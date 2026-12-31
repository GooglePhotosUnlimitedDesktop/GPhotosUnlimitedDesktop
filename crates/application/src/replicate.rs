use crate::error::{HubError, JobError};
use crate::hub::Hub;
use crate::job::{Job, NewFile, dedup_of, expected_size};
use crate::queue::{Finish, new_batch};
use domain::{AccountId, MediaItem, StorageMode, TransferPayload};
use storage::NewTransfer;

/// Comparison of two accounts.
#[derive(Clone, Debug, Default)]
pub struct ReplicaPlan {
    pub missing: Vec<MediaItem>,
    pub bytes: u64,
}

impl Hub {
    /// Refreshes both accounts and lists what the target does not have.
    pub async fn compare_accounts(&self, source: &AccountId, target: &AccountId) -> Result<ReplicaPlan, HubError> {
        if source == target {
            return Err(HubError::Refused("same_account"));
        }
        let (a, b) = tokio::join!(self.refresh(source), self.refresh(target));
        a.and(b)?;
        let missing = self.db.missing_in(source, target)?;
        Ok(ReplicaPlan { bytes: missing.iter().map(|item| item.size_bytes).sum(), missing })
    }

    /// Queues copies from one account to another. Nothing is ever deleted.
    pub fn replicate(
        &self,
        source: &AccountId,
        target: &AccountId,
        items: &[MediaItem],
        mode: StorageMode,
        with_albums: bool,
    ) -> Result<usize, HubError> {
        if source == target {
            return Err(HubError::Refused("same_account"));
        }
        let suspended = self.db.account_settings(target)?.unmetered_suspended.is_some();
        crate::error::check_mode(mode, self.settings().experimental_enabled, suspended).map_err(HubError::Refused)?;
        let (batch, albums) = (new_batch(), self.db.albums(source)?);
        let mut transfers = Vec::with_capacity(items.len());
        for item in items {
            let ids = if with_albums { self.db.collections_of(source, &item.dedup_key)? } else { Vec::new() };
            transfers.push(NewTransfer {
                account: target.clone(),
                batch: batch.clone(),
                name: item.file_name.clone(),
                size: item.size_bytes,
                priority: 0,
                payload: TransferPayload::Replicate {
                    source: source.clone(),
                    media_key: item.media_key.clone(),
                    mode,
                    albums: albums.iter().filter(|a| ids.contains(&a.collection_id)).map(|a| a.title.clone()).collect(),
                    favorite: item.is_favorite,
                    archived: item.is_archived,
                },
                lane: None,
            });
        }
        let count = self.db.enqueue(&transfers)?.len();
        self.queue_changed();
        Ok(count)
    }
}

impl Job {
    pub(crate) async fn replicate(
        &self,
        source: &AccountId,
        media_key: &str,
        mode: StorageMode,
        albums: &[String],
        favorite: bool,
        archived: bool,
    ) -> Result<Finish, JobError> {
        self.check_mode(mode)?;
        if *source == self.record.account {
            return Err(JobError::Attention("account_mismatch"));
        }
        let from = self.hub.api(source).map_err(|_| JobError::Blocked("source_sign_in_required"))?;
        let item = self.hub.db.media_by_key(source, media_key)?.ok_or(JobError::Attention("unavailable"))?;
        // Without a hash there is no way to prove that both sides are equal.
        let sha1 = item.content_sha1().ok_or(JobError::Attention("no_content_hash"))?;
        self.stage("checking")?;
        let existing = self.api.find_by_hash(&sha1).await?;
        let skipped = existing.is_some();
        // What the target account lists the item under.
        let mut dedup_key = dedup_of(&sha1);
        let new_key = match existing {
            Some(key) => key,
            None => {
                let _space = self.reserve(expected_size(&item), false).await?;
                let folder = self.temp_dir(&format!("replicate-{}", self.record.id));
                std::fs::create_dir_all(&folder)?;
                let file = folder.join("original");
                self.stage("downloading")?;
                let fetched = self.fetch_item(&from, &item, &file).await?;
                dedup_key = dedup_of(&fetched.sha1);
                let new = NewFile {
                    path: &file,
                    size: fetched.size,
                    sha1: fetched.sha1,
                    name: item.file_name.clone(),
                    modified_at_s: item.taken_at_ms / 1000,
                    mode,
                };
                // One that is compressed can be there from an earlier try.
                let key = match if fetched.exact { None } else { self.api.find_by_hash(&fetched.sha1).await? } {
                    Some(key) => key,
                    None => self.send(&new).await?,
                };
                std::fs::remove_dir_all(&folder)?;
                key
            }
        };
        self.stage("metadata")?;
        if favorite {
            self.api.set_favorite(&dedup_key, true).await?;
        }
        if archived {
            self.api.set_archived(std::slice::from_ref(&dedup_key), true).await?;
        }
        for title in albums {
            self.add_to_titled_album(title, &new_key).await?;
        }
        if skipped {
            return Ok(Finish::Skipped);
        }
        self.hub.db.add_history(&self.record.account, "replicated", &item.file_name, item.size_bytes)?;
        Ok(Finish::Done)
    }
}
