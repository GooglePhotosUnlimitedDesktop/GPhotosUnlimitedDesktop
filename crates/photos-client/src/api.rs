use crate::Result;
use async_trait::async_trait;
use bytes::Bytes;
use domain::{AccountId, StorageMode};
use futures_util::stream::BoxStream;
use photos_protocol::library::LibraryPage;
use photos_protocol::messages::UploadReceipt;
use std::path::Path;
use std::sync::Arc;

/// Returned by a [`ByteGate`] when the transfer must end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stopped;

/// Called before every chunk: limits speed, pauses, cancels, counts progress.
#[async_trait]
pub trait ByteGate: Send + Sync {
    async fn pass(&self, bytes: usize) -> std::result::Result<(), Stopped>;
    /// The body starts again from its first byte.
    fn restart(&self) {}
}

pub struct NoGate;

#[async_trait]
impl ByteGate for NoGate {
    async fn pass(&self, _: usize) -> std::result::Result<(), Stopped> {
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct CommitUpload {
    pub receipt: UploadReceipt,
    pub file_name: String,
    pub sha1: [u8; 20],
    pub modified_at_s: i64,
    pub mode: StorageMode,
}

pub struct Download {
    /// Offset the server actually starts from. Zero when it ignored the range.
    pub offset: u64,
    /// Size of the whole file, when declared.
    pub total: Option<u64>,
    pub body: BoxStream<'static, Result<Bytes>>,
}

/// Operations on one account.
#[async_trait]
pub trait PhotosApi: Send + Sync {
    fn account(&self) -> &AccountId;

    /// Renews the session and makes one harmless read.
    async fn validate(&self) -> Result<()>;

    async fn sync_state(&self, sync_token: &str) -> Result<LibraryPage>;
    async fn initial_page(&self, resume_token: &str) -> Result<LibraryPage>;
    async fn delta_page(&self, sync_token: &str, resume_token: &str) -> Result<LibraryPage>;

    async fn find_by_hash(&self, sha1: &[u8; 20]) -> Result<Option<String>>;
    async fn upload(&self, path: &Path, size: u64, sha1: &[u8; 20], gate: Arc<dyn ByteGate>) -> Result<UploadReceipt>;
    /// Sent once. After a transient error the caller must look the content up
    /// by hash before trying again.
    async fn commit(&self, commit: &CommitUpload) -> Result<String>;

    async fn download_urls(&self, media_key: &str) -> Result<Vec<String>>;
    /// `split` allows several answers side by side: only for a file whose hash
    /// is known, since nothing else proves that the parts belong together.
    async fn open_download(&self, url: &str, offset: u64, split: bool) -> Result<Download>;
    async fn thumbnail(&self, media_key: &str, width: u32, height: u32) -> Result<Bytes>;

    async fn create_album(&self, title: &str, media_keys: &[String]) -> Result<String>;
    async fn add_to_album(&self, album_key: &str, media_keys: &[String]) -> Result<()>;
    async fn trash(&self, dedup_keys: &[String]) -> Result<()>;
    async fn restore(&self, dedup_keys: &[String]) -> Result<()>;
    /// Deletes trashed items for good. Sent once, like `trash`.
    async fn delete_forever(&self, dedup_keys: &[String]) -> Result<()>;
    async fn set_caption(&self, dedup_key: &str, caption: &str) -> Result<()>;
    async fn set_favorite(&self, dedup_key: &str, favorite: bool) -> Result<()>;
    async fn set_archived(&self, dedup_keys: &[String], archived: bool) -> Result<()>;
}
