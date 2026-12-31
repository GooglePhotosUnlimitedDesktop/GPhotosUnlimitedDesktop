use crate::{Db, Result, StorageError, now_ms};
use domain::{
    AccountId, QuotaState, RecoveryItem, RecoveryState, TransferKind, TransferPayload, TransferRecord, TransferState, Validation,
};
use rusqlite::{OptionalExtension as _, Row, params};
use std::collections::HashSet;

#[derive(Clone, Debug)]
pub struct NewTransfer {
    pub account: AccountId,
    pub batch: String,
    pub name: String,
    pub size: u64,
    pub priority: i64,
    pub payload: TransferPayload,
    /// Runs after the earlier transfers of the same lane.
    pub lane: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StoredRecovery {
    pub id: i64,
    pub account: AccountId,
    pub state: RecoveryState,
    pub item: RecoveryItem,
    pub note: Option<String>,
    pub updated_at_ms: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QueueTotals {
    pub queued: u64,
    pub running: u64,
    pub paused: u64,
    pub awaiting_review: u64,
    pub completed: u64,
    pub failed: u64,
    pub needs_attention: u64,
    pub cancelled: u64,
    /// Bytes to move, counted once for each time they travel: a recovery
    /// downloads and uploads.
    pub queued_bytes: u64,
    pub running_bytes: u64,
    pub paused_bytes: u64,
    /// Recoveries that are queued or running.
    pub recoveries: u64,
}

/// What a list of transfers is ordered by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferOrder {
    Name,
    State,
    Size,
    Kind,
    Account,
    Time,
    Attempts,
    Updated,
}

impl TransferOrder {
    /// `?5` is the time now.
    fn sql(self) -> &'static str {
        match self {
            Self::Name => "name COLLATE NOCASE",
            Self::State => "state || ' ' || stage || ' ' || IFNULL(error, '')",
            Self::Size => "size",
            Self::Kind => "kind",
            Self::Account => "(SELECT display_name FROM profiles WHERE profiles.id = account_id) COLLATE NOCASE",
            Self::Time => "worked_ms + IFNULL(?5 - began_at, 0)",
            Self::Attempts => "attempts",
            Self::Updated => "updated_at",
        }
    }
}

/// One page of a list of transfers.
#[derive(Clone, Copy, Debug)]
pub struct TransferPage<'a> {
    pub account: Option<&'a AccountId>,
    pub states: &'a [TransferState],
    /// Part of the name; empty for all.
    pub words: &'a str,
    /// And whether the last comes first. `None`: unfinished ones in the order
    /// they run, finished ones newest first.
    pub order: Option<(TransferOrder, bool)>,
    pub offset: usize,
    pub limit: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    pub account: AccountId,
    pub event: String,
    pub subject: String,
    pub bytes: u64,
    pub at_ms: i64,
}

/// Transfers that failed for the same reason.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FailureGroup {
    pub code: String,
    pub items: u64,
    pub bytes: u64,
    pub attempts: u32,
    pub last_attempt_ms: i64,
    pub next_attempt_ms: Option<i64>,
    /// How many of them will run again on their own.
    pub retrying: u64,
}

const TRANSFER: &str = "id, account_id, batch, name, size, payload, state, stage, priority, attempts, error, media_key, updated_at, round, not_before, began_at, worked_ms";

fn json<T: serde::de::DeserializeOwned>(row: &Row<'_>, index: usize) -> rusqlite::Result<T> {
    serde_json::from_str(row.get_ref(index)?.as_str()?)
        .map_err(|error| rusqlite::Error::FromSqlConversionFailure(index, rusqlite::types::Type::Text, Box::new(error)))
}

fn transfer(row: &Row<'_>) -> rusqlite::Result<TransferRecord> {
    Ok(TransferRecord {
        id: row.get(0)?,
        account: AccountId::from_stored(row.get::<_, String>(1)?),
        batch: row.get(2)?,
        name: row.get(3)?,
        size: row.get::<_, i64>(4)? as u64,
        payload: json(row, 5)?,
        state: TransferState::from_stored(row.get_ref(6)?.as_str()?),
        stage: row.get(7)?,
        priority: row.get(8)?,
        attempts: row.get(9)?,
        error: row.get(10)?,
        media_key: row.get(11)?,
        updated_at_ms: row.get(12)?,
        round: row.get(13)?,
        next_attempt_ms: row.get(14)?,
        began_at_ms: row.get(15)?,
        worked_ms: row.get::<_, i64>(16)? as u64,
    })
}

fn recovery(row: &Row<'_>) -> rusqlite::Result<StoredRecovery> {
    Ok(StoredRecovery {
        id: row.get(0)?,
        account: AccountId::from_stored(row.get::<_, String>(1)?),
        state: RecoveryState::from_stored(row.get_ref(2)?.as_str()?),
        item: json(row, 3)?,
        note: row.get(4)?,
        updated_at_ms: row.get(5)?,
    })
}

/// Another recovery `n` of the same item takes the place of `r`.
const REPLACED: &str = "EXISTS (SELECT 1 FROM recovery_items AS n WHERE n.account_id = r.account_id AND n.media_key = r.media_key
     AND n.id <> r.id AND (n.state NOT IN ('completed', 'failed', 'needs_attention', 'cancelled') OR n.state = 'completed' AND n.id > r.id))";

const FINISHED: &str = "('completed', 'skipped', 'failed', 'needs_attention', 'cancelled')";

/// A stopped recovery is no longer a problem once another one of the same item
/// goes on in its place, or when it was cancelled. Its record stays.
fn retire_replaced(db: &rusqlite::Connection) -> Result<()> {
    db.execute(
        &format!(
            "UPDATE recovery_items AS r SET state = 'cancelled', note = NULL WHERE state IN ('failed', 'needs_attention')
             AND NOT json_extract(data, '$.trash_requested') AND {REPLACED}"
        ),
        [],
    )?;
    db.execute(
        "UPDATE transfers SET state = 'cancelled', error = NULL WHERE kind = 'recovery' AND state IN ('failed', 'needs_attention')
         AND (SELECT state FROM recovery_items WHERE id = json_extract(payload, '$.item_id')) = 'cancelled'",
        [],
    )?;
    Ok(())
}

