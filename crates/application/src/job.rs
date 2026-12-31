//! Steps shared by every kind of transfer.

use crate::error::JobError;
use crate::hub::Hub;
use crate::queue::Finish;
use domain::{MediaItem, StorageMode, TransferPayload, TransferRecord, dedup_key_from_sha1};
use futures_util::StreamExt as _;
use media_engine::{Interrupted, Sha1Stream};
use photos_client::{ApiError, ByteGate as _, CommitUpload, PhotosApi};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncWriteExt as _;
use transfer_engine::{Claim, Control, Gate, Reservation};

/// How often a file is uploaded again after the server did not accept it.
const REFUSALS: u32 = 1;

pub(crate) struct Job {
    pub hub: Arc<Hub>,
    /// Client of `record.account`, checked by [`Hub::api`].
    pub api: Arc<dyn PhotosApi>,
    pub control: Arc<Control>,
    pub record: TransferRecord,
}

pub(crate) struct NewFile<'a> {
    pub path: &'a Path,
    pub size: u64,
    pub sha1: [u8; 20],
    pub name: String,
    pub modified_at_s: i64,
    pub mode: StorageMode,
}

pub(crate) async fn sha1_of(path: PathBuf, control: Arc<Control>) -> Result<media_engine::Hashes, JobError> {
    let hashing = tokio::task::spawn_blocking(move || media_engine::hash_file(&path, |_| control.halted().is_none()));
    match hashing.await.map_err(|_| JobError::Attention("internal"))? {
        Ok(hashes) => Ok(hashes),
        Err(Interrupted::Stopped) => Err(JobError::Halted),
        Err(Interrupted::Io(error)) => Err(error.into()),
    }
}

impl Job {
    pub async fn run(&self) -> Result<Finish, JobError> {
        match &self.record.payload {
            TransferPayload::Upload { path, mode, album } => self.upload(path, *mode, album.as_deref()).await,
            TransferPayload::Download { media_key, destination, layout, sidecar } => {
                self.download(media_key, destination, *layout, *sidecar).await
            }
            TransferPayload::Recovery { item_id } => self.recover(*item_id).await,
            TransferPayload::Replicate { source, media_key, mode, albums, favorite, archived } => {
                self.replicate(source, media_key, *mode, albums, *favorite, *archived).await
            }
        }
    }

    pub fn stage(&self, stage: &str) -> Result<(), JobError> {
        self.check()?;
        self.hub.db.set_transfer_stage(self.record.id, stage)?;
        self.hub.emit(crate::Event::Transfers);
        Ok(())
    }

    pub fn check(&self) -> Result<(), JobError> {
        if self.control.halted().is_some() { Err(JobError::Halted) } else { Ok(()) }
    }

    pub async fn sleep(&self, time: Duration) -> Result<(), JobError> {
        tokio::select! {
            _ = self.control.wait_halt() => Err(JobError::Halted),
            () = tokio::time::sleep(time) => Ok(()),
        }
    }

    /// A pause for what can take the server long, growing up to some minutes.
    pub async fn long_pause(&self, attempt: u32) -> Result<(), JobError> {
        self.sleep(self.hub.tuning.poll * 2u32.pow(attempt.min(7))).await
    }

    /// Pause before look number `attempt`, growing up to eight times.
    pub async fn poll_pause(&self, attempt: u32) -> Result<(), JobError> {
        self.sleep(self.hub.tuning.poll * 2u32.pow(attempt.min(3))).await
    }

    pub fn claim(&self, batch: bool) -> Result<Claim, JobError> {
        let account = self.record.account.clone();
        let account_limit = self.hub.db.account_settings(&account)?.cache_limit_bytes;
        Ok(Claim { account, account_limit, batch })
    }

    pub async fn reserve(&self, bytes: u64, batch: bool) -> Result<Reservation, JobError> {
        let claim = self.claim(batch)?;
        tokio::select! {
            _ = self.control.wait_halt() => Err(JobError::Halted),
            reserved = self.hub.cache.reserve(bytes, &claim) => Ok(reserved?),
        }
    }

