use crate::format::kind_from_extension;
use domain::{BackupFilter, FileKinds, MediaKind};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use walkdir::WalkDir;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScannedFile {
    pub path: PathBuf,
    pub size: u64,
    pub modified_at_ms: i64,
    pub kind: MediaKind,
}

/// Everything one look at a folder found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scan {
    pub files: Vec<ScannedFile>,
    /// Entries that could not be read.
    pub unreadable: usize,
    /// Files whose format is not a photo or video.
    pub unsupported: usize,
    /// Media left out by the filter.
    pub filtered: usize,
    pub excluded_folders: Vec<PathBuf>,
}

/// Files that were written to very recently are probably still being copied.
pub fn is_stable(modified_at_ms: i64, quiet_for: Duration) -> bool {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    now.saturating_sub(Duration::from_millis(modified_at_ms.max(0) as u64)) >= quiet_for || modified_at_ms > now.as_millis() as i64 + 60_000
}

fn accepts(filter: &BackupFilter, file: &ScannedFile) -> bool {
    let kind = match filter.kinds {
        FileKinds::All => file.kind != MediaKind::Unknown,
        FileKinds::PhotosOnly => file.kind == MediaKind::Photo,
        FileKinds::VideosOnly => file.kind == MediaKind::Video,
    };
    let extension = file.path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    kind && (filter.extensions.is_empty() || filter.extensions.contains(&extension))
        && file.size > 0
        && filter.min_size.is_none_or(|min| file.size >= min)
        && filter.max_size.is_none_or(|max| file.size <= max)
        && filter.modified_after_ms.is_none_or(|after| file.modified_at_ms >= after)
        && filter.modified_before_ms.is_none_or(|before| file.modified_at_ms <= before)
        && (filter.allow_dirs.is_empty() || filter.allow_dirs.iter().any(|dir| file.path.starts_with(dir)))
}

/// Media files below `root`. Links are not followed, so a loop or a link out of the folder cannot
/// widen what is backed up.
pub fn scan(root: &Path, recursive: bool, filter: &BackupFilter, mut keep_going: impl FnMut() -> bool) -> Scan {
    let depth = if recursive { usize::MAX } else { 1 };
    let mut found = Scan::default();
    let mut excluded = Vec::new();
    let walk = WalkDir::new(root).max_depth(depth).follow_links(false).into_iter();
    for entry in walk.filter_entry(|entry| {
        let blocked = filter.block_dirs.iter().any(|dir| entry.path().starts_with(dir));
        if blocked {
            excluded.push(entry.path().to_owned());
        }
        !blocked
    }) {
        if !keep_going() {
            break;
        }
        let Ok(entry) = entry else {
            found.unreadable += 1;
            continue;
        };
        let kind = kind_from_extension(entry.path());
        if !entry.file_type().is_file() {
            continue;
        }
        if kind == MediaKind::Unknown {
            found.unsupported += 1;
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            found.unreadable += 1;
            continue;
        };
        let modified = metadata.modified().ok().and_then(|time| time.duration_since(UNIX_EPOCH).ok()).unwrap_or_default();
        let file = ScannedFile { path: entry.into_path(), size: metadata.len(), modified_at_ms: modified.as_millis() as i64, kind };
        if accepts(filter, &file) {
            found.files.push(file);
        } else {
            found.filtered += 1;
        }
    }
    found.excluded_folders = excluded;
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_apply() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for name in ["a.jpg", "b.txt", "c.mp4", "sub/d.png", "skip/e.jpg"] {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"x").unwrap();
        }
        std::fs::write(root.join("empty.jpg"), b"").unwrap();
        let count = |recursive, filter: BackupFilter| scan(root, recursive, &filter, || true).files.len();
        assert_eq!(count(true, BackupFilter::default()), 4);
        assert_eq!(count(false, BackupFilter::default()), 2);
        assert_eq!(count(true, BackupFilter { block_dirs: vec![root.join("skip")], ..Default::default() }), 3);
        let blocked = scan(root, true, &BackupFilter { block_dirs: vec![root.join("skip")], ..Default::default() }, || true);
        assert_eq!((blocked.unsupported, blocked.filtered, blocked.excluded_folders), (1, 1, vec![root.join("skip")]));
        assert_eq!(count(true, BackupFilter { allow_dirs: vec![root.join("sub")], ..Default::default() }), 1);
        assert_eq!(count(true, BackupFilter { kinds: FileKinds::VideosOnly, ..Default::default() }), 1);
        assert_eq!(count(true, BackupFilter { extensions: vec!["png".into()], ..Default::default() }), 1);
        assert_eq!(count(true, BackupFilter { min_size: Some(2), ..Default::default() }), 0);
    }
}
