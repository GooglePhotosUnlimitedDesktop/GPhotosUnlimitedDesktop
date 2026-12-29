use crate::error::HubError;
use crate::hub::{Event, Hub};
use crate::queue::new_batch;
use crate::transfer::file_label;
use chrono::{Local, NaiveTime, TimeZone as _};
use domain::{AccountId, BackupRule, Schedule, TransferPayload, sha1_from_dedup_key};
use notify::{RecursiveMode, Watcher as _};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use storage::{NewTransfer, now_ms};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BackupOutcome {
    pub found: usize,
    pub queued: usize,
    pub unchanged: usize,
    pub unreadable: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CleanupOutcome {
    pub recycled: usize,
    pub bytes: u64,
    /// Files kept because their backup could not be proven.
    pub kept: usize,
}

fn is_due(rule: &BackupRule, now_ms: i64) -> bool {
    let last = rule.last_run_ms.unwrap_or(0);
    match rule.schedule {
        Schedule::Manual => false,
        // The watcher starts these; the first run catches up.
        Schedule::Watch => rule.last_run_ms.is_none(),
        Schedule::EveryMinutes(minutes) => now_ms - last >= i64::from(minutes.max(1)) * 60_000,
        Schedule::DailyAt(minute) => {
            let Some(now) = Local.timestamp_millis_opt(now_ms).single() else { return false };
            let minute = u32::from(minute.min(1439));
            let time = NaiveTime::from_hms_opt(minute / 60, minute % 60, 0).unwrap_or_default();
            let today = now.date_naive().and_time(time).and_local_timezone(Local).earliest();
            today.is_some_and(|at| now >= at && last < at.timestamp_millis())
        }
    }
}

impl Hub {
    pub fn save_backup_rule(&self, rule: &BackupRule) -> Result<i64, HubError> {
        if !rule.folder.is_dir() {
            return Err(HubError::Refused("folder_missing"));
        }
        // What recovery keeps would go back to the account, at full cost.
        for profile in self.db.profiles()? {
            let kept = self.db.account_settings(&profile.id)?.keep_originals_in;
            if kept.is_some_and(|kept| crate::recovery::overlap(&kept, &rule.folder)) {
                return Err(HubError::Refused("backup_folder_keeps"));
            }
        }
        let id = self.db.save_backup_rule(rule)?;
        self.rescan.notify_one();
        self.emit(Event::Backup);
        Ok(id)
    }

    pub fn delete_backup_rule(&self, id: i64) -> Result<(), HubError> {
        self.db.delete_backup_rule(id)?;
        self.rescan.notify_one();
        self.emit(Event::Backup);
        Ok(())
    }

    /// Queues what is new or changed in the rule's folder.
    pub async fn run_backup(&self, rule: &BackupRule) -> Result<BackupOutcome, HubError> {
        if !rule.folder.is_dir() {
            return Err(HubError::Refused("folder_missing"));
        }
        let mode = self.db.account_settings(&rule.account)?.storage_mode;
        let scan = {
            let rule = rule.clone();
            tokio::task::spawn_blocking(move || media_engine::scan(&rule.folder, rule.recursive, &rule.filter, || true))
        };
        let mut scan = scan.await.map_err(|_| HubError::Refused("internal"))?;
        // Later runs continue the same lane, after what still waits in it.
        let lane = rule.order.map(|_| format!("rule-{}", rule.id));
        if let Some(order) = rule.order {
            media_engine::sort_files(&mut scan.files, order);
        }
        let pending = self.db.pending_upload_paths(&rule.account, lane.as_deref())?;
        let mut outcome = BackupOutcome { found: scan.files.len(), unreadable: scan.unreadable, ..Default::default() };
        let (batch, mut transfers) = (new_batch(), Vec::new());
        for file in scan.files {
            let known = self.db.known_upload(&rule.account, &file.path)?;
            let unchanged = known.is_some_and(|known| known.size == file.size && known.modified_at_ms == file.modified_at_ms);
            if unchanged || pending.contains(&*file.path.to_string_lossy()) {
                outcome.unchanged += 1;
                continue;
            }
            let album = rule.album.title(&file.path, &rule.folder);
            transfers.push(NewTransfer {
                account: rule.account.clone(),
                batch: batch.clone(),
                name: file_label(&file.path),
                size: file.size,
                priority: -1,
                payload: TransferPayload::Upload { path: file.path, mode, album },
                lane: lane.clone(),
            });
        }
        outcome.queued = self.db.enqueue(&transfers)?.len();
        self.db.save_backup_rule(&BackupRule { last_run_ms: Some(now_ms()), ..rule.clone() })?;
        if outcome.queued > 0 {
            self.db.add_history(&rule.account, "backup", &rule.folder.to_string_lossy(), 0)?;
        }
        self.queue_changed();
        self.emit(Event::Backup);
        Ok(outcome)
    }

    /// Watches folders and runs schedules until the application closes.
    pub(crate) async fn run_backups(self: Arc<Self>) {
        let (sender, mut changes) = tokio::sync::mpsc::unbounded_channel::<PathBuf>();
        let mut watchers = HashMap::new();
        let mut touched: HashMap<i64, tokio::time::Instant> = HashMap::new();
        while !self.is_closing() {
            let rules: Vec<_> = self.db.backup_rules().unwrap_or_default().into_iter().filter(|rule| rule.enabled).collect();
            let watched: Vec<_> = rules.iter().filter(|rule| rule.schedule == Schedule::Watch).collect();
            watchers.retain(|key: &(PathBuf, bool), _| watched.iter().any(|rule| (&rule.folder, rule.recursive) == (&key.0, key.1)));
            for rule in &watched {
                let key = (rule.folder.clone(), rule.recursive);
                if watchers.contains_key(&key) || !rule.folder.is_dir() {
                    continue;
                }
                let sender = sender.clone();
                let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                    if let Ok(event) = event.as_ref().map(|event| event.paths.clone()) {
                        event.into_iter().for_each(|path| drop(sender.send(path)));
                    }
                });
                let depth = if rule.recursive { RecursiveMode::Recursive } else { RecursiveMode::NonRecursive };
                match watcher.and_then(|mut watcher| watcher.watch(&rule.folder, depth).map(|()| watcher)) {
                    Ok(watcher) => drop(watchers.insert(key, watcher)),
                    Err(_) => tracing::warn!(rule = rule.id, "folder cannot be watched"),
                }
            }
            for rule in &rules {
                // Changes settle first, so a large copy causes one scan.
                let settled = touched.get(&rule.id).is_some_and(|at| at.elapsed() >= self.tuning.quiet_for);
                if settled || is_due(rule, now_ms()) {
                    touched.remove(&rule.id);
                    if let Err(error) = self.run_backup(rule).await {
                        tracing::warn!(rule = rule.id, code = error.code(), "backup");
                        // Counts as a run, so a missing drive is not retried in a loop.
                        let _ = self.db.save_backup_rule(&BackupRule { last_run_ms: Some(now_ms()), ..rule.clone() });
                        self.notice(Some(&rule.account), error.code(), rule.folder.to_string_lossy());
                    }
                }
            }
            let nap = if touched.is_empty() { Duration::from_secs(20) } else { self.tuning.quiet_for };
            tokio::select! {
                () = self.rescan.notified() => {}
                () = tokio::time::sleep(nap) => {}
                Some(path) = changes.recv() => {
                    let mut paths = vec![path];
                    while let Ok(path) = changes.try_recv() {
                        paths.push(path);
                    }
                    for rule in watched.iter().filter(|rule| paths.iter().any(|path| path.starts_with(&rule.folder))) {
                        touched.insert(rule.id, tokio::time::Instant::now());
                    }
                }
            }
        }
    }

    /// Files of the rule's folder that were uploaded before and still are on
    /// this computer. Whether they are safe to remove is not decided here.
    pub fn uploaded_files(&self, rule: &BackupRule) -> Result<Vec<PathBuf>, HubError> {
        let mut files = self.db.known_upload_paths(&rule.account)?;
        files.retain(|path| path.starts_with(&rule.folder) && (rule.recursive || path.parent() == Some(&rule.folder)) && path.is_file());
        Ok(files)
    }

    /// Moves backed-up files to the recycle bin. Each one is hashed again and
    /// looked up on the server first; anything unproven stays.
    pub async fn recycle_backed_up(&self, account: &AccountId, paths: Vec<PathBuf>) -> Result<CleanupOutcome, HubError> {
        let api = self.api(account)?;
        self.refresh(account).await?;
        let mut outcome = CleanupOutcome::default();
        for path in paths {
            let file = path.clone();
            let hashes = tokio::task::spawn_blocking(move || media_engine::hash_file(&file, |_| true)).await;
            let Ok(Ok(hashes)) = hashes else {
                outcome.kept += 1;
                continue;
            };
            let remote = api.find_by_hash(&hashes.sha1).await?;
            let dedup = domain::dedup_key_from_sha1(&hashes.sha1);
            let proven = remote.is_some()
                && self.db.media_by_dedup(account, &dedup)?.iter().any(|item| {
                    item.is_canonical
                        && !item.is_trashed()
                        && item.is_original_quality
                        && item.size_bytes == hashes.size
                        && sha1_from_dedup_key(&item.dedup_key) == Some(hashes.sha1)
                });
            let recycled = proven && tokio::task::spawn_blocking(move || trash::delete(&path).is_ok()).await.unwrap_or(false);
            if recycled {
                outcome.recycled += 1;
                outcome.bytes += hashes.size;
            } else {
                outcome.kept += 1;
            }
        }
        self.db.add_history(account, "local_cleanup", &outcome.recycled.to_string(), outcome.bytes)?;
        Ok(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedules() {
        let now = Local.with_ymd_and_hms(2026, 6, 10, 15, 0, 0).unwrap().timestamp_millis();
        let rule = |schedule, last_run_ms| BackupRule {
            id: 1,
            account: AccountId::from_stored("a"),
            folder: "x".into(),
            recursive: true,
            album: Default::default(),
            order: None,
            filter: Default::default(),
            schedule,
            enabled: true,
            last_run_ms,
        };
        let hour = 3_600_000;
        assert!(!is_due(&rule(Schedule::Manual, None), now));
        assert!(is_due(&rule(Schedule::Watch, None), now));
        assert!(!is_due(&rule(Schedule::EveryMinutes(90), Some(now - hour)), now));
        assert!(is_due(&rule(Schedule::EveryMinutes(60), Some(now - hour)), now));
        assert!(is_due(&rule(Schedule::DailyAt(14 * 60), Some(now - 2 * hour)), now));
        assert!(!is_due(&rule(Schedule::DailyAt(14 * 60), Some(now - hour / 2)), now));
        assert!(!is_due(&rule(Schedule::DailyAt(16 * 60), Some(now - 2 * hour)), now));
    }
}
