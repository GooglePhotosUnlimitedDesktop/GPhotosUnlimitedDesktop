//! A Google Photos stand-in that lives in memory and can misbehave on demand.
#![allow(dead_code)] // Each test file uses a part of it.

use application::{Connector, Hub, HubError, Paths, Tuning};
use async_trait::async_trait;
use bytes::Bytes;
use domain::{
    AccountId, Album, AlbumSharing, MediaItem, MediaKind, Origin, Profile, QuotaState, RecoveryOptions, StorageMode, TransferRecord,
    TransferState, dedup_key_from_sha1,
};
use futures_util::StreamExt as _;
use media_engine::Sha1Stream;
use photos_client::{ApiError, AuthError, ByteGate, CommitUpload, Download, HttpOptions, PhotosApi, Result};
use photos_protocol::library::LibraryPage;
use photos_protocol::messages::UploadReceipt;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use storage::{MemoryVault, SecretVault};
use tempfile::TempDir;

#[derive(Default)]
pub struct State {
    pub items: Vec<MediaItem>,
    pub entries: Vec<MediaItem>,
    pub albums: Vec<Album>,
    pub content: HashMap<String, Bytes>,
    uploads: Vec<Bytes>,
    next: usize,

    /// Quota given to new items: `None` means no accounting at all.
    pub new_quota: Option<u64>,
    /// New items with these names are charged, whatever `new_quota` says.
    pub charge_names: Vec<String>,
    /// Becomes the quota of every free item after this many library reads.
    pub charge_after_reads: Option<(usize, u64)>,
    /// The commit creates the item, but its answer is lost.
    pub lose_commit_answers: usize,
    /// Commits refused before anything is created.
    pub refuse_commits: usize,
    /// Downloads stop after this many bytes, this many times.
    pub cut_downloads: (usize, usize),
    /// Requests to trash these keys succeed but change nothing.
    pub ignore_trash_of: Vec<String>,
    pub expired: bool,
    pub offline: bool,
    /// Free items start to cost this once something is trashed.
    pub charge_after_trash: Option<u64>,
    /// Requests to restore succeed but change nothing.
    pub ignore_restores: bool,
    pub garbled: bool,
    pub upload_delay: Duration,
    /// After the first commit, uploads wait until this many run together.
    pub gather: usize,
    /// Serves other bytes than it lists.
    pub corrupt_downloads: bool,
    /// What is made of a file sent to be compressed.
    pub compressed_into: Option<(Vec<u8>, (u32, u32), i64)>,
    /// After answering this many lookups by content, no content is found.
    pub forget_after_finds: Option<usize>,
    /// Library reads until the date of a new item is known.
    pub late_details: usize,

    pub commits: usize,
    pub trash_requests: Vec<Vec<String>>,
    pub delete_requests: Vec<Vec<String>>,
    /// Requests to delete forever succeed but change nothing.
    pub ignore_deletes: bool,
    deleted: Vec<String>,
    pub uploading: usize,
    pub most_uploads: usize,
    pub downloaded: usize,
}

#[derive(Default)]
pub struct Server(Mutex<State>);

pub fn sha1(bytes: &[u8]) -> [u8; 20] {
    let mut hash = Sha1Stream::default();
    hash.update(bytes);
    hash.finish()
}

/// A small valid JPEG whose content depends on `seed`.
pub fn jpeg(seed: u8) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    let image = image::RgbImage::from_fn(24, 24, |x, y| image::Rgb([seed, x as u8 * 9, y as u8 * 9]));
    image.write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
    out.into_inner()
}

/// A structurally valid MP4 without a real picture.
pub fn mp4(seed: u8, size: usize) -> Vec<u8> {
    let mut out = b"\0\0\0\x10ftypisom\0\0\0\0".to_vec();
    out.extend((size as u32 + 8).to_be_bytes());
    out.extend(b"mdat");
    out.extend((0..size).map(|n| (n as u8).wrapping_mul(31) ^ seed));
    out
}

