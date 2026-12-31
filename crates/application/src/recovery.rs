//! Quota recovery: replaces items that cost storage with copies that do not.
//!
//! Every step is written to the database before the next one starts, and the
//! original is only trashed through [`may_trash_original`], with facts read
//! from the server immediately before.

use crate::error::{HubError, JobError};
use crate::hub::Hub;
use crate::job::{Job, NewFile, dedup_of, expected_size, sha1_of};
use crate::queue::{Finish, new_batch};
use domain::{
    AccountId, Album, AlbumLink, Eligibility, Ineligible, MediaItem, MediaKind, OutputLayout, QuotaCheck, QuotaState, RecoveryItem,
    RecoveryOptions, RecoveryState, ServedFile, StorageMode, TransferState, TrashBlocker, TrashEvidence, Validation, Verdict, eligibility,
    judge_replacement, may_delete_forever, may_trash_original, metadata_gaps,
};
use futures_util::StreamExt as _;
use media_engine::{MarkerError, claim_unique_path, output_folder, safe_file_name, set_modified};
use photos_protocol::PROTOCOL_REVISION;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use storage::{MediaFilter, SortBy, StoredRecovery, now_ms};
use transfer_engine::Reservation;

/// Result of the read-only scan.
#[derive(Clone, Debug, Default)]
pub struct RecoveryPlan {
    pub eligible: Vec<MediaItem>,
    /// Charged items that are left alone, with the reason.
    pub excluded: Vec<(Ineligible, u64, u64)>,
    pub unknown_quota_items: u64,
}

/// Whether recovery may run on an account, and why.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecoveryStatus {
    pub suspended: Option<String>,
    /// The last trial that still counts, and until when.
    pub validation: Option<(Validation, i64)>,
    /// File name of the item being tried right now.
    pub trial_item: Option<String>,
}

/// What shows that a replacement is safe: what was recorded on the way, and
/// what the server answers now.
#[derive(Clone, Debug)]
pub struct CopyProof {
    pub stored: StoredRecovery,
    /// The old item, when the library still lists it.
    pub original: Option<MediaItem>,
    pub copy: Option<MediaItem>,
    /// The answer of the server just now. `None` before there is a copy.
    pub now: Option<QuotaCheck>,
    /// Properties and albums the copy does not have.
    pub gaps: Vec<&'static str>,
    pub missing_albums: Vec<String>,
}

impl CopyProof {
    /// Everything was proven, and is still true.
    pub fn holds(&self) -> bool {
        let free = |check: Option<QuotaCheck>| check.is_some_and(|check| check.verdict == Verdict::ConfirmedFree);
        let item = &self.stored.item;
        // What the user did not ask for is not missing.
        let recorded = match item.options.checks {
            0 => true,
            1 => item.deep_verified && free(item.first_check),
            _ => item.deep_verified && free(item.first_check) && free(item.second_check),
        };
        recorded && free(self.now) && self.gaps.is_empty() && self.missing_albums.is_empty()
    }
}

pub fn plan_totals(items: &[MediaItem]) -> (u64, u64) {
    (items.len() as u64, items.iter().map(|item| item.quota.charged_bytes()).sum())
}

type AlbumIndex<'a> = HashMap<&'a str, &'a Album>;

fn by_collection(albums: &[Album]) -> AlbumIndex<'_> {
    albums.iter().map(|album| (album.collection_id.as_str(), album)).collect()
}

fn links<'a>(albums: &AlbumIndex<'a>, collections: &[String]) -> Vec<Option<&'a Album>> {
    collections.iter().map(|id| albums.get(id.as_str()).copied()).collect()
}

