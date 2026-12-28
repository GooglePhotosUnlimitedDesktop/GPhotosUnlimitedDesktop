//! The order in which files are uploaded, for those who care about it.

use crate::scan::ScannedFile;
use domain::UploadOrder;
use std::cmp::Ordering;
use std::path::Path;

/// Compares names the way people number them: "2" before "10", "01" next to
/// "1", and without regard to case.
fn natural(a: &str, b: &str) -> Ordering {
    let (mut left, mut right) = (a, b);
    loop {
        let (Some(x), Some(y)) = (left.chars().next(), right.chars().next()) else {
            return left.len().cmp(&right.len()).then_with(|| a.cmp(b));
        };
        let step = if x.is_ascii_digit() && y.is_ascii_digit() {
            let number = |text: &str| text.len() - text.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            let (m, n) = (left.split_at(number(left)), right.split_at(number(right)));
            (left, right) = (m.1, n.1);
            let (m, n) = (m.0.trim_start_matches('0'), n.0.trim_start_matches('0'));
            // Without leading zeros the longer number is the larger one.
            m.len().cmp(&n.len()).then_with(|| m.cmp(n))
        } else {
            (left, right) = (&left[x.len_utf8()..], &right[y.len_utf8()..]);
            x.to_lowercase().cmp(y.to_lowercase())
        };
        if step != Ordering::Equal {
            return step;
        }
    }
}

/// Folder by folder; the files of a folder come before those of its subfolders.
fn by_path(a: &Path, b: &Path) -> Ordering {
    let parts = |path: &Path| {
        path.parent().into_iter().flat_map(Path::components).map(|part| part.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>()
    };
    let (left, right) = (parts(a), parts(b));
    let folders = left.iter().zip(&right).map(|(x, y)| natural(x, y)).find(|step| *step != Ordering::Equal);
    let name = |path: &Path| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    folders.unwrap_or_else(|| left.len().cmp(&right.len())).then_with(|| natural(&name(a), &name(b)))
}

pub fn sort_files(files: &mut [ScannedFile], order: UploadOrder) {
    files.sort_by(|a, b| match order {
        UploadOrder::Name => by_path(&a.path, &b.path),
        UploadOrder::OldestFirst => a.modified_at_ms.cmp(&b.modified_at_ms).then_with(|| by_path(&a.path, &b.path)),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use domain::MediaKind;

    fn sorted(names: &[(&str, i64)], order: UploadOrder) -> Vec<String> {
        let file = |(name, at): &(&str, i64)| ScannedFile { path: name.into(), size: 1, modified_at_ms: *at, kind: MediaKind::Video };
        let mut files: Vec<_> = names.iter().map(file).collect();
        sort_files(&mut files, order);
        files.iter().map(|file| file.path.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn numbers_count_as_numbers() {
        let names = [("v/10.mp4", 1), ("v/Video 2.mp4", 2), ("v/01.mp4", 9), ("v/video 1.mp4", 4), ("v/2.mp4", 5), ("v/día 3.mp4", 6)];
        assert_eq!(sorted(&names, UploadOrder::Name), ["v/01.mp4", "v/2.mp4", "v/10.mp4", "v/día 3.mp4", "v/video 1.mp4", "v/Video 2.mp4"]);
        assert_eq!(sorted(&names, UploadOrder::OldestFirst)[..2], ["v/10.mp4", "v/Video 2.mp4"]);
    }

    #[test]
    fn folders_stay_together() {
        let names = [("c/Part 10/1.mp4", 0), ("c/Part 2/2.mp4", 0), ("c/9.mp4", 0), ("c/Part 2/1.mp4", 0)];
        assert_eq!(sorted(&names, UploadOrder::Name), ["c/9.mp4", "c/Part 2/1.mp4", "c/Part 2/2.mp4", "c/Part 10/1.mp4"]);
    }

    #[test]
    fn the_order_is_total() {
        let names = ["1", "01", "001", "a1", "A1", "a01", "", "a", "é", "99999999999999999999999", "9"];
        for a in names {
            assert_eq!(natural(a, a), Ordering::Equal);
            for b in names {
                assert_eq!(natural(a, b), natural(b, a).reverse(), "{a} {b}");
                for c in names {
                    if natural(a, b).is_lt() && natural(b, c).is_lt() {
                        assert!(natural(a, c).is_lt(), "{a} {b} {c}");
                    }
                }
            }
        }
    }
}