/// A whole video with an index: what the server makes of a compressed item.
pub fn movie(seed: u8, (width, height): (u16, u16), duration_ms: u32, size: usize) -> Vec<u8> {
    let part = |kind: &[u8; 4], body: &[u8]| [&(body.len() as u32 + 8).to_be_bytes()[..], kind, body].concat();
    let header = [&[0; 12][..], &1000u32.to_be_bytes(), &duration_ms.to_be_bytes(), &[0; 80]].concat();
    let picture = [&[0; 76][..], &width.to_be_bytes(), &[0; 2], &height.to_be_bytes(), &[0; 2]].concat();
    let index = [part(b"mvhd", &header), part(b"trak", &part(b"tkhd", &picture))].concat();
    [part(b"ftyp", b"mp42\0\0\0\0"), part(b"moov", &index), part(b"mdat", &vec![seed; size])].concat()
}

impl Server {
    pub fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// Puts an item that costs its own size into the library.
    pub fn add(&self, name: &str, content: Vec<u8>) -> MediaItem {
        let mut state = self.state();
        state.next += 1;
        let item = MediaItem {
            media_key: format!("item-{}", state.next),
            dedup_key: dedup_key_from_sha1(&sha1(&content)),
            is_canonical: true,
            file_name: name.into(),
            kind: if name.ends_with(".mp4") { MediaKind::Video } else { MediaKind::Photo },
            size_bytes: content.len() as u64,
            quota: QuotaState::Charged(content.len() as u64),
            origin: Origin::Own,
            taken_at_ms: 1_700_000_000_000,
            is_original_quality: true,
            ..Default::default()
        };
        state.content.insert(item.media_key.clone(), content.into());
        state.items.push(item.clone());
        item
    }

    /// An item kept compressed: listed with the fingerprint of the file that
    /// was sent and a size of its own, served as `served`.
    pub fn add_compressed(&self, name: &str, served: Vec<u8>, size: (u32, u32), duration_ms: Option<i64>) -> MediaItem {
        let sent = self.add(name, [b"sent once: ", name.as_bytes()].concat());
        self.edit(&sent.media_key, |item| {
            item.is_original_quality = false;
            item.size_bytes = 700;
            item.quota = QuotaState::Charged(700);
            (item.width, item.height, item.duration_ms) = (Some(size.0), Some(size.1), duration_ms);
        });
        self.state().content.insert(sent.media_key.clone(), served.into());
        self.item(&sent.media_key)
    }

    pub fn item(&self, key: &str) -> MediaItem {
        self.state().items.iter().find(|item| item.media_key == key).unwrap().clone()
    }

    pub fn edit(&self, key: &str, change: impl FnOnce(&mut MediaItem)) {
        change(self.state().items.iter_mut().find(|item| item.media_key == key).unwrap());
    }

    pub fn active(&self) -> Vec<MediaItem> {
        self.state().items.iter().filter(|item| !item.is_trashed()).cloned().collect()
    }
}

struct Api {
    account: AccountId,
    server: Arc<Server>,
}

impl Api {
    fn state(&self) -> Result<MutexGuard<'_, State>> {
        let state = self.server.state();
        match () {
            () if state.offline => Err(ApiError::Network("test")),
            () if state.expired => Err(ApiError::Auth(AuthError::Rejected)),
            () => Ok(state),
        }
    }

    fn change(&self, keys: &[String], change: impl Fn(&mut MediaItem)) -> Result<()> {
        self.state()?.items.iter_mut().filter(|item| keys.contains(&item.dedup_key)).for_each(change);
        Ok(())
    }
}

#[async_trait]
impl PhotosApi for Api {
    fn account(&self) -> &AccountId {
        &self.account
    }

    async fn validate(&self) -> Result<()> {
        self.state().map(drop)
    }

    async fn sync_state(&self, _: &str) -> Result<LibraryPage> {
        let mut state = self.state()?;
        if state.garbled {
            return Err(ApiError::Protocol(photos_protocol::ProtocolError::Malformed("test")));
        }
        if let Some((reads, bytes)) = state.charge_after_reads {
            if reads == 0 {
                let free = state.items.iter_mut().filter(|item| item.quota == QuotaState::Free);
                free.for_each(|item| item.quota = QuotaState::Charged(bytes));
            } else {
                state.charge_after_reads = Some((reads - 1, bytes));
            }
        }
        let mut items: Vec<_> = state.items.iter().chain(&state.entries).cloned().collect();
        if state.late_details > 0 && items.iter().any(|item| item.quota == QuotaState::Free) {
            state.late_details -= 1;
            items.iter_mut().filter(|item| item.quota == QuotaState::Free).for_each(|item| item.taken_at_ms = 0);
        }
        Ok(LibraryPage {
            sync_token: "same".into(),
            items,
            albums: state.albums.clone(),
            deleted_media_keys: state.deleted.clone(),
            ..Default::default()
        })
    }

