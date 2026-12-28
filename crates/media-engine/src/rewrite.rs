//! Copies with corrected or removed metadata. Originals are never modified.

use crate::format::{Format, sniff};
use crate::metadata::read_exif;
use chrono::NaiveDateTime;
use exif::experimental::Writer;
use exif::{Context, Field, In, Rational, Tag, Value};
use std::io::{self, Cursor};
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum RewriteError {
    #[error("this format cannot be rewritten")]
    Unsupported,
    #[error("the file is damaged")]
    Malformed,
    #[error("the result was not what was asked for")]
    NotVerified,
    #[error("the destination already exists")]
    Exists,
    #[error(transparent)]
    Io(#[from] io::Error),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Correction {
    pub taken_at: Option<NaiveDateTime>,
    pub location: Option<(f64, f64)>,
}

struct Segments<'a> {
    /// Marker and whole bytes of every segment before the image data.
    header: Vec<(u8, &'a [u8])>,
    image: &'a [u8],
}

fn split(jpeg: &[u8]) -> Result<Segments<'_>, RewriteError> {
    if sniff(jpeg) != Format::Jpeg {
        return Err(RewriteError::Unsupported);
    }
    let (mut header, mut offset) = (Vec::new(), 2);
    loop {
        let head = jpeg.get(offset..offset + 4).ok_or(RewriteError::Malformed)?;
        if head[0] != 0xff {
            return Err(RewriteError::Malformed);
        }
        if head[1] == 0xda {
            return Ok(Segments { header, image: &jpeg[offset..] });
        }
        let len = 2 + usize::from(u16::from_be_bytes([head[2], head[3]]));
        header.push((head[1], jpeg.get(offset..offset + len).ok_or(RewriteError::Malformed)?));
        offset += len;
    }
}

fn is_exif(segment: &(u8, &[u8])) -> bool {
    segment.0 == 0xe1 && segment.1[4..].starts_with(b"Exif\0\0")
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), RewriteError> {
    use std::io::Write as _;
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(|error| match error.kind() {
        io::ErrorKind::AlreadyExists => RewriteError::Exists,
        _ => RewriteError::Io(error),
    })?;
    file.write_all(bytes)?;
    Ok(file.sync_all()?)
}

/// What a copy meant for sharing leaves behind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Privacy {
    /// Every EXIF, XMP, IPTC and comment block, and anything stored after the
    /// image, such as the clip of a motion photo.
    #[default]
    Everything,
    /// Places only: GPS fields and XMP, which can repeat them.
    Location,
    /// Camera, lens, serial numbers, owner and software, and the location.
    LocationAndCamera,
}

const IDENTIFYING: &[Tag] = &[
    Tag::Make,
    Tag::Model,
    Tag::LensMake,
    Tag::LensModel,
    Tag::LensSerialNumber,
    Tag::BodySerialNumber,
    Tag::CameraOwnerName,
    Tag::ImageUniqueID,
    Tag::Software,
    Tag::Artist,
    Tag::Copyright,
    Tag::UserComment,
];

/// Writes a copy without private metadata. The picture is not re-encoded, and
/// orientation and color profile stay. HEIC and video files are refused
/// rather than passed on with their metadata.
pub fn write_private_copy(source: &Path, target: &Path, privacy: Privacy) -> Result<(), RewriteError> {
    let bytes = std::fs::read(source)?;
    let out = match sniff(&bytes) {
        Format::Jpeg => private_jpeg(source, &bytes, privacy)?,
        Format::Png => private_png(&bytes)?,
        Format::WebP => private_webp(&bytes)?,
        _ => return Err(RewriteError::Unsupported),
    };
    write_new(target, &out)
}

fn private_jpeg(source: &Path, bytes: &[u8], privacy: Privacy) -> Result<Vec<u8>, RewriteError> {
    let parts = split(bytes)?;
    let exif = read_exif(source)?;
    let keep = |field: &&Field| match privacy {
        _ if field.ifd_num != In::PRIMARY || matches!(field.value, Value::Unknown(..)) => false,
        Privacy::Everything => field.tag == Tag::Orientation && field.value.get_uint(0).is_some_and(|value| (2..=8).contains(&value)),
        // A maker note can hold places and serial numbers in private formats.
        _ if field.tag == Tag::MakerNote || field.tag.context() == Context::Gps => false,
        Privacy::Location => true,
        Privacy::LocationAndCamera => !IDENTIFYING.contains(&field.tag),
    };
    let fields: Vec<_> = exif.iter().flat_map(|exif| exif.fields()).filter(keep).map(copy_field).collect();
    let mut out = vec![0xff, 0xd8];
    if !fields.is_empty() {
        out.extend(exif_segment(&fields)?);
    }
    for (marker, segment) in &parts.header {
        // APP1 is EXIF or XMP; APP14 holds the color transform that decoding
        // needs. A multi-picture APP2 points at images cut off below.
        let keep = match marker {
            0xe1 => false,
            0xe2 => segment[4..].starts_with(b"ICC_PROFILE\0"),
            0xe3..=0xed | 0xef | 0xfe => false,
            _ => true,
        };
        if keep {
            out.extend(*segment);
        }
    }
    out.extend(&parts.image[..image_end(parts.image)?]);
    Ok(out)
}