impl Hub {
    fn album_links<'a>(&self, account: &AccountId, albums: &AlbumIndex<'a>, dedup_key: &str) -> Result<Vec<Option<&'a Album>>, HubError> {
        Ok(links(albums, &self.db.collections_of(account, dedup_key)?))
    }

    pub fn recovery_status(&self, account: &AccountId) -> Result<RecoveryStatus, HubError> {
        let max_age = i64::from(self.settings().validation_minutes) * 60_000;
        let current = |v: &Validation| v.covers(now_ms(), max_age, v.mode, v.mark_copies, PROTOCOL_REVISION);
        Ok(RecoveryStatus {
            suspended: self.db.account_settings(account)?.recovery_suspended,
            validation: self.db.validation(account)?.filter(current).map(|v| (v.clone(), v.at_ms + max_age)),
            trial_item: self.with_slot(account, |slot| slot.trial_item.clone()),
        })
    }

    pub(crate) fn is_validated(&self, account: &AccountId) -> Result<bool, HubError> {
        Ok(self.recovery_status(account)?.validation.is_some())
    }

    /// Classifies the items that cost storage. Reads only.
    pub async fn scan_recovery(&self, account: &AccountId) -> Result<RecoveryPlan, HubError> {
        self.refresh(account).await?;
        self.plan_recovery(account)
    }

    /// The same from what this computer knows already. Good enough to look
    /// at: every item is read again from the server before it is touched.
    pub fn plan_recovery(&self, account: &AccountId) -> Result<RecoveryPlan, HubError> {
        let albums = self.db.albums(account)?;
        let (albums, collections) = (by_collection(&albums), self.db.charged_collections(account)?);
        let charged = MediaFilter { charged: true, sort: SortBy::Largest, ..Default::default() };
        let mut excluded: HashMap<Ineligible, (u64, u64)> = HashMap::new();
        let mut plan = RecoveryPlan {
            unknown_quota_items: self.db.count_media(account, &MediaFilter { quota_unknown: true, ..Default::default() })?.0,
            ..Default::default()
        };
        let under_way = self.db.recovering(account)?;
        for item in self.db.list_media(account, &charged, i64::MAX as usize, 0)? {
            if under_way.contains(&item.media_key) {
                continue;
            }
            match eligibility(&item, &links(&albums, collections.get(&item.dedup_key).map_or(&[], Vec::as_slice))) {
                Eligibility::Eligible => plan.eligible.push(item),
                Eligibility::No(reason) => {
                    let entry = excluded.entry(reason).or_default();
                    entry.0 += 1;
                    entry.1 += item.quota.charged_bytes();
                }
            }
        }
        plan.excluded = excluded.into_iter().map(|(reason, (items, bytes))| (reason, items, bytes)).collect();
        plan.excluded.sort_by_key(|entry| std::cmp::Reverse(entry.2));
        Ok(plan)
    }

    /// Asks the server about the copy of one recovered item. Reads only.
    pub async fn recovery_proof(&self, item_id: i64) -> Result<CopyProof, HubError> {
        let stored = self.db.recovery_item(item_id)?.ok_or(HubError::Refused("recovery_stopped"))?;
        self.refresh(&stored.account).await?;
        self.read_proof(stored).await
    }

    /// The same for many items of an account at once. Returns those whose
    /// proof does not hold; one that could not be asked about is among them.
    pub async fn recovery_doubts(&self, account: &AccountId, item_ids: &[i64]) -> Result<Vec<i64>, HubError> {
        self.refresh(account).await?;
        let mut asked: Vec<futures_util::future::BoxFuture<'_, (i64, bool)>> = Vec::with_capacity(item_ids.len());
        for &id in item_ids {
            asked.push(Box::pin(async move {
                let stored = self.db.recovery_item(id).ok().flatten().filter(|stored| stored.account == *account);
                let holds = match stored {
                    Some(stored) => self.read_proof(stored).await.is_ok_and(|proof| proof.holds()),
                    None => false,
                };
                (id, holds)
            }));
        }
        let answers: Vec<_> = futures_util::stream::iter(asked).buffer_unordered(8).collect().await;
        Ok(answers.into_iter().filter(|(_, holds)| !holds).map(|(id, _)| id).collect())
    }

    async fn read_proof(&self, stored: StoredRecovery) -> Result<CopyProof, HubError> {
        let account = stored.account.clone();
        let original = self.db.media_by_key(&account, &stored.item.original.media_key)?;
        let mut proof = CopyProof { stored, original, copy: None, now: None, gaps: Vec::new(), missing_albums: Vec::new() };
        let (Some(key), Ok((sha1, _))) = (proof.stored.item.new_media_key.clone(), expected_copy(&proof.stored)) else {
            return Ok(proof);
        };
        proof.copy = self.db.media_by_key(&account, &key)?;
        let listed = judge_replacement(proof.copy.as_ref(), &dedup_of(&sha1), proof.stored.item.listed_copy_size());
        let found = self.api(&account)?.find_by_hash(&sha1).await?;
        proof.now = Some(QuotaCheck { at_ms: now_ms(), verdict: confirm_by_hash(listed, found.as_deref(), &key) });
        if let Some(copy) = &proof.copy {
            // The trash may have changed the old item's own properties.
            let old = proof.original.as_ref().filter(|item| !item.is_trashed()).unwrap_or(&proof.stored.item.original);
            proof.gaps = metadata_gaps(old, copy);
            let present = self.db.collections_of(&account, &copy.dedup_key)?;
            let missing = proof.stored.item.albums.iter().filter(|album| !present.contains(&album.collection_id));
            proof.missing_albums = missing.map(|album| album.title.clone()).collect();
        }
        Ok(proof)
    }

    /// Queues the reviewed items. `options.trash_authorized` covers exactly
    /// these items and nothing else.
    pub fn start_recovery(&self, account: &AccountId, items: &[MediaItem], options: &RecoveryOptions) -> Result<usize, HubError> {
        let settings = self.db.account_settings(account)?;
        if settings.recovery_suspended.is_some() {
            return Err(HubError::Refused("recovery_suspended"));
        }
        let suspended = settings.unmetered_suspended.is_some();
        if !self.settings().experimental_enabled {
            return Err(HubError::Refused("experimental_disabled"));
        }
        crate::error::check_mode(options.mode, true, suspended).map_err(HubError::Refused)?;
        let mut options = options.clone();
        options.settle_doubts();
        if let Some(folder) = &options.keep_in {
            self.may_keep_in(folder)?;
        }
        let albums = self.db.albums(account)?;
        let albums = by_collection(&albums);
        let mut recoveries = Vec::with_capacity(items.len());
        for item in items {
            let links = self.album_links(account, &albums, &item.dedup_key)?;
            if eligibility(item, &links) != Eligibility::Eligible {
                return Err(HubError::Refused("item_not_eligible"));
            }
            let link =
                |a: &Album| AlbumLink { album_key: a.album_key.clone(), collection_id: a.collection_id.clone(), title: a.title.clone() };
            recoveries.push(RecoveryItem {
                original: item.clone(),
                albums: links.into_iter().flatten().map(link).collect(),
                options: options.clone(),
                copy_sha1_hex: None,
                copy_size: None,
                marker: None,
                new_media_key: None,
                new_quota: QuotaState::Unknown,
                deep_verified: false,
                first_check: None,
                second_check: None,
                trash_requested: false,
                delete_requested: false,
                kept_file: None,
                served: None,
            });
        }
        // The trial is the cheapest item to lose time on: the smallest photo,
        // and one without a place, which the server can take long to list.
        let cost = |item: &&MediaItem| (item.kind != MediaKind::Photo, item.latitude.is_some(), item.size_bytes);
        let trial = items.iter().min_by_key(cost).map(|item| item.media_key.as_str());
        let count = self.db.enqueue_recovery(account, &new_batch(), &recoveries, trial)?.len();
        self.queue_changed();
        Ok(count)
    }

    /// Whether originals can be kept in `folder`. A watched folder would send
    /// them back to the account, at full cost.
    pub fn may_keep_in(&self, folder: &Path) -> Result<(), HubError> {
        if !folder.is_absolute() || !folder.is_dir() {
            return Err(HubError::Refused("keep_folder_missing"));
        }
        let watched = self.db.backup_rules()?.into_iter().any(|rule| overlap(&rule.folder, folder));
        // Temporary files are removed without a question.
        if watched || overlap(&self.cache_dir(), folder) {
            return Err(HubError::Refused("keep_folder_watched"));
        }
        Ok(())
    }

    /// Approves trashing the originals of items that wait for review. All
    /// checks are made again before anything is sent.
    pub fn approve_recoveries(&self, transfers: &[i64]) -> Result<(), HubError> {
        for id in transfers {
            let Some(record) = self.db.transfer(*id)? else { continue };
            let domain::TransferPayload::Recovery { item_id } = record.payload else { continue };
            let Some(mut item) = self.db.recovery_item(item_id)? else { continue };
            if record.state == TransferState::AwaitingReview && item.state == RecoveryState::ReadyForReview {
                item.item.options.trash_authorized = true;
                item.item.options.settle_doubts();
                self.db.advance_recovery(&mut item, RecoveryState::ReadyForReview, None)?;
                self.change(*id, &[TransferState::AwaitingReview], TransferState::Queued)?;
            }
        }
        Ok(())
    }

    pub(crate) fn cancel_recovery(&self, item_id: i64) -> Result<(), HubError> {
        if let Some(mut item) = self.db.recovery_item(item_id)? {
            // The local files may be all that is left of the original.
            if item.state.trash_may_have_happened() || (item.item.trash_requested && item.state != RecoveryState::Completed) {
                return Err(HubError::Refused("recovery_finishing"));
            }
            if !item.state.is_terminal() {
                self.db.advance_recovery(&mut item, RecoveryState::Cancelled, None)?;
            }
            self.remove_recovery_files(&item)?;
        }
        Ok(())
    }

    /// Prepares another try. The authorization does not survive, but a
    /// replacement that was uploaded is checked again, not uploaded twice.
    pub(crate) fn reset_recovery(&self, item_id: i64) -> Result<(), HubError> {
        if let Some(mut item) = self.db.recovery_item(item_id)?.filter(|item| item.state.is_terminal()) {
            item.item.options.withdraw();
            item.item.deep_verified = false;
            item.item.first_check = None;
            item.item.second_check = None;
            let next = match (item.item.trash_requested, &item.item.new_media_key) {
                (true, _) => RecoveryState::TrashRequested,
                (false, Some(_)) => RecoveryState::RemoteVerifying,
                (false, None) => RecoveryState::Pending,
            };
            if item.state != RecoveryState::Completed {
                self.db.advance_recovery(&mut item, next, None)?;
            }
        }
        Ok(())
    }

    fn remove_recovery_files(&self, item: &StoredRecovery) -> Result<(), HubError> {
        self.remove_files_of(&item.account, item.id)
    }

    pub(crate) fn remove_files_of(&self, account: &AccountId, item_id: i64) -> Result<(), HubError> {
        let folder = self.cache_dir().join(account.as_str()).join(format!("recovery-{item_id}"));
        if folder.exists() {
            std::fs::remove_dir_all(folder)?;
        }
        Ok(())
    }
}

