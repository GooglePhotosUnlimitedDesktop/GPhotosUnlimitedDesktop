use image::imageops::FilterType;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalImage {
    pub path: PathBuf,
    pub size: u64,
    pub sha256: [u8; 32],
    pub visual: Option<u64>,
    pub pixels: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DuplicateKind {
    /// The same bytes.
    Exact,
    /// They look alike. Always needs a person to decide.
    Similar,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DuplicateGroup {
    pub kind: DuplicateKind,
    /// The suggested one to keep comes first.
    pub files: Vec<LocalImage>,
}

/// 64-bit difference hash and pixel count. `None` when the image cannot be
/// decoded or has too little detail to compare.
pub fn perceptual_hash(path: &Path) -> Option<(u64, u64)> {
    let mut reader = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(1 << 30);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    let pixels = u64::from(image.width()) * u64::from(image.height());
    let small = image.resize_exact(9, 8, FilterType::Triangle).to_luma8();
    let (low, high) = small.pixels().fold((255, 0), |(low, high), p| (p.0[0].min(low), p.0[0].max(high)));
    if high - low < 12 {
        return None;
    }
    let mut hash = 0;
    for y in 0..8 {
        for x in 0..8 {
            hash = hash << 1 | u64::from(small.get_pixel(x, y).0[0] > small.get_pixel(x + 1, y).0[0]);
        }
    }
    Some((hash, pixels))
}

fn find(parents: &mut [usize], mut index: usize) -> usize {
    while parents[index] != index {
        parents[index] = parents[parents[index]];
        index = parents[index];
    }
    index
}

/// Groups files by content, then by look. `max_distance` is the number of
/// differing bits, at most 7: eight bands then share one equal byte, which
/// avoids comparing every pair.
pub fn group_duplicates(files: Vec<LocalImage>, max_distance: u32) -> Vec<DuplicateGroup> {
    let max_distance = max_distance.min(7);
    let mut by_content: HashMap<[u8; 32], Vec<LocalImage>> = HashMap::new();
    for file in files {
        by_content.entry(file.sha256).or_default().push(file);
    }
    let (mut groups, mut distinct) = (Vec::new(), Vec::new());
    for mut same in by_content.into_values() {
        same.sort_by(|a, b| a.path.as_os_str().len().cmp(&b.path.as_os_str().len()).then_with(|| a.path.cmp(&b.path)));
        distinct.push(same[0].clone());
        if same.len() > 1 {
            groups.push(DuplicateGroup { kind: DuplicateKind::Exact, files: same });
        }
    }
    let visual: Vec<_> = distinct.into_iter().filter_map(|file| file.visual.map(|hash| (hash, file))).collect();
    let mut parents: Vec<_> = (0..visual.len()).collect();
    for band in 0..8 {
        let mut buckets: HashMap<u8, Vec<usize>> = HashMap::new();
        for (index, (hash, _)) in visual.iter().enumerate() {
            buckets.entry((hash >> (band * 8)) as u8).or_default().push(index);
        }
        for bucket in buckets.values() {
            for (position, a) in bucket.iter().enumerate() {
                for b in &bucket[position + 1..] {
                    if (visual[*a].0 ^ visual[*b].0).count_ones() <= max_distance {
                        let (a, b) = (find(&mut parents, *a), find(&mut parents, *b));
                        parents[a] = b;
                    }
                }
            }
        }
    }
    let mut similar: HashMap<usize, Vec<LocalImage>> = HashMap::new();
    for (index, (_, file)) in visual.into_iter().enumerate() {
        similar.entry(find(&mut parents, index)).or_default().push(file);
    }
    for mut files in similar.into_values().filter(|files| files.len() > 1) {
        files.sort_by(|a, b| (b.pixels, b.size).cmp(&(a.pixels, a.size)).then_with(|| a.path.cmp(&b.path)));
        groups.push(DuplicateGroup { kind: DuplicateKind::Similar, files });
    }
    let wasted = |group: &DuplicateGroup| group.files.iter().skip(1).map(|file| file.size).sum::<u64>();
    groups.sort_by(|a, b| wasted(b).cmp(&wasted(a)).then_with(|| a.files[0].path.cmp(&b.files[0].path)));
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_resized_photo_is_similar_and_another_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let wave = |f: f32| {
            image::RgbImage::from_fn(200, 150, move |x, y| {
                let v = ((x as f32 / f).sin() + (y as f32 / (f * 0.7)).cos()) * 60.0 + 128.0;
                image::Rgb([v as u8; 3])
            })
        };
        let load = |name: &str, image: &image::RgbImage| {
            let path = dir.path().join(name);
            image.save(&path).unwrap();
            let hashes = crate::hash_file(&path, |_| true).unwrap();
            let (visual, pixels) = perceptual_hash(&path).unzip();
            LocalImage { path, size: hashes.size, sha256: hashes.sha256, visual, pixels: pixels.unwrap_or(0) }
        };
        let big = wave(23.0);
        let small = image::imageops::resize(&big, 100, 75, FilterType::Triangle);
        let files = vec![load("small.png", &small), load("big.png", &big), load("copy of big.png", &big), load("other.png", &wave(11.0))];
        let groups = group_duplicates(files, 6);
        assert_eq!(groups.len(), 2);
        let similar = groups.iter().find(|g| g.kind == DuplicateKind::Similar).unwrap();
        assert_eq!(similar.files[0].path.file_name().unwrap(), "big.png");
        assert_eq!(similar.files.len(), 2);
        let blank = load("blank.png", &image::RgbImage::new(50, 50));
        assert_eq!(blank.visual, None);
    }
}
