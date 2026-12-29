use chrono::{DateTime, Datelike as _};
use domain::{FOLDER_SEPARATOR, MediaItem, MediaKind, OutputLayout};
use std::fs::OpenOptions;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

const RESERVED: &[&str] = &["con", "prn", "aux", "nul", "conin$", "conout$"];

/// Turns a remote name into one safe path component on every platform. The
/// result can never leave its folder.
pub fn safe_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .collect();
    let cleaned = cleaned.trim().trim_end_matches(['.', ' ']);
    let cleaned = if cleaned.is_empty() { "unnamed" } else { cleaned };
    let stem = cleaned.split('.').next().unwrap_or_default().trim_end().to_ascii_lowercase();
    let numbered = (stem.starts_with("com") || stem.starts_with("lpt")) && stem.chars().count() == 4;
    let mut out = if RESERVED.contains(&stem.as_str()) || numbered { format!("_{cleaned}") } else { cleaned.to_owned() };
    // Leaves room for " (123)" and ".part" below the 255-byte limit.
    if out.len() > 200 {
        let extension = Path::new(&out).extension().and_then(|e| e.to_str()).filter(|e| e.len() <= 10).map(|e| format!(".{e}"));
        let extension = extension.unwrap_or_default();
        let mut end = 200 - extension.len();
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out = format!("{}{extension}", out[..end].trim_end_matches(['.', ' ']));
    }
    out
}

/// Folder for a downloaded item, below `root`.
pub fn output_folder(root: &Path, layout: OutputLayout, item: &MediaItem, album: Option<&str>, profile: &str) -> PathBuf {
    let local_ms = item.taken_at_ms.saturating_add(item.timezone_offset_s.saturating_mul(1000));
    let date = DateTime::from_timestamp_millis(local_ms).filter(|_| item.taken_at_ms != 0);
    let dated = |format: &str| date.map_or("undated".to_owned(), |date| date.format(format).to_string());
    match layout {
        OutputLayout::Flat => root.to_owned(),
        OutputLayout::Year => root.join(date.map_or("undated".into(), |date| date.year().to_string())),
        OutputLayout::YearMonth => root.join(dated("%Y")).join(dated("%m")),
        OutputLayout::Date => root.join(dated("%Y-%m-%d")),
        // "Course / CSS" becomes a folder inside a folder again.
        OutputLayout::Album => root.join(album.unwrap_or("No album").split(FOLDER_SEPARATOR).map(safe_file_name).collect::<PathBuf>()),
        OutputLayout::Kind => root.join(match item.kind {
            MediaKind::Photo => "Photos",
            MediaKind::Video => "Videos",
            MediaKind::Unknown => "Other",
        }),
        OutputLayout::Profile => root.join(safe_file_name(profile)),
    }
}

/// Reserves `name`, or `name (2)`, … by creating an empty file, so parallel
/// downloads never choose the same path and nothing is overwritten.
pub fn claim_unique_path(folder: &Path, name: &str) -> io::Result<PathBuf> {
    let path = Path::new(name);
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let extension = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    for number in 1.. {
        let candidate = folder.join(if number == 1 { name.to_owned() } else { format!("{stem} ({number}){extension}") });
        match OpenOptions::new().write(true).create_new(true).open(&candidate) {
            Ok(_) => return Ok(candidate),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    unreachable!("the loop only ends by returning")
}

pub fn set_modified(path: &Path, at_ms: i64) -> io::Result<()> {
    let distance = Duration::from_millis(at_ms.unsigned_abs());
    let time = if at_ms < 0 { UNIX_EPOCH.checked_sub(distance) } else { UNIX_EPOCH.checked_add(distance) };
    OpenOptions::new().write(true).open(path)?.set_modified(time.ok_or(io::ErrorKind::InvalidInput)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_never_leave_the_folder() {
        for name in ["../../etc/passwd", "..", "C:\\x", "a/b", "nul.txt", "COM1.jpg", "x. ", "", "\0", "~"] {
            let safe = safe_file_name(name);
            let path = Path::new(&safe);
            assert_eq!(path.components().count(), 1, "{name} -> {safe}");
            assert!(matches!(path.components().next(), Some(std::path::Component::Normal(_))), "{name} -> {safe}");
        }
        assert_eq!(safe_file_name("nul.txt"), "_nul.txt");
        assert_eq!(safe_file_name("compass.jpg"), "compass.jpg");
        let long = safe_file_name(&format!("{}.jpg", "ã".repeat(300)));
        assert!(long.len() <= 200 && long.ends_with(".jpg"));
    }

    #[test]
    fn layouts_and_unique_names() {
        let item = MediaItem { taken_at_ms: 1_704_067_200_000, timezone_offset_s: -10_800, ..Default::default() };
        let folder = |layout| output_folder(Path::new("r"), layout, &item, Some("a/b"), "me");
        assert_eq!(folder(OutputLayout::YearMonth), Path::new("r").join("2023").join("12"));
        assert_eq!(folder(OutputLayout::Album), Path::new("r").join("a_b"));
        let nested = |album| output_folder(Path::new("r"), OutputLayout::Album, &item, Some(album), "me");
        assert_eq!(nested("Course / CSS"), Path::new("r").join("Course").join("CSS"));
        assert_eq!(nested(".. / .. / C:\\x"), Path::new("r").join("unnamed").join("unnamed").join("C__x"));
        let dir = tempfile::tempdir().unwrap();
        claim_unique_path(dir.path(), "a.jpg").unwrap();
        assert_eq!(claim_unique_path(dir.path(), "a.jpg").unwrap(), dir.path().join("a (2).jpg"));
    }
}