/// Whether one of the folders is, or is inside, the other.
pub(crate) fn overlap(a: &Path, b: &Path) -> bool {
    let real = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let (a, b) = (real(a), real(b));
    a.starts_with(&b) || b.starts_with(&a)
}

/// Outcomes that stop every recovery on the account at once: the answers make
/// no sense, or an original may still be in the trash without a proven copy.
const STOPPING: &[&str] = &["incompatible_answer", "restore_unconfirmed"];
/// Outcomes that end one item and, several in a row, the recovery.
const ALARMING: &[&str] = &[
    "quota_charged",
    "quota_changed",
    "blocked_identity_ambiguous",
    "trash_unconfirmed",
    "delete_unconfirmed",
    "replacement_lost",
    "copy_vanished",
];
/// Outcomes that only say something about the item, unless it is the trial.
const ALARMING_IN_TRIAL: &[&str] =
    &["quota_unknown", "server_deduplicates", "blocked_replacement_missing", "replacement_unavailable", "not_confirmed"];

impl Job {
    fn advance(&self, stored: &mut StoredRecovery, next: RecoveryState) -> Result<(), JobError> {
        self.hub.db.advance_recovery(stored, next, None)?;
        self.hub.db.set_transfer_stage(self.record.id, next.as_str())?;
        self.hub.emit(crate::Event::Transfers);
        Ok(())
    }

    pub(crate) async fn recover(&self, item_id: i64) -> Result<Finish, JobError> {
        let mut stored = self.hub.db.recovery_item(item_id)?.ok_or(JobError::Attention("local_storage"))?;
        if stored.account != self.record.account || *self.api.account() != stored.account {
            return Err(JobError::Attention("account_mismatch"));
        }
        let mut trial = false;
        // Kept until a failure was counted, so the next trial sees the result.
        let mut trial_guard = None;
        let result = self.recover_steps(&mut stored, &mut trial, &mut trial_guard).await;
        if trial {
            self.hub.with_slot(&stored.account, |slot| slot.trial_item = None);
            self.hub.queue_changed();
        }
        match result {
            Ok(finish) => {
                self.hub.trust_recovery(&stored.account).map_err(|_| JobError::Attention("local_storage"))?;
                Ok(finish)
            }
            Err(error) => {
                if let JobError::Attention(code) | JobError::Failed(code) = &error {
                    let subject = &stored.item.original.file_name;
                    let counted = if STOPPING.contains(code) {
                        self.hub.suspend_recovery(&stored.account, code, subject)
                    } else if ALARMING.contains(code) || (trial && ALARMING_IN_TRIAL.contains(code)) {
                        self.hub.doubt_recovery(&stored.account, code, subject, false)
                    } else {
                        Ok(())
                    };
                    counted.map_err(|_| JobError::Attention("local_storage"))?;
                }
                let (state, code) = match &error {
                    JobError::Attention(code) => (RecoveryState::NeedsAttention, *code),
                    JobError::Failed(code) => (RecoveryState::Failed, *code),
                    JobError::Halted if self.control.halted() == Some(transfer_engine::Halt::Cancel) => (RecoveryState::Cancelled, ""),
                    _ => return Err(error),
                };
                if state == RecoveryState::Cancelled && stored.state.trash_may_have_happened() {
                    // Finishing the verification is safer than stopping here.
                    return Err(JobError::Transient("recovery_finishing"));
                }
                if !stored.state.is_terminal() {
                    self.hub.db.advance_recovery(&mut stored, state, Some(code))?;
                }
                // The original was not touched, and a copy that is already in the
                // library is only read again: skipped items must not fill the disk.
                let settled = stored.item.new_media_key.is_some() && !stored.item.trash_requested;
                if state == RecoveryState::Cancelled || settled {
                    let _ = self.hub.remove_recovery_files(&stored);
                }
                Err(error)
            }
        }
    }

