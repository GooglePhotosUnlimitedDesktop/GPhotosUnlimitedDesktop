//! What a file is, read from the file itself.
//!
//! For an item it keeps compressed, the server lists the fingerprint of the
//! file that was sent once and hands out another one, which it made. No hash
//! and no size can prove such a file. What can be proven is that it is whole
//! and shows what the library lists: its resolution and its length.

use crate::format::{Format, sniff};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// Far above the index of any real video, far below what fills the memory.
const LARGEST_INDEX: u64 = 256 << 20;

#[derive(Debug, thiserror::Error)]
pub enum ServedError {
    #[error("this format cannot be read")]
    Unsupported,
    #[error("the file is damaged or incomplete")]
    Malformed,
    #[error(transparent)]
    Io(#[from] io::Error),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shape {
    /// Of every picture or video track, as stored: a turned one has them swapped.
    pub sizes: Vec<(u32, u32)>,
    pub duration_ms: Option<i64>,
}

impl Shape {
    /// Whether this is what the library lists. Something not listed proves nothing.
    pub fn shows(&self, width: Option<u32>, height: Option<u32>, duration_ms: Option<i64>, video: bool) -> bool {
        let (Some(width), Some(height)) = (width, height) else { return false };
        let near = |a: u32, b: u32| a.abs_diff(b) <= 2;
        let same = |&(a, b): &(u32, u32)| near(a, width) && near(b, height) || near(a, height) && near(b, width);
        let lasts = match (video, self.duration_ms, duration_ms) {
            // A file that lasts is a video, whatever the library calls it.
            (_, Some(here), Some(listed)) => (here - listed).abs() <= 1_000,
            (video, None, _) => !video,
            (_, Some(_), None) => false,
        };
        width > 0 && height > 0 && self.sizes.iter().any(same) && lasts
    }
}

#[derive(Clone, Copy)]
struct Piece {
    kind: [u8; 4],
    start: u64,
    body: u64,
    end: u64,
}

fn number(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0, |sum, byte| sum << 8 | u64::from(*byte))
}

/// The boxes of the whole file. They have to end exactly where the file does.
fn pieces(file: &mut File) -> Result<Vec<Piece>, ServedError> {
    let size = file.metadata()?.len();
    let (mut start, mut out) = (0, Vec::new());
    while start < size {
        let mut head = [0; 16];
        let known = (size - start).min(16) as usize;
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut head[..known])?;
        let (len, header) = match number(&head[..4]) {
            // Up to the end, wherever that is: a cut file would look whole.
            0 => return Err(ServedError::Unsupported),
            1 => (number(&head[8..]), 16),
            len => (len, 8),
        };
        let end = start.checked_add(len).filter(|end| len >= header && *end <= size).ok_or(ServedError::Malformed)?;
        out.push(Piece { kind: [head[4], head[5], head[6], head[7]], start, body: start + header, end });
        start = end;
    }
    Ok(out)
}

/// The boxes inside `bytes`: kind, start and the content.
fn children(bytes: &[u8]) -> Vec<([u8; 4], usize, &[u8])> {
    let (mut at, mut out) = (0, Vec::new());
    while let Some(head) = bytes.get(at..at + 8) {
        let len = number(&head[..4]) as usize;
        let Some(body) = at.checked_add(len).filter(|_| len >= 8).and_then(|end| bytes.get(at + 8..end)) else { break };
        out.push(([head[4], head[5], head[6], head[7]], at, body));
        at += len;
    }
    out
}

fn index(file: &mut File) -> Result<(Piece, Vec<u8>), ServedError> {
    let all = pieces(file)?;
    // The parts of a fragmented file point at each other in other ways.
    if all.iter().any(|piece| matches!(&piece.kind, b"moof" | b"mfra")) || !all.iter().any(|piece| &piece.kind == b"mdat") {
        return Err(ServedError::Unsupported);
    }
    let mut found = all.into_iter().filter(|piece| &piece.kind == b"moov");
    let (Some(moov), None) = (found.next(), found.next()) else { return Err(ServedError::Malformed) };
    if moov.end - moov.body > LARGEST_INDEX {
        return Err(ServedError::Unsupported);
    }
    let mut bytes = vec![0; (moov.end - moov.body) as usize];
    file.seek(SeekFrom::Start(moov.body))?;
    file.read_exact(&mut bytes)?;
    Ok((moov, bytes))
}