/// Length of the scans up to and including the end-of-image marker. Tables
/// between progressive scans are skipped by their length, because their
/// contents may look like a marker.
fn image_end(data: &[u8]) -> Result<usize, RewriteError> {
    let mut at = 0;
    loop {
        let [0xff, marker] = *data.get(at..at + 2).ok_or(RewriteError::Malformed)? else {
            at += 1;
            continue;
        };
        match marker {
            0xd9 => return Ok(at + 2),
            0x00 | 0xd0..=0xd7 => at += 2,
            0xff => at += 1,
            _ => {
                let len = data.get(at + 2..at + 4).ok_or(RewriteError::Malformed)?;
                at += 2 + usize::from(u16::from_be_bytes([len[0], len[1]])).max(2);
            }
        }
    }
}

fn private_png(bytes: &[u8]) -> Result<Vec<u8>, RewriteError> {
    let (mut out, mut at) = (bytes[..8].to_vec(), 8);
    loop {
        let head = bytes.get(at..at + 8).ok_or(RewriteError::Malformed)?;
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let chunk = bytes.get(at..at + 12 + len).ok_or(RewriteError::Malformed)?;
        if !matches!(&head[4..], b"eXIf" | b"tEXt" | b"zTXt" | b"iTXt" | b"tIME") {
            out.extend(chunk);
        }
        if &head[4..] == b"IEND" {
            return Ok(out);
        }
        at += chunk.len();
    }
}

fn private_webp(bytes: &[u8]) -> Result<Vec<u8>, RewriteError> {
    let (mut out, mut at) = (bytes[..12].to_vec(), 12);
    let end = 8 + u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
    while at < end {
        let head = bytes.get(at..at + 8).ok_or(RewriteError::Malformed)?;
        let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        let chunk = bytes.get(at..at + 8 + len + len % 2).ok_or(RewriteError::Malformed)?;
        let start = out.len();
        if !matches!(&head[..4], b"EXIF" | b"XMP ") {
            out.extend(chunk);
        }
        if &head[..4] == b"VP8X" {
            // The flags that announce EXIF and XMP.
            out[start + 8] &= !0x0c;
        }
        at += chunk.len();
    }
    let size = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    Ok(out)
}

fn copy_field(field: &Field) -> Field {
    Field { tag: field.tag, ifd_num: field.ifd_num, value: field.value.clone() }
}

fn exif_segment(fields: &[Field]) -> Result<Vec<u8>, RewriteError> {
    let mut writer = Writer::new();
    fields.iter().for_each(|field| writer.push_field(field));
    let mut tiff = Cursor::new(Vec::new());
    writer.write(&mut tiff, false).map_err(|_| RewriteError::Malformed)?;
    let tiff = tiff.into_inner();
    let len = u16::try_from(tiff.len() + 8).map_err(|_| RewriteError::Unsupported)?;
    let mut out = vec![0xff, 0xe1];
    out.extend(len.to_be_bytes());
    out.extend(b"Exif\0\0");
    out.extend(tiff);
    Ok(out)
}

fn degrees(value: f64) -> Value {
    let value = value.abs();
    let minutes = value.fract() * 60.0;
    let seconds = (minutes.fract() * 60.0 * 10_000.0).round() as u32;
    let whole = |n: f64| Rational { num: n as u32, denom: 1 };
    Value::Rational(vec![whole(value.trunc()), whole(minutes.trunc()), Rational { num: seconds, denom: 10_000 }])
}