    async fn recover_steps(
        &self,
        stored: &mut StoredRecovery,
        trial: &mut bool,
        trial_guard: &mut Option<tokio::sync::OwnedMutexGuard<()>>,
    ) -> Result<Finish, JobError> {
        use RecoveryState as S;
        if stored.state == S::Completed {
            return Ok(Finish::Done);
        }
        if stored.state.is_terminal() {
            return Err(JobError::Attention("recovery_stopped"));
        }
        self.check_not_suspended()?;
        // Nothing before the commit is remote, except when the process ended
        // during the commit itself: then the server knows the copy's hash.
        if stored.state == S::Uploading {
            let (sha1, _) = expected_copy(stored)?;
            if let Some(key) = self.api.find_by_hash(&sha1).await? {
                self.record_upload(stored, key)?;
            }
        }
        if matches!(stored.state, S::Scheduled | S::Downloading | S::Downloaded | S::IntegrityVerified | S::Uploading) {
            self.advance(stored, S::Pending)?;
        }
        if stored.state == S::Pending {
            self.go_on_from_earlier_copy(stored).await?;
        }
        // Held while the options are unproven, so one item tests them before
        // the rest of the batch spends bandwidth or storage.
        let mut space = None;
        if stored.state == S::Pending {
            let slot = self.hub.with_slot(&self.record.account, |slot| slot.trial.clone());
            let guard = tokio::select! {
                _ = self.control.wait_halt() => return Err(JobError::Halted),
                guard = slot.lock_owned() => guard,
            };
            // The trial this one waited for may have failed.
            self.check_not_suspended()?;
            if self.covered_by_trial(stored)? {
                // Proven: from here on items run side by side.
                drop(guard);
            } else {
                *trial = true;
                *trial_guard = Some(guard);
                // Whatever the rest of the batch gets, this one is proven.
                stored.item.options.checks = 2;
                stored.item.options.settle_doubts();
                let name = stored.item.original.file_name.clone();
                self.hub.with_slot(&self.record.account, |slot| slot.trial_item = Some(name));
                self.hub.emit(crate::Event::Transfers);
            }
            space = Some(self.replace(stored).await?);
        } else {
            // Files left by an earlier run count against the limits again.
            let held = crate::doctor::folder_size(&self.recovery_dir(stored));
            if let Ok(Some(mut held_space)) = self.hub.cache.try_reserve(held, &self.claim(true)?) {
                held_space.wrote(held);
                space = Some(held_space);
            }
        }
        if stored.state == S::TrashRequested {
            self.settle_unknown_trash(stored).await?;
        }
        if !matches!(stored.state, S::OriginalTrashed | S::RemoteRemovalVerified | S::CleaningLocalCache) {
            self.first_check(stored).await?;
            if stored.item.deep_verified {
                // The server's copy was compared byte by byte and the original
                // is untouched, so the space can serve the next item.
                self.hub.remove_recovery_files(stored).map_err(|_| JobError::Transient("cache_cleanup"))?;
                space = None;
            }
            self.restore_metadata(stored).await?;
            self.advance(stored, S::Stabilizing)?;
            if stored.item.options.checks > 1 {
                self.second_check(stored).await?;
            }
            if trial_guard.take().is_some() {
                let options = &stored.item.options;
                let proof = Validation {
                    at_ms: now_ms(),
                    mode: options.mode,
                    mark_copies: options.mark_copies,
                    protocol_revision: PROTOCOL_REVISION,
                    item: stored.item.original.file_name.clone(),
                };
                self.hub.db.set_validation(&stored.account, Some(&proof))?;
                self.hub.with_slot(&stored.account, |slot| slot.trial_item = None);
                self.hub.queue_changed();
            }
            self.advance(stored, S::ReadyForReview)?;
            if !stored.item.options.trash_authorized {
                return Ok(Finish::Review);
            }
            self.trash_original(stored).await?;
        }
        let finished = self.finish(stored).await;
        drop(space);
        finished
    }

    fn check_not_suspended(&self) -> Result<(), JobError> {
        match self.hub.db.account_settings(&self.record.account)?.recovery_suspended {
            Some(_) => Err(JobError::Blocked("recovery_suspended")),
            None => Ok(()),
        }
    }

    fn covered_by_trial(&self, stored: &StoredRecovery) -> Result<bool, JobError> {
        let max_age = i64::from(self.hub.settings().validation_minutes) * 60_000;
        let options = &stored.item.options;
        let proof = self.hub.db.validation(&stored.account)?;
        Ok(proof.is_some_and(|v| v.covers(now_ms(), max_age, options.mode, options.mark_copies, PROTOCOL_REVISION)))
    }

    fn recovery_dir(&self, stored: &StoredRecovery) -> std::path::PathBuf {
        self.temp_dir(&format!("recovery-{}", stored.id))
    }

    /// The process ended, or the answer got lost, after a trash request. The
    /// server is asked what happened; the request is never repeated without
    /// a new approval.
    async fn settle_unknown_trash(&self, stored: &mut StoredRecovery) -> Result<(), JobError> {
        for attempt in 0..self.hub.tuning.polls.min(4) {
            self.refresh().await?;
            let original = self.hub.db.media_by_key(&stored.account, &stored.item.original.media_key)?;
            if original.is_none_or(|item| item.is_trashed()) {
                return self.advance(stored, RecoveryState::OriginalTrashed);
            }
            self.poll_pause(attempt).await?;
        }
        stored.item.options.withdraw();
        self.advance(stored, RecoveryState::RemoteVerifying)
    }

    /// An earlier recovery of this item may have stopped with its copy in the
    /// library. That copy is taken over instead of making another one; every
    /// check of it is made again, also the comparison of its content.
    async fn go_on_from_earlier_copy(&self, stored: &mut StoredRecovery) -> Result<(), JobError> {
        let db = &self.hub.db;
        let earlier = db.stopped_with_copy(&stored.account, &stored.item.original.media_key, stored.id)?;
        if earlier.is_empty() {
            return Ok(());
        }
        self.refresh().await?;
        for earlier in earlier {
            let (old, options) = (&earlier.item, &stored.item.options);
            let same = old.original.dedup_key == stored.item.original.dedup_key
                && (old.options.mode, old.options.mark_copies) == (options.mode, options.mark_copies)
                && (options.keep_in.is_none() || (options.keep_in == old.options.keep_in && old.kept_file.is_some()));
            let (Some(key), Ok((sha1, _)), true) = (old.new_media_key.clone(), expected_copy(&earlier), same) else { continue };
            let Some(copy) = db.media_by_key(&stored.account, &key)? else { continue };
            if copy.is_trashed() || copy.dedup_key != dedup_of(&sha1) {
                continue;
            }
            let item = &mut stored.item;
            item.new_media_key = Some(key.clone());
            item.copy_sha1_hex = old.copy_sha1_hex.clone();
            (item.copy_size, item.marker, item.served) = (old.copy_size, old.marker.clone(), old.served.clone());
            item.kept_file = old.kept_file.clone();
            item.options.deep_verify = true;
            db.set_transfer_media(self.record.id, &key)?;
            return self.advance(stored, RecoveryState::RemoteVerifying);
        }
        Ok(())
    }