impl Db {
    pub fn enqueue(&self, transfers: &[NewTransfer]) -> Result<Vec<i64>> {
        let mut db = self.lock();
        let transaction = db.transaction()?;
        let mut ids = Vec::with_capacity(transfers.len());
        for new in transfers {
            ids.push(insert_transfer(&transaction, new)?);
        }
        transaction.commit()?;
        Ok(ids)
    }

    /// Creates recovery items and their queue entries together. Items that
    /// already have an active recovery are left out.
    /// `first` runs before the others, as the trial of the batch.
    pub fn enqueue_recovery(&self, account: &AccountId, batch: &str, items: &[RecoveryItem], first: Option<&str>) -> Result<Vec<i64>> {
        let mut db = self.lock();
        let transaction = db.transaction()?;
        let mut ids = Vec::new();
        for item in items {
            let now = now_ms();
            let inserted = transaction.execute(
                "INSERT INTO recovery_items (account_id, media_key, state, data, created_at, updated_at) VALUES (?1, ?2, 'pending', ?3, ?4, ?4)
                 ON CONFLICT DO NOTHING",
                params![account.as_str(), item.original.media_key, serde_json::to_string(item)?, now],
            )?;
            if inserted == 0 {
                continue;
            }
            let item_id = transaction.last_insert_rowid();
            ids.push(insert_transfer(
                &transaction,
                &NewTransfer {
                    account: account.clone(),
                    batch: batch.into(),
                    name: item.original.file_name.clone(),
                    size: item.original.size_bytes,
                    priority: if first == Some(item.original.media_key.as_str()) { 1000 } else { 0 },
                    payload: TransferPayload::Recovery { item_id },
                    lane: None,
                },
            )?);
        }
        retire_replaced(&transaction)?;
        transaction.commit()?;
        Ok(ids)
    }

    /// Whether another recovery of the same item is under way or completed
    /// later. Those that stopped are then taken off the problems.
    pub fn is_replaced(&self, item_id: i64) -> Result<bool> {
        let mut db = self.lock();
        let transaction = db.transaction()?;
        retire_replaced(&transaction)?;
        let sql = format!("SELECT {REPLACED} FROM recovery_items AS r WHERE r.id = ?1");
        let replaced = transaction.query_row(&sql, [item_id], |r| r.get(0)).optional()?.unwrap_or(false);
        transaction.commit()?;
        Ok(replaced)
    }

