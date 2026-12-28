use crate::error::HubError;
use crate::hub::{Hub, disk_space};
use domain::{AccountId, BackupRule, RecoveryState, TransferPayload, TransferState};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;
use storage::{FailureGroup, MediaFilter, now_ms};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Good,
    Warning,
    Problem,
}

/// One checked fact. `code` names the sentence, `value` fills it in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub severity: Severity,
    pub code: &'static str,
    pub value: String,
}

/// State of one backed-up folder compared with the server's library.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FolderReport {
    pub folder: PathBuf,
    pub files: usize,
    pub backed_up: usize,
    pub not_backed_up: usize,
    pub changed: usize,
    /// Uploaded before, but no longer in the library.
    pub missing_remotely: usize,
    pub waiting: usize,
    pub failed: usize,
    pub unreadable: usize,
    pub unsupported: usize,
    pub filtered: usize,
    pub excluded_folders: Vec<PathBuf>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DoctorReport {
    pub findings: Vec<Finding>,
    pub folders: Vec<FolderReport>,
    /// Transfers that stopped or are retried, by cause.
    pub failures: Vec<FailureGroup>,
}

/// A running transfer without progress for this long is reported.
const STUCK: Duration = Duration::from_secs(15 * 60);

const DAY_MS: i64 = 86_400_000;

impl Hub {
    /// Checks one account and this computer. Changes nothing.
    pub async fn diagnose(&self, account: &AccountId) -> Result<DoctorReport, HubError> {
        let mut report = DoctorReport::default();
        let mut add = |severity, code, value: String| report.findings.push(Finding { severity, code, value });
        match self.refresh(account).await {
            Ok(()) => add(Severity::Good, "session_ok", String::new()),
            Err(error) => add(Severity::Problem, "session_failed", error.code().into()),
        }
        let state = self.db.sync_state(account)?;
        match state.synced_at_ms {
            Some(at) if now_ms() - at < DAY_MS => add(Severity::Good, "index_fresh", String::new()),
            _ => add(Severity::Warning, "index_stale", String::new()),
        }
        if state.undecoded > 0 {
            add(Severity::Warning, "rows_not_understood", state.undecoded.to_string());
        }
        let unknown = self.db.count_media(account, &MediaFilter { quota_unknown: true, ..Default::default() })?.0;
        if unknown > 0 {
            add(Severity::Warning, "quota_unknown_items", unknown.to_string());
        }
        let settings = self.db.account_settings(account)?;
        for (code, reason) in [("unmetered_suspended", settings.unmetered_suspended), ("recovery_suspended", settings.recovery_suspended)] {
            if let Some(reason) = reason {
                add(Severity::Problem, code, reason);
            }
        }
        let owned: Vec<_> = self.db.transfers(Some(account), usize::MAX >> 1)?.into_iter().map(|t| t.id).collect();
        let stuck = self.live().running.iter().filter(|r| !r.parked && r.quiet_for >= STUCK && owned.contains(&r.id)).count();
        if stuck > 0 {
            add(Severity::Warning, "transfers_stuck", stuck.to_string());
        }
        let totals = self.db.queue_totals(Some(account))?;
        if totals.failed > 0 {
            add(Severity::Problem, "transfers_failed", totals.failed.to_string());
        }
        if totals.needs_attention > 0 {
            add(Severity::Warning, "transfers_attention", totals.needs_attention.to_string());
        }
        let reserve = self.settings().free_space_reserve;
        match disk_space(&self.cache_dir()) {
            Some(disk) if disk.free > reserve.bytes(disk.total) => add(Severity::Good, "disk_ok", disk.free.to_string()),
            Some(disk) => add(Severity::Problem, "disk_low", disk.free.to_string()),
            None => add(Severity::Problem, "disk_unknown", String::new()),
        }
        for rule in self.db.backup_rules()?.into_iter().filter(|rule| rule.account == *account) {
            if rule.folder.is_dir() {
                report.folders.push(self.check_folder(&rule).await?);
            } else {
                let value = rule.folder.to_string_lossy().into_owned();
                report.findings.push(Finding { severity: Severity::Problem, code: "folder_missing", value });
            }
        }
        report.failures = self.db.failure_groups(account)?;
        report.findings.sort_by_key(|finding| std::cmp::Reverse(finding.severity));
        Ok(report)
    }

