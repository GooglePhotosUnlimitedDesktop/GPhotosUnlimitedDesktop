use crate::dates::date_from_file_name;
use chrono::{DateTime, NaiveDateTime, Utc};
use exif::{Exif, In, Reader, Tag, Value};
use serde::Serialize;
use std::fs::File;
use std::io::{self, BufReader, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct LocalMetadata {
    pub path: PathBuf,
    pub size: u64,
    pub modified_at: Option<DateTime<Utc>>,
    /// Camera clock; EXIF rarely says which timezone it was.
    pub taken_at: Option<NaiveDateTime>,
    pub date_in_name: Option<NaiveDateTime>,
    pub camera_make: Option<String>,
    pub camera_model: Option<String>,
    pub lens: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub has_exif: bool,
}

fn text(exif: &Exif, tag: Tag) -> Option<String> {
    let Value::Ascii(parts) = &exif.get_field(tag, In::PRIMARY)?.value else { return None };
    let text = String::from_utf8_lossy(parts.first()?).trim_matches(['\0', ' ']).to_owned();
    (!text.is_empty()).then_some(text)
}

fn coordinate(exif: &Exif, value: Tag, reference: Tag, negative: &str, max: f64) -> Option<f64> {
    let Value::Rational(parts) = &exif.get_field(value, In::PRIMARY)?.value else { return None };
    let [degrees, minutes, seconds] = parts.as_slice() else { return None };
    let degrees = degrees.to_f64() + minutes.to_f64() / 60.0 + seconds.to_f64() / 3600.0;
    if !degrees.is_finite() || degrees > max {
        return None;
    }
    Some(if text(exif, reference)?.eq_ignore_ascii_case(negative) { -degrees } else { degrees })
}

pub(crate) fn parse_exif_date(text: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(text.trim(), "%Y:%m:%d %H:%M:%S").ok()
}

pub(crate) fn read_exif(path: &Path) -> io::Result<Option<Exif>> {
    let mut reader = BufReader::new(File::open(path)?);
    // Files without EXIF, or with a damaged block, simply have none.
    Ok(Reader::new().read_from_container(&mut reader).ok())
}

pub fn read_metadata(path: &Path) -> io::Result<LocalMetadata> {
    let file = std::fs::metadata(path)?;
    let mut out = LocalMetadata {
        path: path.to_owned(),
        size: file.len(),
        modified_at: file.modified().ok().map(Into::into),
        date_in_name: path.file_name().and_then(|name| date_from_file_name(&name.to_string_lossy())),
        ..Default::default()
    };
    let Some(exif) = read_exif(path)? else { return Ok(out) };
    let number = |tag| exif.get_field(tag, In::PRIMARY).and_then(|field| field.value.get_uint(0));
    out.has_exif = true;
    out.taken_at = [Tag::DateTimeOriginal, Tag::DateTimeDigitized, Tag::DateTime]
        .into_iter()
        .find_map(|tag| text(&exif, tag).and_then(|value| parse_exif_date(&value)));
    out.camera_make = text(&exif, Tag::Make);
    out.camera_model = text(&exif, Tag::Model);
    out.lens = text(&exif, Tag::LensModel);
    out.width = number(Tag::PixelXDimension);
    out.height = number(Tag::PixelYDimension);
    out.latitude = coordinate(&exif, Tag::GPSLatitude, Tag::GPSLatitudeRef, "S", 90.0);
    out.longitude = coordinate(&exif, Tag::GPSLongitude, Tag::GPSLongitudeRef, "W", 180.0);
    Ok(out)
}

/// Codes of the problems worth showing for a file.
pub fn audit(metadata: &LocalMetadata) -> Vec<&'static str> {
    let mut issues = Vec::new();
    match (metadata.taken_at, metadata.date_in_name) {
        (None, Some(_)) => issues.push("date_only_in_name"),
        (None, None) => issues.push("no_date"),
        (Some(taken), Some(named)) if (taken.date() - named.date()).num_days().abs() > 1 => issues.push("date_disagrees_with_name"),
        _ => {}
    }
    if metadata.taken_at.is_some_and(|taken| taken > Utc::now().naive_utc() + chrono::Duration::days(1)) {
        issues.push("date_in_future");
    }
    if metadata.latitude.is_some() {
        issues.push("has_location");
    }
    issues
}

pub fn export_json(rows: &[LocalMetadata], out: impl Write) -> serde_json::Result<()> {
    serde_json::to_writer_pretty(out, rows)
}

pub fn export_csv(rows: &[LocalMetadata], out: impl Write) -> csv::Result<()> {
    let mut writer = csv::Writer::from_writer(out);
    for row in rows {
        writer.serialize(row)?;
    }
    writer.flush()?;
    Ok(())
}
