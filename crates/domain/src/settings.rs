use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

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
    Spanish,
    French,
    German,
    Indonesian,
    Russian,
    Hindi,
    SimplifiedChinese,
    Japanese,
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

/// What is heard when something happens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sound {
    Off,
    Chime,
    Bell,
    Marimba,
    Drop,
    Fanfare,
    Alert,
}

impl Sound {
    pub const ALL: [Self; 7] = [Self::Off, Self::Chime, Self::Bell, Self::Marimba, Self::Drop, Self::Fanfare, Self::Alert];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Chime => "chime",
            Self::Bell => "bell",
            Self::Marimba => "marimba",
            Self::Drop => "drop",
            Self::Fanfare => "fanfare",
            Self::Alert => "alert",
        }
    }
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
    /// Offers the modes that rely on unconfirmed server behavior. It does not
    /// choose one: accounts still start with `StorageMode::Original`.
    pub experimental_enabled: bool,
    /// Looks for a newer version at the start and once a day.
    pub auto_check_updates: bool,
    /// Seconds between the two quota checks of a replacement.
    pub settle_seconds: u32,
    /// How long a successful trial item is trusted.
    pub validation_minutes: u32,
    /// Closing the window keeps transfers running in the tray.
    pub close_to_tray: bool,
    pub notifications: bool,
    /// When nothing is left to transfer.
    pub sound_finished: Sound,
    /// When one item is done and others follow.
    pub sound_item: Sound,
    /// When something needs the user.
    pub sound_attention: Sound,
    /// Keeps the computer from falling asleep while something is transferred.
    pub keep_awake: bool,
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
            experimental_enabled: true,
            auto_check_updates: true,
            settle_seconds: 120,
            validation_minutes: 360,
            close_to_tray: true,
            notifications: true,
            sound_finished: Sound::Chime,
            sound_item: Sound::Off,
            sound_attention: Sound::Alert,
            keep_awake: false,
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
    /// Recoveries in a row that went wrong. One that goes well ends the row.
    pub recovery_doubts: u32,
    /// Copies that were charged after everything had been confirmed.
    pub late_charges: u32,
    /// Temporary storage of this account, within the global limit.
    pub cache_limit_bytes: Option<u64>,
    /// Where recovery keeps every original, if the user wants that.
    pub keep_originals_in: Option<PathBuf>,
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

/// Uploads one file at a time in this order, so each one arrives after the
/// one before it. Without an order, files go in parallel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UploadOrder {
    /// By folder and name, with numbers in their natural order.
    Name,
    /// By the date the file was last changed.
    OldestFirst,
}

/// The album an uploaded file goes to. Albums are created when missing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlbumChoice {
    #[default]
    None,
    /// Named after the file's folder.
    Folder,
    /// Named after the whole way from the chosen folder, such as
    /// "Trip / Day 1", because the service has no albums inside albums.
    Path,
    /// One album for everything.
    Named(String),
}

impl AlbumChoice {
    /// `root` is the folder the user chose.
    pub fn title(&self, file: &Path, root: &Path) -> Option<String> {
        let name = |path: &Path| path.file_name().map(|name| name.to_string_lossy().into_owned());
        let title = match self {
            Self::None => None,
            Self::Folder => file.parent().and_then(name),
            Self::Path => {
                let below = file.parent()?.strip_prefix(root).ok();
                let below = below.into_iter().flat_map(|path| path.iter().map(|part| part.to_string_lossy().into_owned()));
                let first = if file.starts_with(root) && file != root { name(root) } else { file.parent().and_then(name) };
                Some(first.into_iter().chain(below).collect::<Vec<_>>().join(" / "))
            }
            Self::Named(title) => Some(title.trim().to_owned()),
        };
        title.filter(|title| !title.is_empty())
    }
}

/// A folder backed up to one account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupRule {
    pub id: i64,
    pub account: crate::AccountId,
    pub folder: PathBuf,
    pub recursive: bool,
    #[serde(default)]
    pub album: AlbumChoice,
    #[serde(default)]
    pub order: Option<UploadOrder>,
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
    fn experimental_modes_are_offered_but_not_chosen_by_default() {
        let settings = GlobalSettings::default();
        assert!(settings.experimental_enabled && settings.auto_check_updates);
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

    #[test]
    fn albums_are_named_after_folders() {
        let title = |choice: AlbumChoice, file: &str, root: &str| choice.title(Path::new(file), Path::new(root));
        assert_eq!(title(AlbumChoice::None, "p/Trip/1.jpg", "p/Trip"), None);
        assert_eq!(title(AlbumChoice::Folder, "p/Trip/Day 1/1.jpg", "p/Trip").unwrap(), "Day 1");
        assert_eq!(title(AlbumChoice::Path, "p/Trip/Day 1/1.jpg", "p/Trip").unwrap(), "Trip / Day 1");
        assert_eq!(title(AlbumChoice::Path, "p/Trip/1.jpg", "p/Trip").unwrap(), "Trip");
        // A single file was chosen, not a folder.
        assert_eq!(title(AlbumChoice::Path, "p/Trip/1.jpg", "p/Trip/1.jpg").unwrap(), "Trip");
        assert_eq!(title(AlbumChoice::Named("  ".into()), "p/1.jpg", "p"), None);
        assert_eq!(title(AlbumChoice::Named(" Best ".into()), "p/1.jpg", "p").unwrap(), "Best");
    }
}
