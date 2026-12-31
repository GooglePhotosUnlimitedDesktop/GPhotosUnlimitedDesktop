//! Local persistence. Structured data lives in SQLite; secrets live only in
//! the operating system's credential store.

mod accounts;
mod db;
mod library;
mod queue;
mod vault;

pub use db::{Db, StorageError};
pub use library::{Breakdown, KnownUpload, MediaFilter, QuotaReport, SortBy, SyncState};
pub use queue::{FailureGroup, HistoryEntry, NewTransfer, QueueTotals, StoredRecovery, TransferOrder, TransferPage};
pub use vault::{MemoryVault, MovedVault, SecretVault, SystemVault};

pub type Result<T> = std::result::Result<T, StorageError>;

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
