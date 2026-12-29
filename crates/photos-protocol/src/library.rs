//! Library synchronization: field masks and page parsing.

use crate::Result;
use crate::mask::encode_library;
use crate::wire::Message;
use domain::{Album, AlbumSharing, MediaItem, MediaKind, Origin, QuotaState, dedup_key_from_sha1};
use serde_json::Value;
use std::sync::LazyLock;

static MASKS: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("../assets/library_masks.json")).expect("embedded masks are valid JSON"));

/// First call of a sync. An empty token asks for the whole library.
pub fn state_request(sync_token: &str) -> Vec<u8> {
    encode_library(&MASKS["get_library_state"], sync_token, "")
}

/// Next page of an initial sync.
pub fn initial_page_request(resume_token: &str) -> Vec<u8> {
    encode_library(&MASKS["get_library_page_init"], "", resume_token)
}

/// Next page of a delta sync.
pub fn delta_page_request(sync_token: &str, resume_token: &str) -> Vec<u8> {
    encode_library(&MASKS["get_library_page"], sync_token, resume_token)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LibraryPage {
    pub sync_token: String,
    pub resume_token: String,
    pub more_after_sync: bool,
    pub items: Vec<MediaItem>,
    pub albums: Vec<Album>,
    pub deleted_media_keys: Vec<String>,
    /// Entries whose known fields did not have the expected type. Any makes
    /// the resulting index incomplete.
    pub undecoded: usize,
}

pub fn parse_page(raw: &[u8]) -> Result<LibraryPage> {
    let mut page = LibraryPage::default();
    let Some(root) = Message::parse(raw)?.message(1)? else { return Ok(page) };
    page.resume_token = root.str(1)?.unwrap_or_default().to_owned();
    page.sync_token = root.str(6)?.unwrap_or_default().to_owned();
    page.more_after_sync = root.int(7)? == Some(2);
    for entry in root.repeated(2) {
        match entry.and_then(Message::parse).and_then(|message| parse_item(&message)) {
            Ok(Some(item)) => page.items.push(item),
            Ok(None) | Err(_) => page.undecoded += 1,
        }
    }
    for entry in root.repeated(3) {
        match entry.and_then(Message::parse).and_then(|message| parse_album(&message)) {
            Ok(Some(album)) => page.albums.push(album),
            Ok(None) | Err(_) => page.undecoded += 1,
        }
    }
    for entry in root.repeated(9) {
        match entry.and_then(Message::parse).and_then(|message| parse_deletion(&message)) {
            Ok(Some(key)) => page.deleted_media_keys.push(key),
            Ok(None) => {}
            Err(_) => page.undecoded += 1,
        }
    }
    Ok(page)
}

fn parse_deletion(entry: &Message<'_>) -> Result<Option<String>> {
    let Some(target) = entry.message(1)? else { return Ok(None) };
    if target.int(1)? != Some(1) {
        return Ok(None);
    }
    Ok(target.message(2)?.map(|key| key.str(1)).transpose()?.flatten().map(str::to_owned))
}

fn parse_album(entry: &Message<'_>) -> Result<Option<Album>> {
    let Some(album_key) = entry.str(1)?.filter(|key| !key.is_empty()) else { return Ok(None) };
    let info = entry.message(2)?.unwrap_or_default();
    let sharing = match info.message(14)?.map(|state| state.int(1)).transpose()?.flatten() {
        Some(1) => AlbumSharing::Private,
        Some(2) => AlbumSharing::Shared,
        _ => AlbumSharing::Unknown,
    };
    Ok(Some(Album {
        album_key: album_key.to_owned(),
        // What the entries of the album carry as their collection.
        collection_id: album_key.to_owned(),
        title: info.str(5)?.unwrap_or_default().to_owned(),
        total_items: info.int(7)?.unwrap_or_default(),
        sharing,
    }))
}

fn nested_int(message: &Message<'_>, field: u32, inner: u32) -> Result<Option<u64>> {
    Ok(message.message(field)?.map(|m| m.int(inner)).transpose()?.flatten())
}

fn small(value: Option<u64>) -> Option<u32> {
    value.and_then(|v| u32::try_from(v).ok())
}

fn parse_item(entry: &Message<'_>) -> Result<Option<MediaItem>> {
    let Some(media_key) = entry.str(1)?.filter(|key| !key.is_empty()) else { return Ok(None) };
    let info = entry.message(2)?.unwrap_or_default();
    let media = entry.message(5)?.unwrap_or_default();

    let mut dedup_key = info.message(21)?.map(|m| m.str(1)).transpose()?.flatten().unwrap_or_default().to_owned();
    if dedup_key.is_empty()
        && let Some(hash) = info.message(13)?.map(|m| m.bytes(1)).transpose()?.flatten()
        && let Ok(sha1) = <&[u8; 20]>::try_from(hash)
    {
        dedup_key = dedup_key_from_sha1(sha1);
    }
    if dedup_key.is_empty() {
        dedup_key = media_key.to_owned();
    }

    let mut is_canonical = true;
    for property in info.repeated(5) {
        is_canonical &= Message::parse(property?)?.int(1)? != Some(27);
    }

    // The accounting record names both the charge and the stored quality. A
    // zero is not written on the wire, so an absent charge inside a present
    // record is "no charge", while an absent record says nothing at all.
    let (quota, is_original_quality) = match info.message(35)? {
        None => (QuotaState::Unknown, false),
        Some(record) => {
            let quota = match record.int(2)? {
                None | Some(0) => QuotaState::Free,
                Some(bytes) => QuotaState::Charged(bytes),
            };
            (quota, record.int(3)? == Some(2))
        }
    };

    let mut item = MediaItem {
        media_key: media_key.to_owned(),
        dedup_key,
        is_canonical,
        collection_id: info.message(1)?.map(|m| m.str(1)).transpose()?.flatten().unwrap_or_default().to_owned(),
        file_name: info.str(4)?.filter(|name| !name.is_empty()).map_or_else(|| format!("{media_key}.bin"), str::to_owned),
        caption: info.str(3)?.filter(|text| !text.is_empty()).map(str::to_owned),
        kind: match media.int(1)? {
            Some(1) => MediaKind::Photo,
            Some(2) => MediaKind::Video,
            _ => MediaKind::Unknown,
        },
        size_bytes: info.int(10)?.unwrap_or_default(),
        quota,
        origin: match nested_int(&info, 30, 1)? {
            None | Some(1) => Origin::Own,
            Some(3) => Origin::Partner,
            Some(4) => Origin::Shared,
            Some(_) => Origin::Unknown,
        },
        taken_at_ms: info.int(7)?.unwrap_or_default() as i64,
        // In milliseconds, like the time itself.
        timezone_offset_s: info.int(8)?.unwrap_or_default() as i64 / 1000,
        uploaded_at_ms: info.int(9)?.unwrap_or_default() as i64,
        trashed_at_ms: nested_int(&info, 16, 3)?.unwrap_or_default() as i64,
        is_archived: nested_int(&info, 29, 1)? == Some(1),
        is_favorite: nested_int(&info, 31, 1)? == Some(1),
        is_locked: nested_int(&info, 39, 1)? == Some(1),
        is_original_quality,
        ..Default::default()
    };

    if let Some(photo) = media.message(2)? {
        item.is_edited = photo.has(4);
        if let Some(details) = photo.at(&[1, 9])? {
            item.width = small(details.int(1)?);
            item.height = small(details.int(2)?);
            if let Some(camera) = details.message(5)? {
                item.camera_make = camera.str(1)?.map(str::to_owned);
                item.camera_model = camera.str(2)?.map(str::to_owned);
            }
        }
    }
    if let Some(details) = media.at(&[3, 4])? {
        item.duration_ms = details.int(1)?.map(|v| v as i64);
        item.width = small(details.int(4)?);
        item.height = small(details.int(5)?);
    }
    item.is_motion = media.at(&[5, 2, 4])?.is_some();

    if let Some(point) = entry.at(&[17, 1])? {
        let degrees = |raw: Option<u64>| raw.map(|v| f64::from(v as u32 as i32) / 1e7);
        item.latitude = degrees(point.int(1)?);
        item.longitude = degrees(point.int(2)?);
    }
    Ok(Some(item))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mask::encode;
    use serde_json::json;

    fn page(entry: Value) -> LibraryPage {
        parse_page(&encode(&json!({"1": {"1": "resume", "6": "sync", "7": 2, "2": [entry]}}))).unwrap()
    }

    #[test]
    fn tokens_are_placed_in_the_request() {
        let raw = delta_page_request("SYNC", "RESUME");
        let root = Message::parse(&raw).unwrap().message(1).unwrap().unwrap();
        assert_eq!((root.str(4), root.str(6)), (Ok(Some("RESUME")), Ok(Some("SYNC"))));
        let raw = state_request("");
        assert_eq!(Message::parse(&raw).unwrap().message(1).unwrap().unwrap().str(6), Ok(Some("")));
    }

    #[test]
    fn parses_a_charged_photo() {
        let page = page(json!({
            "1": "KEY",
            "2": {"1": {"1": "COL"}, "3": "caption", "4": "a.jpg", "7": 1_700_000_000_000u64, "10": 123,
                  "21": {"1": "2jmj7l5rSw0yVb_vlWAYkK_YBwk"}, "29": {"1": 1}, "31": {"1": 1}, "35": {"2": 123, "3": 2}},
            "5": {"1": 1, "2": {"1": {"9": {"1": 40, "2": 30, "5": {"1": "Maker", "2": "Cam"}}}}},
        }));
        assert_eq!((page.sync_token.as_str(), page.resume_token.as_str(), page.more_after_sync), ("sync", "resume", true));
        let item = &page.items[0];
        assert_eq!(item.quota, QuotaState::Charged(123));
        assert!(item.is_canonical && item.is_archived && item.is_favorite && item.is_original_quality && !item.is_edited);
        assert_eq!((item.width, item.height, item.camera_model.as_deref()), (Some(40), Some(30), Some("Cam")));
        assert!(item.content_sha1().is_some());
        assert_eq!(item.caption.as_deref(), Some("caption"));
    }

    #[test]
    fn a_missing_accounting_record_is_unknown_not_free() {
        assert_eq!(page(json!({"1": "K", "2": {"4": "a"}})).items[0].quota, QuotaState::Unknown);
        assert_eq!(page(json!({"1": "K", "2": {"4": "a", "35": {"3": 2}}})).items[0].quota, QuotaState::Free);
    }

    #[test]
    fn album_entries_and_flags_are_told_apart() {
        let parsed = page(json!({"1": "K", "2": {"5": [{"1": 1}, {"1": 27}], "39": {"1": 1}, "16": {"3": 9}}, "5": {"2": {"4": {}}}}));
        let item = &parsed.items[0];
        assert!(!item.is_canonical && item.is_locked && item.is_trashed() && item.is_edited);
        // A flag container must not be read as a caption.
        assert_eq!(page(json!({"1": "K", "2": {"31": {"1": 1}}})).items[0].caption, None);
    }

    #[test]
    fn the_time_zone_comes_in_milliseconds() {
        let parsed = page(json!({"1": "K", "2": {"7": 1_788_404_197_000u64, "8": -10_800_000i64 as u64}}));
        assert_eq!((parsed.items[0].taken_at_ms, parsed.items[0].timezone_offset_s), (1_788_404_197_000, -10_800));
    }

    #[test]
    fn type_changes_are_counted_not_defaulted() {
        let parsed = page(json!({"1": "K", "2": {"35": {"2": "text"}}}));
        assert_eq!((parsed.items.len(), parsed.undecoded), (0, 1));
    }

    #[test]
    fn parses_albums_and_deletions() {
        let raw = encode(&json!({"1": {
            "3": [{"1": "ALB", "2": {"5": "Trip", "7": 3, "14": {"1": 1}}, "4": {"2": {"3": "COL"}}}, {"1": "ALB2", "2": {"5": "X"}}],
            "9": [{"1": {"1": 1, "2": {"1": "GONE"}}}, {"1": {"1": 4}}],
        }}));
        let parsed = parse_page(&raw).unwrap();
        assert_eq!(parsed.albums[0].sharing, AlbumSharing::Private);
        // As seen in two real libraries: entries carry the key of the album,
        // not the number in its record.
        let entry = page(json!({"1": "K", "2": {"1": {"1": "ALB"}, "5": {"1": 27}}}));
        assert_eq!(parsed.albums[0].collection_id, entry.items[0].collection_id);
        assert_eq!(parsed.albums[1].sharing, AlbumSharing::Unknown);
        assert_eq!(parsed.deleted_media_keys, ["GONE"]);
    }

    #[test]
    fn negative_coordinates() {
        let raw = [0x0a, 0x1a, 0x12, 0x18, 0x0a, 1, b'K', 0x8a, 0x01, 0x0c, 0x0a, 0x0a, 0x0d];
        let mut raw = raw.to_vec();
        raw.extend((-235_000_000i32).to_le_bytes());
        raw.push(0x15);
        raw.extend((-466_000_000i32).to_le_bytes());
        // Fix up the lengths for the hand-built entry.
        let entry = raw[4..].to_vec();
        let mut root = vec![0x12, entry.len() as u8];
        root.extend(entry);
        let mut full = vec![0x0a, root.len() as u8];
        full.extend(root);
        let item = &parse_page(&full).unwrap().items[0];
        assert_eq!((item.latitude, item.longitude), (Some(-23.5), Some(-46.6)));
    }
}