/// Copies a JPEG with a corrected date or location, then reads it back.
/// The embedded thumbnail and the maker note are not carried over: both rely
/// on positions that change when the block is rebuilt.
pub fn write_corrected_copy(source: &Path, target: &Path, correction: &Correction) -> Result<(), RewriteError> {
    let bytes = std::fs::read(source)?;
    let parts = split(&bytes)?;
    let exif = read_exif(source)?;
    let mut replaced = vec![Tag::MakerNote];
    let mut fields = Vec::new();
    let ascii = |tag, text: String| Field { tag, ifd_num: In::PRIMARY, value: Value::Ascii(vec![text.into_bytes()]) };
    if let Some(date) = correction.taken_at {
        for tag in [Tag::DateTimeOriginal, Tag::DateTimeDigitized] {
            replaced.push(tag);
            fields.push(ascii(tag, date.format("%Y:%m:%d %H:%M:%S").to_string()));
        }
    }
    if let Some((latitude, longitude)) = correction.location {
        if !(-90.0..=90.0).contains(&latitude) || !(-180.0..=180.0).contains(&longitude) {
            return Err(RewriteError::Malformed);
        }
        fields.push(ascii(Tag::GPSLatitudeRef, if latitude < 0.0 { "S" } else { "N" }.into()));
        fields.push(ascii(Tag::GPSLongitudeRef, if longitude < 0.0 { "W" } else { "E" }.into()));
        fields.push(Field { tag: Tag::GPSLatitude, ifd_num: In::PRIMARY, value: degrees(latitude) });
        fields.push(Field { tag: Tag::GPSLongitude, ifd_num: In::PRIMARY, value: degrees(longitude) });
    }
    if let Some(exif) = &exif {
        let kept = exif.fields().filter(|field| {
            field.ifd_num == In::PRIMARY
                && !replaced.contains(&field.tag)
                && !(correction.location.is_some() && field.tag.context() == Context::Gps)
                && !matches!(field.value, Value::Unknown(..))
        });
        fields.extend(kept.map(copy_field));
    }
    let mut out = vec![0xff, 0xd8];
    out.extend(exif_segment(&fields)?);
    parts.header.iter().filter(|segment| !is_exif(segment)).for_each(|(_, segment)| out.extend(*segment));
    out.extend(parts.image);
    write_new(target, &out)?;
    let written = crate::read_metadata(target)?;
    let near = |a: Option<f64>, b: f64| a.is_some_and(|a| (a - b).abs() < 1e-5);
    let date_ok = correction.taken_at.is_none_or(|date| written.taken_at == Some(date));
    let place_ok = correction.location.is_none_or(|(a, b)| near(written.latitude, a) && near(written.longitude, b));
    if date_ok && place_ok {
        return Ok(());
    }
    // This is the copy created above, never a file of the user.
    std::fs::remove_file(target)?;
    Err(RewriteError::NotVerified)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corrected_then_private_copies() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name);
        image::RgbImage::new(16, 16).save(path("a.jpg")).unwrap();
        let before = std::fs::read(path("a.jpg")).unwrap();
        let taken_at = chrono::NaiveDate::from_ymd_opt(2020, 2, 3).unwrap().and_hms_opt(4, 5, 6);
        let correction = Correction { taken_at, location: Some((-23.55052, -46.633308)) };
        write_corrected_copy(&path("a.jpg"), &path("b.jpg"), &correction).unwrap();
        // A second correction keeps what the first one wrote.
        write_corrected_copy(&path("b.jpg"), &path("c.jpg"), &Correction { taken_at, location: None }).unwrap();
        let read = crate::read_metadata(&path("c.jpg")).unwrap();
        assert_eq!(read.taken_at, taken_at);
        assert!((read.longitude.unwrap() + 46.633308).abs() < 1e-5);
        write_private_copy(&path("c.jpg"), &path("d.jpg"), Privacy::Everything).unwrap();
        let read = crate::read_metadata(&path("d.jpg")).unwrap();
        assert_eq!((read.taken_at, read.latitude, read.has_exif), (None, None, false));
        write_private_copy(&path("c.jpg"), &path("e.jpg"), Privacy::Location).unwrap();
        let read = crate::read_metadata(&path("e.jpg")).unwrap();
        assert_eq!((read.taken_at, read.latitude), (taken_at, None));
        assert_eq!(std::fs::read(path("a.jpg")).unwrap(), before);
        assert!(matches!(write_private_copy(&path("a.jpg"), &path("b.jpg"), Privacy::Everything), Err(RewriteError::Exists)));
        assert_eq!(image::open(path("d.jpg")).unwrap().to_rgb8(), image::open(path("a.jpg")).unwrap().to_rgb8());
    }

    fn private(bytes: &[u8]) -> Result<Vec<u8>, RewriteError> {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        std::fs::write(&a, bytes).unwrap();
        write_private_copy(&a, &b, Privacy::Everything)?;
        Ok(std::fs::read(b).unwrap())
    }

    #[test]
    fn nothing_hides_behind_or_between_the_image_data() {
        let encode = |format| {
            let mut out = Cursor::new(Vec::new());
            image::RgbImage::from_fn(20, 20, |x, y| image::Rgb([x as u8 * 9, y as u8 * 9, 7])).write_to(&mut out, format).unwrap();
            out.into_inner()
        };
        let jpeg = encode(image::ImageFormat::Jpeg);
        assert_eq!(private(&[jpeg.as_slice(), b"ftypmp42 GPS"].concat()).unwrap(), jpeg);

        let png = encode(image::ImageFormat::Png);
        let text = [b"\0\0\0\x06tEXtGPS\0ab".as_slice(), &[0; 4]].concat();
        assert_eq!(private(&[&png[..33], &text, &png[33..]].concat()).unwrap(), png);

        let webp = encode(image::ImageFormat::WebP);
        let mut tagged = [webp.as_slice(), b"EXIF\x03\0\0\0GPS\0"].concat();
        let size = tagged.len() as u32 - 8;
        tagged[4..8].copy_from_slice(&size.to_le_bytes());
        assert_eq!(private(&tagged).unwrap(), webp);

        assert!(matches!(private(b"\0\0\0\x18ftypheic\0\0\0\0"), Err(RewriteError::Unsupported)));
        assert!(private(&jpeg[..jpeg.len() - 2]).is_err());
    }
}
