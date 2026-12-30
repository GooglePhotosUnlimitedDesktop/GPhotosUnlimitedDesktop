//! Use cases of the application, independent of any user interface.
//!
//! [`Hub`] is the single entry point. A desktop window, and later a command
//! line, only call its methods and listen to its [`Event`]s.

mod backup;
mod browser;
mod connection;
mod doctor;
mod error;
mod governed;
mod hub;
mod job;
mod library;
mod queue;
mod recovery;
mod replicate;
mod share;
mod sync;
mod tools;
mod transfer;
mod updates;

pub use backup::{BackupOutcome, CleanupOutcome};
pub use doctor::{DoctorReport, Finding, FolderReport, Severity};
pub use error::HubError;
pub use hub::{Connector, Event, GoogleConnector, Hub, Live, Notice, Paths, Running, Tuning};
pub use library::{BatchOutcome, DownloadRequest, RemoteDuplicate, UploadOptions};
pub use queue::Cleared;
pub use recovery::{CopyProof, RecoveryPlan, RecoveryStatus, plan_totals};
pub use replicate::ReplicaPlan;
pub use share::ShareOutcome;
pub use tools::{CorrectionOutcome, CorrectionPlan, Discard, Progress};
pub use updates::{Package, TRIAL, UPDATED, Update, tidy as tidy_updates};
