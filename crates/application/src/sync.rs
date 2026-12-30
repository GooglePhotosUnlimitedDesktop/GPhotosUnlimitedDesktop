use crate::error::{HubError, api_code};
use crate::hub::{Event, Hub};
use domain::{AccountId, QuotaState, RecoveryState};
use photos_client::{ApiError, AuthError};
use photos_protocol::ProtocolError;
use photos_protocol::library::LibraryPage;
use std::sync::{Mutex, PoisonError};
use storage::{SyncState, now_ms};
use tokio::time::Instant;

#[derive(Default)]
pub(crate) struct SyncSlot(tokio::sync::Mutex<Option<Instant>>);

/// Same bound the reference client uses against a server that keeps asking
/// for one more round.
const MAX_ROUNDS: usize = 10;
/// How many recoveries may go wrong before the account stops.
const RECOVERY_DOUBTS: u32 = 3;

impl Hub {
    /// Brings the local index up to date. Returns once a read that *started
    /// after this call* has finished, so callers can trust what they see;
    /// parallel callers share it.
    pub async fn refresh(&self, account: &AccountId) -> Result<(), HubError> {
        let asked = Instant::now();
        let slot = self.with_slot(account, |slot| slot.sync.clone());
        let mut started = slot.0.lock().await;
        if started.is_some_and(|at| at > asked) {
            return Ok(());
        }
        let now = Instant::now();
        let result = self.read_library(account).await;
        match &result {
            Ok(()) => {
                *started = Some(now);
                self.watch_quota(account).await?;
                self.emit(Event::Library(account.clone()));
            }
            Err(HubError::Api(ApiError::Auth(AuthError::Rejected | AuthError::NeedsBrowser))) => self.sign_in_expired(account),
            Err(HubError::Api(error)) => {
                tracing::warn!(%account, code = api_code(error), "library refresh failed");
                if api_code(error) == "incompatible_answer" {
                    self.suspend_recovery(account, "incompatible_answer", "")?;
                }
            }
            Err(error) => tracing::warn!(%account, code = error.code(), "library refresh failed"),
        }
        result
    }

    async fn read_library(&self, account: &AccountId) -> Result<(), HubError> {
        let api = self.api(account)?;
        let mut state = self.db.sync_state(account)?;
        let apply = |state: &mut SyncState, page: &LibraryPage| {
            state.undecoded += page.undecoded as u64;
            self.db.apply_page(account, &page.items, &page.albums, &page.deleted_media_keys, state)
        };
        if !state.initialized {
            if state.resume_token.is_empty() {
                let page = api.sync_state("").await?;
                state.sync_token.clone_from(&page.sync_token);
                state.resume_token.clone_from(&page.resume_token);
                apply(&mut state, &page)?;
            }
            // The position is saved with each page, so closing the application
            // does not restart a long first read.
            while !state.resume_token.is_empty() {
                let page = api.initial_page(&state.resume_token).await?;
                if page.resume_token == state.resume_token {
                    return Err(ApiError::Protocol(ProtocolError::Malformed("page order")).into());
                }
                state.resume_token.clone_from(&page.resume_token);
                apply(&mut state, &page)?;
                self.emit(Event::Library(account.clone()));
            }
            state.initialized = true;
        }
        for _ in 0..MAX_ROUNDS {
            let context = state.sync_token.clone();
            let first = api.sync_state(&context).await?;
            // Changes are stored under the old position until the round is
            // complete; applying them twice gives the same result.
            apply(&mut state, &first)?;
            let mut resume = first.resume_token.clone();
            while !resume.is_empty() {
                let page = api.delta_page(&context, &resume).await?;
                if page.resume_token == resume {
                    return Err(ApiError::Protocol(ProtocolError::Malformed("page order")).into());
                }
                apply(&mut state, &page)?;
                resume = page.resume_token;
            }
            if !first.sync_token.is_empty() {
                state.sync_token = first.sync_token;
            }
            state.synced_at_ms = Some(now_ms());
            self.db.apply_page(account, &[], &[], &[], &state)?;
            if !first.more_after_sync || state.sync_token == context {
                break;
            }
        }
        Ok(())
    }

    /// Reads the whole library again.
    pub async fn rebuild_library(&self, account: &AccountId) -> Result<(), HubError> {
        {
            let slot = self.with_slot(account, |slot| slot.sync.clone());
            let _idle = slot.0.lock().await;
            self.db.reset_library(account)?;
        }
        self.refresh(account).await
    }

