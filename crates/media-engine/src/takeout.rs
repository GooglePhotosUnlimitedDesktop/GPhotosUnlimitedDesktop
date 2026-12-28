use serde::Deserialize;
use std::io;
use std::path::{Path, PathBuf};

/// What a Google Takeout `.json` file says about its photo or video.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TakeoutMetadata {
    pub title: String,
    pub description: Option<String>,
    pub taken_at_s: Option<i64>,
    pub location: Option<(f64, f64)>,
}

#[derive(Deserialize)]
struct Raw {
    title: String,
    #[serde(default)]
    description: String,
    #[serde(rename = "photoTakenTime")]
    taken: Option<Time>,
    #[serde(rename = "geoData")]
    geo: Option<Geo>,
}

#[derive(Deserialize)]
struct Time {
    timestamp: String,
}

#[derive(Deserialize)]
struct Geo {
    latitude: f64,
    longitude: f64,
}

pub fn read_takeout(path: &Path) -> io::Result<TakeoutMetadata> {
    if std::fs::metadata(path)?.len() > 1 << 20 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let raw: Raw = serde_json::from_slice(&std::fs::read(path)?)?;
    Ok(TakeoutMetadata {
        title: raw.title,
        description: Some(raw.description).filter(|text| !text.is_empty()),
        taken_at_s: raw.taken.and_then(|time| time.timestamp.parse().ok()),
        // Takeout writes 0, 0 when it does not know the place.
        location: raw.geo.map(|geo| (geo.latitude, geo.longitude)).filter(|place| *place != (0.0, 0.0)),
    })
}

/// Takeout shortens sidecar names in several ways, so candidates are matched
/// by prefix and confirmed by the title inside the file.
pub fn find_takeout_sidecar(media: &Path) -> Option<PathBuf> {
    let name = media.file_name()?.to_str()?;
    let exact = media.with_file_name(format!("{name}.json"));
    if exact.is_file() {
        return Some(exact);
    }
    let prefix: String = name.chars().take(46).collect();
    std::fs::read_dir(media.parent()?).ok()?.flatten().map(|entry| entry.path()).find(|path| {
        let candidate = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        candidate.starts_with(&prefix) && candidate.ends_with(".json") && read_takeout(path).is_ok_and(|data| data.title == name)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_and_reads_sidecars() {
        let dir = tempfile::tempdir().unwrap();
        let photo = dir.path().join("IMG_1.jpg");
        assert_eq!(find_takeout_sidecar(&photo), None);
        let sidecar = dir.path().join("IMG_1.jpg.supplemental-metadata.json");
        let json = r#"{"title":"IMG_1.jpg","description":"","photoTakenTime":{"timestamp":"1500000000"},"geoData":{"latitude":0.0,"longitude":0.0}}"#;
        std::fs::write(&sidecar, json).unwrap();
        assert_eq!(find_takeout_sidecar(&photo), Some(sidecar.clone()));
        let data = read_takeout(&sidecar).unwrap();
        assert_eq!((data.taken_at_s, data.location, data.description), (Some(1_500_000_000), None, None));
    }
}
