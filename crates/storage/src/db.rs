use crate::Result;
use rusqlite::Connection;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("stored data could not be read: {0}")]
    Corrupt(#[from] serde_json::Error),
    #[error("the database was created by a newer version")]
    NewerSchema,
    #[error("the database failed its integrity check")]
    Integrity,
    #[error("the operation does not belong to this account or is not allowed now")]
    Refused,
    #[error("credential store: {0}")]
    Vault(String),
}

/// Each entry upgrades the schema by one version. Released entries never change.
const MIGRATIONS: &[&str] = &[
    include_str!("schema/001_initial.sql"),
    include_str!("schema/002_lanes.sql"),
    include_str!("schema/003_timeline.sql"),
    include_str!("schema/004_uploads.sql"),
    include_str!("schema/005_corrections.sql"),
    include_str!("schema/006_recovery.sql"),
    include_str!("schema/007_cleared.sql"),
    include_str!("schema/008_time.sql"),
    include_str!("schema/009_media.sql"),
];

/// Handle to the database. Cheap to clone; statements are short.
#[derive(Clone)]
pub struct Db {
    connection: Arc<Mutex<Connection>>,
    /// For reports over a whole library, so that they never hold up the rest.
    reports: Arc<Mutex<Connection>>,
}

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        let connection = Connection::open(path)?;
        let verdict: String = connection.query_row("PRAGMA quick_check(1)", [], |row| row.get(0))?;
        if verdict != "ok" {
            return Err(StorageError::Integrity);
        }
        let mut db = Self::prepare(connection)?;
        let reports = Connection::open(path)?;
        reports.busy_timeout(Duration::from_secs(10))?;
        reports.create_collation("NUMBERED", domain::natural_order)?;
        reports.execute_batch("PRAGMA query_only = ON;")?;
        db.reports = Arc::new(Mutex::new(reports));
        Ok(db)
    }

    pub fn in_memory() -> Result<Self> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(mut connection: Connection) -> Result<Self> {
        connection.busy_timeout(Duration::from_secs(10))?;
        // For queries only: an index would not open without it.
        connection.create_collation("NUMBERED", domain::natural_order)?;
        // FULL: a recorded trash intent must survive a power cut.
        connection.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL; PRAGMA foreign_keys = ON;
             PRAGMA cache_size = -16384;",
        )?;
        connection.set_prepared_statement_cache_capacity(64);
        let version: usize = connection.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))? as usize;
        if version > MIGRATIONS.len() {
            return Err(StorageError::NewerSchema);
        }
        for (index, migration) in MIGRATIONS.iter().enumerate().skip(version) {
            let transaction = connection.transaction()?;
            transaction.execute_batch(migration)?;
            transaction.pragma_update(None, "user_version", (index + 1) as i64)?;
            transaction.commit()?;
        }
        let connection = Arc::new(Mutex::new(connection));
        Ok(Self { reports: connection.clone(), connection })
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Connection> {
        // A panic while holding the lock rolled its transaction back.
        self.connection.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Reads what was committed, without waiting for [`Self::lock`].
    pub(crate) fn lock_reports(&self) -> MutexGuard<'_, Connection> {
        self.reports.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reopening_keeps_data_and_newer_schemas_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.db");
        Db::open(&path).unwrap().set_value("k", &5).unwrap();
        let db = Db::open(&path).unwrap();
        assert_eq!(db.value::<i32>("k").unwrap(), Some(5));
        db.lock().pragma_update(None, "user_version", 999).unwrap();
        drop(db);
        assert!(matches!(Db::open(&path), Err(StorageError::NewerSchema)));
    }

    #[test]
    fn a_damaged_file_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.db");
        std::fs::write(&path, vec![0x41; 8192]).unwrap();
        assert!(Db::open(&path).is_err());
    }
}
