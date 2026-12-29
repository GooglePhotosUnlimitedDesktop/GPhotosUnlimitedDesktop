//! Typed requests and responses.

use crate::endpoints::{ANDROID_API_VERSION, CLIENT_VERSION_CODE};
use crate::mask;
use crate::wire::{Message, Value};
use crate::{ProtocolError, Result};
use domain::StorageMode;
use prost::Message as _;
use serde_json::json;

/// The device a commit is attributed to. The server derives storage
/// accounting from it, which is why the result is always read back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceProfile {
    pub make: &'static str,
    pub model: &'static str,
    /// 3 keeps the original, 1 lets the server reduce it.
    pub storage_policy: i64,
}

impl DeviceProfile {
    pub fn for_mode(mode: StorageMode) -> Self {
        let (model, storage_policy) = match mode {
            StorageMode::Original => ("Pixel 8", 3),
            StorageMode::OriginalUnmetered => ("Pixel XL", 3),
            StorageMode::StorageSaver => ("Pixel 2", 1),
        };
        Self { make: "Google", model, storage_policy }
    }
}

#[derive(Clone, PartialEq, prost::Message)]
struct UploadTokenRequest {
    #[prost(int32, tag = "1")]
    f1: i32,
    #[prost(int32, tag = "2")]
    f2: i32,
    #[prost(int32, tag = "3")]
    f3: i32,
    #[prost(int32, tag = "4")]
    f4: i32,
    #[prost(int64, tag = "7")]
    size: i64,
}

#[derive(Clone, PartialEq, prost::Message)]
struct Timestamp {
    #[prost(int64, tag = "1")]
    seconds: i64,
    #[prost(int64, tag = "2")]
    nanoseconds: i64,
}

#[derive(Clone, PartialEq, prost::Message)]
struct Blueprint {
    #[prost(bytes = "vec", tag = "1")]
    upload_token: Vec<u8>,
    #[prost(string, tag = "2")]
    file_name: String,
    #[prost(bytes = "vec", tag = "3")]
    sha1: Vec<u8>,
    #[prost(message, optional, tag = "4")]
    modified: Option<Timestamp>,
    #[prost(int64, tag = "7")]
    storage_policy: i64,
    #[prost(int64, tag = "10")]
    upload_quality: i64,
}

#[derive(Clone, PartialEq, prost::Message)]
struct Device {
    #[prost(string, tag = "3")]
    model: String,
    #[prost(string, tag = "4")]
    make: String,
    #[prost(int64, tag = "5")]
    android_api_version: i64,
}

impl From<DeviceProfile> for Device {
    fn from(profile: DeviceProfile) -> Self {
        Self { model: profile.model.into(), make: profile.make.into(), android_api_version: ANDROID_API_VERSION.into() }
    }
}

#[derive(Clone, PartialEq, prost::Message)]
struct CreateMediaItems {
    #[prost(message, repeated, tag = "1")]
    items: Vec<Blueprint>,
    #[prost(message, optional, tag = "2")]
    device: Option<Device>,
    #[prost(bytes = "vec", tag = "3")]
    capabilities: Vec<u8>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct AddToAlbum {
    #[prost(string, repeated, tag = "1")]
    media_keys: Vec<String>,
    #[prost(string, tag = "2")]
    album_key: String,
    #[prost(message, optional, tag = "5")]
    kind: Option<IntBox>,
    #[prost(message, optional, tag = "6")]
    device: Option<Device>,
    #[prost(int64, tag = "7")]
    timestamp: i64,
}

#[derive(Clone, PartialEq, prost::Message)]
struct IntBox {
    #[prost(int64, tag = "1")]
    value: i64,
}

pub fn upload_token_request(size: u64) -> Vec<u8> {
    UploadTokenRequest { f1: 2, f2: 2, f3: 1, f4: 3, size: size as i64 }.encode_to_vec()
}

/// The upload's final answer, embedded unchanged in the commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadReceipt(Vec<u8>);

impl UploadReceipt {
    pub fn parse(raw: &[u8]) -> Result<Self> {
        let message = Message::parse(raw)?;
        if message.int(1)? != Some(2) {
            return Err(ProtocolError::Unsupported("upload receipt version"));
        }
        if message.bytes(2)?.is_none_or(<[u8]>::is_empty) {
            return Err(ProtocolError::Missing("upload receipt token"));
        }
        Ok(Self(raw.to_vec()))
    }
}

pub struct Commit<'a> {
    pub receipt: &'a UploadReceipt,
    pub file_name: &'a str,
    pub sha1: [u8; 20],
    pub modified_at_s: i64,
    pub device: DeviceProfile,
}

pub fn commit_request(commit: &Commit<'_>) -> Vec<u8> {
    CreateMediaItems {
        items: vec![Blueprint {
            upload_token: commit.receipt.0.clone(),
            file_name: commit.file_name.into(),
            sha1: commit.sha1.to_vec(),
            // The reference sends this constant next to the time.
            modified: Some(Timestamp { seconds: commit.modified_at_s, nanoseconds: 46_000_000 }),
            storage_policy: commit.device.storage_policy,
            upload_quality: 1,
        }],
        device: Some(commit.device.into()),
        capabilities: vec![1, 3],
    }
    .encode_to_vec()
}