    /// Folder for temporary files of this item, inside the account's folder.
    pub fn temp_dir(&self, name: &str) -> PathBuf {
        self.hub.cache_dir().join(self.record.account.as_str()).join(name)
    }

    fn upload_gate(&self) -> Arc<Gate> {
        Arc::new(Gate::new(self.control.clone(), self.hub.lanes(&self.record.account).upload_speed.clone()))
    }

    /// Uploads, commits and confirms with a separate read. The answer to the
    /// commit alone is not taken as proof.
    pub async fn send(&self, file: &NewFile<'_>) -> Result<String, JobError> {
        let mut refused = 0;
        let media_key = loop {
            self.stage("uploading")?;
            self.control.start_stage(file.size, 0);
            // Nothing is in the library before the commit: also a slow answer can be left behind.
            let receipt = tokio::select! {
                biased;
                _ = self.control.wait_halt() => return Err(JobError::Halted),
                receipt = self.api.upload(file.path, file.size, &file.sha1, self.upload_gate()) => receipt?,
            };
            self.stage("committing")?;
            let commit =
                CommitUpload { receipt, file_name: file.name.clone(), sha1: file.sha1, modified_at_s: file.modified_at_s, mode: file.mode };
            match self.commit(&commit).await? {
                Ok(key) => break key,
                // The server now and then does not accept an upload that it
                // took whole. A receipt is for one use, so the file goes again.
                Err(_) if refused < REFUSALS => {
                    refused += 1;
                    self.poll_pause(refused).await?;
                }
                Err(error) => return Err(error.into()),
            }
        };
        self.stage("confirming")?;
        if self.find_committed(&file.sha1).await?.is_none() {
            return Err(JobError::Attention("not_confirmed"));
        }
        self.hub.db.set_transfer_media(self.record.id, &media_key)?;
        Ok(media_key)
    }

    /// The inner error is a refusal that left nothing in the library.
    async fn commit(&self, commit: &CommitUpload) -> Result<Result<String, ApiError>, JobError> {
        for _ in 0..3 {
            match self.api.commit(commit).await {
                Ok(key) => return Ok(Ok(key)),
                // Refused before doing anything.
                Err(error @ (ApiError::Auth(_) | ApiError::RateLimited { .. })) => return Err(error.into()),
                Err(ApiError::Http(status)) if (400..500).contains(&status) && status != 408 => {
                    tracing::warn!(id = self.record.id, status, "commit refused");
                    // An earlier try whose answer was lost may have made it.
                    return Ok(self.api.find_by_hash(&commit.sha1).await?.ok_or(ApiError::Http(status)));
                }
                // Anything else may have created the item: look before repeating.
                Err(error) => {
                    tracing::warn!(id = self.record.id, code = crate::error::api_code(&error), "commit unclear, looking it up");
                    if let Some(key) = self.find_committed(&commit.sha1).await? {
                        return Ok(Ok(key));
                    }
                    if !error.is_transient() {
                        return Err(JobError::Attention("not_confirmed"));
                    }
                }
            }
        }
        Err(JobError::Transient("server_error"))
    }

    async fn find_committed(&self, sha1: &[u8; 20]) -> Result<Option<String>, JobError> {
        for attempt in 0..self.hub.tuning.polls.min(4) {
            if let Some(key) = self.api.find_by_hash(sha1).await? {
                return Ok(Some(key));
            }
            self.poll_pause(attempt).await?;
        }
        Ok(None)
    }

