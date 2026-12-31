use crate::error::{HubError, JobError};
use crate::hub::{Event, Hub, RunningJob, locked};
use crate::job::Job;
use domain::{AccountId, RecoveryState, TransferKind, TransferPayload, TransferRecord, TransferState};
use std::sync::Arc;
use std::time::Duration;
use storage::now_ms;
use transfer_engine::{Control, Halt};

/// Result of a transfer that ran to its end.
pub(crate) enum Finish {
    Done,
    /// The content was already there.
    Skipped,
    Review,
}

/// What came of tidying a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cleared {
    pub removed: usize,
    /// Left on the list because they are not settled.
    pub kept: usize,
}

const MAX_ATTEMPTS: u32 = 6;

/// More when the cause is outside this computer and passes by itself, like a
/// connection that is down for the night: about a day. A failing server may
/// only fail for this one file, which must not hold others that long.
fn most_attempts(code: &str) -> u32 {
    match code {
        "network" | "rate_limited" => 150,
        "server_error" => 20,
        _ => MAX_ATTEMPTS,
    }
}

/// Nothing new starts below this much free memory.
const MEMORY_RESERVE: u64 = 512 << 20;
/// Started per account, kind and pass, so one huge queue cannot delay others.
const STARTS_PER_PASS: usize = 256;

impl Hub {
    /// Number of transfers of a kind worth having in progress. They wait for
    /// the limiters inside; a few extra keep those busy.
    fn in_progress_target(&self, account: &AccountId, kind: TransferKind) -> usize {
        let lanes = self.lanes(account);
        let (up, down, small) = (lanes.uploads.allowed(), lanes.downloads.allowed(), lanes.operations.allowed());
        let allowed = match kind {
            TransferKind::Upload => up,
            TransferKind::Download => down,
            // Each is in one direction at a time, or with small files mostly
            // in none, waiting for an answer: enough of them for all three.
            TransferKind::Recovery | TransferKind::Replicate => {
                up.zip(down).zip(small).map(|((up, down), small)| up.saturating_add(down).saturating_add(small))
            }
        };
        allowed.map_or(usize::MAX, |allowed| allowed.saturating_add(2))
    }

    pub(crate) async fn run_queue(self: Arc<Self>) {
        let mut system = sysinfo::System::new();
        while !self.is_closing() {
            system.refresh_memory();
            let on_battery = self.settings().pause_on_battery && on_battery();
            if system.available_memory() > MEMORY_RESERVE
                && !on_battery
                && let Err(error) = self.start_queued()
            {
                tracing::error!(code = error.code(), "queue");
            }
            let _ = tokio::time::timeout(Duration::from_secs(10), self.wake.notified()).await;
        }
    }

    fn start_queued(self: &Arc<Self>) -> Result<(), HubError> {
        for (account, kind) in self.db.queued_kinds()? {
            let ours = |(owner, k, _): &&RunningJob| *owner == account && *k == kind;
            let (running, parked) = {
                let all = locked(&self.running);
                (all.values().filter(ours).count(), all.values().filter(ours).filter(|(.., control)| control.is_parked()).count())
            };
            // Until one item proved that recovery works here, only one runs.
            let proven = kind != TransferKind::Recovery || self.is_validated(&account)?;
            let (running, target) = if proven { (running - parked, self.in_progress_target(&account, kind)) } else { (running, 1) };
            let room = target.saturating_sub(running).min(STARTS_PER_PASS);
            let ready = self.db.next_queued(&account, kind, room)?;
            let more = ready.len() == STARTS_PER_PASS;
            for record in ready {
                self.start_one(record)?;
            }
            if more {
                self.wake.notify_one();
            }
        }
        Ok(())
    }