    /// Download, verify, mark and upload.
    async fn replace(&self, stored: &mut StoredRecovery) -> Result<Reservation, JobError> {
        use RecoveryState as S;
        let options = stored.item.options.clone();
        self.check_mode(options.mode)?;
        self.advance(stored, S::Scheduled)?;
        self.refresh().await?;
        let key = stored.item.original.media_key.clone();
        let original = self.hub.db.media_by_key(&stored.account, &key)?.ok_or(JobError::Attention("blocked_original_missing"))?;
        let albums = self.hub.db.albums(&stored.account)?;
        let links = self
            .hub
            .album_links(&stored.account, &by_collection(&albums), &original.dedup_key)
            .map_err(|_| JobError::Attention("local_storage"))?;
        if eligibility(&original, &links) != Eligibility::Eligible || original.dedup_key != stored.item.original.dedup_key {
            return Err(JobError::Attention("item_not_eligible"));
        }
        let listed_sha1 = original.content_sha1().ok_or(JobError::Attention("item_not_eligible"))?;
        if !options.mark_copies && original.is_original_quality && self.api.find_by_hash(&listed_sha1).await?.is_some() {
            // Identical bytes would return this same item, never a new one.
            return Err(JobError::Attention("server_deduplicates"));
        }
        // Videos are marked in place, so they need no second copy.
        let copies = if options.mark_copies && original.kind != MediaKind::Video { 2 } else { 1 };
        let mut space = self.reserve(expected_size(&original).saturating_mul(copies).saturating_add(4096), true).await?;
        let folder = self.recovery_dir(stored);
        std::fs::create_dir_all(&folder)?;
        self.advance(stored, S::Downloading)?;
        let file = folder.join("original");
        let fetched = self.fetch_item(&self.api, &original, &file).await?;
        let (mut sha1, mut size) = (fetched.sha1, fetched.size);
        stored.item.served = (!fetched.exact).then(|| ServedFile { sha1_hex: hex::encode(sha1), size });
        space.wrote(size);
        self.advance(stored, S::Downloaded)?;
        let on_disk = sha1_of(file.clone(), self.control.clone()).await?;
        if on_disk.sha1 != sha1 || on_disk.size != size {
            return Err(JobError::Attention("hash_mismatch"));
        }
        self.advance(stored, S::IntegrityVerified)?;
        self.keep_original(stored, &file).await?;

        let mut file = file;
        if !fetched.exact && self.keep_place(&original, &mut file).await? {
            let placed = sha1_of(file.clone(), self.control.clone()).await?;
            (sha1, size) = (placed.sha1, placed.size);
        }

        let copy = folder.join("copy");
        let marked = match options.mark_copies {
            true => match mark(&file, &copy, original.kind == MediaKind::Video, sha1).await {
                Ok(marked) => Some(marked),
                // The server never had this file, so it is new to it as it is.
                Err(JobError::Attention("marker_unsupported")) if !fetched.exact && file.exists() => None,
                Err(error) => return Err(error),
            },
            false => None,
        };
        let (upload, copy_sha1, copy_size) = match marked {
            Some((marker, sha1)) => {
                if copies == 2 {
                    space.wrote(size);
                }
                stored.item.marker = Some(format!("{}+{}", marker.offset, marker.len));
                (copy, sha1, size + marker.len)
            }
            None => (file, sha1, size),
        };
        if self.api.find_by_hash(&copy_sha1).await?.is_some() {
            return Err(JobError::Attention("server_deduplicates"));
        }
        // Recorded before the upload so an interrupted commit can be found.
        stored.item.copy_sha1_hex = Some(hex::encode(copy_sha1));
        stored.item.copy_size = Some(copy_size);
        self.advance(stored, S::Uploading)?;
        let new = NewFile {
            path: &upload,
            size: copy_size,
            sha1: copy_sha1,
            name: original.file_name.clone(),
            modified_at_s: original.taken_at_ms / 1000,
            mode: options.mode,
        };
        let new_key = self.send(&new).await?;
        self.record_upload(stored, new_key)?;
        Ok(space)
    }

    /// A file the server made can lack the place that the library lists, and no
    /// request can set it later: it is written into the temporary file, before
    /// anything is uploaded. Returns whether that was needed.
    async fn keep_place(&self, item: &MediaItem, file: &mut PathBuf) -> Result<bool, JobError> {
        let Some((latitude, longitude)) = item.latitude.zip(item.longitude) else { return Ok(false) };
        let (source, target, video) = (file.clone(), file.with_file_name("placed"), item.kind == MediaKind::Video);
        let work = move || -> Result<Option<PathBuf>, JobError> {
            if video {
                let lost = |error| match error {
                    media_engine::ServedError::Io(error) => JobError::from(error),
                    _ => JobError::Attention("metadata_not_kept"),
                };
                if media_engine::video_has_place(&source).map_err(lost)? {
                    return Ok(None);
                }
                media_engine::add_place(&source, latitude, longitude).map_err(lost)?;
                return Ok(Some(source));
            }
            if media_engine::read_metadata(&source)?.latitude.is_some() {
                return Ok(None);
            }
            if target.exists() {
                std::fs::remove_file(&target)?;
            }
            let place = media_engine::Correction { taken_at: None, location: Some((latitude, longitude)) };
            match media_engine::write_corrected_copy(&source, &target, &place) {
                Ok(()) => Ok(Some(target)),
                Err(media_engine::RewriteError::Io(error)) => Err(error.into()),
                Err(_) => Err(JobError::Attention("metadata_not_kept")),
            }
        };
        let placed = tokio::task::spawn_blocking(work).await.map_err(|_| JobError::Attention("internal"))??;
        Ok(placed.is_some_and(|placed| {
            *file = placed;
            true
        }))
    }

    /// Puts the verified original where the user wants it, and reads it back
    /// from there. Nothing is uploaded before that.
    async fn keep_original(&self, stored: &mut StoredRecovery, file: &Path) -> Result<(), JobError> {
        let Some(root) = stored.item.options.keep_in.clone() else { return Ok(()) };
        if stored.item.kept_file.is_some() && self.require_kept(stored).await.is_ok() {
            return Ok(());
        }
        // An unplugged drive waits, and is never replaced by a new folder.
        if !root.is_dir() {
            return Err(JobError::Blocked("keep_folder_missing"));
        }
        let original = &stored.item.original;
        let mut name = safe_file_name(&original.file_name);
        if stored.item.served.is_some()
            && let Some(extension) = media_engine::better_extension(file, &name)?
        {
            name = Path::new(&name).with_extension(extension).to_string_lossy().into_owned();
        }
        let folder = output_folder(&root, OutputLayout::YearMonth, original, None, "");
        std::fs::create_dir_all(&folder)?;
        let same = folder.join(&name);
        if !self.is_original(stored, &same).await? {
            let free = crate::hub::free_space(&folder).ok_or(JobError::Blocked("disk_unknown"))?;
            if free < stored.item.source().1.saturating_add(64 << 20) {
                return Err(JobError::Blocked("keep_folder_full"));
            }
            let part = folder.join(format!(".{name}.{}.part", stored.id));
            let (from, to, taken_at) = (file.to_owned(), part.clone(), original.taken_at_ms);
            let copied = tokio::task::spawn_blocking(move || {
                std::fs::copy(&from, &to)?;
                if taken_at != 0 {
                    set_modified(&to, taken_at)?;
                }
                // On the drive itself, not only on its way there.
                std::fs::OpenOptions::new().write(true).open(&to)?.sync_all()
            });
            copied.await.map_err(|_| JobError::Attention("internal"))?.map_err(|_| JobError::Blocked("keep_folder_failed"))?;
            if !self.is_original(stored, &part).await? {
                let _ = std::fs::remove_file(&part);
                return Err(JobError::Attention("keep_mismatch"));
            }
            let target = claim_unique_path(&folder, &name)?;
            std::fs::rename(&part, &target)?;
            stored.item.kept_file = Some(target);
        } else {
            stored.item.kept_file = Some(same);
        }
        self.advance(stored, RecoveryState::IntegrityVerified)
    }

