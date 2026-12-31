//! Measures the connection to Google Photos, to tell how long work will take.
//!
//! Only Google Photos is asked: three questions time the answers, a few items
//! of the library are read for the download, and test data is sent for the
//! upload. That data is always cut short and never committed, so it does not
//! become an item. No other server takes part.

use crate::hub::locked;
use crate::{Hub, HubError};
use async_trait::async_trait;
use domain::{AccountId, Connection};
use futures_util::StreamExt as _;
use futures_util::future::join_all;
use photos_client::{ApiError, ByteGate, PhotosApi, Stopped};
use rand::RngCore as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use storage::{MediaFilter, SortBy, now_ms};
use tokio::time::Instant;

const KEY: &str = "connection";
/// At once in each direction: one alone does not fill a fast connection.
const LANES: usize = 4;
/// Each direction ends after this time or this much.
const TIME: Duration = Duration::from_secs(6);
const MOST: u64 = 64 << 20;
const TEST_FILE: u64 = 2 * MOST;

/// Counts what passed since it was made. Opening the connections counts too:
/// a handful of bytes at once would look like a speed nobody has.
struct Meter {
    began: Instant,
    passed: AtomicU64,
    last_ms: AtomicU64,
}

impl Meter {
    fn new() -> Arc<Self> {
        Arc::new(Self { began: Instant::now(), passed: AtomicU64::new(0), last_ms: AtomicU64::new(0) })
    }

    /// False when enough passed.
    fn count(&self, bytes: usize) -> bool {
        let spent = self.began.elapsed();
        let passed = self.passed.fetch_add(bytes as u64, Ordering::Relaxed) + bytes as u64;
        self.last_ms.fetch_max(spent.as_millis() as u64, Ordering::Relaxed);
        spent < TIME && passed < MOST
    }

    fn per_second(&self) -> Option<u64> {
        let (passed, ms) = (self.passed.load(Ordering::Relaxed), self.last_ms.load(Ordering::Relaxed));
        (passed > 0).then(|| (passed * 1000 / ms.max(1)).max(1))
    }
}

#[async_trait]
impl ByteGate for Meter {
    async fn pass(&self, bytes: usize) -> Result<(), Stopped> {
        if self.count(bytes) { Ok(()) } else { Err(Stopped) }
    }
}

fn made_up_hash() -> [u8; 20] {
    let mut hash = [0; 20];
    rand::rng().fill_bytes(&mut hash);
    hash
}

async fn read_some(api: &dyn PhotosApi, media_key: &str, meter: &Meter) -> Result<(), ApiError> {
    let urls = api.download_urls(media_key).await?;
    let Some(url) = urls.first() else { return Ok(()) };
    let mut body = api.open_download(url, 0, true).await?.body;
    while let Some(chunk) = body.next().await {
        if !meter.count(chunk?.len()) {
            break;
        }
    }
    Ok(())
}

impl Hub {
    /// The last measurement, as this account can use it: within its limits.
    pub fn connection(&self, account: &AccountId) -> Result<Option<Connection>, HubError> {
        let Some(mut connection) = self.db.value::<Connection>(KEY)? else { return Ok(None) };
        let own = self.db.account_settings(account)?.limits;
        let limits = own.unwrap_or_else(|| self.settings().limits);
        connection.download = connection.download.min(limits.download_bytes_per_s.unwrap_or(u64::MAX));
        connection.upload = connection.upload.min(limits.upload_bytes_per_s.unwrap_or(u64::MAX));
        Ok(Some(connection))
    }

    /// Reads and sends for a few seconds. Changes nothing in the account.
    pub async fn measure_connection(&self, account: &AccountId) -> Result<Connection, HubError> {
        // Both would only see what the other leaves.
        if !locked(&self.running).is_empty() {
            return Err(HubError::Refused("measure_busy"));
        }
        let filter = MediaFilter { sort: SortBy::Largest, ..Default::default() };
        let samples = self.db.list_media(account, &filter, LANES, 0)?;
        if samples.is_empty() {
            return Err(HubError::Refused("measure_empty"));
        }
        let api = self.api(account)?;
        let mut round_trip = Duration::MAX;
        for _ in 0..3 {
            let asked = Instant::now();
            api.find_by_hash(&made_up_hash()).await?;
            round_trip = round_trip.min(asked.elapsed());
        }

        let down = Meter::new();
        // The time also holds when nothing arrives any more.
        let reads = join_all(samples.iter().map(|item| read_some(&*api, &item.media_key, &down)));
        let failed = tokio::time::timeout(TIME * 2, reads).await.unwrap_or_default().into_iter().find_map(Result::err);
        let download = down.per_second().ok_or_else(|| failed.map_or(HubError::Refused("measure_failed"), HubError::Api))?;

        let folder = self.cache_dir();
        std::fs::create_dir_all(&folder)?;
        let file = folder.join(format!("connection-test-{:016x}.tmp", rand::random::<u64>()));
        std::fs::File::create(&file)?.set_len(TEST_FILE)?;
        let up = Meter::new();
        let hashes: Vec<_> = (0..LANES).map(|_| made_up_hash()).collect();
        // The meter stops every one of them long before the end of the file.
        let sends = join_all(hashes.iter().map(|hash| api.upload(&file, TEST_FILE, hash, up.clone())));
        let failed = tokio::time::timeout(TIME * 2, sends).await.unwrap_or_default().into_iter().find_map(Result::err);
        // Windows refuses while a read that was cut short still ends.
        for _ in 0..50 {
            if std::fs::remove_file(&file).is_ok() || !file.exists() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let failed = failed.filter(|error| !matches!(error, ApiError::Stopped));
        let upload = up.per_second().ok_or_else(|| failed.map_or(HubError::Refused("measure_failed"), HubError::Api))?;

        let measured = Connection { at_ms: now_ms(), round_trip_ms: round_trip.as_millis() as u64, download, upload };
        self.db.set_value(KEY, &measured)?;
        Ok(self.connection(account)?.unwrap_or(measured))
    }
}
