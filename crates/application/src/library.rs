use crate::error::HubError;
use crate::hub::Hub;
use crate::queue::new_batch;
use crate::transfer::{expand, file_label};
use bytes::Bytes;
use domain::{AccountId, AlbumChoice, MediaItem, OutputLayout, StorageMode, TransferPayload, UploadOrder};
use futures_util::StreamExt as _;
use photos_client::ApiError;
use std::io::Write as _;
use std::path::PathBuf;
use storage::{MediaFilter, NewTransfer};

#[derive(Clone, Debug)]
pub struct DownloadRequest {
    pub destination: PathBuf,
    pub layout: OutputLayout,
    pub sidecar: bool,
}

/// What a change to many items really did, read back from the server.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BatchOutcome {
    pub done: usize,
    pub unconfirmed: Vec<MediaItem>,
    pub error: Option<&'static str>,
}

/// How the files of one upload are treated.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UploadOptions {
    pub mode: StorageMode,
    pub album: AlbumChoice,
    pub order: Option<UploadOrder>,
}

/// Content held by more than one account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteDuplicate {
    pub file_name: String,
    pub size: u64,
    pub accounts: Vec<AccountId>,
}

impl Hub {
    /// Queues files and folders for one or more accounts. Returns the number
    /// of transfers created.
    pub async fn upload(&self, paths: Vec<PathBuf>, accounts: &[AccountId], options: &UploadOptions) -> Result<usize, HubError> {
        let settings = self.settings();
        let mode = options.mode;
        for account in accounts {
            let suspended = self.db.account_settings(account)?.unmetered_suspended.is_some();
            crate::error::check_mode(mode, settings.experimental_enabled, suspended).map_err(HubError::Refused)?;
        }
        let UploadOptions { album, order, .. } = options.clone();
        let find = move || expand(&paths, &album, order);
        let files = tokio::task::spawn_blocking(find).await.map_err(|_| HubError::Refused("internal"))?;
        let batch = new_batch();
        let mut transfers = Vec::new();
        for account in accounts {
            let pending = self.db.pending_upload_paths(account, None)?;
            transfers.extend(files.iter().filter(|(file, _)| !pending.contains(&*file.path.to_string_lossy())).map(|(file, album)| {
                NewTransfer {
                    account: account.clone(),
                    batch: batch.clone(),
                    name: file_label(&file.path),
                    size: file.size,
                    priority: 0,
                    payload: TransferPayload::Upload { path: file.path.clone(), mode, album: album.clone() },
                    lane: order.map(|_| batch.clone()),
                }
            }));
        }
        let count = self.db.enqueue(&transfers)?.len();
        self.queue_changed();
        Ok(count)
    }

    pub fn download(&self, account: &AccountId, items: &[MediaItem], request: &DownloadRequest) -> Result<usize, HubError> {
        let batch = new_batch();
        let transfers: Vec<_> = items
            .iter()
            .map(|item| NewTransfer {
                account: account.clone(),
                batch: batch.clone(),
                name: item.file_name.clone(),
                size: item.size_bytes,
                priority: 0,
                payload: TransferPayload::Download {
                    media_key: item.media_key.clone(),
                    destination: request.destination.clone(),
                    layout: request.layout,
                    sidecar: request.sidecar,
                },
                lane: None,
            })
            .collect();
        let count = self.db.enqueue(&transfers)?.len();
        self.queue_changed();
        Ok(count)
    }

    /// Queues everything a filter matches.
    pub fn download_matching(&self, account: &AccountId, filter: &MediaFilter, request: &DownloadRequest) -> Result<usize, HubError> {
        let items = self.db.list_media(account, filter, i64::MAX as usize, 0)?;
        self.download(account, &items, request)
    }

    pub async fn thumbnail(&self, account: &AccountId, media_key: &str, size: u32) -> Result<Bytes, HubError> {
        Ok(self.api(account)?.thumbnail(media_key, size, size).await?)
    }

    pub async fn set_favorite(&self, account: &AccountId, items: &[MediaItem], favorite: bool) -> Result<BatchOutcome, HubError> {
        let api = self.api(account)?;
        // One item per request is all the service offers; the limiter decides
        // how many run together.
        let sent = futures_util::stream::iter(dedup_keys(items))
            .map(|key| {
                let api = api.clone();
                async move { api.set_favorite(&key, favorite).await }
            })
            .buffer_unordered(64)
            .filter_map(async |result| result.err())
            .collect::<Vec<_>>()
            .await;
        self.reconcile(account, items, sent.first(), |now| now.is_favorite == favorite).await
    }

    pub async fn set_archived(&self, account: &AccountId, items: &[MediaItem], archived: bool) -> Result<BatchOutcome, HubError> {
        let api = self.api(account)?;
        let sent = in_batches(&dedup_keys(items), |keys| {
            let api = api.clone();
            async move { api.set_archived(&keys, archived).await }
        })
        .await;
        self.reconcile(account, items, sent.as_ref().err(), |now| now.is_archived == archived).await
    }