    /// Downloads the original bytes of an item and proves it by hash, or by
    /// size when the server gave no hash. With a `target` the file is resumed
    /// if a part of it exists; without one the data is only checked.
    ///
    /// `listed` is an item the server keeps compressed: what it serves is
    /// another file than the one it has the fingerprint of. That file has to
    /// be whole and show what the library lists, and is never put together
    /// from two answers.
    pub async fn fetch(
        &self,
        api: &Arc<dyn PhotosApi>,
        media_key: &str,
        target: Option<&Path>,
        sha1: Option<[u8; 20]>,
        size: u64,
        listed: Option<&MediaItem>,
    ) -> Result<Fetched, JobError> {
        let gate = Gate::new(self.control.clone(), self.hub.lanes(api.account()).download_speed.clone());
        let mut last = JobError::Attention("unavailable");
        for attempt in 0..5u32 {
            self.check()?;
            // Signed addresses expire, so each round asks for new ones.
            let urls = match api.download_urls(media_key).await {
                Err(ApiError::Http(404 | 410)) => return Err(JobError::Attention("unavailable")),
                urls => urls?,
            };
            let mut interrupted = false;
            for url in urls {
                match self.fetch_url(api, &url, target, (sha1, size, listed), &gate).await {
                    Ok(fetched) => return Ok(fetched),
                    Err(error @ JobError::Transient(_)) => {
                        interrupted = true;
                        last = error;
                        break;
                    }
                    Err(error @ JobError::Attention(_)) => {
                        // Not the original: this address served something else.
                        last = error;
                        if let Some(target) = target {
                            tokio::fs::File::create(target).await?;
                        }
                    }
                    Err(error) => return Err(error),
                }
            }
            if !interrupted {
                break;
            }
            self.poll_pause(attempt).await?;
        }
        Err(last)
    }

    async fn fetch_url(
        &self,
        api: &Arc<dyn PhotosApi>,
        url: &str,
        target: Option<&Path>,
        (sha1, size, listed): (Option<[u8; 20]>, u64, Option<&MediaItem>),
        gate: &Gate,
    ) -> Result<Fetched, JobError> {
        // The size of a file the server makes itself is not known before.
        let full = if listed.is_some() { 0 } else { size };
        let mut announced = None;
        let (mut hasher, mut done) = match target {
            Some(path) if listed.is_none() && path.exists() => hash_part(path.to_owned()).await?,
            _ => Default::default(),
        };
        if full > 0 && done > full {
            (hasher, done) = Default::default();
        }
        if full == 0 || done < full {
            let download = match api.open_download(url, done, listed.is_none()).await {
                // The part is not a prefix the server accepts.
                Err(ApiError::Http(416)) => {
                    (hasher, done) = Default::default();
                    api.open_download(url, 0, listed.is_none()).await?
                }
                Err(ApiError::Http(400..=499)) => return Err(JobError::Attention("unavailable")),
                download => download?,
            };
            if download.offset != done {
                (hasher, done) = Default::default();
            }
            let mut file = match target {
                Some(path) => {
                    let file = tokio::fs::OpenOptions::new().write(true).create(true).truncate(false).open(path).await?;
                    file.set_len(done).await?;
                    let mut file = tokio::io::BufWriter::with_capacity(1 << 20, file);
                    tokio::io::AsyncSeekExt::seek(&mut file, std::io::SeekFrom::Start(done)).await?;
                    Some(file)
                }
                None => None,
            };
            announced = download.total;
            self.control.start_stage(download.total.unwrap_or(size), done);
            let mut body = download.body;
            let mut result = Ok(());
            while let Some(chunk) = body.next().await {
                let chunk = match chunk {
                    Ok(chunk) => chunk,
                    Err(error) => {
                        result = Err(JobError::from(error));
                        break;
                    }
                };
                if gate.pass(chunk.len()).await.is_err() {
                    result = Err(JobError::Halted);
                    break;
                }
                if let Some(file) = &mut file {
                    file.write_all(&chunk).await?;
                }
                hasher.update(&chunk);
                done += chunk.len() as u64;
            }
            if let Some(mut file) = file {
                file.flush().await?;
                file.get_ref().sync_all().await?;
            }
            result?;
            if download.total.is_some_and(|total| done < total) {
                return Err(JobError::Transient("network"));
            }
        }
        let digest = hasher.finish();
        let fetched = Fetched { sha1: digest, size: done, exact: true };
        match (sha1, listed, target) {
            (Some(expected), ..) if digest == expected => Ok(fetched),
            (None, ..) if size > 0 && done == size => Ok(fetched),
            (_, Some(item), Some(path)) if announced == Some(done) && shows(path.to_owned(), item).await? => {
                Ok(Fetched { exact: false, ..fetched })
            }
            (_, Some(_), _) => Err(JobError::Attention("served_unproven")),
            (Some(_), None, _) => Err(JobError::Attention("hash_mismatch")),
            (None, None, _) => Err(JobError::Attention("size_mismatch")),
        }
    }