fn video_shape(moov: &[u8]) -> Result<Shape, ServedError> {
    let mut shape = Shape::default();
    for (kind, _, body) in children(moov) {
        if &kind == b"mvhd" {
            let long = body.first() == Some(&1);
            let (scale, length) = if long { (20..24, 24..32) } else { (12..16, 16..20) };
            let (scale, length) = body.get(scale).zip(body.get(length)).ok_or(ServedError::Malformed)?;
            let scale = number(scale);
            if scale == 0 {
                return Err(ServedError::Malformed);
            }
            shape.duration_ms = Some((u128::from(number(length)) * 1000 / u128::from(scale)).min(i64::MAX as u128) as i64);
        }
        if &kind == b"trak" {
            for (_, _, head) in children(body).into_iter().filter(|(kind, ..)| kind == b"tkhd") {
                let size = head.len().checked_sub(8).map(|at| &head[at..]).ok_or(ServedError::Malformed)?;
                // 16.16 fixed point; sound has none.
                let (width, height) = (number(&size[..4]) as u32 >> 16, number(&size[4..]) as u32 >> 16);
                if width > 0 && height > 0 {
                    shape.sizes.push((width, height));
                }
            }
        }
    }
    Ok(shape)
}

/// Resolutions named in the properties of a HEIF or AVIF file.
fn heif_shape(file: &mut File) -> Result<Shape, ServedError> {
    let all = pieces(file)?;
    let meta = all.iter().find(|piece| &piece.kind == b"meta").ok_or(ServedError::Malformed)?;
    if meta.end - meta.body > LARGEST_INDEX {
        return Err(ServedError::Unsupported);
    }
    let mut bytes = vec![0; (meta.end - meta.body) as usize];
    file.seek(SeekFrom::Start(meta.body))?;
    file.read_exact(&mut bytes)?;
    let sizes = bytes.windows(16).filter(|part| part.starts_with(b"ispe"));
    Ok(Shape { sizes: sizes.map(|part| (number(&part[8..12]) as u32, number(&part[12..]) as u32)).collect(), duration_ms: None })
}

fn format_of(file: &mut File) -> io::Result<Format> {
    let mut head = Vec::new();
    file.seek(SeekFrom::Start(0))?;
    Read::by_ref(file).take(32).read_to_end(&mut head)?;
    Ok(sniff(&head))
}

/// Reads the shape of a file and proves that it is whole: a video by its
/// structure up to the last byte, a picture by decoding all of it.
pub fn read_shape(path: &Path) -> Result<Shape, ServedError> {
    let mut file = File::open(path)?;
    match format_of(&mut file)? {
        Format::IsoVideo => video_shape(&index(&mut file)?.1),
        Format::Heif => heif_shape(&mut file),
        Format::Jpeg | Format::Png | Format::Gif | Format::WebP | Format::Bmp | Format::Tiff => {
            let mut reader = image::ImageReader::open(path)?.with_guessed_format()?;
            let mut limits = image::Limits::default();
            limits.max_alloc = Some(1 << 30);
            reader.limits(limits);
            let image = reader.decode().map_err(|error| match error {
                image::ImageError::IoError(error) if error.kind() != io::ErrorKind::UnexpectedEof => ServedError::Io(error),
                image::ImageError::Unsupported(_) | image::ImageError::Limits(_) => ServedError::Unsupported,
                _ => ServedError::Malformed,
            })?;
            Ok(Shape { sizes: vec![(image.width(), image.height())], duration_ms: None })
        }
        _ => Err(ServedError::Unsupported),
    }
}