    async fn is_original(&self, stored: &StoredRecovery, file: &Path) -> Result<bool, JobError> {
        let (sha1, size) = stored.item.source();
        if !std::fs::metadata(file).is_ok_and(|metadata| metadata.is_file() && metadata.len() == size) {
            return Ok(false);
        }
        Ok(Some(hex::encode(sha1_of(file.to_owned(), self.control.clone()).await?.sha1)) == sha1)
    }

    /// Reads the kept original again, all of it, right before the other one goes.
    async fn require_kept(&self, stored: &StoredRecovery) -> Result<(), JobError> {
        let Some(root) = &stored.item.options.keep_in else { return Ok(()) };
        if !root.is_dir() {
            return Err(JobError::Blocked("keep_folder_missing"));
        }
        match &stored.item.kept_file {
            Some(file) if self.is_original(stored, file).await? => Ok(()),
            _ => Err(JobError::Attention("keep_lost")),
        }
    }

    fn record_upload(&self, stored: &mut StoredRecovery, new_key: String) -> Result<(), JobError> {
        if new_key == stored.item.original.media_key {
            return Err(JobError::Attention("server_deduplicates"));
        }
        stored.item.new_media_key = Some(new_key);
        self.advance(stored, RecoveryState::Uploaded)
    }

    /// Reads the replacement back from the server and records the verdict.
    async fn check_quota(&self, stored: &StoredRecovery) -> Result<QuotaCheck, JobError> {
        let (sha1, _) = expected_copy(stored)?;
        let key = stored.item.new_media_key.as_deref().ok_or(JobError::Attention("local_storage"))?;
        // The accounting can appear a little after the item itself.
        let known = stored.item.options.checks > 0;
        let row = self.wait_for_item(key, |item| !known || item.quota != QuotaState::Unknown).await?;
        let listed = judge_replacement(row.as_ref(), &dedup_of(&sha1), stored.item.listed_copy_size());
        // A second, independent question that no local index can answer.
        let found = self.api.find_by_hash(&sha1).await?;
        let verdict = confirm_by_hash(listed, found.as_deref(), key);
        Ok(QuotaCheck { at_ms: now_ms(), verdict })
    }

    fn require_free(&self, stored: &StoredRecovery, check: QuotaCheck) -> Result<(), JobError> {
        Err(JobError::Attention(match check.verdict {
            Verdict::ConfirmedFree => return Ok(()),
            Verdict::ConfirmedCharged(bytes) => {
                let name = &stored.item.original.file_name;
                self.hub.db.add_history(&stored.account, "quota_charged", name, bytes)?;
                "quota_charged"
            }
            // Only its arrival was asked for.
            Verdict::Unknown if stored.item.options.checks == 0 => return Ok(()),
            Verdict::Unknown => "quota_unknown",
            Verdict::NotIndexed => "blocked_replacement_missing",
            Verdict::Unavailable => "replacement_unavailable",
            Verdict::Ambiguous => "blocked_identity_ambiguous",
        }))
    }

    async fn first_check(&self, stored: &mut StoredRecovery) -> Result<(), JobError> {
        use RecoveryState as S;
        if stored.state != S::RemoteVerifying {
            self.advance(stored, S::RemoteVerifying)?;
        }
        let check = self.check_quota(stored).await?;
        // An earlier free verdict keeps its time, so a restart does not begin
        // the waiting time again.
        if !matches!(stored.item.first_check, Some(QuotaCheck { verdict: Verdict::ConfirmedFree, .. })) {
            stored.item.first_check = Some(check);
        }
        stored.item.new_quota = match check.verdict {
            Verdict::ConfirmedFree => QuotaState::Free,
            Verdict::ConfirmedCharged(bytes) => QuotaState::Charged(bytes),
            _ => QuotaState::Unknown,
        };
        self.advance(stored, S::QuotaVerifying)?;
        self.require_free(stored, check)?;
        if stored.item.options.deep_verify && !stored.item.deep_verified {
            let (sha1, size) = expected_copy(stored)?;
            let key = stored.item.new_media_key.clone().unwrap_or_default();
            self.control.start_stage(size, 0);
            let row = self.hub.db.media_by_key(&stored.account, &key)?.ok_or(JobError::Attention("blocked_replacement_missing"))?;
            if stored.item.options.mode == StorageMode::StorageSaver && !row.is_original_quality {
                // Compressed on request: other bytes, the same picture.
                let folder = self.recovery_dir(stored);
                std::fs::create_dir_all(&folder)?;
                self.fetch_item(&self.api, &row, &folder.join("served")).await?;
            } else {
                self.fetch(&self.api, &key, None, Some(sha1), size, None).await?;
            }
            stored.item.deep_verified = true;
        }
        self.advance(stored, S::MetadataRestoring)
    }

    /// Waits out the stabilization time and asks the server again.
    async fn second_check(&self, stored: &mut StoredRecovery) -> Result<(), JobError> {
        let first = stored.item.first_check.map_or_else(now_ms, |check| check.at_ms);
        let wait = first + self.settle_ms().max(1) - now_ms();
        self.control.set_parked(true);
        self.hub.wake.notify_one();
        let waited = self.sleep(Duration::from_millis(wait.max(0) as u64)).await;
        self.control.set_parked(false);
        waited?;
        let check = self.check_quota(stored).await?;
        stored.item.second_check = Some(check);
        self.hub.db.advance_recovery(stored, RecoveryState::Stabilizing, None)?;
        self.require_free(stored, check).map_err(|error| match error {
            // It was free before: what the server says cannot be relied on.
            JobError::Attention("quota_charged" | "quota_unknown") => JobError::Attention("quota_changed"),
            error => error,
        })
    }

    fn settle_ms(&self) -> i64 {
        i64::from(self.hub.settings().settle_seconds) * 1000
    }