    /// Downloads an item to `target` and proves it in the way it allows.
    pub async fn fetch_item(&self, api: &Arc<dyn PhotosApi>, item: &MediaItem, target: &Path) -> Result<Fetched, JobError> {
        let listed = (!item.is_original_quality).then_some(item);
        self.fetch(api, &item.media_key, Some(target), item.content_sha1(), item.size_bytes, listed).await
    }

    /// Waits until the library shows the item with this key.
    pub async fn wait_for_item(&self, media_key: &str, ready: impl Fn(&MediaItem) -> bool) -> Result<Option<MediaItem>, JobError> {
        let mut last = None;
        for attempt in 0..self.hub.tuning.polls {
            self.refresh().await?;
            last = self.hub.db.media_by_key(&self.record.account, media_key)?;
            if last.as_ref().is_some_and(&ready) {
                break;
            }
            self.poll_pause(attempt).await?;
        }
        Ok(last)
    }

    pub async fn refresh(&self) -> Result<(), JobError> {
        self.check()?;
        self.hub.refresh(&self.record.account).await.map_err(|error| match error {
            crate::HubError::Api(error) => error.into(),
            crate::HubError::Storage(error) => error.into(),
            error => JobError::Blocked(error.code()),
        })
    }

    /// Finds the private album with this title or creates it, once.
    pub async fn add_to_titled_album(&self, title: &str, media_key: &str) -> Result<(), JobError> {
        let account = &self.record.account;
        let known = self.hub.with_slot(account, |slot| slot.albums.clone());
        let mut known = known.lock().await;
        let keys = [media_key.to_owned()];
        let existing = match known.get(title) {
            Some(key) => Some(key.clone()),
            None => {
                let albums = self.hub.db.albums(account)?;
                let own = albums.into_iter().find(|a| a.title == title && a.sharing == domain::AlbumSharing::Private);
                own.map(|album| album.album_key)
            }
        };
        let key = match existing {
            Some(key) => {
                self.api.add_to_album(&key, &keys).await?;
                key
            }
            None => self.api.create_album(title, &keys).await?,
        };
        known.insert(title.to_owned(), key);
        Ok(())
    }
}

/// A proven download.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Fetched {
    pub sha1: [u8; 20],
    pub size: u64,
    /// These are the bytes that were sent to the server once.
    pub exact: bool,
}

/// Whether the file is whole and shows what the library lists.
async fn shows(path: PathBuf, item: &MediaItem) -> Result<bool, JobError> {
    let (width, height, duration, video) = (item.width, item.height, item.duration_ms, item.kind == domain::MediaKind::Video);
    let shape = tokio::task::spawn_blocking(move || media_engine::read_shape(&path)).await.map_err(|_| JobError::Attention("internal"))?;
    match shape {
        Ok(shape) => Ok(shape.shows(width, height, duration, video)),
        Err(media_engine::ServedError::Io(error)) => Err(error.into()),
        Err(_) => Ok(false),
    }
}

/// Room for a file that the server makes: often larger than what it lists.
pub(crate) fn expected_size(item: &MediaItem) -> u64 {
    if item.is_original_quality { item.size_bytes } else { item.size_bytes.saturating_mul(2) }
}

async fn hash_part(path: PathBuf) -> Result<(Sha1Stream, u64), JobError> {
    let read = move || -> std::io::Result<(Sha1Stream, u64)> {
        let (mut file, mut hasher, mut size) = (std::fs::File::open(path)?, Sha1Stream::default(), 0);
        let mut buffer = vec![0; 1 << 20];
        loop {
            match file.read(&mut buffer)? {
                0 => return Ok((hasher, size)),
                read => {
                    hasher.update(&buffer[..read]);
                    size += read as u64;
                }
            }
        }
    };
    Ok(tokio::task::spawn_blocking(read).await.map_err(|_| JobError::Attention("internal"))??)
}

pub(crate) fn dedup_of(sha1: &[u8; 20]) -> String {
    dedup_key_from_sha1(sha1)
}
