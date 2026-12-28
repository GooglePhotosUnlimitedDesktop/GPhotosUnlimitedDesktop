use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    Photo,
    Video,
    #[default]
    Unknown,
}

impl MediaKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Photo => "photo",
            Self::Video => "video",
            Self::Unknown => "unknown",
        }
    }

    pub fn from_stored(value: &str) -> Self {
        match value {
            "photo" => Self::Photo,
            "video" => Self::Video,
            _ => Self::Unknown,
        }
    }
}

/// What the server said an item costs. "Did not say" is a separate answer
/// and is never treated as zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuotaState {
    #[default]
    Unknown,
    Free,
    Charged(u64),
}

impl QuotaState {
    pub fn charged_bytes(self) -> u64 {
        match self {
            Self::Charged(bytes) => bytes,
            Self::Free | Self::Unknown => 0,
        }
    }

    /// Database encoding: `NULL` is unknown.
    pub fn to_stored(self) -> Option<i64> {
        match self {
            Self::Unknown => None,
            Self::Free => Some(0),
            Self::Charged(bytes) => Some(i64::try_from(bytes).unwrap_or(i64::MAX)),
        }
    }

    pub fn from_stored(value: Option<i64>) -> Self {
        match value {
            Some(0) => Self::Free,
            Some(bytes) if bytes > 0 => Self::Charged(bytes as u64),
            _ => Self::Unknown,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Own,
    Partner,
    Shared,
    #[default]
    Unknown,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Own => "own",
            Self::Partner => "partner",
            Self::Shared => "shared",
            Self::Unknown => "unknown",
        }
    }

    pub fn from_stored(value: &str) -> Self {
        match value {
            "own" => Self::Own,
            "partner" => Self::Partner,
            "shared" => Self::Shared,
            _ => Self::Unknown,
        }
    }
}

/// One row of the remote library, as last reported by the server.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MediaItem {
    pub media_key: String,
    pub dedup_key: String,
    /// False for rows that only represent membership of an album.
    pub is_canonical: bool,
    pub collection_id: String,
    pub file_name: String,
    pub caption: Option<String>,
    pub kind: MediaKind,
    pub size_bytes: u64,
    pub quota: QuotaState,
    pub origin: Origin,
    pub taken_at_ms: i64,
    pub timezone_offset_s: i64,
    pub uploaded_at_ms: i64,
    pub trashed_at_ms: i64,
    pub is_archived: bool,
    pub is_favorite: bool,
    pub is_locked: bool,
    pub is_edited: bool,
    /// Live or motion photo: the still download does not carry the clip.
    pub is_motion: bool,
    pub is_original_quality: bool,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub duration_ms: Option<i64>,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub camera_make: Option<String>,
    pub camera_model: Option<String>,
}

impl MediaItem {
    pub fn is_trashed(&self) -> bool {
        self.trashed_at_ms > 0
    }

    /// SHA-1 of the original bytes, when the server's key is a content hash.
    pub fn content_sha1(&self) -> Option<[u8; 20]> {
        sha1_from_dedup_key(&self.dedup_key)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlbumSharing {
    Private,
    Shared,
    /// The album record did not say. Treated like shared wherever it matters.
    #[default]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Album {
    /// Key accepted by the album write calls.
    pub album_key: String,
    /// Identifier carried by the album's membership rows.
    pub collection_id: String,
    pub title: String,
    pub total_items: u64,
    pub sharing: AlbumSharing,
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// The server's deduplication key: URL-safe base64 of the SHA-1, unpadded.
pub fn dedup_key_from_sha1(sha1: &[u8; 20]) -> String {
    let mut out = String::with_capacity(27);
    for chunk in sha1.chunks(3) {
        let word = u32::from(chunk[0]) << 16 | u32::from(*chunk.get(1).unwrap_or(&0)) << 8 | u32::from(*chunk.get(2).unwrap_or(&0));
        for index in 0..=chunk.len() {
            out.push(ALPHABET[(word >> (18 - 6 * index) & 63) as usize] as char);
        }
    }
    out
}

/// Inverse of [`dedup_key_from_sha1`]. `None` when the key is not a content hash.
pub fn sha1_from_dedup_key(key: &str) -> Option<[u8; 20]> {
    if key.len() != 27 {
        return None;
    }
    let mut out = [0u8; 20];
    let (mut bits, mut count, mut written) = (0u32, 0u32, 0usize);
    for byte in key.bytes() {
        let value = ALPHABET.iter().position(|c| *c == byte)? as u32;
        bits = bits << 6 | value;
        count += 6;
        if count >= 8 && written < 20 {
            count -= 8;
            out[written] = (bits >> count) as u8;
            written += 1;
            bits &= (1 << count) - 1;
        }
    }
    (written == 20 && bits == 0).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedup_key_round_trips() {
        for seed in 0..=255u8 {
            let sha1: [u8; 20] = std::array::from_fn(|i| seed.wrapping_mul(31).wrapping_add(i as u8 * 7));
            let key = dedup_key_from_sha1(&sha1);
            assert_eq!(key.len(), 27);
            assert_eq!(sha1_from_dedup_key(&key), Some(sha1));
        }
    }

    #[test]
    fn known_dedup_key() {
        // SHA-1 of the empty input, base64 "2jmj7l5rSw0yVb/vlWAYkK/YBwk=".
        let sha1 = [0xda, 0x39, 0xa3, 0xee, 0x5e, 0x6b, 0x4b, 0x0d, 0x32, 0x55, 0xbf, 0xef, 0x95, 0x60, 0x18, 0x90, 0xaf, 0xd8, 0x07, 0x09];
        assert_eq!(dedup_key_from_sha1(&sha1), "2jmj7l5rSw0yVb_vlWAYkK_YBwk");
    }

    #[test]
    fn media_keys_are_not_mistaken_for_hashes() {
        assert_eq!(sha1_from_dedup_key("AF1QipNotAHashButAMediaKeyOfSomeLength"), None);
        assert_eq!(sha1_from_dedup_key(""), None);
    }

    #[test]
    fn unknown_quota_survives_storage_and_is_not_free() {
        for state in [QuotaState::Unknown, QuotaState::Free, QuotaState::Charged(42)] {
            assert_eq!(QuotaState::from_stored(state.to_stored()), state);
        }
        assert_ne!(QuotaState::from_stored(None), QuotaState::Free);
        assert_eq!(QuotaState::from_stored(Some(-1)), QuotaState::Unknown);
    }
}
