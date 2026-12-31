//! Applies the concurrency limits to every call, in one place.

use async_trait::async_trait;
use bytes::Bytes;
use domain::{AccountId, TransferLimits};
use futures_util::StreamExt as _;
use photos_client::{ByteGate, CommitUpload, Download, PhotosApi, Result};
use photos_protocol::library::LibraryPage;
use photos_protocol::messages::UploadReceipt;
use std::path::Path;
use std::sync::{Arc, RwLock};
use transfer_engine::{Bandwidth, Hint, Limiter};

/// Limits shared by the accounts that use the global settings, or owned by an
/// account that has its own.
pub(crate) struct Lanes {
    pub uploads: Arc<Limiter>,
    pub downloads: Arc<Limiter>,
    pub operations: Arc<Limiter>,
    pub upload_speed: Arc<Bandwidth>,
    pub download_speed: Arc<Bandwidth>,
}

impl Lanes {
    pub fn new(limits: &TransferLimits) -> Arc<Self> {
        // Only where "automatic" begins; it grows from here.
        let cores = std::thread::available_parallelism().map_or(4, usize::from);
        Arc::new(Self {
            // One connection to a distant server fills little of a fast line.
            uploads: Limiter::new(limits.uploads, cores.max(8)),
            downloads: Limiter::new(limits.downloads, cores.max(8)),
            operations: Limiter::new(limits.operations, cores * 2),
            upload_speed: Arc::new(Bandwidth::new(limits.upload_bytes_per_s)),
            download_speed: Arc::new(Bandwidth::new(limits.download_bytes_per_s)),
        })
    }

    pub fn apply(&self, limits: &TransferLimits) {
        self.uploads.set_mode(limits.uploads);
        self.downloads.set_mode(limits.downloads);
        self.operations.set_mode(limits.operations);
        self.upload_speed.set_limit(limits.upload_bytes_per_s);
        self.download_speed.set_limit(limits.download_bytes_per_s);
    }

    pub fn report(&self, hint: Hint) {
        for limiter in [&self.uploads, &self.downloads, &self.operations] {
            limiter.report(hint);
        }
    }
}

/// Follows an account when it switches between global and own limits.
pub(crate) type LaneSlot = Arc<RwLock<Arc<Lanes>>>;

pub(crate) fn lanes(slot: &LaneSlot) -> Arc<Lanes> {
    slot.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
}

pub(crate) struct Governed {
    pub api: Arc<dyn PhotosApi>,
    pub lanes: LaneSlot,
}

impl Governed {
    async fn small<T>(&self, call: impl Future<Output = Result<T>>) -> Result<T> {
        let lanes = lanes(&self.lanes);
        let _permit = lanes.operations.acquire().await;
        let result = call.await;
        if result.is_ok() {
            lanes.operations.report(Hint::Success);
        }
        result
    }
}

#[async_trait]
impl PhotosApi for Governed {
    fn account(&self) -> &AccountId {
        self.api.account()
    }

    async fn validate(&self) -> Result<()> {
        self.small(self.api.validate()).await
    }

    async fn sync_state(&self, sync_token: &str) -> Result<LibraryPage> {
        self.small(self.api.sync_state(sync_token)).await
    }

    async fn initial_page(&self, resume_token: &str) -> Result<LibraryPage> {
        self.small(self.api.initial_page(resume_token)).await
    }

    async fn delta_page(&self, sync_token: &str, resume_token: &str) -> Result<LibraryPage> {
        self.small(self.api.delta_page(sync_token, resume_token)).await
    }

    async fn find_by_hash(&self, sha1: &[u8; 20]) -> Result<Option<String>> {
        self.small(self.api.find_by_hash(sha1)).await
    }

    async fn upload(&self, path: &Path, size: u64, sha1: &[u8; 20], gate: Arc<dyn ByteGate>) -> Result<UploadReceipt> {
        let lanes = lanes(&self.lanes);
        let _permit = lanes.uploads.acquire().await;
        let result = self.api.upload(path, size, sha1, gate).await;
        if result.is_ok() {
            lanes.uploads.report(Hint::Success);
        }
        result
    }

    async fn commit(&self, commit: &CommitUpload) -> Result<String> {
        self.small(self.api.commit(commit)).await
    }

    async fn download_urls(&self, media_key: &str) -> Result<Vec<String>> {
        self.small(self.api.download_urls(media_key)).await
    }

    /// The permit lives as long as the body.
    async fn open_download(&self, url: &str, offset: u64, split: bool) -> Result<Download> {
        let lanes = lanes(&self.lanes);
        let permit = lanes.downloads.acquire().await;
        let download = self.api.open_download(url, offset, split).await?;
        lanes.downloads.report(Hint::Success);
        let body = download.body.map(move |chunk| {
            let _held = &permit;
            chunk
        });
        Ok(Download { body: body.boxed(), ..download })
    }

    async fn thumbnail(&self, media_key: &str, width: u32, height: u32) -> Result<Bytes> {
        self.small(self.api.thumbnail(media_key, width, height)).await
    }

    async fn create_album(&self, title: &str, media_keys: &[String]) -> Result<String> {
        self.small(self.api.create_album(title, media_keys)).await
    }

    async fn add_to_album(&self, album_key: &str, media_keys: &[String]) -> Result<()> {
        self.small(self.api.add_to_album(album_key, media_keys)).await
    }

    async fn trash(&self, dedup_keys: &[String]) -> Result<()> {
        self.small(self.api.trash(dedup_keys)).await
    }

    async fn restore(&self, dedup_keys: &[String]) -> Result<()> {
        self.small(self.api.restore(dedup_keys)).await
    }

    async fn delete_forever(&self, dedup_keys: &[String]) -> Result<()> {
        self.small(self.api.delete_forever(dedup_keys)).await
    }

    async fn set_caption(&self, dedup_key: &str, caption: &str) -> Result<()> {
        self.small(self.api.set_caption(dedup_key, caption)).await
    }

    async fn set_favorite(&self, dedup_key: &str, favorite: bool) -> Result<()> {
        self.small(self.api.set_favorite(dedup_key, favorite)).await
    }

    async fn set_archived(&self, dedup_keys: &[String], archived: bool) -> Result<()> {
        self.small(self.api.set_archived(dedup_keys, archived)).await
    }
}
