//! Quota recovery rules: which items qualify, which state follows which, and
//! the single gate that decides whether an original may go to the trash.

use crate::{AccountId, Album, AlbumSharing, MediaItem, Origin, QuotaState, StorageMode};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Persistent state of one item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryState {
    Pending,
    Scheduled,
    Downloading,
    Downloaded,
    IntegrityVerified,
    Uploading,
    /// The replacement was committed and its key is known.
    Uploaded,
    RemoteVerifying,
    QuotaVerifying,
    MetadataRestoring,
    /// First quota check passed; waiting before the second one.
    Stabilizing,
    ReadyForReview,
    /// Written before the trash request is sent, so a crash can never lead to
    /// the request being repeated without looking at the server first.
    TrashRequested,
    OriginalTrashed,
    RemoteRemovalVerified,
    CleaningLocalCache,
    Completed,
    Failed,
    NeedsAttention,
    Cancelled,
}

impl RecoveryState {
    pub const ALL: [Self; 20] = [
        Self::Pending,
        Self::Scheduled,
        Self::Downloading,
        Self::Downloaded,
        Self::IntegrityVerified,
        Self::Uploading,
        Self::Uploaded,
        Self::RemoteVerifying,
        Self::QuotaVerifying,
        Self::MetadataRestoring,
        Self::Stabilizing,
        Self::ReadyForReview,
        Self::TrashRequested,
        Self::OriginalTrashed,
        Self::RemoteRemovalVerified,
        Self::CleaningLocalCache,
        Self::Completed,
        Self::Failed,
        Self::NeedsAttention,
        Self::Cancelled,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Scheduled => "scheduled",
            Self::Downloading => "downloading",
            Self::Downloaded => "downloaded",
            Self::IntegrityVerified => "integrity_verified",
            Self::Uploading => "uploading",
            Self::Uploaded => "uploaded",
            Self::RemoteVerifying => "remote_verifying",
            Self::QuotaVerifying => "quota_verifying",
            Self::MetadataRestoring => "metadata_restoring",
            Self::Stabilizing => "stabilizing",
            Self::ReadyForReview => "ready_for_review",
            Self::TrashRequested => "trash_requested",
            Self::OriginalTrashed => "original_trashed",
            Self::RemoteRemovalVerified => "remote_removal_verified",
            Self::CleaningLocalCache => "cleaning_local_cache",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::NeedsAttention => "needs_attention",
            Self::Cancelled => "cancelled",
        }
    }

    /// An unreadable stored value stops the item instead of restarting it.
    pub fn from_stored(value: &str) -> Self {
        Self::ALL.into_iter().find(|state| state.as_str() == value).unwrap_or(Self::NeedsAttention)
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::NeedsAttention | Self::Cancelled)
    }

    /// Past this point the server may already have trashed the original.
    pub fn trash_may_have_happened(self) -> bool {
        matches!(self, Self::TrashRequested | Self::OriginalTrashed | Self::RemoteRemovalVerified | Self::CleaningLocalCache)
    }

    pub fn can_become(self, next: Self) -> bool {
        use RecoveryState::*;
        if self == next {
            return true;
        }
        match (self, next) {
            (Completed, _) => false,
            // A user may retry. With a replacement already uploaded the item is
            // verified again instead of being uploaded twice, and after a trash
            // request the server is asked first.
            (Failed | NeedsAttention | Cancelled, Pending | RemoteVerifying) => true,
            (Failed | NeedsAttention, TrashRequested) => true,
            (Failed | NeedsAttention | Cancelled, _) => false,
            // Cancelling cannot undo a trash request that may have been applied.
            (state, Cancelled) => !state.trash_may_have_happened(),
            (_, Failed | NeedsAttention) => true,
            // Interrupted before the commit: nothing remote changed, start over.
            (Scheduled | Downloading | Downloaded | IntegrityVerified | Uploading, Pending) => true,
            // It goes on from the copy that an earlier try left.
            (Pending, RemoteVerifying)
            | (Pending, Scheduled)
            | (Scheduled, Downloading)
            | (Downloading, Downloaded)
            | (Downloaded, IntegrityVerified)
            | (IntegrityVerified, Uploading)
            | (Uploading, Uploaded)
            | (Uploaded, RemoteVerifying)
            | (RemoteVerifying, QuotaVerifying)
            | (QuotaVerifying, MetadataRestoring)
            | (MetadataRestoring, Stabilizing)
            | (Stabilizing, ReadyForReview)
            | (ReadyForReview, TrashRequested)
            | (TrashRequested, OriginalTrashed)
            | (OriginalTrashed, RemoteRemovalVerified)
            | (RemoteRemovalVerified, CleaningLocalCache)
            | (CleaningLocalCache, Completed) => true,
            // After a restart every remote check is made again.
            (QuotaVerifying | MetadataRestoring | Stabilizing | ReadyForReview | TrashRequested, RemoteVerifying) => true,
            _ => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryOptions {
    pub mode: StorageMode,
    /// Experimental. Adds an ignorable marker to a temporary copy so the
    /// server does not deduplicate it against the original.
    pub mark_copies: bool,
    /// Download the replacement again and compare every byte before trashing.
    pub deep_verify: bool,
    /// How often the copy must be confirmed as free before its original may
    /// go: 2, 1, or 0, which only asks that the copy arrived whole.
    #[serde(default = "both_checks")]
    pub checks: u8,
    /// The user reviewed the selection and approved trashing its originals.
    pub trash_authorized: bool,
    /// Experimental. The user also approved deleting those originals forever
    /// once they are in the trash. Means nothing without `trash_authorized`.
    #[serde(default)]
    pub delete_forever: bool,
    /// Where the user wants every original kept, such as an external drive.
    #[serde(default)]
    pub keep_in: Option<PathBuf>,
}

fn both_checks() -> u8 {
    2
}

impl RecoveryOptions {
    /// The number of ways to end a recovery, from the quickest to the one that
    /// leaves every original to the user.
    pub const LEVELS: u8 = 7;

    /// 1, 3 and 5 delete the original forever and 2, 4 and 6 trash it, after
    /// no, one or two checks. The last one waits for the review.
    pub fn level(&self) -> u8 {
        if !self.trash_authorized {
            return Self::LEVELS;
        }
        self.checks.min(2) * 2 + if self.delete_forever { 1 } else { 2 }
    }

    /// An unknown level is the careful one.
    pub fn set_level(&mut self, level: u8) {
        self.trash_authorized = (1..Self::LEVELS).contains(&level);
        self.delete_forever = self.trash_authorized && level % 2 == 1;
        self.checks = if self.trash_authorized { (level - 1) / 2 } else { 2 };
        // Without a changed copy the server gives the original back.
        self.mark_copies |= self.trash_authorized;
        self.settle_doubts();
    }

    /// Takes back the approval to remove the original.
    pub fn withdraw(&mut self) {
        self.set_level(Self::LEVELS);
    }

    /// Makes the choices agree. A check always includes the bytes, and what
    /// was not approved for removal gets both.
    pub fn settle_doubts(&mut self) {
        self.delete_forever &= self.trash_authorized;
        if self.trash_authorized {
            self.checks = self.checks.min(2);
            self.deep_verify = self.checks > 0;
        } else {
            self.checks = 2;
        }
    }
}

impl Default for RecoveryOptions {
    fn default() -> Self {
        Self {
            mode: StorageMode::OriginalUnmetered,
            mark_copies: true,
            deep_verify: true,
            checks: 2,
            trash_authorized: false,
            delete_forever: false,
            keep_in: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlbumLink {
    pub album_key: String,
    pub collection_id: String,
    pub title: String,
}

/// Everything the pipeline persists about one item.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RecoveryItem {
    /// The original exactly as the user reviewed it.
    pub original: MediaItem,
    pub albums: Vec<AlbumLink>,
    pub options: RecoveryOptions,
    pub copy_sha1_hex: Option<String>,
    pub copy_size: Option<u64>,
    pub marker: Option<String>,
    pub new_media_key: Option<String>,
    pub new_quota: QuotaState,
    pub deep_verified: bool,
    /// Results of the two separate quota checks.
    #[serde(default)]
    pub first_check: Option<QuotaCheck>,
    #[serde(default)]
    pub second_check: Option<QuotaCheck>,
    /// A trash request was sent at some point, whatever came of it.
    #[serde(default)]
    pub trash_requested: bool,
    /// The same for the request to delete the original forever.
    #[serde(default)]
    pub delete_requested: bool,
    /// The original outside this program's own folders, read back and proven.
    #[serde(default)]
    pub kept_file: Option<PathBuf>,
    /// What was downloaded, for an item the server keeps compressed: another
    /// file than the one its fingerprint and size are of.
    #[serde(default)]
    pub served: Option<ServedFile>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServedFile {
    pub sha1_hex: String,
    pub size: u64,
}

impl RecoveryItem {
    /// Fingerprint and size of the file that was downloaded.
    pub fn source(&self) -> (Option<String>, u64) {
        match &self.served {
            Some(served) => (Some(served.sha1_hex.clone()), served.size),
            None => {
                (self.original.content_sha1().map(|sha1| sha1.iter().map(|byte| format!("{byte:02x}")).collect()), self.original.size_bytes)
            }
        }
    }

    /// The size the copy must have, unless the server was asked to compress it.
    pub fn listed_copy_size(&self) -> Option<u64> {
        if self.options.mode == StorageMode::StorageSaver { None } else { self.copy_size }
    }
}

/// What one look at the server said about a replacement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotaCheck {
    pub at_ms: i64,
    pub verdict: Verdict,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    ConfirmedFree,
    ConfirmedCharged(u64),
    /// The item is listed without accounting. Never read as zero.
    Unknown,
    NotIndexed,
    /// Listed, but in the trash or locked.
    Unavailable,
    /// The key or content is not what was uploaded.
    Ambiguous,
}

/// Judges the row the server lists for a replacement. Without a size, the
/// server was asked to compress it and lists the size of what it made.
pub fn judge_replacement(row: Option<&MediaItem>, expected_dedup: &str, expected_size: Option<u64>) -> Verdict {
    let Some(row) = row else { return Verdict::NotIndexed };
    if row.dedup_key != expected_dedup
        || expected_dedup.is_empty()
        || !row.is_canonical
        || expected_size.is_some_and(|size| row.size_bytes != size)
    {
        return Verdict::Ambiguous;
    }
    if row.is_trashed() || row.is_locked {
        return Verdict::Unavailable;
    }
    match row.quota {
        QuotaState::Free => Verdict::ConfirmedFree,
        QuotaState::Charged(bytes) => Verdict::ConfirmedCharged(bytes),
        QuotaState::Unknown => Verdict::Unknown,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ineligible {
    NotCharged,
    QuotaUnknown,
    AlbumEntry,
    Trashed,
    Locked,
    NotOwned,
    Edited,
    MotionPhoto,
    NoContentHash,
    SharedAlbum,
}

impl Ineligible {
    pub const ALL: [Self; 10] = [
        Self::NotCharged,
        Self::QuotaUnknown,
        Self::AlbumEntry,
        Self::Trashed,
        Self::Locked,
        Self::NotOwned,
        Self::Edited,
        Self::MotionPhoto,
        Self::NoContentHash,
        Self::SharedAlbum,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eligibility {
    Eligible,
    No(Ineligible),
}

/// Decides whether an item can be recovered without losing anything the
/// protocol gives no way to restore. `None` in `albums` is an album the item
/// belongs to but whose record was not readable.
pub fn eligibility(item: &MediaItem, albums: &[Option<&Album>]) -> Eligibility {
    let reason = if !item.is_canonical {
        Ineligible::AlbumEntry
    } else if item.is_trashed() {
        Ineligible::Trashed
    } else if item.is_locked {
        Ineligible::Locked
    } else if item.origin != Origin::Own {
        Ineligible::NotOwned
    } else if item.quota == QuotaState::Unknown {
        Ineligible::QuotaUnknown
    } else if item.quota == QuotaState::Free {
        Ineligible::NotCharged
    } else if item.is_edited {
        Ineligible::Edited
    } else if item.is_motion {
        Ineligible::MotionPhoto
    } else if item.content_sha1().is_none() {
        Ineligible::NoContentHash
    } else if albums.iter().any(|album| album.is_none_or(|a| a.sharing != AlbumSharing::Private)) {
        Ineligible::SharedAlbum
    } else {
        return Eligibility::Eligible;
    };
    Eligibility::No(reason)
}

/// Facts gathered from the server and the disk immediately before trashing.
#[derive(Clone, Debug)]
pub struct TrashEvidence<'a> {
    pub job_account: &'a AccountId,
    /// Account of the client that would send the request.
    pub client_account: &'a AccountId,
    pub reviewed: &'a MediaItem,
    pub original_now: Option<&'a MediaItem>,
    pub replacement_now: Option<&'a MediaItem>,
    pub expected_new_key: Option<&'a str>,
    pub expected_new_dedup: Option<&'a str>,
    pub expected_new_size: Option<u64>,
    /// The server was asked to compress the copy, so its size is its own.
    pub compressed: bool,
    pub deep_verified: bool,
    pub albums_restored: bool,
    pub recoverable_copy_exists: bool,
    /// The original is where the user wanted it kept, or was not wanted anywhere.
    pub kept: bool,
    pub authorized: bool,
    /// Checks the user asked for, 0 to 2.
    pub checks: u8,
    pub first_check: Option<QuotaCheck>,
    pub second_check: Option<QuotaCheck>,
    /// Required time between the two checks.
    pub settle_ms: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrashBlocker {
    NotAuthorized,
    WrongAccount,
    OriginalMissing,
    OriginalChanged,
    ReplacementMissing,
    ReplacementIsOriginal,
    IdentityAmbiguous,
    ReplacementTrashed,
    SizeMismatch,
    ContentNotVerified,
    QuotaUnknown,
    QuotaCharged,
    MetadataMissing,
    NoRecoverableCopy,
    NotKept,
    NotStabilized,
}

impl TrashBlocker {
    pub fn code(self) -> &'static str {
        match self {
            Self::NotAuthorized => "not_authorized",
            Self::WrongAccount => "wrong_account",
            Self::OriginalMissing => "original_missing",
            Self::OriginalChanged => "original_changed",
            Self::ReplacementMissing => "replacement_missing",
            Self::ReplacementIsOriginal => "replacement_is_original",
            Self::IdentityAmbiguous => "identity_ambiguous",
            Self::ReplacementTrashed => "replacement_trashed",
            Self::SizeMismatch => "size_mismatch",
            Self::ContentNotVerified => "content_not_verified",
            Self::QuotaUnknown => "quota_unknown",
            Self::QuotaCharged => "quota_charged",
            Self::MetadataMissing => "metadata_missing",
            Self::NoRecoverableCopy => "no_recoverable_copy",
            Self::NotKept => "not_kept",
            Self::NotStabilized => "not_stabilized",
        }
    }
}

/// Names of the properties the replacement does not carry over.
pub fn metadata_gaps(original: &MediaItem, replacement: &MediaItem) -> Vec<&'static str> {
    let mut gaps = Vec::new();
    if (original.taken_at_ms - replacement.taken_at_ms).abs() > 1_000 {
        gaps.push("capture_date");
    }
    if original.is_favorite != replacement.is_favorite {
        gaps.push("favorite");
    }
    if original.is_archived != replacement.is_archived {
        gaps.push("archived");
    }
    if original.caption.as_deref().unwrap_or_default() != replacement.caption.as_deref().unwrap_or_default() {
        gaps.push("caption");
    }
    // A place corrected by hand is not in the file, so the copy would show the
    // old one. A kilometre covers how the server rounds.
    let near = |a: Option<f64>, b: Option<f64>| a.is_none_or(|a| b.is_some_and(|b| (a - b).abs() < 0.01));
    if !near(original.latitude, replacement.latitude) || !near(original.longitude, replacement.longitude) {
        gaps.push("location");
    }
    gaps
}

/// The only gate in front of a trash request. Anything unknown blocks it.
pub fn may_trash_original(e: &TrashEvidence<'_>) -> Result<(), TrashBlocker> {
    if !e.authorized {
        return Err(TrashBlocker::NotAuthorized);
    }
    if e.job_account != e.client_account {
        return Err(TrashBlocker::WrongAccount);
    }
    let original = e.original_now.ok_or(TrashBlocker::OriginalMissing)?;
    if original.media_key != e.reviewed.media_key
        || original.dedup_key != e.reviewed.dedup_key
        || original.size_bytes != e.reviewed.size_bytes
        || original.is_edited != e.reviewed.is_edited
        || original.is_trashed()
        || original.is_locked
    {
        return Err(TrashBlocker::OriginalChanged);
    }
    replacement_is_proven(e, original)
}

/// The only gate in front of deleting an original forever. There is no way
/// back, so everything that allowed the trash must still be true.
pub fn may_delete_forever(e: &TrashEvidence<'_>) -> Result<(), TrashBlocker> {
    if !e.authorized {
        return Err(TrashBlocker::NotAuthorized);
    }
    if e.job_account != e.client_account {
        return Err(TrashBlocker::WrongAccount);
    }
    let original = e.original_now.ok_or(TrashBlocker::OriginalMissing)?;
    if original.media_key != e.reviewed.media_key
        || original.dedup_key != e.reviewed.dedup_key
        || original.size_bytes != e.reviewed.size_bytes
        || !original.is_trashed()
        || original.is_locked
    {
        return Err(TrashBlocker::OriginalChanged);
    }
    // The trash may have changed the original's own properties.
    replacement_is_proven(e, e.reviewed)
}

/// The copy is there, is the expected one and lacks nothing. With checks it
/// was also compared byte by byte and is free. A charge always blocks.
fn replacement_is_proven(e: &TrashEvidence<'_>, original: &MediaItem) -> Result<(), TrashBlocker> {
    let new = e.replacement_now.ok_or(TrashBlocker::ReplacementMissing)?;
    if new.media_key == original.media_key {
        return Err(TrashBlocker::ReplacementIsOriginal);
    }
    // Trash requests address items by dedup key: a shared key would take both.
    if new.dedup_key == original.dedup_key
        || new.dedup_key.is_empty()
        || !new.is_canonical
        || e.expected_new_key != Some(new.media_key.as_str())
        || e.expected_new_dedup != Some(new.dedup_key.as_str())
    {
        return Err(TrashBlocker::IdentityAmbiguous);
    }
    if new.is_trashed() {
        return Err(TrashBlocker::ReplacementTrashed);
    }
    if !e.compressed && e.expected_new_size != Some(new.size_bytes) {
        return Err(TrashBlocker::SizeMismatch);
    }
    if e.checks > 0 && !e.deep_verified {
        return Err(TrashBlocker::ContentNotVerified);
    }
    match new.quota {
        QuotaState::Free => {}
        QuotaState::Unknown if e.checks == 0 => {}
        QuotaState::Unknown => return Err(TrashBlocker::QuotaUnknown),
        QuotaState::Charged(_) => return Err(TrashBlocker::QuotaCharged),
    }
    if !e.albums_restored || !metadata_gaps(original, new).is_empty() {
        return Err(TrashBlocker::MetadataMissing);
    }
    if !e.recoverable_copy_exists {
        return Err(TrashBlocker::NoRecoverableCopy);
    }
    if !e.kept {
        return Err(TrashBlocker::NotKept);
    }
    let free = |check: Option<QuotaCheck>| check.filter(|check| check.verdict == Verdict::ConfirmedFree).map(|check| check.at_ms);
    let settled = match e.checks {
        0 => true,
        1 => free(e.first_check).is_some(),
        _ => free(e.first_check).zip(free(e.second_check)).is_some_and(|(first, second)| second > first && second - first >= e.settle_ms),
    };
    if !settled {
        return Err(TrashBlocker::NotStabilized);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dedup_key_from_sha1;

    fn item(key: &str, seed: u8, quota: QuotaState) -> MediaItem {
        MediaItem {
            media_key: key.into(),
            dedup_key: dedup_key_from_sha1(&[seed; 20]),
            is_canonical: true,
            origin: Origin::Own,
            size_bytes: 100,
            quota,
            taken_at_ms: 1_700_000_000_000,
            ..Default::default()
        }
    }

    type Change = fn(&mut MediaItem, &mut MediaItem, &mut TrashEvidence<'_>);

    /// Runs the trash gate on otherwise perfect evidence after `change`.
    fn gate(change: impl FnOnce(&mut MediaItem, &mut MediaItem, &mut TrashEvidence<'_>)) -> Result<(), TrashBlocker> {
        judge(may_trash_original, change)
    }

    fn judge(
        gate: fn(&TrashEvidence<'_>) -> Result<(), TrashBlocker>,
        change: impl FnOnce(&mut MediaItem, &mut MediaItem, &mut TrashEvidence<'_>),
    ) -> Result<(), TrashBlocker> {
        let account = AccountId::from_email("a@example.com");
        let reviewed = item("old", 1, QuotaState::Charged(100));
        let expected = dedup_key_from_sha1(&[2; 20]);
        let mut original = reviewed.clone();
        let mut new = item("new", 2, QuotaState::Free);
        let mut evidence = TrashEvidence {
            job_account: &account,
            client_account: &account,
            reviewed: &reviewed,
            original_now: None,
            replacement_now: None,
            expected_new_key: Some("new"),
            expected_new_dedup: Some(&expected),
            expected_new_size: Some(100),
            compressed: false,
            deep_verified: true,
            albums_restored: true,
            recoverable_copy_exists: true,
            kept: true,
            authorized: true,
            checks: 2,
            first_check: Some(QuotaCheck { at_ms: 1_000, verdict: Verdict::ConfirmedFree }),
            second_check: Some(QuotaCheck { at_ms: 9_000, verdict: Verdict::ConfirmedFree }),
            settle_ms: 5_000,
        };
        change(&mut original, &mut new, &mut evidence);
        let evidence = TrashEvidence { original_now: Some(&original), replacement_now: Some(&new), ..evidence };
        gate(&evidence)
    }

    #[test]
    fn only_a_trashed_original_with_a_proven_copy_is_deleted_forever() {
        use TrashBlocker::*;
        let gate = |change: Change| {
            judge(may_delete_forever, |o, n, e| {
                o.trashed_at_ms = 5;
                change(o, n, e);
            })
        };
        assert_eq!(gate(|_, _, _| {}), Ok(()));
        let cases: [(Change, TrashBlocker); 14] = [
            (|_, _, e| e.authorized = false, NotAuthorized),
            (|o, _, _| o.trashed_at_ms = 0, OriginalChanged),
            (|o, _, _| o.media_key = "other".into(), OriginalChanged),
            (|o, _, _| o.size_bytes = 1, OriginalChanged),
            (|o, _, _| o.is_locked = true, OriginalChanged),
            (|_, n, _| n.trashed_at_ms = 5, ReplacementTrashed),
            (|_, n, _| n.media_key = "other".into(), IdentityAmbiguous),
            (|o, n, _| n.dedup_key = o.dedup_key.clone(), IdentityAmbiguous),
            (|_, n, _| n.size_bytes = 99, SizeMismatch),
            (|_, n, _| n.quota = QuotaState::Unknown, QuotaUnknown),
            (|_, n, _| n.quota = QuotaState::Charged(1), QuotaCharged),
            (|_, n, _| n.is_favorite = true, MetadataMissing),
            (|_, _, e| e.second_check = None, NotStabilized),
            (|_, _, e| e.deep_verified = false, ContentNotVerified),
        ];
        for (change, blocker) in cases {
            assert_eq!(gate(change), Err(blocker));
        }
    }

    #[test]
    fn complete_evidence_passes() {
        assert_eq!(gate(|_, _, _| {}), Ok(()));
    }

    #[test]
    fn every_missing_fact_blocks_the_trash() {
        use TrashBlocker::*;
        assert_eq!(gate(|_, _, e| e.authorized = false), Err(NotAuthorized));
        assert_eq!(gate(|_, n, _| n.quota = QuotaState::Unknown), Err(QuotaUnknown));
        assert_eq!(gate(|_, n, _| n.quota = QuotaState::Charged(1)), Err(QuotaCharged));
        assert_eq!(gate(|_, n, _| n.media_key = "old".into()), Err(ReplacementIsOriginal));
        assert_eq!(gate(|o, n, _| n.dedup_key = o.dedup_key.clone()), Err(IdentityAmbiguous));
        assert_eq!(gate(|_, n, _| n.media_key = "other".into()), Err(IdentityAmbiguous));
        assert_eq!(gate(|_, n, _| n.trashed_at_ms = 5), Err(ReplacementTrashed));
        assert_eq!(gate(|_, n, _| n.size_bytes = 99), Err(SizeMismatch));
        assert_eq!(gate(|_, _, e| e.deep_verified = false), Err(ContentNotVerified));
        assert_eq!(gate(|o, _, _| o.is_favorite = true), Err(MetadataMissing));
        assert_eq!(gate(|_, _, e| e.albums_restored = false), Err(MetadataMissing));
        // A place corrected by hand is not in the file.
        let place = |item: &mut MediaItem, at: f64| (item.latitude, item.longitude) = (Some(1.), Some(at));
        assert_eq!(gate(|o, _, _| place(o, 2.)), Err(MetadataMissing));
        assert_eq!(gate(|o, n, _| (place(o, 2.), place(n, 2.5)).0), Err(MetadataMissing));
        assert_eq!(gate(|o, n, _| (place(o, 2.), place(n, 2.0001)).0), Ok(()));
        assert_eq!(gate(|_, _, e| e.recoverable_copy_exists = false), Err(NoRecoverableCopy));
        assert_eq!(gate(|_, _, e| e.kept = false), Err(NotKept));
        assert_eq!(gate(|o, _, _| o.trashed_at_ms = 5), Err(OriginalChanged));
        assert_eq!(gate(|o, _, _| o.is_edited = true), Err(OriginalChanged));
    }

    #[test]
    fn two_separate_free_checks_are_required() {
        let check = |at_ms, verdict| Some(QuotaCheck { at_ms, verdict });
        let refused = Err(TrashBlocker::NotStabilized);
        assert_eq!(gate(|_, _, e| e.first_check = None), refused);
        assert_eq!(gate(|_, _, e| e.second_check = None), refused);
        assert_eq!(gate(|_, _, e| e.second_check = check(3_000, Verdict::ConfirmedFree)), refused);
        assert_eq!(gate(|_, _, e| e.second_check = check(9_000, Verdict::ConfirmedCharged(5))), refused);
        assert_eq!(gate(|_, _, e| e.first_check = check(1_000, Verdict::Unknown)), refused);
    }

    #[test]
    fn fewer_checks_still_ask_for_the_right_copy() {
        use TrashBlocker::*;
        for (checks, forever) in [(0, false), (0, true), (1, false), (1, true)] {
            let gate = |change: Change| {
                judge(if forever { may_delete_forever } else { may_trash_original }, |o, n, e| {
                    o.trashed_at_ms = if forever { 5 } else { 0 };
                    (e.checks, e.second_check) = (checks, None);
                    if checks == 0 {
                        (e.first_check, e.deep_verified) = (None, false);
                    }
                    change(o, n, e);
                })
            };
            assert_eq!(gate(|_, _, _| {}), Ok(()));
            let cases: [(Change, TrashBlocker); 9] = [
                (|_, _, e| e.authorized = false, NotAuthorized),
                (|_, n, _| n.trashed_at_ms = 5, ReplacementTrashed),
                (|_, n, _| n.media_key = "other".into(), IdentityAmbiguous),
                (|_, n, _| n.dedup_key = dedup_key_from_sha1(&[9; 20]), IdentityAmbiguous),
                (|_, n, _| n.size_bytes = 99, SizeMismatch),
                (|_, n, _| n.quota = QuotaState::Charged(1), QuotaCharged),
                (|_, n, _| n.is_favorite = true, MetadataMissing),
                (|_, _, e| e.recoverable_copy_exists = false, NoRecoverableCopy),
                (|_, _, e| e.kept = false, NotKept),
            ];
            for (change, blocker) in cases {
                assert_eq!(gate(change), Err(blocker), "{checks} checks, forever {forever}");
            }
            let unknown = if checks == 0 { Ok(()) } else { Err(QuotaUnknown) };
            assert_eq!(gate(|_, n, _| n.quota = QuotaState::Unknown), unknown);
        }
        assert_eq!(gate(|_, _, e| (e.checks, e.first_check) = (1, None)), Err(NotStabilized));
        assert_eq!(gate(|_, _, e| (e.checks, e.deep_verified) = (1, false)), Err(ContentNotVerified));
    }

    #[test]
    fn levels_say_what_they_do() {
        let mut options = RecoveryOptions::default();
        assert_eq!((options.level(), options.mark_copies), (RecoveryOptions::LEVELS, true));
        let expected = [(0, true), (0, false), (1, true), (1, false), (2, true), (2, false)];
        for (level, (checks, forever)) in (1..).zip(expected) {
            options.set_level(level);
            assert_eq!((options.level(), options.checks, options.delete_forever), (level, checks, forever));
            assert!(options.trash_authorized && options.deep_verify == (checks > 0));
        }
        for level in [7, 0, 200] {
            options.set_level(1);
            options.set_level(level);
            assert_eq!((options.level(), options.checks), (7, 2));
            assert!(!options.trash_authorized && !options.delete_forever);
        }
        // Stored before there was a choice.
        let mut old = serde_json::to_value(RecoveryOptions::default()).unwrap();
        old.as_object_mut().unwrap().remove("checks");
        assert_eq!(serde_json::from_value::<RecoveryOptions>(old).unwrap().checks, 2);
    }

    #[test]
    fn every_answer_about_a_replacement_has_its_own_verdict() {
        let row = item("new", 2, QuotaState::Free);
        let judge = |row: &MediaItem| judge_replacement(Some(row), &dedup_key_from_sha1(&[2; 20]), Some(100));
        assert_eq!(judge(&row), Verdict::ConfirmedFree);
        assert_eq!(judge(&MediaItem { quota: QuotaState::Charged(7), ..row.clone() }), Verdict::ConfirmedCharged(7));
        assert_eq!(judge(&MediaItem { quota: QuotaState::Unknown, ..row.clone() }), Verdict::Unknown);
        assert_eq!(judge(&MediaItem { trashed_at_ms: 1, ..row.clone() }), Verdict::Unavailable);
        assert_eq!(judge(&MediaItem { size_bytes: 1, ..row.clone() }), Verdict::Ambiguous);
        assert_eq!(judge(&item("new", 3, QuotaState::Free)), Verdict::Ambiguous);
        assert_eq!(judge_replacement(None, "x", Some(1)), Verdict::NotIndexed);
    }

    #[test]
    fn another_account_never_passes() {
        let other = AccountId::from_email("b@example.com");
        let account = AccountId::from_email("a@example.com");
        let reviewed = item("old", 1, QuotaState::Charged(100));
        let evidence = TrashEvidence {
            job_account: &account,
            client_account: &other,
            reviewed: &reviewed,
            original_now: Some(&reviewed),
            replacement_now: None,
            expected_new_key: None,
            expected_new_dedup: None,
            expected_new_size: None,
            compressed: false,
            deep_verified: false,
            albums_restored: true,
            recoverable_copy_exists: true,
            kept: true,
            authorized: true,
            checks: 0,
            first_check: None,
            second_check: None,
            settle_ms: 0,
        };
        assert_eq!(may_trash_original(&evidence), Err(TrashBlocker::WrongAccount));
    }

    #[test]
    fn trash_is_only_reachable_from_review() {
        use RecoveryState::*;
        for state in RecoveryState::ALL {
            // The last two re-enter it only to ask the server what happened.
            let allowed = matches!(state, ReadyForReview | TrashRequested | Failed | NeedsAttention);
            assert_eq!(state.can_become(RecoveryState::TrashRequested), allowed, "{state:?}");
        }
    }

    #[test]
    fn a_possible_trash_cannot_be_cancelled_or_restarted() {
        for state in RecoveryState::ALL.into_iter().filter(|s| s.trash_may_have_happened()) {
            assert!(!state.can_become(RecoveryState::Cancelled));
            assert!(!state.can_become(RecoveryState::Pending));
        }
    }

    #[test]
    fn stored_states_round_trip_and_garbage_needs_attention() {
        for state in RecoveryState::ALL {
            assert_eq!(RecoveryState::from_stored(state.as_str()), state);
        }
        assert_eq!(RecoveryState::from_stored("???"), RecoveryState::NeedsAttention);
    }

    #[test]
    fn a_copy_compressed_on_request_has_its_own_size_and_nothing_else() {
        let own = |_: &mut MediaItem, new: &mut MediaItem, e: &mut TrashEvidence<'_>| {
            (new.size_bytes, e.compressed) = (40, true);
        };
        assert_eq!(gate(own), Ok(()));
        assert_eq!(
            gate(|o, n, e| {
                own(o, n, e);
                e.deep_verified = false;
            }),
            Err(TrashBlocker::ContentNotVerified)
        );
        assert_eq!(gate(|_, new, _| new.size_bytes = 40), Err(TrashBlocker::SizeMismatch));
    }

    #[test]
    fn eligibility_fails_closed() {
        let good = item("k", 1, QuotaState::Charged(5));
        let private = Album { sharing: AlbumSharing::Private, ..Default::default() };
        let shared = Album { sharing: AlbumSharing::Shared, ..Default::default() };
        assert_eq!(eligibility(&good, &[Some(&private)]), Eligibility::Eligible);
        assert_eq!(eligibility(&good, &[Some(&shared)]), Eligibility::No(Ineligible::SharedAlbum));
        assert_eq!(eligibility(&good, &[None]), Eligibility::No(Ineligible::SharedAlbum));
        let unknown = MediaItem { quota: QuotaState::Unknown, ..good.clone() };
        assert_eq!(eligibility(&unknown, &[]), Eligibility::No(Ineligible::QuotaUnknown));
        let motion = MediaItem { is_motion: true, ..good.clone() };
        assert_eq!(eligibility(&motion, &[]), Eligibility::No(Ineligible::MotionPhoto));
        let unhashed = MediaItem { dedup_key: "AF1Qip".into(), ..good };
        assert_eq!(eligibility(&unhashed, &[]), Eligibility::No(Ineligible::NoContentHash));
    }
}