    /// Quota watchdog: reads back what unmetered uploads and replacements
    /// really cost. The first upload that was charged suspends both; a copy
    /// that is charged later counts towards the limit of recovery. Runs after
    /// every read of the library, so that is noticed too.
    async fn watch_quota(&self, account: &AccountId) -> Result<(), HubError> {
        for upload in self.db.unchecked_unmetered(account, 1000)? {
            let Some(item) = self.db.media_by_key(account, &upload.media_key)? else { continue };
            self.db.record_upload_quota(account, &upload.path, item.quota)?;
            if let QuotaState::Charged(bytes) = item.quota {
                self.suspend_unmetered(account, &item.file_name, bytes)?;
            }
        }
        for (mut stored, quota, original_trashed) in self.db.charged_replacements(account)? {
            // What this program trashed for a copy that is not free comes
            // back. Once: afterwards the user decides about it.
            if stored.item.trash_requested && original_trashed {
                tracing::warn!(id = stored.id, "the copy is charged, restoring the original");
                if let Err(error) = self.api(account)?.restore(std::slice::from_ref(&stored.item.original.dedup_key)).await {
                    // Still in the trash at the next reading, so it is asked again.
                    tracing::warn!(id = stored.id, code = api_code(&error), "restoring");
                }
            } else if stored.item.trash_requested && stored.state.is_terminal() {
                stored.item.trash_requested = false;
                let (state, note) = (stored.state, stored.note.clone());
                self.db.advance_recovery(&mut stored, state, note.as_deref())?;
            }
            if stored.state != RecoveryState::Completed || matches!(stored.item.new_quota, QuotaState::Charged(_)) {
                continue; // Reported before.
            }
            stored.item.new_quota = quota;
            let state = stored.state;
            self.db.advance_recovery(&mut stored, state, Some("quota_changed"))?;
            let name = &stored.item.original.file_name;
            self.db.add_history(account, "quota_charged", name, quota.charged_bytes())?;
            self.doubt_recovery(account, "quota_charged", name, true)?;
        }
        Ok(())
    }

    pub(crate) fn suspend_unmetered(&self, account: &AccountId, subject: &str, bytes: u64) -> Result<(), HubError> {
        self.db.add_history(account, "quota_charged", subject, bytes)?;
        self.stop_unmetered(account, subject)
    }

    /// One recovery went wrong. Its original stays and the next one is tried,
    /// alone, as a new trial. Too many stop the account: each charged copy
    /// takes storage beside its original. Charges that come `late`, after the
    /// item had gone well, are never forgotten because others go well.
    pub(crate) fn doubt_recovery(&self, account: &AccountId, code: &'static str, subject: &str, late: bool) -> Result<(), HubError> {
        static COUNTING: Mutex<()> = Mutex::new(());
        let _counting = COUNTING.lock().unwrap_or_else(PoisonError::into_inner);
        self.db.set_validation(account, None)?;
        let mut count = 0;
        self.update_account_settings(account, |settings| {
            let counter = if late { &mut settings.late_charges } else { &mut settings.recovery_doubts };
            *counter = counter.saturating_add(1);
            count = *counter;
        })?;
        tracing::warn!(%account, code, count, late, "a recovery went wrong");
        if count < RECOVERY_DOUBTS {
            return Ok(());
        }
        if matches!(code, "quota_charged" | "quota_changed") {
            return self.stop_unmetered(account, subject);
        }
        self.suspend_recovery(account, code, subject)
    }

    /// A recovery went well, so the ones that went wrong are no longer in a row.
    pub(crate) fn trust_recovery(&self, account: &AccountId) -> Result<(), HubError> {
        if self.db.account_settings(account)?.recovery_doubts > 0 {
            self.update_account_settings(account, |settings| settings.recovery_doubts = 0)?;
        }
        Ok(())
    }

    fn stop_unmetered(&self, account: &AccountId, subject: &str) -> Result<(), HubError> {
        self.suspend_recovery(account, "quota_charged", subject)?;
        if self.db.account_settings(account)?.unmetered_suspended.is_none() {
            self.update_account_settings(account, |settings| settings.unmetered_suspended = Some("quota_charged".into()))?;
            self.db.pause_unmetered(account, "unmetered_suspended")?;
            self.notice(Some(account), "unmetered_suspended", subject);
            self.emit(Event::Transfers);
        }
        Ok(())
    }

    /// Stops recovery on this account only. Files and originals stay as they
    /// are, and a new trial item is needed after the user lifts it.
    pub(crate) fn suspend_recovery(&self, account: &AccountId, code: &'static str, subject: &str) -> Result<(), HubError> {
        self.db.set_validation(account, None)?;
        if self.db.account_settings(account)?.recovery_suspended.is_none() {
            tracing::warn!(%account, code, "recovery suspended");
            self.update_account_settings(account, |settings| settings.recovery_suspended = Some(code.into()))?;
            self.db.pause_recoveries(account, "recovery_suspended")?;
            self.db.add_history(account, "recovery_suspended", code, 0)?;
            self.notice(Some(account), "recovery_suspended", subject);
            self.emit(Event::Transfers);
        }
        Ok(())
    }

    /// The user looked at the cause and wants to try again. Paused transfers
    /// stay paused until they are resumed.
    pub fn lift_suspensions(&self, account: &AccountId) -> Result<(), HubError> {
        self.db.set_validation(account, None)?;
        self.update_account_settings(account, |settings| {
            settings.unmetered_suspended = None;
            settings.recovery_suspended = None;
            settings.recovery_doubts = 0;
            settings.late_charges = 0;
        })
    }
}
