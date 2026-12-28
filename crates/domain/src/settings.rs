use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// How uploads are declared to the server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageMode {
    /// Original quality, counts against storage.
    #[default]
    Original,
    /// Experimental: original quality, meant not to count against storage.
    /// The result is always read back from the server.
    OriginalUnmetered,
    /// Reduced quality chosen by the server.
    StorageSaver,
}

impl StorageMode {
    pub const ALL: [Self; 3] = [Self::Original, Self::OriginalUnmetered, Self::StorageSaver];

    pub fn expects_no_quota(self) -> bool {
        self == Self::OriginalUnmetered
    }
}

/// User choice for a number of parallel operations. There is no built-in maximum.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Concurrency {
    #[default]
    Automatic,
    Custom(u32),
    /// No configured ceiling; the engine still adapts to memory and the server.
    Unlimited,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpaceReserve {
    /// Scales with the disk.
    #[default]
    Automatic,
    Custom(u64),
}

impl SpaceReserve {
    /// Automatic keeps 5 % of the disk, between 1 and 20 GiB.
    pub fn bytes(self, disk_size: u64) -> u64 {
        match self {
            Self::Automatic => (disk_size / 20).clamp(1 << 30, 20 << 30),
            Self::Custom(bytes) => bytes,
        }
    }
}

