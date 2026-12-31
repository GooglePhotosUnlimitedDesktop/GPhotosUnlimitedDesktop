//! Uploads and downloads.

use crate::error::{JobError, check_mode};
use crate::job::{Job, NewFile, dedup_of, expected_size, sha1_of};
use crate::queue::Finish;
use domain::{AlbumChoice, MediaItem, OutputLayout, StorageMode, UploadOrder};
use media_engine::{ScannedFile, claim_unique_path, output_folder, safe_file_name, set_modified};
use serde::Serialize;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use storage::KnownUpload;

fn stamp(path: &Path) -> Result<(u64, i64), JobError> {
    let metadata = std::fs::metadata(path)?;
    let modified = metadata.modified()?.duration_since(UNIX_EPOCH).unwrap_or_default();
    Ok((metadata.len(), modified.as_millis() as i64))
}

/// JSON written next to a download when asked for.
#[derive(Serialize)]
struct Sidecar<'a> {
    format: &'static str,
    sha1: Option<String>,
    albums: Vec<String>,
    item: &'a MediaItem,
}

impl Job {
    pub(crate) fn check_mode(&self, mode: StorageMode) -> Result<(), JobError> {
        let suspended = self.hub.db.account_settings(&self.record.account)?.unmetered_suspended.is_some();
        check_mode(mode, self.hub.settings().experimental_enabled, suspended).map_err(JobError::Blocked)
    }

    pub(crate) async fn upload(&self, path: &Path, mode: StorageMode, album: Option<&str>) -> Result<Finish, JobError> {
        self.check_mode(mode)?;
        self.stage("hashing")?;
        let before = stamp(path)?;
        if !media_engine::is_stable(before.1, self.hub.tuning.quiet_for) {
            return Err(JobError::Transient("file_changing"));
        }
        self.control.start_stage(before.0, 0);
        let hashes = sha1_of(path.to_owned(), self.control.clone()).await?;
        if stamp(path)? != before || hashes.size != before.0 {
            return Err(JobError::Transient("file_changing"));
        }
        self.stage("checking")?;
        let existing = self.api.find_by_hash(&hashes.sha1).await?;
        let skipped = existing.is_some();
        let media_key = match existing {
            Some(key) => key,
            None => {
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let file = NewFile { path, size: before.0, sha1: hashes.sha1, name, modified_at_s: before.1 / 1000, mode };
                let key = self.send(&file).await?;
                // The server checked the hash; this catches a file replaced
                // meanwhile, which has to be uploaded again as a new version.
                if stamp(path)? != before {
                    return Err(JobError::Transient("file_changing"));
                }
                key
            }
        };
        if let Some(title) = album {
            self.stage("album")?;
            self.add_to_titled_album(title, &media_key).await?;
        }
        let account = &self.record.account;
        self.hub.db.remember_upload(
            account,
            &KnownUpload {
                path: path.to_string_lossy().into_owned(),
                size: before.0,
                modified_at_ms: before.1,
                sha1_hex: hex::encode(hashes.sha1),
                media_key: media_key.clone(),
                unmetered: mode.expects_no_quota() && !skipped,
            },
        )?;
        if skipped {
            self.hub.db.set_transfer_media(self.record.id, &media_key)?;
            return Ok(Finish::Skipped);
        }
        self.hub.db.add_history(account, "uploaded", &self.record.name, before.0)?;
        if mode.expects_no_quota() {
            // Lets the watchdog read back the real cost as early as possible.
            let (hub, account) = (self.hub.clone(), account.clone());
            tokio::spawn(async move { hub.refresh(&account).await });
        }
        Ok(Finish::Done)
    }