/// Media key of the committed item. An accepted answer without one is an error.
pub fn parse_commit_response(raw: &[u8]) -> Result<String> {
    for item in Message::parse(raw)?.repeated(1) {
        if let Some(result) = Message::parse(item?)?.message(3)?
            && let Some(key) = result.str(1)?.filter(|key| !key.is_empty())
        {
            return Ok(key.to_owned());
        }
    }
    Err(ProtocolError::Missing("media key"))
}

pub fn find_by_hash_request(sha1: &[u8; 20]) -> Vec<u8> {
    let mut hash = vec![0x0a, 20];
    hash.extend_from_slice(sha1);
    let mut inner = vec![0x0a, hash.len() as u8];
    inner.extend(hash);
    inner.extend([0x12, 0]);
    let mut out = vec![0x0a, inner.len() as u8];
    out.extend(inner);
    out
}

pub fn parse_find_by_hash(raw: &[u8]) -> Result<Option<String>> {
    let key = match Message::parse(raw)?.at(&[1, 2, 2])? {
        Some(found) => found.str(1)?.filter(|key| !key.is_empty()).map(str::to_owned),
        None => None,
    };
    Ok(key)
}

pub fn create_album_request(title: &str, media_keys: &[String], now_s: i64) -> Vec<u8> {
    let device = DeviceProfile::for_mode(StorageMode::OriginalUnmetered);
    let keys: Vec<_> = media_keys.iter().map(|key| json!({"1": {"1": key}})).collect();
    mask::encode(&json!({
        "1": title, "2": now_s.max(0), "3": 1, "4": keys, "6": {}, "7": {"1": 3},
        "8": {"3": device.model, "4": device.make, "5": ANDROID_API_VERSION},
    }))
}

pub fn parse_create_album(raw: &[u8]) -> Result<String> {
    let created = Message::parse(raw)?.message(1)?.ok_or(ProtocolError::Missing("album"))?;
    created.str(1)?.filter(|key| !key.is_empty()).map(str::to_owned).ok_or(ProtocolError::Missing("album key"))
}

pub fn add_to_album_request(album_key: &str, media_keys: &[String], now_s: i64) -> Vec<u8> {
    AddToAlbum {
        media_keys: media_keys.to_vec(),
        album_key: album_key.into(),
        kind: Some(IntBox { value: 2 }),
        device: Some(DeviceProfile::for_mode(StorageMode::OriginalUnmetered).into()),
        timestamp: now_s,
    }
    .encode_to_vec()
}

pub fn trash_request(dedup_keys: &[String]) -> Vec<u8> {
    mask::encode(&json!({
        "2": 1, "3": dedup_keys, "4": 1,
        "8": {"4": {"2": {}, "3": {"1": {}}, "4": {}, "5": {"1": {}}}},
        "9": {"1": 5, "2": {"1": CLIENT_VERSION_CODE, "2": ANDROID_API_VERSION.to_string()}},
    }))
}

pub fn restore_request(dedup_keys: &[String]) -> Vec<u8> {
    mask::encode(&json!({
        "2": 3, "3": dedup_keys, "4": 2,
        "8": {"4": {"2": {}, "3": {"1": {}}}},
        "9": {"1": 5, "2": {"1": CLIENT_VERSION_CODE, "2": ANDROID_API_VERSION.to_string()}},
    }))
}

/// Deletes items that are in the trash, with no way back.
pub fn delete_forever_request(dedup_keys: &[String]) -> Vec<u8> {
    mask::encode(&json!({
        "2": 2, "3": dedup_keys, "4": 2,
        "8": {"4": {"2": {}, "3": {"1": {}}, "4": {}, "5": {"1": {}}}},
        "9": "",
    }))
}

pub fn set_caption_request(dedup_key: &str, caption: &str) -> Vec<u8> {
    mask::encode(&json!({"2": caption, "3": dedup_key}))
}

pub fn set_favorite_request(dedup_key: &str, favorite: bool) -> Vec<u8> {
    mask::encode(&json!({"1": {"2": dedup_key}, "2": {"1": if favorite { 1 } else { 2 }}, "3": {"1": {"19": {}}}}))
}

pub fn set_archived_request(dedup_keys: &[String], archived: bool) -> Vec<u8> {
    let action = if archived { 1 } else { 2 };
    let items: Vec<_> = dedup_keys.iter().map(|key| json!({"1": key, "2": {"1": action}})).collect();
    mask::encode(&json!({"1": items, "3": 1}))
}

pub fn download_request(media_key: &str) -> Vec<u8> {
    mask::encode(&json!({
        "1": {"1": {"1": media_key}},
        "2": {"1": {"7": {"2": {}}}, "5": {"2": {}, "3": {}, "5": {"1": {}, "3": 0}}},
    }))
}