    /// Other recoveries of the same item that stopped after their copy was in
    /// the library and before anything was trashed, newest first.
    pub fn stopped_with_copy(&self, account: &AccountId, media_key: &str, except: i64) -> Result<Vec<StoredRecovery>> {
        let db = self.lock();
        let mut statement = db.prepare_cached(
            "SELECT id, account_id, state, data, note, updated_at FROM recovery_items
             WHERE account_id = ?1 AND media_key = ?2 AND id <> ?3 AND state IN ('failed', 'needs_attention', 'cancelled')
             AND json_extract(data, '$.new_media_key') IS NOT NULL AND NOT json_extract(data, '$.trash_requested') ORDER BY id DESC",
        )?;
        let rows = statement.query_map(params![account.as_str(), media_key, except], recovery)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn transfer(&self, id: i64) -> Result<Option<TransferRecord>> {
        let sql = format!("SELECT {TRANSFER} FROM transfers WHERE id = ?1");
        Ok(self.lock().query_row(&sql, [id], transfer).optional()?)
    }

    /// Newest first, unfinished before finished.
    pub fn transfers(&self, account: Option<&AccountId>, limit: usize) -> Result<Vec<TransferRecord>> {
        let sql = format!(
            "SELECT {TRANSFER} FROM transfers WHERE ?1 IS NULL OR account_id = ?1
             ORDER BY state = 'running' DESC, state IN {FINISHED}, priority DESC, CASE WHEN state IN {FINISHED} THEN -updated_at ELSE id END
             LIMIT ?2"
        );
        let db = self.lock();
        let mut statement = db.prepare_cached(&sql)?;
        let rows =
            statement.query_map(params![account.map(AccountId::as_str), limit as i64], transfer)?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// Transfers in any of `states`: unfinished ones in the order they run,
    /// finished ones newest first.
    pub fn transfers_in(&self, account: Option<&AccountId>, states: &[TransferState], limit: usize) -> Result<Vec<TransferRecord>> {
        Ok(self.transfers_page(&TransferPage { account, states, words: "", order: None, offset: 0, limit })?.0)
    }

    /// A page of transfers, and how many there are on all pages.
    pub fn transfers_page(&self, page: &TransferPage<'_>) -> Result<(Vec<TransferRecord>, u64)> {
        let states: Vec<_> = page.states.iter().map(|state| format!("'{}'", state.as_str())).collect();
        let wanted = format!(
            "FROM transfers WHERE (?1 IS NULL OR account_id = ?1) AND state IN ({}) AND (?2 = '' OR name LIKE ?2 ESCAPE '\\')",
            states.join(",")
        );
        let order = match page.order {
            Some((by, last_first)) => format!("{}{}, id", by.sql(), if last_first { " DESC" } else { "" }),
            None => format!(
                "state = 'running' DESC, state IN {FINISHED}, priority DESC, CASE WHEN state IN {FINISHED} THEN -updated_at ELSE id END"
            ),
        };
        let words = page.words.trim().replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        let words = if words.is_empty() { words } else { format!("%{words}%") };
        let account = page.account.map(AccountId::as_str);
        let whole = |number: usize| i64::try_from(number).unwrap_or(i64::MAX);
        let db = self.lock();
        // The time is named even where the order does not need it.
        let sql = format!("SELECT {TRANSFER} {wanted} AND ?5 IS NOT NULL ORDER BY {order} LIMIT ?3 OFFSET ?4");
        let rows = db
            .prepare(&sql)?
            .query_map(params![account, words, whole(page.limit), whole(page.offset), now_ms()], transfer)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let all = db.query_row(&format!("SELECT COUNT(*) {wanted}"), params![account, words], |row| row.get::<_, i64>(0))?;
        Ok((rows, all as u64))
    }

    /// Next queued transfers of one account and kind, in priority order.
    /// Ready to start, in order. In a lane only the first unfinished transfer
    /// is ready; a failed one holds the lane until it is retried or cancelled.
    pub fn next_queued(&self, account: &AccountId, kind: TransferKind, limit: usize) -> Result<Vec<TransferRecord>> {
        let sql = format!(
            "SELECT {TRANSFER} FROM transfers AS t WHERE state = 'queued' AND account_id = ?1 AND kind = ?2 AND not_before <= ?4
             AND (lane IS NULL OR NOT EXISTS (
                SELECT 1 FROM transfers AS e WHERE e.account_id = t.account_id AND e.lane = t.lane AND e.id < t.id
                AND e.lane IS NOT NULL AND e.state NOT IN ('completed', 'skipped', 'cancelled')))
             ORDER BY priority DESC, id LIMIT ?3"
        );
        let db = self.lock();
        let mut statement = db.prepare_cached(&sql)?;
        let rows = statement
            .query_map(params![account.as_str(), kind.as_str(), limit as i64, now_ms()], transfer)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// Accounts and kinds that have something queued.
    pub fn queued_kinds(&self) -> Result<Vec<(AccountId, TransferKind)>> {
        let db = self.lock();
        let mut statement =
            db.prepare_cached("SELECT DISTINCT account_id, kind FROM transfers WHERE state = 'queued' AND not_before <= ?1")?;
        let mut rows = statement.query([now_ms()])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let kind: String = row.get(1)?;
            let kinds = [TransferKind::Upload, TransferKind::Download, TransferKind::Recovery, TransferKind::Replicate];
            if let Some(kind) = kinds.into_iter().find(|k| k.as_str() == kind) {
                out.push((AccountId::from_stored(row.get::<_, String>(0)?), kind));
            }
        }
        Ok(out)
    }

    /// Paths that already wait or run for this account, and those that hold
    /// `lane` after failing.
    pub fn pending_upload_paths(&self, account: &AccountId, lane: Option<&str>) -> Result<HashSet<String>> {
        let db = self.lock();
        let mut statement = db.prepare_cached(
            "SELECT json_extract(payload, '$.path') FROM transfers
             WHERE account_id = ?1 AND kind = 'upload' AND (state IN ('queued', 'running', 'paused')
             OR (lane = ?2 AND state IN ('failed', 'needs_attention')))",
        )?;
        let rows = statement.query_map(params![account.as_str(), lane], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    pub fn pause_recoveries(&self, account: &AccountId, reason: &str) -> Result<usize> {
        Ok(self.lock().execute(
            "UPDATE transfers SET state = 'paused', error = ?2, updated_at = ?3 WHERE account_id = ?1 AND state = 'queued' AND kind = 'recovery'",
            params![account.as_str(), reason, now_ms()],
        )?)
    }

    /// Stops queued uploads and recoveries that count on free storage.
    pub fn pause_unmetered(&self, account: &AccountId, reason: &str) -> Result<usize> {
        Ok(self.lock().execute(
            "UPDATE transfers SET state = 'paused', error = ?2, updated_at = ?3 WHERE account_id = ?1 AND state = 'queued'
             AND (kind = 'recovery' OR json_extract(payload, '$.mode') = 'original_unmetered')",
            params![account.as_str(), reason, now_ms()],
        )?)
    }

    pub fn set_transfer_state(&self, id: i64, state: TransferState, error: Option<&str>) -> Result<()> {
        self.lock().prepare_cached("UPDATE transfers SET state = ?2, error = ?3, updated_at = ?4 WHERE id = ?1")?.execute(params![
            id,
            state.as_str(),
            error,
            now_ms()
        ])?;
        Ok(())
    }

    pub fn start_transfer(&self, id: i64) -> Result<bool> {
        let changed = self.lock().execute(
            "UPDATE transfers SET state = 'running', attempts = attempts + 1, updated_at = ?2 WHERE id = ?1 AND state = 'queued'",
            params![id, now_ms()],
        )?;
        Ok(changed == 1)
    }

    /// Adds to the history of a transfer's failures.
    pub fn record_transfer_error(&self, id: i64, code: &str) -> Result<()> {
        self.lock().execute(
            "INSERT INTO transfer_errors (transfer_id, attempt, code, at) SELECT id, attempts, ?2, ?3 FROM transfers WHERE id = ?1",
            params![id, code, now_ms()],
        )?;
        Ok(())
    }

    /// Earlier failures, newest first: attempt, code and time.
    pub fn transfer_errors(&self, id: i64) -> Result<Vec<(u32, String, i64)>> {
        let db = self.lock();
        let mut statement = db.prepare_cached("SELECT attempt, code, at FROM transfer_errors WHERE transfer_id = ?1 ORDER BY id DESC")?;
        let rows = statement.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// Returns a running transfer to the queue, not before the given time.
    pub fn requeue_at(&self, id: i64, code: &str, not_before_ms: i64) -> Result<()> {
        self.lock().execute(
            "UPDATE transfers SET state = 'queued', error = ?2, not_before = ?3, updated_at = ?4 WHERE id = ?1",
            params![id, code, not_before_ms, now_ms()],
        )?;
        Ok(())
    }

    /// Grants a new round of automatic attempts. The history stays.
    pub fn renew_attempts(&self, id: i64) -> Result<()> {
        self.lock().execute("UPDATE transfers SET round = attempts, not_before = 0 WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Unfinished and failed transfers that have a problem, grouped by cause.
    pub fn failure_groups(&self, account: &AccountId) -> Result<Vec<FailureGroup>> {
        let db = self.lock();
        let mut statement = db.prepare_cached(
            "SELECT error, COUNT(*), SUM(size), MAX(attempts), MAX(updated_at),
                    MIN(CASE WHEN state = 'queued' THEN not_before END), SUM(state = 'queued')
             FROM transfers WHERE account_id = ?1 AND error IS NOT NULL
             AND state IN ('queued', 'paused', 'failed', 'needs_attention') GROUP BY error ORDER BY 2 DESC",
        )?;
        let rows = statement.query_map([account.as_str()], |r| {
            Ok(FailureGroup {
                code: r.get(0)?,
                items: r.get::<_, i64>(1)? as u64,
                bytes: r.get::<_, i64>(2)? as u64,
                attempts: r.get(3)?,
                last_attempt_ms: r.get(4)?,
                next_attempt_ms: r.get(5)?,
                retrying: r.get::<_, i64>(6)? as u64,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn validation(&self, account: &AccountId) -> Result<Option<Validation>> {
        let sql = "SELECT data FROM validations WHERE account_id = ?1";
        Ok(self.lock().query_row(sql, [account.as_str()], |r| json(r, 0)).optional()?)
    }

    /// `None` forgets the account's validation.
    pub fn set_validation(&self, account: &AccountId, validation: Option<&Validation>) -> Result<()> {
        let db = self.lock();
        match validation {
            Some(v) => {
                db.execute("INSERT OR REPLACE INTO validations VALUES (?1, ?2)", params![account.as_str(), serde_json::to_string(v)?])?
            }
            None => db.execute("DELETE FROM validations WHERE account_id = ?1", [account.as_str()])?,
        };
        Ok(())
    }

    pub fn set_transfer_stage(&self, id: i64, stage: &str) -> Result<()> {
        // Each step also keeps the time worked so far, in case the program closes.
        let sql = "UPDATE transfers SET stage = ?2, worked_ms = worked_ms + COALESCE(MAX(0, ?3 - began_at), 0),
             began_at = CASE WHEN began_at IS NULL THEN NULL ELSE ?3 END WHERE id = ?1";
        self.lock().prepare_cached(sql)?.execute(params![id, stage, now_ms()])?;
        Ok(())
    }

    pub fn set_transfer_media(&self, id: i64, media_key: &str) -> Result<()> {
        self.lock().execute("UPDATE transfers SET media_key = ?2 WHERE id = ?1", params![id, media_key])?;
        Ok(())
    }

    pub fn set_priority(&self, id: i64, priority: i64) -> Result<()> {
        self.lock().execute("UPDATE transfers SET priority = ?2 WHERE id = ?1", params![id, priority])?;
        Ok(())
    }

    /// Moves transfers between states in bulk. `account` or `batch` narrow it.
    pub fn move_transfers(
        &self,
        from: &[TransferState],
        to: TransferState,
        account: Option<&AccountId>,
        batch: Option<&str>,
    ) -> Result<usize> {
        let from: Vec<_> = from.iter().map(|state| state.as_str()).collect();
        Ok(self.lock().execute(
            "UPDATE transfers SET state = ?2, updated_at = ?5 WHERE state IN (SELECT value FROM json_each(?1))
             AND (?3 IS NULL OR account_id = ?3) AND (?4 IS NULL OR batch = ?4)",
            params![serde_json::to_string(&from)?, to.as_str(), account.map(AccountId::as_str), batch, now_ms()],
        )?)
    }

    /// Cancels transfers in one of the states, and their recoveries with them,
    /// in one step: nothing can start halfway. `id`, `account` and `batch`
    /// narrow it. A recovery that may have trashed its original is left alone,
    /// because its local files may be all that is left. Returns the recoveries.
    pub fn cancel_transfers(
        &self,
        from: &[TransferState],
        id: Option<i64>,
        account: Option<&AccountId>,
        batch: Option<&str>,
    ) -> Result<Vec<(AccountId, i64)>> {
        let from: Vec<_> = from.iter().map(|state| state.as_str()).collect();
        let (from, account, now) = (serde_json::to_string(&from)?, account.map(AccountId::as_str), now_ms());
        let mut db = self.lock();
        let transaction = db.transaction()?;
        let mut recoveries = Vec::new();
        {
            let mut chosen = transaction.prepare_cached(
                "SELECT t.id, r.id, r.account_id FROM transfers AS t
                 LEFT JOIN recovery_items AS r ON t.kind = 'recovery' AND r.id = json_extract(t.payload, '$.item_id')
                 WHERE t.state IN (SELECT value FROM json_each(?1)) AND (?2 IS NULL OR t.id = ?2)
                 AND (?3 IS NULL OR t.account_id = ?3) AND (?4 IS NULL OR t.batch = ?4)
                 AND (r.id IS NULL OR r.state = 'completed' OR NOT (json_extract(r.data, '$.trash_requested')
                    OR r.state IN ('trash_requested', 'original_trashed', 'remote_removal_verified', 'cleaning_local_cache')))",
            )?;
            let chosen: Vec<(i64, Option<i64>, Option<String>)> = chosen
                .query_map(params![from, id, account, batch], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<_>>()?;
            let mut transfer =
                transaction.prepare_cached("UPDATE transfers SET state = 'cancelled', error = NULL, updated_at = ?2 WHERE id = ?1")?;
            let mut recovery = transaction.prepare_cached(
                "UPDATE recovery_items SET state = 'cancelled', note = NULL, updated_at = ?2
                 WHERE id = ?1 AND state NOT IN ('completed', 'failed', 'needs_attention', 'cancelled')",
            )?;
            for (id, item, owner) in chosen {
                transfer.execute(params![id, now])?;
                if let (Some(item), Some(owner)) = (item, owner) {
                    recovery.execute(params![item, now])?;
                    recoveries.push((AccountId::from_stored(owner), item));
                }
            }
        }
        transaction.commit()?;
        Ok(recoveries)
    }

    /// Pauses what waits in an account's queue and records why.
    pub fn pause_queued(&self, account: &AccountId, cause: &str) -> Result<usize> {
        Ok(self.lock().execute(
            "UPDATE transfers SET state = 'paused', error = ?2, updated_at = ?3 WHERE state = 'queued' AND account_id = ?1",
            params![account.as_str(), cause, now_ms()],
        )?)
    }

    /// After a crash nothing is running: what was goes back to the queue.
    pub fn requeue_interrupted(&self) -> Result<usize> {
        // The time while the program was closed is not work.
        self.lock().execute("UPDATE transfers SET began_at = NULL WHERE state = 'running'", [])?;
        // What earlier versions left on the list of problems.
        retire_replaced(&self.lock())?;
        self.move_transfers(&[TransferState::Running], TransferState::Queued, None, None)
    }

    /// Takes ended transfers off the list. Others in `ids` are left alone.
    pub fn remove_transfers(&self, ids: &[i64]) -> Result<usize> {
        let mut db = self.lock();
        let transaction = db.transaction()?;
        let mut removed = 0;
        {
            let mut statement = transaction.prepare_cached(
                "DELETE FROM transfers WHERE id = ?1 AND state IN ('completed', 'skipped', 'cancelled', 'failed', 'needs_attention')",
            )?;
            for id in ids {
                removed += statement.execute([id])?;
            }
        }
        transaction.commit()?;
        Ok(removed)
    }

    /// Takes ended recoveries off the list and keeps what is known about them.
    pub fn hide_recoveries(&self, ids: &[i64]) -> Result<usize> {
        let mut db = self.lock();
        let transaction = db.transaction()?;
        let mut hidden = 0;
        {
            let mut statement = transaction.prepare_cached(
                "UPDATE recovery_items SET cleared = 1 WHERE id = ?1 AND state IN ('completed', 'cancelled', 'failed', 'needs_attention')",
            )?;
            for id in ids {
                hidden += statement.execute([id])?;
            }
        }
        transaction.commit()?;
        Ok(hidden)
    }

    pub fn queue_totals(&self, account: Option<&AccountId>) -> Result<QueueTotals> {
        let db = self.lock();
        let mut statement = db.prepare_cached(
            "SELECT state, COUNT(*), kind, SUM(size) FROM transfers WHERE ?1 IS NULL OR account_id = ?1 GROUP BY state, kind",
        )?;
        let mut rows = statement.query([account.map(AccountId::as_str)])?;
        let mut totals = QueueTotals::default();
        while let Some(row) = rows.next()? {
            let count = row.get::<_, i64>(1)? as u64;
            let (kind, size) = (row.get_ref(2)?.as_str().unwrap_or_default(), row.get::<_, i64>(3)? as u64);
            let bytes = if matches!(kind, "recovery" | "replicate") { size.saturating_mul(2) } else { size };
            let state = TransferState::from_stored(row.get_ref(0)?.as_str().unwrap_or_default());
            if kind == "recovery" && matches!(state, TransferState::Queued | TransferState::Running) {
                totals.recoveries += count;
            }
            match state {
                TransferState::Queued => (totals.queued, totals.queued_bytes) = (totals.queued + count, totals.queued_bytes + bytes),
                TransferState::Running => (totals.running, totals.running_bytes) = (totals.running + count, totals.running_bytes + bytes),
                TransferState::Paused => (totals.paused, totals.paused_bytes) = (totals.paused + count, totals.paused_bytes + bytes),
                TransferState::AwaitingReview => totals.awaiting_review += count,
                TransferState::Completed | TransferState::Skipped => totals.completed += count,
                TransferState::Failed => totals.failed += count,
                TransferState::NeedsAttention => totals.needs_attention += count,
                TransferState::Cancelled => totals.cancelled += count,
            }
        }
        Ok(totals)
    }

    pub fn recovery_item(&self, id: i64) -> Result<Option<StoredRecovery>> {
        let sql = "SELECT id, account_id, state, data, note, updated_at FROM recovery_items WHERE id = ?1";
        Ok(self.lock().query_row(sql, [id], recovery).optional()?)
    }

    /// Media keys with a recovery under way.
    pub fn recovering(&self, account: &AccountId) -> Result<std::collections::HashSet<String>> {
        let conn = self.lock();
        let mut statement = conn.prepare_cached(
            "SELECT media_key FROM recovery_items
             WHERE account_id = ?1 AND state NOT IN ('completed', 'failed', 'needs_attention', 'cancelled')",
        )?;
        let keys = statement.query_map([account.as_str()], |row| row.get(0))?;
        Ok(keys.collect::<rusqlite::Result<_>>()?)
    }

    /// Recoveries, those that need the user first and those that did not start
    /// last, so a long queue never hides what is ready.
    pub fn recovery_items(&self, account: &AccountId, limit: usize) -> Result<Vec<StoredRecovery>> {
        let db = self.lock();
        let mut statement = db.prepare_cached(
            "WITH ranked AS (
                SELECT id, updated_at, CASE state WHEN 'ready_for_review' THEN 0 WHEN 'needs_attention' THEN 1 WHEN 'failed' THEN 1
                    WHEN 'completed' THEN 3 WHEN 'cancelled' THEN 4 WHEN 'pending' THEN 5 ELSE 2 END AS rank
                FROM recovery_items WHERE account_id = ?1 AND cleared = 0 ORDER BY rank, updated_at DESC, id DESC LIMIT ?2)
             SELECT r.id, r.account_id, r.state, r.data, r.note, r.updated_at FROM ranked JOIN recovery_items AS r ON r.id = ranked.id
             ORDER BY ranked.rank, ranked.updated_at DESC, ranked.id DESC",
        )?;
        let rows = statement.query_map(params![account.as_str(), limit as i64], recovery)?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// How many recoveries of the account are in each state.
    pub fn recovery_counts(&self, account: &AccountId) -> Result<Vec<(RecoveryState, u64)>> {
        let db = self.lock();
        let mut statement =
            db.prepare_cached("SELECT state, COUNT(*) FROM recovery_items WHERE account_id = ?1 AND cleared = 0 GROUP BY state")?;
        let rows = statement.query_map([account.as_str()], |row| {
            Ok((RecoveryState::from_stored(&row.get::<_, String>(0)?), row.get::<_, i64>(1)? as u64))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Recoveries that ended, or got as far as the trash, whose copy costs
    /// storage now, and whether the original is in the trash.
    pub fn charged_replacements(&self, account: &AccountId) -> Result<Vec<(StoredRecovery, QuotaState, bool)>> {
        let db = self.lock();
        let mut statement = db.prepare_cached(
            "SELECT r.id, r.account_id, r.state, r.data, r.note, r.updated_at, m.quota, COALESCE(o.trashed_at, 0) > 0 FROM recovery_items r
             JOIN media m ON m.account_id = r.account_id AND m.media_key = json_extract(r.data, '$.new_media_key')
             LEFT JOIN media o ON o.account_id = r.account_id AND o.media_key = r.media_key
             WHERE r.account_id = ?1 AND m.quota > 0
             AND r.state IN ('completed', 'original_trashed', 'remote_removal_verified', 'needs_attention', 'failed')",
        )?;
        let rows = statement
            .query_map([account.as_str()], |row| Ok((recovery(row)?, QuotaState::from_stored(row.get(6)?), row.get(7)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// The only way a recovery item changes state. Refuses transitions the
    /// domain does not allow, and data recorded for another account.
    pub fn advance_recovery(&self, stored: &mut StoredRecovery, next: RecoveryState, note: Option<&str>) -> Result<()> {
        let mut db = self.lock();
        let transaction = db.transaction()?;
        let current: String = transaction
            .query_row(
                "SELECT state FROM recovery_items WHERE id = ?1 AND account_id = ?2",
                params![stored.id, stored.account.as_str()],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(StorageError::Refused)?;
        if !RecoveryState::from_stored(&current).can_become(next) {
            return Err(StorageError::Refused);
        }
        let now = now_ms();
        transaction.execute(
            "UPDATE recovery_items SET state = ?2, data = ?3, note = ?4, updated_at = ?5 WHERE id = ?1",
            params![stored.id, next.as_str(), serde_json::to_string(&stored.item)?, note, now],
        )?;
        transaction.commit()?;
        (stored.state, stored.note, stored.updated_at_ms) = (next, note.map(str::to_owned), now);
        Ok(())
    }

    /// Bytes and items recovered so far.
    pub fn recovered_totals(&self, account: Option<&AccountId>) -> Result<(u64, u64)> {
        Ok(self.lock().query_row(
            "SELECT COUNT(*), COALESCE(SUM(json_extract(data, '$.original.quota.charged')), 0) FROM recovery_items
             WHERE state = 'completed' AND (?1 IS NULL OR account_id = ?1)",
            [account.map(AccountId::as_str)],
            |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64)),
        )?)
    }

    pub fn add_history(&self, account: &AccountId, event: &str, subject: &str, bytes: u64) -> Result<()> {
        self.lock().execute(
            "INSERT INTO history (account_id, event, subject, bytes, at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![account.as_str(), event, subject, bytes as i64, now_ms()],
        )?;
        Ok(())
    }

    pub fn history(&self, account: Option<&AccountId>, limit: usize) -> Result<Vec<HistoryEntry>> {
        let db = self.lock();
        let mut statement = db.prepare_cached(
            "SELECT account_id, event, subject, bytes, at FROM history WHERE ?1 IS NULL OR account_id = ?1 ORDER BY id DESC LIMIT ?2",
        )?;
        let rows = statement
            .query_map(params![account.map(AccountId::as_str), limit as i64], |r| {
                Ok(HistoryEntry {
                    account: AccountId::from_stored(r.get::<_, String>(0)?),
                    event: r.get(1)?,
                    subject: r.get(2)?,
                    bytes: r.get::<_, i64>(3)? as u64,
                    at_ms: r.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }
}

fn insert_transfer(transaction: &rusqlite::Transaction<'_>, new: &NewTransfer) -> Result<i64> {
    transaction
        .prepare_cached(
            "INSERT INTO transfers (account_id, batch, kind, name, size, payload, state, priority, created_at, updated_at, lane)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'queued', ?7, ?8, ?8, ?9)",
        )?
        .execute(params![
            new.account.as_str(),
            new.batch,
            new.payload.kind().as_str(),
            new.name,
            new.size as i64,
            serde_json::to_string(&new.payload)?,
            new.priority,
            now_ms(),
            new.lane
        ])?;
    Ok(transaction.last_insert_rowid())
}

#[cfg(test)]
mod tests {
    use super::*;
    use domain::{MediaItem, QuotaState, RecoveryOptions, StorageMode};

    fn recovery_item(key: &str) -> RecoveryItem {
        RecoveryItem {
            original: MediaItem { media_key: key.into(), quota: QuotaState::Charged(77), ..Default::default() },
            albums: vec![],
            options: RecoveryOptions::default(),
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
        }
    }

    fn upload(account: &AccountId, priority: i64) -> NewTransfer {
        NewTransfer {
            account: account.clone(),
            batch: "b".into(),
            name: "n".into(),
            size: 1,
            priority,
            payload: TransferPayload::Upload { path: "x".into(), mode: StorageMode::Original, album: None },
            lane: None,
        }
    }

    #[test]
    fn an_item_is_recovered_by_one_job_at_a_time() {
        let db = Db::in_memory().unwrap();
        let account = db.add_profile("a@example.com").unwrap().id;
        assert_eq!(db.enqueue_recovery(&account, "1", &[recovery_item("k"), recovery_item("k")], None).unwrap().len(), 1);
        assert!(db.enqueue_recovery(&account, "2", &[recovery_item("k")], None).unwrap().is_empty());
    }

    #[test]
    fn a_queue_and_its_recoveries_are_cancelled_together() {
        let db = Db::in_memory().unwrap();
        let account = db.add_profile("a@example.com").unwrap().id;
        let other = db.add_profile("b@example.com").unwrap().id;
        db.enqueue_recovery(&other, "1", &[recovery_item("k0")], None).unwrap();
        let items: Vec<_> = (1..=2000).map(|n| recovery_item(&format!("k{n}"))).collect();
        db.enqueue_recovery(&account, "1", &items, None).unwrap();
        let mut finishing = db.recovery_items(&account, 1).unwrap().remove(0);
        finishing.item.trash_requested = true;
        let data = serde_json::to_string(&finishing.item).unwrap();
        db.lock().execute("UPDATE recovery_items SET data = ?2 WHERE id = ?1", params![finishing.id, data]).unwrap();

        let queued = [TransferState::Queued];
        let cancelled = db.cancel_transfers(&queued, None, Some(&account), None).unwrap();
        assert_eq!(cancelled.len(), 1999, "one may have trashed its original");
        assert!(cancelled.iter().all(|(owner, id)| *owner == account && *id != finishing.id));
        assert_eq!(db.recovering(&account).unwrap().len(), 1);
        assert_eq!((db.recovering(&other).unwrap().len(), db.transfers_in(None, &queued, 9).unwrap().len()), (1, 2));

        // What an earlier version listed as a problem.
        let stopped = db.transfers_in(None, &[TransferState::Cancelled], 1).unwrap()[0].id;
        db.set_transfer_state(stopped, TransferState::NeedsAttention, Some("recovery_stopped")).unwrap();
        db.requeue_interrupted().unwrap();
        let stopped = db.transfer(stopped).unwrap().unwrap();
        assert_eq!((stopped.state, stopped.error), (TransferState::Cancelled, None));
    }

    #[test]
    fn forbidden_transitions_and_foreign_accounts_are_refused() {
        let db = Db::in_memory().unwrap();
        let account = db.add_profile("a@example.com").unwrap().id;
        let other = db.add_profile("b@example.com").unwrap().id;
        db.enqueue_recovery(&account, "1", &[recovery_item("k")], None).unwrap();
        let mut stored = db.recovery_items(&account, 1).unwrap().remove(0);
        assert!(matches!(db.advance_recovery(&mut stored, RecoveryState::TrashRequested, None), Err(StorageError::Refused)));
        let mut foreign = StoredRecovery { account: other, ..stored.clone() };
        assert!(matches!(db.advance_recovery(&mut foreign, RecoveryState::Scheduled, None), Err(StorageError::Refused)));
        db.advance_recovery(&mut stored, RecoveryState::Scheduled, None).unwrap();
        assert_eq!(db.recovery_item(stored.id).unwrap().unwrap().state, RecoveryState::Scheduled);
    }

    #[test]
    fn queue_follows_priority() {
        let db = Db::in_memory().unwrap();
        let a = db.add_profile("a@example.com").unwrap().id;
        let b = db.add_profile("b@example.com").unwrap().id;
        let ids = db.enqueue(&[upload(&a, 0), upload(&b, 5), upload(&a, 1)]).unwrap();
        let order = |account| db.next_queued(account, TransferKind::Upload, 9).unwrap().iter().map(|t| t.id).collect::<Vec<_>>();
        assert_eq!((order(&a), order(&b)), (vec![ids[2], ids[0]], vec![ids[1]]));
        assert_eq!(db.queued_kinds().unwrap().len(), 2);
        assert_eq!(db.pending_upload_paths(&a, None).unwrap().len(), 1);
        assert!(db.start_transfer(ids[0]).unwrap());
        assert!(!db.start_transfer(ids[0]).unwrap());
        assert_eq!(db.requeue_interrupted().unwrap(), 1);
        assert_eq!(db.transfers(None, 10).unwrap().len(), 3);
        assert_eq!(db.pause_unmetered(&a, "x").unwrap(), 0);
    }

    #[test]
    fn only_the_time_at_work_counts() {
        let db = Db::in_memory().unwrap();
        let a = db.add_profile("a@example.com").unwrap().id;
        let id = db.enqueue(&[upload(&a, 0)]).unwrap()[0];
        let read = || db.transfers(None, 1).unwrap().remove(0);
        // Moves the clock instead of waiting.
        let earlier = |ms: i64| db.lock().execute("UPDATE transfers SET began_at = began_at - ?1", [ms]).unwrap();
        assert_eq!(read().took_ms(now_ms()), 0);
        db.start_transfer(id).unwrap();
        earlier(5_000);
        assert!((5_000..8_000).contains(&read().took_ms(now_ms())));
        db.requeue_at(id, "network", 0).unwrap();
        let first = read();
        assert!(first.began_at_ms.is_none() && (5_000..8_000).contains(&first.worked_ms));
        assert_eq!(first.took_ms(now_ms() + 60_000), first.worked_ms, "waiting is not work");
        // Each step keeps the time so far; what follows a crash is unknown.
        db.start_transfer(id).unwrap();
        earlier(1_000);
        db.set_transfer_stage(id, "hashing").unwrap();
        earlier(9_000_000);
        assert_eq!(db.requeue_interrupted().unwrap(), 1);
        assert!((1_000..4_000).contains(&(read().worked_ms - first.worked_ms)));
        let totals = db.queue_totals(None).unwrap();
        assert_eq!((totals.queued, totals.queued_bytes, totals.recoveries), (1, read().size, 0));
    }

    #[test]
    fn a_paused_queue_says_why() {
        let db = Db::in_memory().unwrap();
        let a = db.add_profile("a@example.com").unwrap().id;
        let b = db.add_profile("b@example.com").unwrap().id;
        db.enqueue(&[upload(&a, 0), upload(&b, 0)]).unwrap();
        assert_eq!(db.pause_queued(&a, "sign_in_required").unwrap(), 1);
        let paused = db.transfers(Some(&a), 10).unwrap().remove(0);
        assert_eq!((paused.state, paused.error.as_deref()), (TransferState::Paused, Some("sign_in_required")));
        assert_eq!(db.transfers(Some(&b), 10).unwrap()[0].state, TransferState::Queued);
    }

    #[test]
    fn a_long_queue_shows_what_is_ready_first() {
        let db = Db::in_memory().unwrap();
        let account = db.add_profile("a@example.com").unwrap().id;
        let items: Vec<_> = (0..50).map(|n| recovery_item(&n.to_string())).collect();
        let ids = db.enqueue_recovery(&account, "1", &items, None).unwrap();
        assert_eq!(ids.len(), 50);
        db.lock().execute("UPDATE recovery_items SET state = 'ready_for_review' WHERE media_key = '0'", []).unwrap();
        db.lock().execute("UPDATE recovery_items SET state = 'completed' WHERE media_key = '1'", []).unwrap();
        db.lock().execute("UPDATE recovery_items SET state = 'failed' WHERE media_key = '2'", []).unwrap();
        let shown: Vec<_> = db.recovery_items(&account, 3).unwrap().into_iter().map(|item| item.item.original.media_key).collect();
        assert_eq!(shown, ["0", "2", "1"]);
        let mut counts = db.recovery_counts(&account).unwrap();
        counts.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        assert_eq!((counts.len(), counts[0]), (4, (RecoveryState::Pending, 47)));
    }

    #[test]
    fn recovered_bytes_are_summed() {
        let db = Db::in_memory().unwrap();
        let account = db.add_profile("a@example.com").unwrap().id;
        db.enqueue_recovery(&account, "1", &[recovery_item("k")], None).unwrap();
        db.lock().execute("UPDATE recovery_items SET state = 'completed'", []).unwrap();
        assert_eq!(db.recovered_totals(None).unwrap(), (1, 77));
    }

    #[test]
    fn failures_keep_their_history_and_wait_for_their_time() {
        let db = Db::in_memory().unwrap();
        let account = db.add_profile("a@example.com").unwrap().id;
        let id = db.enqueue(&[upload(&account, 0)]).unwrap()[0];
        db.start_transfer(id).unwrap();
        db.record_transfer_error(id, "network").unwrap();
        db.requeue_at(id, "network", now_ms() + 60_000).unwrap();
        assert!(db.queued_kinds().unwrap().is_empty());
        let group = db.failure_groups(&account).unwrap().remove(0);
        assert_eq!((group.code.as_str(), group.items, group.attempts, group.retrying), ("network", 1, 1, 1));
        assert!(group.next_attempt_ms.unwrap() > now_ms());
        db.renew_attempts(id).unwrap();
        assert_eq!(db.queued_kinds().unwrap().len(), 1);
        assert_eq!(db.transfer_errors(id).unwrap().len(), 1);
    }

    #[test]
    fn validations_belong_to_one_account() {
        let db = Db::in_memory().unwrap();
        let a = db.add_profile("a@example.com").unwrap().id;
        let b = db.add_profile("b@example.com").unwrap().id;
        let proof =
            Validation { at_ms: 1, mode: StorageMode::OriginalUnmetered, mark_copies: true, protocol_revision: 1, item: "x".into() };
        db.set_validation(&a, Some(&proof)).unwrap();
        assert_eq!((db.validation(&a).unwrap(), db.validation(&b).unwrap()), (Some(proof), None));
        db.set_validation(&a, None).unwrap();
        assert_eq!(db.validation(&a).unwrap(), None);
    }

    #[test]
    fn transfers_are_listed_by_state_in_their_order() {
        let db = Db::in_memory().unwrap();
        let a = db.add_profile("a@example.com").unwrap().id;
        let b = db.add_profile("b@example.com").unwrap().id;
        let ids = db.enqueue(&[upload(&a, 0), upload(&a, 5), upload(&b, 9), upload(&a, 0)]).unwrap();
        db.set_transfer_state(ids[3], TransferState::Running, None).unwrap();
        let list = |account, states: &[TransferState], limit| -> Vec<i64> {
            db.transfers_in(account, states, limit).unwrap().iter().map(|transfer| transfer.id).collect()
        };
        assert_eq!(list(Some(&a), &TransferState::ALL, 9), [ids[3], ids[1], ids[0]]);
        assert_eq!(list(None, &[TransferState::Queued], 2), [ids[2], ids[1]]);
        assert!(list(None, &[], 9).is_empty());
    }

    #[test]
    fn a_long_list_comes_in_pages_ordered_as_a_whole() {
        let db = Db::in_memory().unwrap();
        let account = db.add_profile("a@example.com").unwrap().id;
        let named = |name: &str, size| NewTransfer { name: name.into(), size, ..upload(&account, 0) };
        let new = [named("b_1.jpg", 3), named("A1.jpg", 9), named("c.mp4", 1), named("b%2.jpg", 7)];
        let ids = db.enqueue(&new).unwrap();
        let all = TransferPage { account: None, states: &TransferState::ALL, words: "", order: None, offset: 0, limit: 3 };
        let read = |page: TransferPage<'_>| {
            let (rows, all) = db.transfers_page(&page).unwrap();
            (rows.into_iter().map(|row| ids.iter().position(|id| *id == row.id).unwrap()).collect::<Vec<_>>(), all)
        };
        assert_eq!(read(all), (vec![0, 1, 2], 4));
        assert_eq!(read(TransferPage { offset: 3, ..all }), (vec![3], 4));
        assert_eq!(read(TransferPage { offset: 9, ..all }), (vec![], 4));
        let by = |order, last_first| TransferPage { order: Some((order, last_first)), ..all };
        assert_eq!(read(by(TransferOrder::Name, false)).0, [1, 3, 0]);
        assert_eq!(read(by(TransferOrder::Size, true)).0, [1, 3, 0]);
        for order in [TransferOrder::State, TransferOrder::Kind, TransferOrder::Account, TransferOrder::Time] {
            assert_eq!(read(by(order, false)).0, [0, 1, 2], "{order:?}");
        }
        for order in [TransferOrder::Attempts, TransferOrder::Updated] {
            assert_eq!(read(by(order, false)).1, 4, "{order:?}");
        }
        // What stands for anything in a search of the database is only a letter here.
        assert_eq!(read(TransferPage { words: "B_", ..all }), (vec![0], 1));
        assert_eq!(read(TransferPage { words: "%", ..all }), (vec![3], 1));
        assert_eq!(read(TransferPage { words: ".jpg", ..all }), (vec![0, 1, 3], 3));
    }

    #[test]
    fn a_lane_moves_one_by_one_and_waits_for_a_failure() {
        let db = Db::in_memory().unwrap();
        let account = db.add_profile("a@example.com").unwrap().id;
        let other = db.add_profile("b@example.com").unwrap().id;
        let in_lane = |account| NewTransfer { lane: Some("l".into()), ..upload(account, 0) };
        // A higher priority does not jump the lane.
        let last = NewTransfer { priority: 9, ..in_lane(&account) };
        let ids = db.enqueue(&[in_lane(&account), in_lane(&account), last, upload(&account, 0), in_lane(&other)]).unwrap();
        let next = |account| -> Vec<i64> {
            db.next_queued(account, TransferKind::Upload, 9).unwrap().iter().map(|transfer| transfer.id).collect()
        };
        assert_eq!(next(&account), [ids[0], ids[3]]);
        assert_eq!(next(&other), [ids[4]]);
        db.set_transfer_state(ids[0], TransferState::Running, None).unwrap();
        assert_eq!(next(&account), [ids[3]]);
        db.set_transfer_state(ids[0], TransferState::Failed, Some("network")).unwrap();
        assert_eq!(next(&account), [ids[3]]);
        assert_eq!(db.pending_upload_paths(&account, Some("l")).unwrap().len(), 1);
        db.set_transfer_state(ids[0], TransferState::Cancelled, None).unwrap();
        assert_eq!(next(&account), [ids[1], ids[3]]);
        db.set_transfer_state(ids[1], TransferState::Completed, None).unwrap();
        assert_eq!(next(&account), [ids[2], ids[3]]);
    }
}