    pub(crate) async fn download(&self, media_key: &str, root: &Path, layout: OutputLayout, sidecar: bool) -> Result<Finish, JobError> {
        let account = &self.record.account;
        let item = self.hub.db.media_by_key(account, media_key)?.ok_or(JobError::Attention("unavailable"))?;
        let albums: Vec<_> = {
            let ids = self.hub.db.collections_of(account, &item.dedup_key)?;
            self.hub.db.albums(account)?.into_iter().filter(|a| ids.contains(&a.collection_id)).map(|a| a.title).collect()
        };
        let profile = self.hub.db.profiles()?.into_iter().find(|p| p.id == *account).map(|p| p.display_name).unwrap_or_default();
        let folder = output_folder(root, layout, &item, albums.first().map(String::as_str), &profile);
        std::fs::create_dir_all(&folder)?;
        let mut name = safe_file_name(&item.file_name);
        let sha1 = item.content_sha1();
        let present = folder.join(&name);
        if let (Some(sha1), Ok(metadata)) = (sha1, std::fs::metadata(&present))
            && metadata.len() == item.size_bytes
            && sha1_of(present, self.control.clone()).await?.sha1 == sha1
        {
            return Ok(Finish::Skipped);
        }
        let free = crate::hub::free_space(&folder).ok_or(JobError::Blocked("disk_unknown"))?;
        if free < expected_size(&item).saturating_add(64 << 20) {
            return Err(JobError::Blocked("disk_full"));
        }
        self.stage("downloading")?;
        // Named after the item, so an interrupted download finds its own part.
        let short = &dedup_of(&media_engine_sha1(media_key))[..12];
        let part = folder.join(format!(".{name}.{short}.part"));
        let fetched = self.fetch_item(&self.api, &item, &part).await;
        let fetched = match fetched {
            Ok(fetched) => fetched,
            Err(error) => {
                // A part that failed verification is useless; an interrupted one is not.
                if matches!(error, JobError::Attention(_)) && part.exists() {
                    std::fs::remove_file(&part)?;
                }
                return Err(error);
            }
        };
        self.stage("finishing")?;
        if !fetched.exact {
            // The server turns some formats into others and keeps the name.
            if let Some(extension) = media_engine::better_extension(&part, &name)? {
                name = Path::new(&name).with_extension(extension).to_string_lossy().into_owned();
            }
            let present = folder.join(&name);
            if std::fs::metadata(&present).is_ok_and(|metadata| metadata.len() == fetched.size)
                && sha1_of(present, self.control.clone()).await?.sha1 == fetched.sha1
            {
                std::fs::remove_file(&part)?;
                return Ok(Finish::Skipped);
            }
        }
        if item.taken_at_ms != 0 {
            set_modified(&part, item.taken_at_ms)?;
        }
        let target = claim_unique_path(&folder, &name)?;
        std::fs::rename(&part, &target)?;
        if sidecar {
            let data = Sidecar { format: "GPhotosUnlimitedDesktop-sidecar-1", sha1: Some(hex::encode(fetched.sha1)), albums, item: &item };
            let json = serde_json::to_vec_pretty(&data).map_err(|_| JobError::Attention("internal"))?;
            let file = format!("{}.json", target.file_name().unwrap_or_default().to_string_lossy());
            std::fs::write(claim_unique_path(&folder, &file)?, json)?;
        }
        self.hub.db.add_history(account, "downloaded", &item.file_name, item.size_bytes)?;
        Ok(Finish::Done)
    }
}

fn media_engine_sha1(text: &str) -> [u8; 20] {
    let mut hash = media_engine::Sha1Stream::default();
    hash.update(text.as_bytes());
    hash.finish()
}

pub(crate) fn file_label(path: &Path) -> String {
    path.file_name().map_or_else(|| path.to_string_lossy().into_owned(), |name| name.to_string_lossy().into_owned())
}

/// Files and folders picked or dropped by the user, as media files with the
/// album each goes to.
pub(crate) fn expand(paths: &[PathBuf], album: &AlbumChoice, order: Option<UploadOrder>) -> Vec<(ScannedFile, Option<String>)> {
    let filter = domain::BackupFilter::default();
    let mut titles = HashMap::new();
    let mut files = Vec::new();
    for root in paths {
        for file in media_engine::scan(root, true, &filter, || true).files {
            // A file inside a folder that was also picked goes once.
            if let Entry::Vacant(title) = titles.entry(file.path.clone()) {
                title.insert(album.title(&file.path, root));
                files.push(file);
            }
        }
    }
    if let Some(order) = order {
        media_engine::sort_files(&mut files, order);
    }
    files
        .into_iter()
        .map(|file| {
            let title = titles.remove(&file.path).flatten();
            (file, title)
        })
        .collect()
}
