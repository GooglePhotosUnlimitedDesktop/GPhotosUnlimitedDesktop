use crate::{AccountId, OutputLayout, StorageMode};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferKind {
    Upload,
    Download,
    Recovery,
    Replicate,
}

impl TransferKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Upload => "upload",
            Self::Download => "download",
            Self::Recovery => "recovery",
            Self::Replicate => "replicate",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferState {
    Queued,
    Running,
    Paused,
    /// A recovery item waiting for the user to approve trashing its original.
    AwaitingReview,
    Completed,
    /// Nothing to do: the content was already where it was meant to go.
    Skipped,
    Failed,
    NeedsAttention,
    Cancelled,
}

impl TransferState {
    pub const ALL: [Self; 9] = [
        Self::Queued,
        Self::Running,
        Self::Paused,
        Self::AwaitingReview,
        Self::Completed,
        Self::Skipped,
        Self::Failed,
        Self::NeedsAttention,
        Self::Cancelled,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::AwaitingReview => "awaiting_review",
            Self::Completed => "completed",
            Self::Skipped => "skipped",
            Self::Failed => "failed",
            Self::NeedsAttention => "needs_attention",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn from_stored(value: &str) -> Self {
        Self::ALL.into_iter().find(|state| state.as_str() == value).unwrap_or(Self::NeedsAttention)
    }

    pub fn is_finished(self) -> bool {
        matches!(self, Self::Completed | Self::Skipped | Self::Failed | Self::NeedsAttention | Self::Cancelled)
    }
}

/// What a transfer has to do. Stored as JSON next to the record.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TransferPayload {
    Upload { path: PathBuf, mode: StorageMode, album: Option<String> },
    Download { media_key: String, destination: PathBuf, layout: OutputLayout, sidecar: bool },
    Recovery { item_id: i64 },
    Replicate { source: AccountId, media_key: String, mode: StorageMode, albums: Vec<String>, favorite: bool, archived: bool },
}

impl TransferPayload {
    pub fn kind(&self) -> TransferKind {
        match self {
            Self::Upload { .. } => TransferKind::Upload,
            Self::Download { .. } => TransferKind::Download,
            Self::Recovery { .. } => TransferKind::Recovery,
            Self::Replicate { .. } => TransferKind::Replicate,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TransferRecord {
    pub id: i64,
    /// The account the operation was created for. Never changes afterwards.
    pub account: AccountId,
    pub batch: String,
    pub name: String,
    pub size: u64,
    pub payload: TransferPayload,
    pub state: TransferState,
    pub stage: String,
    pub priority: i64,
    pub attempts: u32,
    pub error: Option<String>,
    pub media_key: Option<String>,
    pub updated_at_ms: i64,
    /// Attempts made before the last manual retry.
    pub round: u32,
    /// Earliest time of the next automatic attempt. Zero: no wait.
    pub next_attempt_ms: i64,
    /// When it began to run, while it does.
    pub began_at_ms: Option<i64>,
    /// Time it ran before, without its time in the queue.
    pub worked_ms: u64,
}

impl TransferRecord {
    /// How long the work on it took until now.
    pub fn took_ms(&self, now_ms: i64) -> u64 {
        self.worked_ms + self.began_at_ms.map_or(0, |began| now_ms.saturating_sub(began).max(0) as u64)
    }
}