/// Download addresses, most likely original first. Which one holds the
/// original is only proven by hashing what it serves.
pub fn parse_download_urls(raw: &[u8]) -> Result<Vec<String>> {
    let root = Message::parse(raw)?;
    let Some(files) = root.at(&[1, 5])? else { return Ok(Vec::new()) };
    let mut found: Vec<(u8, String)> = Vec::new();
    for (container, ranked) in [(2, [(6, 0), (5, 9)]), (3, [(6, 1), (5, 2)])] {
        let Some(group) = files.message(container)? else { continue };
        for (field, value) in group.fields() {
            let Value::Bytes(bytes) = value else { continue };
            let Some(url) = std::str::from_utf8(bytes).ok().filter(|text| text.starts_with("https://")) else { continue };
            let rank = ranked.iter().find(|(number, _)| number == field).map_or(5, |(_, rank)| *rank);
            found.push((rank, url.to_owned()));
        }
    }
    found.sort_by_key(|(rank, _)| *rank);
    let mut urls: Vec<String> = Vec::new();
    for (_, url) in found {
        if !urls.contains(&url) {
            urls.push(url);
        }
    }
    Ok(urls)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn receipt() -> UploadReceipt {
        UploadReceipt::parse(&[8, 2, 0x12, 3, 9, 9, 9]).unwrap()
    }

    #[test]
    fn commit_carries_mode_and_receipt() {
        let raw = commit_request(&Commit {
            receipt: &receipt(),
            file_name: "a.jpg",
            sha1: [7; 20],
            modified_at_s: 1_700_000_000,
            device: DeviceProfile::for_mode(StorageMode::OriginalUnmetered),
        });
        let message = Message::parse(&raw).unwrap();
        let item = message.message(1).unwrap().unwrap();
        assert_eq!(item.bytes(1), Ok(Some(&[8u8, 2, 0x12, 3, 9, 9, 9][..])));
        assert_eq!(item.str(2), Ok(Some("a.jpg")));
        assert_eq!(item.bytes(3), Ok(Some(&[7u8; 20][..])));
        assert_eq!(item.message(4).unwrap().unwrap().int(1), Ok(Some(1_700_000_000)));
        assert_eq!((item.int(7), item.int(10)), (Ok(Some(3)), Ok(Some(1))));
        let device = message.message(2).unwrap().unwrap();
        assert_eq!((device.str(3), device.int(5)), (Ok(Some("Pixel XL")), Ok(Some(28))));
        assert_eq!(message.bytes(3), Ok(Some(&[1u8, 3][..])));
    }

    #[test]
    fn receipts_of_an_unknown_version_are_rejected() {
        assert!(UploadReceipt::parse(&[8, 3, 0x12, 1, 9]).is_err());
        assert!(UploadReceipt::parse(&[8, 2]).is_err());
        assert!(UploadReceipt::parse(b"<html>").is_err());
    }

    #[test]
    fn accepted_commit_without_key_is_an_error() {
        assert_eq!(parse_commit_response(&[]), Err(ProtocolError::Missing("media key")));
        assert_eq!(parse_commit_response(&mask::encode(&json!({"1": {"3": {"1": "KEY"}}}))), Ok("KEY".into()));
    }

    #[test]
    fn hash_lookup_round_trip() {
        let message = find_by_hash_request(&[3; 20]);
        let hash = Message::parse(&message).unwrap().at(&[1, 1]).unwrap().unwrap();
        assert_eq!(hash.bytes(1), Ok(Some(&[3u8; 20][..])));
        assert_eq!(parse_find_by_hash(&[]), Ok(None));
        assert_eq!(parse_find_by_hash(&mask::encode(&json!({"1": {"2": {"2": {"1": "K"}}}}))), Ok(Some("K".into())));
    }

    #[test]
    fn trash_requests_differ_in_the_action() {
        let keys = vec!["a".to_owned(), "b".to_owned()];
        let (trash, restore) = (trash_request(&keys), restore_request(&keys));
        let (trash, restore) = (Message::parse(&trash).unwrap(), Message::parse(&restore).unwrap());
        assert_eq!((trash.int(2), restore.int(2)), (Ok(Some(1)), Ok(Some(3))));
        assert_eq!(trash.repeated(3).count(), 2);
        // The exact bytes of the reference client, since nothing undoes it.
        let deletion = [
            0x10, 2, 0x1a, 1, b'a', 0x1a, 1, b'b', 0x20, 2, 0x42, 14, 0x22, 12, 0x12, 0, 0x1a, 2, 0x0a, 0, 0x22, 0, 0x2a, 2, 0x0a, 0, 0x4a,
            0,
        ];
        assert_eq!(delete_forever_request(&keys), deletion);
    }

    #[test]
    fn original_comes_before_edited_download() {
        let raw = mask::encode(&json!({"1": {"5": {
            "2": {"5": "https://e.googleusercontent.com", "6": "https://o.googleusercontent.com"},
            "3": {"5": "https://v.googlevideo.com"},
        }}}));
        let urls = parse_download_urls(&raw).unwrap();
        assert_eq!(urls, ["https://o.googleusercontent.com", "https://v.googlevideo.com", "https://e.googleusercontent.com"]);
        assert!(parse_download_urls(&[]).unwrap().is_empty());
    }
}
