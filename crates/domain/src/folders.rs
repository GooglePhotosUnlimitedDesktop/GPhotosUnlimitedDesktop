//! Albums as folders inside folders. The service has no such thing, so the way
//! from the first folder is in the title: "Course / CSS / Layout".

use crate::Album;
use std::cmp::Ordering;
use std::collections::BTreeMap;

pub const FOLDER_SEPARATOR: &str = " / ";

/// Compares names the way people number them: "2" before "10", "01" next to
/// "1", and without regard to case.
pub fn natural_order(a: &str, b: &str) -> Ordering {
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

/// One level of the tree. A folder that only holds others has no album.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    /// The whole way, which names the folder.
    pub path: String,
    pub name: String,
    pub depth: usize,
    /// The albums here and in every folder below.
    pub collections: Vec<String>,
}

impl Folder {
    pub fn parent(&self) -> Option<&str> {
        (self.depth > 0).then(|| self.path.rsplit_once(FOLDER_SEPARATOR).map(|(parent, _)| parent)).flatten()
    }
}

fn parts(title: &str) -> Vec<&str> {
    let parts: Vec<_> = title.split(FOLDER_SEPARATOR).map(str::trim).collect();
    // A title that only happens to hold the separator stays as it is.
    if parts.iter().any(|part| part.is_empty()) { vec![title] } else { parts }
}

/// Every folder, each followed by those inside it.
pub fn folders(albums: &[Album]) -> Vec<Folder> {
    let mut found: BTreeMap<Vec<&str>, Vec<String>> = BTreeMap::new();
    for album in albums {
        let way = parts(&album.title);
        for depth in 1..=way.len() {
            found.entry(way[..depth].to_vec()).or_default().push(album.collection_id.clone());
        }
    }
    let mut found: Vec<_> = found.into_iter().collect();
    found.sort_by(|(a, _), (b, _)| {
        let first = a.iter().zip(b).map(|(a, b)| natural_order(a, b)).find(|step| *step != Ordering::Equal);
        first.unwrap_or_else(|| a.len().cmp(&b.len()))
    });
    let folder = |(way, collections): (Vec<&str>, Vec<String>)| Folder {
        path: way.join(FOLDER_SEPARATOR),
        name: way.last().copied().unwrap_or_default().to_owned(),
        depth: way.len() - 1,
        collections,
    };
    found.into_iter().map(folder).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(titles: &[&str]) -> Vec<Folder> {
        let album = |title: &&str| Album { title: (*title).into(), collection_id: format!("id-{title}"), ..Default::default() };
        folders(&titles.iter().map(album).collect::<Vec<_>>())
    }

    #[test]
    fn titles_become_folders_in_folders() {
        let tree = tree(&["Course / 10 CSS", "Trip", "Course / 2 HTML / Intro", "course b"]);
        let shown: Vec<_> = tree.iter().map(|folder| (folder.depth, folder.name.as_str(), folder.collections.len())).collect();
        assert_eq!(shown, [(0, "Course", 2), (1, "2 HTML", 1), (2, "Intro", 1), (1, "10 CSS", 1), (0, "course b", 1), (0, "Trip", 1)]);
        assert_eq!(tree[2].path, "Course / 2 HTML / Intro");
        assert_eq!((tree[2].parent(), tree[0].parent()), (Some("Course / 2 HTML"), None));
    }

    #[test]
    fn odd_titles_stay_whole_and_equal_ones_share_a_folder() {
        let tree = tree(&["A /  / B", " / x", "AC/DC", "Same", "Same"]);
        assert!(tree.iter().all(|folder| folder.depth == 0 && folder.parent().is_none()));
        assert_eq!(tree.iter().find(|folder| folder.name == "Same").unwrap().collections.len(), 2);
        assert_eq!(tree.len(), 4);
    }
}