    async fn initial_page(&self, _: &str) -> Result<LibraryPage> {
        unreachable!("the first answer has no further pages")
    }

    async fn delta_page(&self, _: &str, _: &str) -> Result<LibraryPage> {
        unreachable!("the first answer has no further pages")
    }

    async fn find_by_hash(&self, sha1: &[u8; 20]) -> Result<Option<String>> {
        let key = dedup_key_from_sha1(sha1);
        let mut state = self.state()?;
        let found = state.items.iter().find(|item| item.dedup_key == key).map(|item| item.media_key.clone());
        if found.is_some()
            && let Some(left) = &mut state.forget_after_finds
        {
            if *left == 0 {
                return Ok(None);
            }
            *left -= 1;
        }
        Ok(found)
    }

    async fn upload(&self, path: &Path, size: u64, _: &[u8; 20], gate: Arc<dyn ByteGate>) -> Result<UploadReceipt> {
        let delay = {
            let mut state = self.state()?;
            state.uploading += 1;
            state.most_uploads = state.most_uploads.max(state.uploading);
            state.upload_delay
        };
        let passed = gate.pass(size as usize).await;
        tokio::time::sleep(delay).await;
        for _ in 0..1000 {
            let gathered = {
                let state = self.state()?;
                state.commits == 0 || state.most_uploads >= state.gather
            };
            if gathered {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let mut state = self.state()?;
        state.uploading -= 1;
        passed.map_err(|_| ApiError::Stopped)?;
        state.uploads.push(std::fs::read(path).map_err(|_| ApiError::LocalFile)?.into());
        // Field 1 = 2, field 2 = the number of the upload.
        Ok(UploadReceipt::parse(&[8, 2, 18, 1, state.uploads.len() as u8]).unwrap())
    }

    async fn commit(&self, commit: &CommitUpload) -> Result<String> {
        let mut state = self.state()?;
        state.commits += 1;
        if state.refuse_commits > 0 {
            state.refuse_commits -= 1;
            return Err(ApiError::Http(400));
        }
        let content = state.uploads.iter().rev().find(|content| sha1(content) == commit.sha1).unwrap().clone();
        let dedup_key = dedup_key_from_sha1(&commit.sha1);
        if let Some(existing) = state.items.iter().find(|item| item.dedup_key == dedup_key) {
            return Ok(existing.media_key.clone());
        }
        state.next += 1;
        let new_quota = if state.charge_names.contains(&commit.file_name) { Some(9) } else { state.new_quota };
        let mut content = content;
        let mut item = MediaItem {
            media_key: format!("item-{}", state.next),
            dedup_key,
            is_canonical: true,
            file_name: commit.file_name.clone(),
            size_bytes: content.len() as u64,
            quota: new_quota.map_or(QuotaState::Unknown, |bytes| QuotaState::from_stored(Some(bytes as i64))),
            origin: Origin::Own,
            taken_at_ms: commit.modified_at_s * 1000,
            is_original_quality: commit.mode != StorageMode::StorageSaver,
            ..Default::default()
        };
        if commit.mode == StorageMode::StorageSaver
            && let Some((made, size, duration)) = state.compressed_into.clone()
        {
            item.size_bytes = made.len() as u64 / 2;
            (item.width, item.height, item.duration_ms) = (Some(size.0), Some(size.1), Some(duration));
            content = made.into();
        }
        state.content.insert(item.media_key.clone(), content);
        state.items.push(item.clone());
        if state.lose_commit_answers > 0 {
            state.lose_commit_answers -= 1;
            return Err(ApiError::Http(500));
        }
        Ok(item.media_key)
    }

    async fn download_urls(&self, media_key: &str) -> Result<Vec<String>> {
        Ok(vec![self.state()?.content.contains_key(media_key).then(|| media_key.to_owned()).ok_or(ApiError::Http(404))?])
    }

    async fn open_download(&self, url: &str, offset: u64, _: bool) -> Result<Download> {
        let mut state = self.state()?;
        let mut content = state.content[url].to_vec();
        if state.corrupt_downloads {
            content[0] ^= 1;
        }
        let total = content.len() as u64;
        let mut chunks: Vec<Result<Bytes>> =
            Bytes::from(content).slice(offset as usize..).chunks(1000).map(|c| Ok(Bytes::copy_from_slice(c))).collect();
        if state.cut_downloads.1 > 0 {
            state.cut_downloads.1 -= 1;
            chunks.truncate(state.cut_downloads.0.div_ceil(1000));
            chunks.push(Err(ApiError::Network("cut")));
        }
        state.downloaded += chunks.iter().flatten().map(Bytes::len).sum::<usize>();
        Ok(Download { offset, total: Some(total), body: futures_util::stream::iter(chunks).boxed() })
    }

    async fn thumbnail(&self, media_key: &str, _: u32, _: u32) -> Result<Bytes> {
        Ok(self.state()?.content.get(media_key).cloned().unwrap_or_default())
    }

    async fn create_album(&self, title: &str, media_keys: &[String]) -> Result<String> {
        let key = format!("album-{title}");
        self.state()?.albums.push(Album {
            album_key: key.clone(),
            collection_id: format!("collection-{title}"),
            title: title.into(),
            total_items: 0,
            sharing: AlbumSharing::Private,
        });
        self.add_to_album(&key, media_keys).await?;
        Ok(key)
    }

    async fn add_to_album(&self, album_key: &str, media_keys: &[String]) -> Result<()> {
        let mut state = self.state()?;
        let collection_id = state.albums.iter().find(|album| album.album_key == album_key).unwrap().collection_id.clone();
        for key in media_keys {
            let item = state.items.iter().find(|item| item.media_key == *key).unwrap().clone();
            let entry =
                MediaItem { media_key: format!("{key}-in-{album_key}"), is_canonical: false, collection_id: collection_id.clone(), ..item };
            state.entries.push(entry);
        }
        Ok(())
    }

    async fn trash(&self, dedup_keys: &[String]) -> Result<()> {
        let ignored = {
            let mut state = self.state()?;
            state.trash_requests.push(dedup_keys.to_vec());
            if let Some(bytes) = state.charge_after_trash {
                let free = state.items.iter_mut().filter(|item| item.quota == QuotaState::Free);
                free.for_each(|item| item.quota = QuotaState::Charged(bytes));
            }
            state.ignore_trash_of.clone()
        };
        let keys: Vec<_> = dedup_keys.iter().filter(|key| !ignored.contains(key)).cloned().collect();
        self.change(&keys, |item| item.trashed_at_ms = 1)
    }

    async fn restore(&self, dedup_keys: &[String]) -> Result<()> {
        if self.state()?.ignore_restores {
            return Ok(());
        }
        self.change(dedup_keys, |item| item.trashed_at_ms = 0)
    }

    async fn delete_forever(&self, dedup_keys: &[String]) -> Result<()> {
        let mut state = self.state()?;
        state.delete_requests.push(dedup_keys.to_vec());
        if !state.ignore_deletes {
            let (gone, kept) = std::mem::take(&mut state.items).into_iter().partition(|item| dedup_keys.contains(&item.dedup_key));
            state.items = kept;
            state.deleted.extend(Vec::into_iter(gone).map(|item: MediaItem| item.media_key));
        }
        Ok(())
    }

    async fn set_caption(&self, dedup_key: &str, caption: &str) -> Result<()> {
        self.change(&[dedup_key.to_owned()], |item| item.caption = Some(caption.to_owned()))
    }

    async fn set_favorite(&self, dedup_key: &str, favorite: bool) -> Result<()> {
        self.change(&[dedup_key.to_owned()], |item| item.is_favorite = favorite)
    }

    async fn set_archived(&self, dedup_keys: &[String], archived: bool) -> Result<()> {
        self.change(dedup_keys, |item| item.is_archived = archived)
    }
}

struct Network(HashMap<String, Arc<Server>>);

#[async_trait]
impl Connector for Network {
    async fn sign_in(&self, token: &str, _: &HttpOptions) -> std::result::Result<(String, String), HubError> {
        Ok((token.to_owned(), token.to_owned()))
    }

    fn connect(&self, secret: &str, _: HttpOptions) -> std::result::Result<Arc<dyn PhotosApi>, HubError> {
        let server = self.0.get(secret).ok_or(HubError::NotSignedIn)?.clone();
        Ok(Arc::new(Api { account: AccountId::from_email(secret), server }))
    }
}

pub struct World {
    pub hub: Arc<Hub>,
    pub dir: TempDir,
    pub a: AccountId,
    pub b: AccountId,
    pub server_a: Arc<Server>,
    pub server_b: Arc<Server>,
    vault: Arc<dyn SecretVault>,
}

fn open(dir: &TempDir, servers: &[(&str, &Arc<Server>)], vault: Arc<dyn SecretVault>, late: Duration) -> Arc<Hub> {
    let network = Network(servers.iter().map(|(email, server)| ((*email).to_owned(), (*server).clone())).collect());
    let ms = Duration::from_millis;
    let tuning = Tuning { poll: ms(1), polls: 4, late, requeue: ms(5), quiet_for: Duration::ZERO };
    Hub::open(Paths { data: dir.path().join("data") }, vault, Arc::new(network), tuning).unwrap()
}

impl World {
    /// Two signed-in accounts whose new items are free, with the queue
    /// running and no waiting time between the quota checks.
    pub async fn new() -> Self {
        // Enough for a few looks; tests that count on it take a patient one.
        Self::waiting(Duration::from_millis(50)).await
    }

    /// One that waits up to `late` for details that are listed late.
    pub async fn waiting(late: Duration) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (server_a, server_b) = (Arc::new(Server::default()), Arc::new(Server::default()));
        for server in [&server_a, &server_b] {
            server.state().new_quota = Some(0);
        }
        let vault: Arc<dyn SecretVault> = Arc::new(MemoryVault::default());
        let hub = open(&dir, &[("a@example.com", &server_a), ("b@example.com", &server_b)], vault.clone(), late);
        hub.update_settings(|settings| {
            settings.experimental_enabled = true;
            settings.settle_seconds = 0;
            settings.free_space_reserve = domain::SpaceReserve::Custom(0);
        })
        .unwrap();
        let sign_in = async |email: &str| -> Profile { hub.sign_in(email).await.unwrap() };
        let (a, b) = (sign_in("a@example.com").await.id, sign_in("b@example.com").await.id);
        hub.start();
        Self { hub, dir, a, b, server_a, server_b, vault }
    }

    /// Ends the application and starts it again on the same data.
    pub async fn restart(&mut self) {
        self.hub.shutdown().await;
        self.hub = open(
            &self.dir,
            &[("a@example.com", &self.server_a), ("b@example.com", &self.server_b)],
            self.vault.clone(),
            Duration::from_millis(50),
        );
        self.hub.start();
    }

    pub fn file(&self, name: &str, content: &[u8]) -> std::path::PathBuf {
        let path = self.dir.path().join("files").join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, content).unwrap();
        path
    }