    fn start_one(self: &Arc<Self>, record: TransferRecord) -> Result<(), HubError> {
        let control = Control::new(record.size);
        {
            // Under the lock, so a pause sees the transfer either queued or running.
            let mut running = locked(&self.running);
            if self.is_closing() || !self.db.start_transfer(record.id)? {
                return Ok(());
            }
            running.insert(record.id, (record.account.clone(), record.payload.kind(), control.clone()));
        }
        self.emit(Event::Transfers);
        let hub = self.clone();
        tokio::spawn(async move {
            let id = record.id;
            // A panic must not leave the transfer "running" forever.
            let work = tokio::spawn(hub.clone().run_one(record.clone(), control.clone()));
            let (state, error) = match work.await {
                Ok(outcome) => outcome,
                Err(_) => (TransferState::NeedsAttention, Some("internal")),
            };
            let saved = error.map_or(Ok(()), |code| hub.db.record_transfer_error(id, code)).and_then(|()| match error {
                Some(code) if state == TransferState::Queued => {
                    // At most some ten minutes.
                    let round = (record.attempts - record.round).min(6);
                    let delay = hub.tuning.requeue * 2u32.pow(round);
                    let waker = hub.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(delay).await;
                        waker.wake.notify_one();
                    });
                    hub.db.requeue_at(id, code, now_ms() + delay.as_millis() as i64)
                }
                _ => hub.db.set_transfer_state(id, state, error),
            });
            if let Err(error) = saved {
                tracing::error!(%error, "transfer state");
            }
            locked(&hub.running).remove(&id);
            tracing::info!(id, account = %record.account, kind = record.payload.kind().as_str(), state = state.as_str(), error, "transfer");
            hub.wake.notify_one();
            hub.emit(Event::Transfers);
        });
        Ok(())
    }

    async fn run_one(self: Arc<Self>, record: TransferRecord, control: Arc<Control>) -> (TransferState, Option<&'static str>) {
        let attempts = record.attempts + 1 - record.round;
        let account = record.account.clone();
        let result = match self.api(&account) {
            Ok(api) => Job { hub: self.clone(), api, control: control.clone(), record }.run().await,
            Err(HubError::Api(error)) => Err(error.into()),
            Err(error) => Err(JobError::Blocked(error.code())),
        };
        let halted = || match control.halted() {
            Some(Halt::Pause) => TransferState::Paused,
            Some(Halt::Cancel) => TransferState::Cancelled,
            Some(Halt::Shutdown) | None => TransferState::Queued,
        };
        match result {
            Ok(Finish::Done) => (TransferState::Completed, None),
            Ok(Finish::Skipped) => (TransferState::Skipped, None),
            Ok(Finish::Review) => (TransferState::AwaitingReview, None),
            Err(JobError::Halted) => (halted(), None),
            Err(JobError::Attention(code)) => (TransferState::NeedsAttention, Some(code)),
            Err(JobError::Failed(code)) => (TransferState::Failed, Some(code)),
            Err(JobError::Transient(code)) if attempts >= most_attempts(code) => (TransferState::Failed, Some(code)),
            Err(JobError::Transient(_)) if control.halted().is_some() => (halted(), None),
            Err(JobError::Transient(code)) => (TransferState::Queued, Some(code)),
            Err(JobError::Blocked(code)) => {
                if code == "sign_in_required" {
                    self.sign_in_expired(&account);
                }
                (TransferState::Paused, Some(code))
            }
        }
    }

    fn halt_where(&self, reason: Halt, matches: impl Fn(i64, &AccountId) -> bool) {
        for (_, (_, _, control)) in locked(&self.running).iter().filter(|(id, (account, ..))| matches(**id, account)) {
            control.halt(reason);
        }
    }

    pub fn pause(&self, id: i64) -> Result<(), HubError> {
        self.change(id, &[TransferState::Queued], TransferState::Paused)?;
        self.halt_where(Halt::Pause, |running, _| running == id);
        Ok(())
    }

    pub fn resume(&self, id: i64) -> Result<(), HubError> {
        self.db.renew_attempts(id)?;
        self.change(id, &[TransferState::Paused], TransferState::Queued)
    }

    /// Cancels a transfer. A recovery that may already have trashed its
    /// original is left to finish its verification.
    pub fn cancel(&self, id: i64) -> Result<(), HubError> {
        const STOPPABLE: &[TransferState] = &[
            TransferState::Queued,
            TransferState::Paused,
            TransferState::AwaitingReview,
            TransferState::Failed,
            TransferState::NeedsAttention,
        ];
        let recoveries = self.db.cancel_transfers(STOPPABLE, Some(id), None, None)?;
        self.halt_where(Halt::Cancel, |running, _| running == id);
        self.forget_files(&recoveries)?;
        if self.db.transfer(id)?.is_some_and(|record| STOPPABLE.contains(&record.state)) {
            return Err(HubError::Refused("recovery_finishing"));
        }
        Ok(())
    }

    fn forget_files(&self, recoveries: &[(AccountId, i64)]) -> Result<(), HubError> {
        self.queue_changed();
        recoveries.iter().try_for_each(|(account, item)| self.remove_files_of(account, *item))
    }

    pub fn retry(&self, id: i64) -> Result<(), HubError> {
        let Some(record) = self.db.transfer(id)? else { return Ok(()) };
        if !matches!(record.state, TransferState::Failed | TransferState::NeedsAttention | TransferState::Cancelled) {
            return Ok(());
        }
        if let TransferPayload::Recovery { item_id } = record.payload {
            if self.db.is_replaced(item_id)? {
                // Another one of the same item does the work already.
                self.queue_changed();
                return Ok(());
            }
            self.reset_recovery(item_id)?;
        }
        self.db.renew_attempts(id)?;
        self.change(id, &[TransferState::Failed, TransferState::NeedsAttention, TransferState::Cancelled], TransferState::Queued)
    }

    pub fn set_priority(&self, id: i64, priority: i64) -> Result<(), HubError> {
        self.db.set_priority(id, priority)?;
        self.emit(Event::Transfers);
        Ok(())
    }

    /// `None` acts on every account.
    pub fn pause_all(&self, account: Option<&AccountId>) -> Result<(), HubError> {
        self.db.move_transfers(&[TransferState::Queued], TransferState::Paused, account, None)?;
        self.halt_where(Halt::Pause, |_, owner| account.is_none_or(|account| account == owner));
        self.emit(Event::Transfers);
        Ok(())
    }

    pub fn resume_all(&self, account: Option<&AccountId>) -> Result<(), HubError> {
        self.db.move_transfers(&[TransferState::Paused], TransferState::Queued, account, None)?;
        self.queue_changed();
        Ok(())
    }

    pub fn retry_failed(&self, account: Option<&AccountId>) -> Result<(), HubError> {
        for record in self.db.transfers(account, usize::MAX >> 1)?.into_iter().filter(|r| r.state == TransferState::Failed) {
            self.retry(record.id)?;
        }
        Ok(())
    }

    /// Tries again everything that stopped for one reason. The record of what
    /// went wrong is kept.
    pub fn retry_cause(&self, account: &AccountId, code: &str) -> Result<usize, HubError> {
        let mut count = 0;
        for record in self.db.transfers(Some(account), usize::MAX >> 1)?.into_iter().filter(|r| r.error.as_deref() == Some(code)) {
            match record.state {
                TransferState::Failed | TransferState::NeedsAttention => self.retry(record.id)?,
                TransferState::Paused | TransferState::Queued => {
                    self.db.renew_attempts(record.id)?;
                    self.change(record.id, &[TransferState::Paused], TransferState::Queued)?;
                }
                _ => continue,
            }
            count += 1;
        }
        Ok(count)
    }

    pub fn cancel_all(&self, account: Option<&AccountId>, batch: Option<&str>) -> Result<(), HubError> {
        // All at once, so that nothing starts while a long queue is emptied.
        let waiting = [TransferState::Queued, TransferState::Paused, TransferState::AwaitingReview];
        let recoveries = self.db.cancel_transfers(&waiting, None, account, batch)?;
        let running = self.db.transfers_in(account, &[TransferState::Running], usize::MAX)?;
        let ours: Vec<_> = running.iter().filter(|r| batch.is_none_or(|batch| batch == r.batch)).map(|r| r.id).collect();
        self.halt_where(Halt::Cancel, |running, _| ours.contains(&running));
        self.forget_files(&recoveries)
    }

    /// Takes ended transfers off the list, all of an account or of everyone.
    pub fn clear_transfers_in(&self, account: Option<&AccountId>, states: &[TransferState]) -> Result<Cleared, HubError> {
        self.clear_records(self.db.transfers_in(account, states, usize::MAX)?)
    }

    /// The same for chosen ones.
    pub fn clear_transfers(&self, ids: &[i64]) -> Result<Cleared, HubError> {
        let records = ids.iter().filter_map(|id| self.db.transfer(*id).transpose()).collect::<Result<_, _>>()?;
        self.clear_records(records)
    }

    fn clear_records(&self, records: Vec<TransferRecord>) -> Result<Cleared, HubError> {
        let (mut ids, mut kept) = (Vec::new(), 0);
        for record in records {
            let ended = record.state.is_finished() || matches!(record.state, TransferState::Failed | TransferState::NeedsAttention);
            let settled = match record.payload {
                TransferPayload::Recovery { item_id } if ended => self.settle_recovery_files(item_id)?,
                _ => true,
            };
            if ended && settled { ids.push(record.id) } else { kept += 1 }
        }
        let removed = self.db.remove_transfers(&ids)?;
        // A failed file can hold those after it in an ordered upload.
        self.queue_changed();
        Ok(Cleared { removed, kept })
    }

    /// Takes ended recoveries of an account off the list, with their
    /// transfers. Nothing changes in Google Photos, and the copies are still
    /// watched.
    pub fn clear_recoveries(&self, account: &AccountId, states: &[RecoveryState]) -> Result<Cleared, HubError> {
        let mut transfers = std::collections::HashMap::new();
        for record in self.db.transfers_in(Some(account), &TransferState::ALL, usize::MAX)? {
            if let TransferPayload::Recovery { item_id } = record.payload {
                transfers.insert(item_id, record);
            }
        }
        let (mut items, mut kept) = (Vec::new(), 0);
        let mut records = Vec::new();
        for stored in self.db.recovery_items(account, usize::MAX >> 1)? {
            if !states.contains(&stored.state) || !stored.state.is_terminal() {
                continue;
            }
            // It ends a moment before its transfer does.
            let busy =
                transfers.get(&stored.id).is_some_and(|record| matches!(record.state, TransferState::Running | TransferState::Queued));
            if busy || !self.settle_recovery_files(stored.id)? {
                kept += 1;
                continue;
            }
            items.push(stored.id);
            records.extend(transfers.remove(&stored.id).map(|record| record.id));
        }
        self.db.remove_transfers(&records)?;
        let removed = self.db.hide_recoveries(&items)?;
        self.queue_changed();
        Ok(Cleared { removed, kept })
    }

    /// Removes the temporary files of an ended recovery. `false` while it is
    /// not known what became of the original: then nothing may be forgotten.
    /// The same while a stopped one has a copy in the library: another try goes
    /// on from it, and forgetting it would leave two of the same.
    fn settle_recovery_files(&self, item_id: i64) -> Result<bool, HubError> {
        if let Some(stored) = self.db.recovery_item(item_id)?
            && matches!(stored.state, RecoveryState::NeedsAttention | RecoveryState::Failed)
            && let Some(key) = &stored.item.new_media_key
            && self.db.media_by_key(&stored.account, key)?.is_some_and(|copy| !copy.is_trashed())
        {
            return Ok(false);
        }
        match self.cancel_recovery(item_id) {
            Ok(()) => Ok(true),
            Err(HubError::Refused("recovery_finishing")) => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn change(&self, id: i64, from: &[TransferState], to: TransferState) -> Result<(), HubError> {
        if self.db.transfer(id)?.is_some_and(|record| from.contains(&record.state)) {
            self.db.set_transfer_state(id, to, None)?;
        }
        self.queue_changed();
        Ok(())
    }

    pub(crate) fn queue_changed(&self) {
        self.wake.notify_one();
        self.emit(Event::Transfers);
    }
}

fn on_battery() -> bool {
    let batteries = starship_battery::Manager::new().and_then(|manager| manager.batteries());
    batteries.is_ok_and(|mut all| all.any(|battery| battery.is_ok_and(|b| b.state() == starship_battery::State::Discharging)))
}

/// Identifies the transfers started together.
pub(crate) fn new_batch() -> String {
    hex::encode(rand::random::<[u8; 8]>())
}