    async fn restore_metadata(&self, stored: &mut StoredRecovery) -> Result<(), JobError> {
        let key = stored.item.new_media_key.clone().ok_or(JobError::Attention("local_storage"))?;
        let account = stored.account.clone();
        let (began, mut attempt, mut looks) = (std::time::Instant::now(), 0, 0);
        while attempt < self.hub.tuning.polls.min(4) {
            self.refresh().await?;
            let missing = |key: &str| JobError::Attention(if key.is_empty() { "local_storage" } else { "blocked_replacement_missing" });
            let new = self.hub.db.media_by_key(&account, &key)?.ok_or_else(|| missing(&key))?;
            // The original can have changed since the review; copy what it has now.
            let original_key = &stored.item.original.media_key;
            let original = self.hub.db.media_by_key(&account, original_key)?.ok_or(JobError::Attention("blocked_original_missing"))?;
            let gaps = metadata_gaps(&original, &new);
            let missing_albums = self.missing_albums(stored, &new.dedup_key)?;
            if gaps.is_empty() && missing_albums.is_empty() {
                return Ok(());
            }
            if gaps.iter().any(|gap| matches!(*gap, "capture_date" | "location")) {
                // No known request can set these. The server reads them from
                // the file, for a video often a quarter of an hour or more
                // after it arrived. Others go on meanwhile.
                if began.elapsed() >= self.hub.tuning.late {
                    return Err(JobError::Attention("metadata_not_kept"));
                }
                self.control.set_parked(true);
                self.hub.wake.notify_one();
                let waited = self.long_pause(looks).await;
                self.control.set_parked(false);
                waited?;
                looks += 1;
                continue;
            }
            for gap in gaps {
                match gap {
                    "favorite" => self.api.set_favorite(&new.dedup_key, original.is_favorite).await?,
                    "archived" => self.api.set_archived(std::slice::from_ref(&new.dedup_key), original.is_archived).await?,
                    "caption" => self.api.set_caption(&new.dedup_key, original.caption.as_deref().unwrap_or_default()).await?,
                    _ => {}
                }
            }
            for album in &missing_albums {
                self.api.add_to_album(&album.album_key, std::slice::from_ref(&key)).await?;
            }
            self.poll_pause(attempt).await?;
            attempt += 1;
        }
        Err(JobError::Attention("metadata_not_restored"))
    }

    fn missing_albums(&self, stored: &StoredRecovery, new_dedup: &str) -> Result<Vec<AlbumLink>, JobError> {
        let present = self.hub.db.collections_of(&stored.account, new_dedup)?;
        Ok(stored.item.albums.iter().filter(|album| !present.contains(&album.collection_id)).cloned().collect())
    }

    /// Asks `gate` with what the library and the disk say now.
    fn judge(&self, stored: &StoredRecovery, gate: Gate, authorized: bool) -> Result<Result<(), TrashBlocker>, JobError> {
        let db = &self.hub.db;
        let item = &stored.item;
        let original = db.media_by_key(&stored.account, &item.original.media_key)?;
        let new_key = item.new_media_key.as_deref();
        let new = new_key.map(|key| db.media_by_key(&stored.account, key)).transpose()?.flatten();
        let expected_dedup =
            item.copy_sha1_hex.as_deref().and_then(|text| hex::decode(text).ok()?.try_into().ok()).map(|sha1: [u8; 20]| dedup_of(&sha1));
        let folder = self.recovery_dir(stored);
        let has = |name: &str, size: u64| std::fs::metadata(folder.join(name)).is_ok_and(|m| m.len() == size);
        // The marked copy contains the original; its marker is on record.
        let local_ok = has("original", item.source().1)
            || item.copy_size.is_some_and(|size| has("original", size))
            || (item.marker.is_some() && item.copy_size.is_some_and(|size| has("copy", size)));
        // An album the original joined after the review would be lost.
        let known: Vec<_> = item.albums.iter().map(|album| album.collection_id.clone()).collect();
        let now = db.collections_of(&stored.account, &item.original.dedup_key)?;
        let albums_ok = now.iter().all(|id| known.contains(id))
            && new.as_ref().is_some_and(|new| self.missing_albums(stored, &new.dedup_key).is_ok_and(|missing| missing.is_empty()));
        Ok(gate(&TrashEvidence {
            job_account: &stored.account,
            client_account: self.api.account(),
            reviewed: &item.original,
            original_now: original.as_ref(),
            replacement_now: new.as_ref(),
            expected_new_key: new_key,
            expected_new_dedup: expected_dedup.as_deref(),
            expected_new_size: item.copy_size,
            compressed: item.options.mode == StorageMode::StorageSaver,
            deep_verified: item.deep_verified,
            albums_restored: albums_ok,
            recoverable_copy_exists: local_ok || item.deep_verified,
            kept: item.options.keep_in.is_none()
                || item.kept_file.as_ref().is_some_and(|file| std::fs::metadata(file).is_ok_and(|m| m.len() == item.source().1)),
            authorized,
            checks: item.options.checks,
            first_check: item.first_check,
            second_check: item.second_check,
            settle_ms: self.settle_ms(),
        }))
    }

    /// Asks the server itself, not the library read before, whether it still
    /// has the copy. The last thing done before an original is touched.
    async fn require_copy(&self, stored: &StoredRecovery) -> Result<(), JobError> {
        let (sha1, _) = expected_copy(stored)?;
        if self.api.find_by_hash(&sha1).await? == stored.item.new_media_key {
            return Ok(());
        }
        tracing::warn!(id = stored.id, "the copy is gone, original kept");
        Err(JobError::Attention("copy_vanished"))
    }

    async fn trash_original(&self, stored: &mut StoredRecovery) -> Result<(), JobError> {
        self.require_kept(stored).await?;
        self.refresh().await?;
        self.judge(stored, may_trash_original, stored.item.options.trash_authorized)?.map_err(|blocker| {
            tracing::warn!(id = stored.id, blocker = blocker.code(), "original kept");
            JobError::Attention("original_kept")
        })?;
        self.require_copy(stored).await?;
        self.check()?;
        // The watchdog may have stopped the account since this item started.
        self.check_not_suspended()?;
        let dedup_key = stored.item.original.dedup_key.clone();
        stored.item.trash_requested = true;
        self.advance(stored, RecoveryState::TrashRequested)?;
        // Sent once. Whatever the answer, the library decides what happened.
        if let Err(error) = self.api.trash(&[dedup_key]).await {
            tracing::warn!(id = stored.id, code = crate::error::api_code(&error), "trash request unclear");
        }
        for attempt in 0..self.hub.tuning.polls {
            self.hub.refresh(&stored.account).await.map_err(|_| JobError::Transient("network"))?;
            let now = self.hub.db.media_by_key(&stored.account, &stored.item.original.media_key)?;
            if now.is_none_or(|item| item.is_trashed()) {
                return self.advance(stored, RecoveryState::OriginalTrashed);
            }
            tokio::time::sleep(self.hub.tuning.poll * 2u32.pow(attempt.min(3))).await;
        }
        Err(JobError::Attention("trash_unconfirmed"))
    }