    /// Reads the library back and counts item by item what really changed. A
    /// request that succeeded as a whole proves nothing about its parts.
    async fn reconcile(
        &self,
        account: &AccountId,
        items: &[MediaItem],
        error: Option<&ApiError>,
        changed: impl Fn(&MediaItem) -> bool,
    ) -> Result<BatchOutcome, HubError> {
        let mut outcome = BatchOutcome { error: error.map(crate::error::api_code), ..Default::default() };
        for attempt in 0..self.tuning.polls.clamp(1, 4) {
            if attempt > 0 {
                tokio::time::sleep(self.tuning.poll).await;
            }
            self.refresh(account).await?;
            outcome.unconfirmed.clear();
            for item in items {
                if !self.db.media_by_key(account, &item.media_key)?.is_some_and(|now| changed(&now)) {
                    outcome.unconfirmed.push(item.clone());
                }
            }
            if outcome.unconfirmed.is_empty() {
                break;
            }
        }
        outcome.done = items.len() - outcome.unconfirmed.len();
        Ok(outcome)
    }

    pub async fn set_caption(&self, account: &AccountId, item: &MediaItem, caption: &str) -> Result<(), HubError> {
        self.api(account)?.set_caption(&item.dedup_key, caption).await?;
        self.refresh(account).await
    }

    /// Moves items to Google's trash. The trash is never emptied.
    pub async fn trash(&self, account: &AccountId, items: &[MediaItem]) -> Result<BatchOutcome, HubError> {
        self.move_trash(account, items, true).await
    }

    pub async fn restore(&self, account: &AccountId, items: &[MediaItem]) -> Result<BatchOutcome, HubError> {
        self.move_trash(account, items, false).await
    }

    async fn move_trash(&self, account: &AccountId, items: &[MediaItem], trash: bool) -> Result<BatchOutcome, HubError> {
        let api = self.api(account)?;
        // Look first: what already is where it should be is not sent again.
        self.refresh(account).await?;
        let mut pending = Vec::new();
        for item in items {
            if self.db.media_by_key(account, &item.media_key)?.is_some_and(|now| now.is_trashed() != trash) {
                pending.push(item.clone());
            }
        }
        let send = |keys: Vec<String>| {
            let api = api.clone();
            async move { if trash { api.trash(&keys).await } else { api.restore(&keys).await } }
        };
        let sent = in_batches(&dedup_keys(&pending), send).await;
        let outcome = self.reconcile(account, items, sent.as_ref().err(), |now| now.is_trashed() == trash).await?;
        self.db.add_history(account, if trash { "trashed" } else { "restored" }, &outcome.done.to_string(), 0)?;
        Ok(outcome)
    }

    pub async fn add_to_album(&self, account: &AccountId, title: &str, items: &[MediaItem]) -> Result<(), HubError> {
        let title = title.trim();
        if title.is_empty() || items.is_empty() {
            return Err(HubError::Refused("name_empty"));
        }
        let api = self.api(account)?;
        let keys: Vec<_> = items.iter().map(|item| item.media_key.clone()).collect();
        let slot = self.with_slot(account, |slot| slot.albums.clone());
        let mut known = slot.lock().await;
        let private = |a: &domain::Album| a.title == title && a.sharing == domain::AlbumSharing::Private;
        let mut album = known.get(title).cloned().or(self.db.albums(account)?.into_iter().find(private).map(|a| a.album_key));
        for chunk in keys.chunks(500) {
            match &album {
                Some(key) => api.add_to_album(key, chunk).await?,
                None => album = Some(api.create_album(title, chunk).await?),
            }
        }
        if let Some(key) = album {
            known.insert(title.to_owned(), key);
        }
        drop(known);
        self.refresh(account).await
    }

    /// Writes the selection as CSV.
    pub fn export_items(&self, items: &[MediaItem], path: &std::path::Path) -> Result<(), HubError> {
        let mut out = std::io::BufWriter::new(std::fs::File::create(path)?);
        writeln!(out, "file_name,kind,size_bytes,quota_bytes,taken_at,archived,favorite,sha1,media_key")?;
        for item in items {
            let quota = item.quota.to_stored().map_or("unknown".into(), |bytes| bytes.to_string());
            let taken = chrono::DateTime::from_timestamp_millis(item.taken_at_ms).map(|at| at.to_rfc3339()).unwrap_or_default();
            let sha1 = item.content_sha1().map(hex::encode).unwrap_or_default();
            writeln!(
                out,
                "{},{},{},{quota},{taken},{},{},{sha1},{}",
                csv_field(&item.file_name),
                item.kind.as_str(),
                item.size_bytes,
                item.is_archived,
                item.is_favorite,
                csv_field(&item.media_key),
            )?;
        }
        Ok(out.flush()?)
    }