    pub async fn recover(&self, account: &AccountId, options: &RecoveryOptions) -> usize {
        let plan = self.hub.scan_recovery(account).await.unwrap();
        self.hub.start_recovery(account, &plan.eligible, options).unwrap()
    }

    pub fn transfers(&self, account: &AccountId) -> Vec<TransferRecord> {
        self.hub.db().transfers(Some(account), 10_000).unwrap()
    }

    /// Waits until no transfer of the account can change on its own.
    pub async fn settled(&self, account: &AccountId) -> Vec<TransferRecord> {
        let moving = |t: &TransferRecord| matches!(t.state, TransferState::Queued | TransferState::Running);
        self.until(|| !self.transfers(account).iter().any(moving)).await;
        self.transfers(account)
    }

    pub async fn until(&self, done: impl Fn() -> bool) {
        for _ in 0..2000 {
            if done() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("still waiting: {:#?}", self.hub.db().transfers(None, 20).unwrap());
    }
}

/// Marked copies, trashing authorized.
pub fn authorized() -> RecoveryOptions {
    RecoveryOptions {
        mode: StorageMode::OriginalUnmetered,
        mark_copies: true,
        deep_verify: true,
        checks: 2,
        trash_authorized: true,
        delete_forever: false,
        keep_in: None,
    }
}

pub fn states(transfers: &[TransferRecord]) -> Vec<(TransferState, Option<&str>)> {
    transfers.iter().map(|t| (t.state, t.error.as_deref())).collect()
}