    async fn check_folder(&self, rule: &BackupRule) -> Result<FolderReport, HubError> {
        let mut report = FolderReport { folder: rule.folder.clone(), ..Default::default() };
        let scan = {
            let rule = rule.clone();
            tokio::task::spawn_blocking(move || media_engine::scan(&rule.folder, rule.recursive, &rule.filter, || true))
        };
        let scan = scan.await.map_err(|_| HubError::Refused("internal"))?;
        (report.unreadable, report.unsupported, report.filtered) = (scan.unreadable, scan.unsupported, scan.filtered);
        report.excluded_folders = scan.excluded_folders;
        let mut open = HashMap::new();
        for transfer in self.db.transfers(Some(&rule.account), usize::MAX >> 1)? {
            if let TransferPayload::Upload { path, .. } = transfer.payload {
                // Listed newest first; the newest attempt counts.
                open.entry(path).or_insert(transfer.state);
            }
        }
        for file in scan.files {
            report.files += 1;
            match open.get(&file.path) {
                Some(TransferState::Queued | TransferState::Running | TransferState::Paused) => report.waiting += 1,
                Some(TransferState::Failed | TransferState::NeedsAttention) => report.failed += 1,
                _ => {}
            }
            match self.db.known_upload(&rule.account, &file.path)? {
                None => report.not_backed_up += 1,
                Some(known) if (known.size, known.modified_at_ms) != (file.size, file.modified_at_ms) => report.changed += 1,
                Some(known) => {
                    let sha1 = hex::decode(&known.sha1_hex).ok().and_then(|bytes| bytes.try_into().ok());
                    let rows = match sha1 {
                        Some(sha1) => self.db.media_by_dedup(&rule.account, &domain::dedup_key_from_sha1(&sha1))?,
                        None => Vec::new(),
                    };
                    if rows.iter().any(|item| item.is_canonical && !item.is_trashed()) {
                        report.backed_up += 1;
                    } else {
                        report.missing_remotely += 1;
                    }
                }
            }
        }
        Ok(report)
    }

    /// Temporary folders no transfer needs any more, with their size.
    pub fn orphaned_cache(&self) -> Result<(Vec<PathBuf>, u64), HubError> {
        let (mut folders, mut bytes) = (Vec::new(), 0);
        for account in self.db.profiles()? {
            let Ok(entries) = std::fs::read_dir(self.cache_dir().join(account.id.as_str())) else { continue };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let needed = match name.split_once('-').and_then(|(kind, id)| Some((kind, id.parse::<i64>().ok()?))) {
                    Some(("recovery", id)) => self.db.recovery_item(id)?.is_some_and(|item| {
                        // A stopped recovery may still need its files.
                        !matches!(item.state, RecoveryState::Completed | RecoveryState::Cancelled)
                    }),
                    Some(("replicate", id)) => self.db.transfer(id)?.is_some_and(|transfer| !transfer.state.is_finished()),
                    // Not created by this application: never offered for removal.
                    _ => true,
                };
                if !needed {
                    bytes += folder_size(&entry.path());
                    folders.push(entry.path());
                }
            }
        }
        Ok((folders, bytes))
    }

    pub fn clean_orphaned_cache(&self) -> Result<u64, HubError> {
        let (folders, bytes) = self.orphaned_cache()?;
        for folder in folders {
            std::fs::remove_dir_all(folder)?;
        }
        Ok(bytes)
    }
}

pub(crate) fn folder_size(path: &std::path::Path) -> u64 {
    std::fs::read_dir(path).into_iter().flatten().flatten().filter_map(|entry| entry.metadata().ok()).map(|m| m.len()).sum()
}