    /// Writes the transfers of an account, with their results, as CSV.
    pub fn export_transfers(&self, account: Option<&AccountId>, path: &std::path::Path) -> Result<(), HubError> {
        let mut out = std::io::BufWriter::new(std::fs::File::create(path)?);
        writeln!(out, "name,kind,size_bytes,state,error,attempts,updated_at")?;
        for t in self.db.transfers(account, usize::MAX >> 1)? {
            let at = chrono::DateTime::from_timestamp_millis(t.updated_at_ms).map(|at| at.to_rfc3339()).unwrap_or_default();
            let (kind, state, error) = (t.payload.kind().as_str(), t.state.as_str(), t.error.unwrap_or_default());
            writeln!(out, "{},{kind},{},{state},{error},{},{at}", csv_field(&t.name), t.size, t.attempts)?;
        }
        Ok(out.flush()?)
    }

    /// Writes the storage audit of one account, or of all, as CSV.
    pub fn export_audit(&self, account: Option<&AccountId>, path: &std::path::Path) -> Result<(), HubError> {
        let mut out = std::io::BufWriter::new(std::fs::File::create(path)?);
        writeln!(out, "account,section,label,items,bytes")?;
        for profile in self.db.profiles()?.into_iter().filter(|p| account.is_none_or(|account| *account == p.id)) {
            let report = self.db.quota_report(&profile.id)?;
            let name = csv_field(&profile.display_name);
            for (label, items, bytes) in [
                ("charged", report.charged_items, report.charged_bytes),
                ("free_file_sizes", report.free_items, report.free_file_bytes),
                ("unknown_file_sizes", report.unknown_items, report.unknown_file_bytes),
            ] {
                writeln!(out, "{name},total,{label},{items},{bytes}")?;
            }
            for (section, rows) in [
                ("year", &report.by_year),
                ("month", &report.by_month),
                ("album", &report.by_album),
                ("kind", &report.by_kind),
                ("format", &report.by_format),
            ] {
                for row in rows {
                    writeln!(out, "{name},{section},{},{},{}", csv_field(&row.label), row.items, row.bytes)?;
                }
            }
        }
        Ok(out.flush()?)
    }

    pub fn duplicates_between_accounts(&self) -> Result<Vec<RemoteDuplicate>, HubError> {
        Ok(self.db.shared_content()?.into_iter().map(|(file_name, size, accounts)| RemoteDuplicate { file_name, size, accounts }).collect())
    }
}

/// Sends keys in groups that grow while the server accepts them and shrink
/// when it refuses one, down to single items. A group whose outcome is unknown
/// ends the run: the caller reads the server's state instead of repeating.
async fn in_batches<F: Future<Output = Result<(), ApiError>>>(
    keys: &[String],
    mut send: impl FnMut(Vec<String>) -> F,
) -> Result<(), ApiError> {
    let (mut at, mut size, mut refused) = (0, 50, Ok(()));
    while at < keys.len() {
        let group = &keys[at..keys.len().min(at + size)];
        match send(group.to_vec()).await {
            Ok(()) => {
                at += group.len();
                size = (size * 2).min(500);
            }
            Err(ApiError::Http(status)) if (400..500).contains(&status) && group.len() > 1 => size = group.len().div_ceil(2),
            Err(error @ ApiError::Http(400..=499)) => {
                at += 1;
                refused = Err(error);
            }
            Err(error) => return Err(error),
        }
    }
    refused
}

fn dedup_keys(items: &[MediaItem]) -> Vec<String> {
    let mut keys: Vec<_> = items.iter().map(|item| item.dedup_key.clone()).filter(|key| !key.is_empty()).collect();
    keys.sort();
    keys.dedup();
    keys
}

/// Quotes a value, and defuses text a spreadsheet would run as a formula.
fn csv_field(text: &str) -> String {
    let guard = if text.starts_with(['=', '+', '-', '@']) { "'" } else { "" };
    format!("\"{guard}{}\"", text.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn groups_adapt_to_what_the_server_accepts() {
        let keys: Vec<_> = (0..900).map(|n| n.to_string()).collect();
        let (mut accepted, mut largest) = (Vec::new(), 0);
        let result = in_batches(&keys, |group| {
            let refused = group.len() > 120 || group.contains(&"7".to_owned());
            if !refused {
                largest = largest.max(group.len());
                accepted.extend(group);
            }
            std::future::ready(if refused { Err(ApiError::Http(400)) } else { Ok(()) })
        })
        .await;
        assert!(matches!(result, Err(ApiError::Http(400))));
        assert_eq!(accepted.len(), 899);
        assert!(largest > 50);
    }

    #[tokio::test]
    async fn an_unclear_answer_is_not_repeated() {
        let keys: Vec<_> = (0..200).map(|n| n.to_string()).collect();
        let mut calls = 0;
        let result = in_batches(&keys, |_| {
            calls += 1;
            std::future::ready(Err(ApiError::Http(503)))
        })
        .await;
        assert!(result.is_err());
        assert_eq!(calls, 1);
    }
}
