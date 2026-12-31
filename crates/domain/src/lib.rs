//! Domain model: accounts, media, settings and the quota-recovery state machine.
//!
//! This crate performs no I/O, so every safety rule in it can be tested exhaustively.

mod account;
mod folders;
mod forecast;
mod media;
mod pace;
mod recovery;
mod settings;
mod transfer;

pub use account::{AccountId, Profile, normalize_email};
pub use folders::{FOLDER_SEPARATOR, Folder, folders, natural_order};
pub use forecast::Connection;
pub use media::{Album, AlbumSharing, MediaItem, MediaKind, Origin, QuotaState, dedup_key_from_sha1, sha1_from_dedup_key};
pub use pace::{Load, Pace, Run};
pub use recovery::{
    AlbumLink, Eligibility, Ineligible, QuotaCheck, RecoveryItem, RecoveryOptions, RecoveryState, ServedFile, TrashBlocker, TrashEvidence,
    Verdict, eligibility, judge_replacement, may_delete_forever, may_trash_original, metadata_gaps,
};
pub use settings::{
    AccountSettings, AlbumChoice, BackupFilter, BackupRule, Concurrency, FileKinds, GlobalSettings, InvalidSize, Language, OutputLayout,
    Schedule, Sound, SpaceReserve, StorageMode, ThemeChoice, TransferLimits, UploadOrder, Validation, parse_bytes,
};
pub use transfer::{TransferKind, TransferPayload, TransferRecord, TransferState};