/// The usual extension of the file's real format, when it is another one than
/// its name says. The server turns some formats into others.
pub fn better_extension(path: &Path, name: &str) -> io::Result<Option<&'static str>> {
    let (usual, fitting): (&str, &[&str]) = match format_of(&mut File::open(path)?)? {
        Format::Jpeg => ("jpg", &["jpg", "jpeg", "jpe", "jfif"]),
        Format::Png => ("png", &["png"]),
        Format::Gif => ("gif", &["gif"]),
        Format::WebP => ("webp", &["webp"]),
        Format::IsoVideo => ("mp4", &["mp4", "mov", "m4v", "3gp", "3g2"]),
        _ => return Ok(None),
    };
    let extension = Path::new(name).extension().and_then(|text| text.to_str()).unwrap_or_default().to_ascii_lowercase();
    Ok((!fitting.contains(&extension.as_str())).then_some(usual))
}

fn names_a_place(moov: &[u8]) -> bool {
    let has = |name: &[u8]| moov.windows(name.len()).any(|part| part == name);
    has(b"\xa9xyz") || has(b"location.ISO6709") || has(b"loci")
}

fn boxed(kind: &[u8; 4], parts: &[&[u8]]) -> Result<Vec<u8>, ServedError> {
    let len = 8 + parts.iter().map(|part| part.len()).sum::<usize>();
    let mut out = u32::try_from(len).map_err(|_| ServedError::Unsupported)?.to_be_bytes().to_vec();
    out.extend(kind);
    parts.iter().for_each(|part| out.extend(*part));
    Ok(out)
}

/// Whether the video itself says where it was taken.
pub fn video_has_place(path: &Path) -> Result<bool, ServedError> {
    let mut file = File::open(path)?;
    if format_of(&mut file)? != Format::IsoVideo {
        return Err(ServedError::Unsupported);
    }
    Ok(names_a_place(&index(&mut file)?.1))
}