/// `None` always means "no limit set by the user".
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TransferLimits {
    pub downloads: Concurrency,
    pub uploads: Concurrency,
    pub operations: Concurrency,
    pub download_bytes_per_s: Option<u64>,
    pub upload_bytes_per_s: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    System,
    English,
    BrazilianPortuguese,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
    Black,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputLayout {
    Flat,
    Year,
    #[default]
    YearMonth,
    Date,
    Album,
    Kind,
    Profile,
}

impl OutputLayout {
    pub const ALL: [Self; 7] = [Self::Flat, Self::Year, Self::YearMonth, Self::Date, Self::Album, Self::Kind, Self::Profile];
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GlobalSettings {
    pub language: Language,
    pub theme: ThemeChoice,
    pub limits: TransferLimits,
    /// Total temporary storage. `None`: bounded only by the free-space reserve.
    pub cache_limit_bytes: Option<u64>,
    /// Bytes of one recovery batch in flight. `None`: no batch limit.
    pub batch_limit_bytes: Option<u64>,
    /// Free disk space the engine never uses.
    pub free_space_reserve: SpaceReserve,
    /// Lets a file larger than the cache limit run alone.
    pub allow_oversized_alone: bool,
    pub cache_dir: Option<PathBuf>,
    /// Unlocks modes that rely on unconfirmed server behavior.
    pub experimental_enabled: bool,
    pub check_updates: bool,
    /// Seconds between the two quota checks of a replacement.
    pub settle_seconds: u32,
    /// How long a successful trial item is trusted.
    pub validation_minutes: u32,
    /// Closing the window keeps transfers running in the tray.
    pub close_to_tray: bool,
    pub notifications: bool,
    /// Starts nothing new while a laptop runs on battery.
    pub pause_on_battery: bool,
    pub proxy: Option<String>,
}

impl Default for GlobalSettings {
    fn default() -> Self {
        Self {
            language: Language::System,
            theme: ThemeChoice::System,
            limits: TransferLimits::default(),
            cache_limit_bytes: Some(10 << 30),
            batch_limit_bytes: None,
            free_space_reserve: SpaceReserve::Automatic,
            allow_oversized_alone: false,
            cache_dir: None,
            experimental_enabled: false,
            check_updates: false,
            settle_seconds: 120,
            validation_minutes: 360,
            close_to_tray: true,
            notifications: true,
            pause_on_battery: false,
            proxy: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountSettings {
    /// Replaces the global limits for this account.
    pub limits: Option<TransferLimits>,
    pub storage_mode: StorageMode,
    /// Set by the quota watchdog, with the reason, when uploads cost storage
    /// unexpectedly. Only the user clears it.
    pub unmetered_suspended: Option<String>,
    /// Set, with the reason, when recovery cannot be trusted on this account.
    pub recovery_suspended: Option<String>,
    /// Temporary storage of this account, within the global limit.
    pub cache_limit_bytes: Option<u64>,
}

/// Proof that one trial item really was stored without cost. It belongs to an
/// account and is dropped when anything it depended on changes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Validation {
    pub at_ms: i64,
    pub mode: StorageMode,
    pub mark_copies: bool,
    pub protocol_revision: u32,
    pub item: String,
}

impl Validation {
    pub fn covers(&self, now_ms: i64, max_age_ms: i64, mode: StorageMode, mark_copies: bool, protocol_revision: u32) -> bool {
        let age = now_ms - self.at_ms;
        // A clock that went backwards proves nothing either.
        (0..max_age_ms).contains(&age) && (self.mode, self.mark_copies, self.protocol_revision) == (mode, mark_copies, protocol_revision)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKinds {
    #[default]
    All,
    PhotosOnly,
    VideosOnly,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackupFilter {
    pub kinds: FileKinds,
    /// Lower-case, without the dot. Empty accepts every supported format.
    pub extensions: Vec<String>,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    pub modified_after_ms: Option<i64>,
    pub modified_before_ms: Option<i64>,
    /// Only folders below one of these are scanned. Empty accepts all.
    pub allow_dirs: Vec<PathBuf>,
    pub block_dirs: Vec<PathBuf>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Schedule {
    /// Runs only when asked.
    #[default]
    Manual,
    /// Uploads as files appear.
    Watch,
    EveryMinutes(u32),
    /// Minutes after local midnight.
    DailyAt(u16),
}

/// A folder backed up to one account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupRule {
    pub id: i64,
    pub account: crate::AccountId,
    pub folder: PathBuf,
    pub recursive: bool,
    pub album_per_folder: bool,
    pub filter: BackupFilter,
    pub schedule: Schedule,
    pub enabled: bool,
    pub last_run_ms: Option<i64>,
}

/// The text is not a size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidSize;

/// Parses "10 GB", "512kb", "1.5 MB" (binary units). Empty input is "no limit".
pub fn parse_bytes(text: &str) -> Result<Option<u64>, InvalidSize> {
    let text = text.trim().to_lowercase().replace(',', ".");
    if text.is_empty() {
        return Ok(None);
    }
    let split = text.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let number: f64 = number.parse().map_err(|_| InvalidSize)?;
    let scale = match unit.trim().trim_end_matches("/s") {
        "" | "b" => 1u64,
        "k" | "kb" | "kib" => 1 << 10,
        "m" | "mb" | "mib" => 1 << 20,
        "g" | "gb" | "gib" => 1 << 30,
        "t" | "tb" | "tib" => 1 << 40,
        _ => return Err(InvalidSize),
    };
    let bytes = number * scale as f64;
    if bytes < 1.0 || bytes > i64::MAX as f64 { Err(InvalidSize) } else { Ok(Some(bytes as u64)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sizes() {
        assert_eq!(parse_bytes("10 GB"), Ok(Some(10 << 30)));
        assert_eq!(parse_bytes("1,5 MB/s"), Ok(Some(1_572_864)));
        assert_eq!(parse_bytes(" "), Ok(None));
        assert_eq!(parse_bytes("0"), Err(InvalidSize));
        assert_eq!(parse_bytes("ten"), Err(InvalidSize));
    }

    #[test]
    fn large_custom_concurrency_is_kept() {
        let json = serde_json::to_string(&Concurrency::Custom(100_000)).unwrap();
        assert_eq!(serde_json::from_str::<Concurrency>(&json).unwrap(), Concurrency::Custom(100_000));
    }

    #[test]
    fn risky_behavior_is_off_by_default() {
        let settings = GlobalSettings::default();
        assert!(!settings.experimental_enabled && !settings.check_updates);
        assert_eq!(AccountSettings::default().storage_mode, StorageMode::Original);
    }

    #[test]
    fn a_validation_covers_only_what_was_tried() {
        let proof =
            Validation { at_ms: 1_000, mode: StorageMode::OriginalUnmetered, mark_copies: true, protocol_revision: 1, item: "a".into() };
        let covers = |now, mode, mark, revision| proof.covers(now, 500, mode, mark, revision);
        assert!(covers(1_200, StorageMode::OriginalUnmetered, true, 1));
        assert!(!covers(1_500, StorageMode::OriginalUnmetered, true, 1), "expired");
        assert!(!covers(900, StorageMode::OriginalUnmetered, true, 1), "clock went back");
        assert!(!covers(1_200, StorageMode::StorageSaver, true, 1));
        assert!(!covers(1_200, StorageMode::OriginalUnmetered, false, 1));
        assert!(!covers(1_200, StorageMode::OriginalUnmetered, true, 2));
    }

    #[test]
    fn the_automatic_reserve_scales() {
        assert_eq!(SpaceReserve::Automatic.bytes(8 << 30), 1 << 30);
        assert_eq!(SpaceReserve::Automatic.bytes(100 << 30), 5 << 30);
        assert_eq!(SpaceReserve::Automatic.bytes(4 << 40), 20 << 30);
        assert_eq!(SpaceReserve::Custom(0).bytes(4 << 40), 0);
    }
}