    /// Deletes the trashed original for good, only it, after every check was
    /// made once more. Any doubt leaves it in the trash.
    async fn delete_original(&self, stored: &mut StoredRecovery) -> Result<(), JobError> {
        self.refresh().await?;
        let key = stored.item.original.media_key.clone();
        if self.hub.db.media_by_key(&stored.account, &key)?.is_none() {
            return Ok(());
        }
        // After a restart the first request may still have worked: only look.
        if !stored.item.delete_requested {
            self.require_kept(stored).await?;
            let authorized = stored.item.options.trash_authorized && stored.item.options.delete_forever;
            self.judge(stored, may_delete_forever, authorized)?.map_err(|blocker| {
                tracing::warn!(id = stored.id, blocker = blocker.code(), "original kept in the trash");
                JobError::Attention("original_in_trash")
            })?;
            if let Err(error) = self.require_copy(stored).await {
                // The trash empties itself one day.
                let vanished = matches!(error, JobError::Attention("copy_vanished"));
                return Err(if vanished && !self.bring_back(stored).await? { JobError::Attention("restore_unconfirmed") } else { error });
            }
            self.check()?;
            self.check_not_suspended()?;
            stored.item.delete_requested = true;
            self.advance(stored, RecoveryState::RemoteRemovalVerified)?;
            // Sent once, like the trash request.
            if let Err(error) = self.api.delete_forever(std::slice::from_ref(&stored.item.original.dedup_key)).await {
                tracing::warn!(id = stored.id, code = crate::error::api_code(&error), "delete request unclear");
            }
        }
        for attempt in 0..self.hub.tuning.polls {
            self.hub.refresh(&stored.account).await.map_err(|_| JobError::Transient("network"))?;
            if self.hub.db.media_by_key(&stored.account, &key)?.is_none() {
                return Ok(());
            }
            tokio::time::sleep(self.hub.tuning.poll * 2u32.pow(attempt.min(3))).await;
        }
        Err(JobError::Attention("delete_unconfirmed"))
    }

    /// Takes the original out of the trash and looks whether it is back.
    async fn bring_back(&self, stored: &mut StoredRecovery) -> Result<bool, JobError> {
        for attempt in 0..self.hub.tuning.polls {
            let asked = self.api.restore(std::slice::from_ref(&stored.item.original.dedup_key)).await;
            let read = self.hub.refresh(&stored.account).await;
            if asked.is_ok() && read.is_ok() {
                let original = self.hub.db.media_by_key(&stored.account, &stored.item.original.media_key)?;
                if original.is_some_and(|item| !item.is_trashed()) {
                    stored.item.trash_requested = false;
                    return Ok(true);
                }
            }
            tokio::time::sleep(self.hub.tuning.poll * 2u32.pow(attempt.min(3))).await;
        }
        Ok(false)
    }

    async fn finish(&self, stored: &mut StoredRecovery) -> Result<Finish, JobError> {
        use RecoveryState as S;
        if matches!(stored.state, S::OriginalTrashed | S::RemoteRemovalVerified) && !stored.item.delete_requested {
            // Asked once more now that the original is in the trash. Unless the
            // copy is still there and free, the original comes back.
            let check = self.check_quota(stored).await?;
            if let Err(error) = self.require_free(stored, check) {
                let error = match check.verdict {
                    Verdict::NotIndexed => JobError::Attention("copy_vanished"),
                    Verdict::Unavailable => JobError::Attention("replacement_lost"),
                    Verdict::Unknown => JobError::Attention("quota_changed"),
                    _ => error,
                };
                return Err(if self.bring_back(stored).await? { error } else { JobError::Attention("restore_unconfirmed") });
            }
        }
        if stored.state == S::OriginalTrashed {
            self.advance(stored, S::RemoteRemovalVerified)?;
        }
        if stored.state == S::RemoteRemovalVerified {
            if stored.item.options.delete_forever {
                self.delete_original(stored).await?;
            }
            self.advance(stored, S::CleaningLocalCache)?;
        }
        self.hub.remove_recovery_files(stored).map_err(|_| JobError::Transient("cache_cleanup"))?;
        self.advance(stored, S::Completed)?;
        let item = &stored.item.original;
        self.hub.db.add_history(&stored.account, "recovered", &item.file_name, item.quota.charged_bytes())?;
        Ok(Finish::Done)
    }
}

type Gate = fn(&TrashEvidence<'_>) -> Result<(), TrashBlocker>;

/// What the library says about a copy, unless the lookup by content disagrees.
fn confirm_by_hash(listed: Verdict, found: Option<&str>, key: &str) -> Verdict {
    match found {
        None => Verdict::NotIndexed,
        Some(found) if found != key => Verdict::Ambiguous,
        Some(_) => listed,
    }
}

/// Hash and size the uploaded copy must have.
fn expected_copy(stored: &StoredRecovery) -> Result<([u8; 20], u64), JobError> {
    let sha1 = stored.item.copy_sha1_hex.as_deref().and_then(|text| hex::decode(text).ok()?.try_into().ok());
    sha1.zip(stored.item.copy_size).ok_or(JobError::Attention("local_storage"))
}

/// Creates the marked copy and proves that it holds the original unchanged.
/// `in_place` turns the temporary file itself into the copy.
async fn mark(original: &Path, copy: &Path, in_place: bool, original_sha1: [u8; 20]) -> Result<(media_engine::Marker, [u8; 20]), JobError> {
    let (original, copy) = (original.to_owned(), copy.to_owned());
    let tag = format!("GPhotosUnlimitedDesktop:{}", hex::encode(rand::random::<[u8; 16]>()));
    let work = move || {
        let marker = if in_place {
            std::fs::rename(&original, &copy)?;
            media_engine::append_marker(&copy, &tag)?
        } else {
            media_engine::write_marked_copy(&original, &copy, &tag)?
        };
        let (sha1, _) = media_engine::prove_marked(&copy, marker, original_sha1)?;
        Ok((marker, sha1))
    };
    match tokio::task::spawn_blocking(work).await {
        Ok(Ok(written)) => Ok(written),
        Ok(Err(MarkerError::Io(error))) => Err(error.into()),
        Ok(Err(_)) => Err(JobError::Attention("marker_unsupported")),
        Err(_) => Err(JobError::Attention("internal")),
    }
}