/// Writes a place into a temporary video, the way phones do. The new index
/// goes to the end and the old one becomes free space of the same length, so
/// picture and sound neither move nor change.
pub fn add_place(path: &Path, latitude: f64, longitude: f64) -> Result<(), ServedError> {
    if !(-90.0..=90.0).contains(&latitude) || !(-180.0..=180.0).contains(&longitude) {
        return Err(ServedError::Malformed);
    }
    let before = read_shape(path)?;
    let mut file = File::options().read(true).write(true).open(path)?;
    let (old, moov) = index(&mut file)?;
    let text = format!("{latitude:+08.4}{longitude:+09.4}/");
    // Length of the text and the language code for "undetermined".
    let place = boxed(b"\xa9xyz", &[&(text.len() as u16).to_be_bytes(), &0x15c7u16.to_be_bytes(), text.as_bytes()])?;
    let new = match children(&moov).into_iter().find(|(kind, ..)| kind == b"udta") {
        Some((_, at, body)) => boxed(b"moov", &[&moov[..at], &boxed(b"udta", &[&place, body])?, &moov[at + 8 + body.len()..]])?,
        None => boxed(b"moov", &[&moov, &boxed(b"udta", &[&place])?])?,
    };
    file.seek(SeekFrom::End(0))?;
    file.write_all(&new)?;
    file.seek(SeekFrom::Start(old.start + 4))?;
    file.write_all(b"free")?;
    file.sync_all()?;
    drop(file);
    if read_shape(path)? != before || !video_has_place(path)? {
        return Err(ServedError::Malformed);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        boxed(kind, &[body]).unwrap()
    }

    fn movie(width: u16, height: u16, seconds: u32, extra: &[u8]) -> Vec<u8> {
        let mvhd = [&[0; 12][..], &1000u32.to_be_bytes(), &(seconds * 1000).to_be_bytes(), &[0; 80]].concat();
        let size = [width.to_be_bytes(), [0; 2], height.to_be_bytes(), [0; 2]].concat();
        let picture = part(b"trak", &part(b"tkhd", &[&[0; 76][..], &size].concat()));
        let sound = part(b"trak", &part(b"tkhd", &[0; 84]));
        let moov = part(b"moov", &[part(b"mvhd", &mvhd), picture, sound, extra.to_vec()].concat());
        [part(b"ftyp", b"mp42\0\0\0\0"), moov, part(b"mdat", b"picture and sound")].concat()
    }

    fn saved(content: &[u8]) -> tempfile::NamedTempFile {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), content).unwrap();
        file
    }

    #[test]
    fn a_whole_video_shows_what_is_listed() {
        let whole = movie(1080, 1920, 61, &[]);
        let shape = read_shape(saved(&whole).path()).unwrap();
        assert_eq!(shape, Shape { sizes: vec![(1080, 1920)], duration_ms: Some(61_000) });
        assert!(shape.shows(Some(1080), Some(1920), Some(61_213), true));
        assert!(shape.shows(Some(1920), Some(1080), Some(61_000), true), "turned");
        assert!(!shape.shows(Some(720), Some(1280), Some(61_000), true), "a smaller one");
        assert!(!shape.shows(Some(1080), Some(1920), Some(59_000), true), "a shorter one");
        assert!(!shape.shows(None, Some(1920), Some(61_000), true) && !shape.shows(Some(1080), Some(1920), None, false), "not listed");
        for cut in [1, 10, 17, 30] {
            assert!(read_shape(saved(&whole[..whole.len() - cut]).path()).is_err(), "{cut} bytes less");
        }
        assert!(read_shape(saved(&[&whole[..], b"tail"].concat()).path()).is_err());
        assert!(read_shape(saved(&part(b"ftyp", b"mp42\0\0\0\0")).path()).is_err());
    }

    #[test]
    fn a_picture_is_decoded_to_its_end() {
        let mut out = io::Cursor::new(Vec::new());
        image::RgbImage::from_fn(64, 48, |x, y| image::Rgb([x as u8 * 3, y as u8 * 5, 9]))
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        let whole = out.into_inner();
        let shape = read_shape(saved(&whole).path()).unwrap();
        assert!(shape.shows(Some(48), Some(64), None, false) && !shape.shows(Some(64), Some(40), None, false));
        assert!(read_shape(saved(&whole[..whole.len() / 2]).path()).is_err());
        assert!(read_shape(saved(b"<html>").path()).is_err());
    }

    #[test]
    fn a_place_is_added_without_touching_the_rest() {
        let udta = part(b"udta", &part(b"meta", b"kept"));
        for extra in [&[][..], &udta] {
            let before = movie(640, 480, 5, extra);
            let file = saved(&before);
            assert!(!video_has_place(file.path()).unwrap());
            add_place(file.path(), -23.55052, -46.633308).unwrap();
            let after = std::fs::read(file.path()).unwrap();
            assert!(after.windows(18).any(|part| part == b"-23.5505-046.6333/"));
            assert_eq!(
                after.windows(4).filter(|part| part == b"kept").count(),
                before.windows(4).filter(|part| part == b"kept").count() * 2
            );
            // Giving the old index its name back leaves the file as it was.
            let mut undone = after[..before.len()].to_vec();
            let old = undone.windows(4).position(|part| part == b"free").unwrap();
            undone[old..old + 4].copy_from_slice(b"moov");
            assert_eq!(undone, before);
        }
        assert!(add_place(saved(&movie(6, 4, 1, &[])).path(), 91.0, 0.0).is_err());
    }

    #[test]
    fn the_extension_follows_the_content() {
        let video = saved(&movie(6, 4, 1, &[]));
        assert_eq!(better_extension(video.path(), "a.avi").unwrap(), Some("mp4"));
        assert_eq!(better_extension(video.path(), "a.MOV").unwrap(), None);
        assert_eq!(better_extension(saved(b"\xff\xd8\xff\xe0").path(), "a.heic").unwrap(), Some("jpg"));
        assert_eq!(better_extension(saved(b"?").path(), "a.dng").unwrap(), None);
    }
}
