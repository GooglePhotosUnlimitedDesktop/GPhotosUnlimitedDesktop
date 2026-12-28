//! Temporary copies with a marker that decoders ignore.
//!
//! The server recognizes content by its SHA-1, so an identical file can never
//! become a separate item. A marked copy differs by one inserted span and by
//! nothing else: [`prove_marked`] proves that removing the span gives
//! back the original, byte for byte. Written from the JPEG (T.81), PNG, GIF89a
//! and ISO BMFF (14496-12) specifications. WebP and Matroska would need a
//! second change elsewhere in the file, so they are refused.

use crate::format::{Format, sniff};
use crate::hash::Sha1Stream;
use std::fs::File;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// Position and length of the inserted span.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Marker {
    pub offset: u64,
    pub len: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum MarkerError {
    #[error("this format cannot carry a marker safely")]
    Unsupported,
    #[error("the file structure is not what its format requires")]
    Malformed,
    #[error("the copy does not reproduce the original")]
    NotIdentical,
    #[error(transparent)]
    Io(#[from] io::Error),
}

fn at(file: &mut (impl Read + Seek), offset: u64, buffer: &mut [u8]) -> Result<(), MarkerError> {
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(buffer).map_err(|e| if e.kind() == io::ErrorKind::UnexpectedEof { MarkerError::Malformed } else { e.into() })
}

/// After the leading APP0/APP1 segments. They must stay first, and offsets
/// inside a multi-picture APP2 segment are relative to that segment.
fn jpeg_offset(file: &mut (impl Read + Seek)) -> Result<u64, MarkerError> {
    let mut offset = 2;
    loop {
        let mut head = [0; 4];
        at(file, offset, &mut head)?;
        if head[0] != 0xff {
            return Err(MarkerError::Malformed);
        }
        if !matches!(head[1], 0xe0 | 0xe1) {
            return Ok(offset);
        }
        offset += 2 + u64::from(u16::from_be_bytes([head[2], head[3]])).max(2);
    }
}

fn png_offset(file: &mut (impl Read + Seek), size: u64) -> Result<u64, MarkerError> {
    let mut offset = 8;
    while offset + 12 <= size {
        let mut head = [0; 8];
        at(file, offset, &mut head)?;
        if &head[4..] == b"IEND" {
            return Ok(offset);
        }
        offset += 12 + u64::from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]));
    }
    Err(MarkerError::Malformed)
}

/// Before the trailer byte, which has to be the last one.
fn gif_offset(file: &mut (impl Read + Seek), size: u64) -> Result<u64, MarkerError> {
    let mut trailer = [0];
    at(file, size.checked_sub(1).filter(|at| *at >= 13).ok_or(MarkerError::Malformed)?, &mut trailer)?;
    if trailer == [0x3b] { Ok(size - 1) } else { Err(MarkerError::Malformed) }
}

/// Appending keeps every absolute offset valid. Refused when the last box has
/// no fixed end, or is an index that readers look for at the end of the file.
fn iso_offset(file: &mut (impl Read + Seek), size: u64) -> Result<u64, MarkerError> {
    let (mut offset, mut last) = (0, [0; 4]);
    while offset < size {
        let mut head = [0; 8];
        at(file, offset, &mut head)?;
        last.copy_from_slice(&head[4..]);
        let len = match u32::from_be_bytes([head[0], head[1], head[2], head[3]]) {
            0 => return Err(MarkerError::Unsupported),
            1 => {
                let mut long = [0; 8];
                at(file, offset + 8, &mut long)?;
                u64::from_be_bytes(long)
            }
            len => u64::from(len),
        };
        if len < 8 {
            return Err(MarkerError::Malformed);
        }
        offset = offset.checked_add(len).ok_or(MarkerError::Malformed)?;
    }
    if offset != size {
        return Err(MarkerError::Malformed);
    }
    if &last == b"mfra" { Err(MarkerError::Unsupported) } else { Ok(size) }
}

fn crc32(parts: &[&[u8]]) -> u32 {
    let mut crc = !0u32;
    for byte in parts.iter().flat_map(|part| part.iter()) {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = crc >> 1 ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

fn span(format: Format, tag: &str) -> Result<Vec<u8>, MarkerError> {
    let tag = tag.as_bytes();
    if tag.is_empty() || tag.len() > 200 || !tag.is_ascii() {
        return Err(MarkerError::Malformed);
    }
    let mut out = Vec::new();
    match format {
        Format::Jpeg => {
            out.extend([0xff, 0xfe]);
            out.extend((tag.len() as u16 + 2).to_be_bytes());
            out.extend(tag);
        }
        Format::Png => {
            let body = [b"Comment\0".as_slice(), tag].concat();
            out.extend((body.len() as u32).to_be_bytes());
            out.extend(b"tEXt");
            out.extend(&body);
            out.extend(crc32(&[b"tEXt", &body]).to_be_bytes());
        }
        Format::Gif => {
            out.extend([0x21, 0xfe, tag.len() as u8]);
            out.extend(tag);
            out.push(0);
        }
        Format::Heif | Format::IsoVideo => {
            out.extend((tag.len() as u32 + 8).to_be_bytes());
            out.extend(b"free");
            out.extend(tag);
        }
        _ => return Err(MarkerError::Unsupported),
    }
    Ok(out)
}

/// Adds the marker at the end of the file itself, for formats where that is
/// its place. Large videos then need no second copy. `Unsupported` means that
/// [`write_marked_copy`] has to be used; the file is untouched in that case.
pub fn append_marker(path: &Path, tag: &str) -> Result<Marker, MarkerError> {
    let mut file = File::options().read(true).write(true).open(path)?;
    let size = file.metadata()?.len();
    let format = head_format(&mut file)?;
    if !matches!(format, Format::Heif | Format::IsoVideo) {
        return Err(MarkerError::Unsupported);
    }
    let offset = iso_offset(&mut file, size)?;
    let span = span(format, tag)?;
    file.seek(SeekFrom::Start(offset))?;
    if let Err(error) = file.write_all(&span).and_then(|()| file.sync_all()) {
        // Without the partial marker the file is the original again.
        file.set_len(size)?;
        return Err(error.into());
    }
    Ok(Marker { offset, len: span.len() as u64 })
}

fn head_format(file: &mut File) -> Result<Format, MarkerError> {
    let mut head = Vec::new();
    Read::by_ref(file).take(32).read_to_end(&mut head)?;
    Ok(sniff(&head))
}

/// Writes `original` plus one marker span to `copy`.
pub fn write_marked_copy(original: &Path, copy: &Path, tag: &str) -> Result<Marker, MarkerError> {
    let mut source = File::open(original)?;
    let size = source.metadata()?.len();
    let format = head_format(&mut source)?;
    let offset = match format {
        Format::Jpeg => jpeg_offset(&mut source)?,
        Format::Png => png_offset(&mut source, size)?,
        Format::Gif => gif_offset(&mut source, size)?,
        Format::Heif | Format::IsoVideo => iso_offset(&mut source, size)?,
        _ => return Err(MarkerError::Unsupported),
    };
    let span = span(format, tag)?;
    source.seek(SeekFrom::Start(0))?;
    let mut target = BufWriter::with_capacity(1 << 20, File::create(copy)?);
    io::copy(&mut Read::by_ref(&mut source).take(offset), &mut target)?;
    target.write_all(&span)?;
    io::copy(&mut source, &mut target)?;
    target.flush()?;
    target.get_ref().sync_all()?;
    Ok(Marker { offset, len: span.len() as u64 })
}

/// Reads the marked file from disk once and proves that without the span it
/// has the original's SHA-1. Returns the SHA-1 and size of the whole file.
pub fn prove_marked(copy: &Path, marker: Marker, original_sha1: [u8; 20]) -> Result<([u8; 20], u64), MarkerError> {
    let mut file = File::open(copy)?;
    let (mut whole, mut without) = (Sha1Stream::default(), Sha1Stream::default());
    let (span_start, span_end) = (marker.offset, marker.offset + marker.len);
    let mut position = 0;
    let mut buffer = vec![0; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        let chunk = &buffer[..read];
        whole.update(chunk);
        let local = |at: u64| at.saturating_sub(position).min(read as u64) as usize;
        without.update(&chunk[..local(span_start)]);
        without.update(&chunk[local(span_end)..]);
        position += read as u64;
    }
    if position < span_end || without.finish() != original_sha1 {
        return Err(MarkerError::NotIdentical);
    }
    Ok((whole.finish(), position))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(format: image::ImageFormat) -> Vec<u8> {
        let pixels = image::RgbImage::from_fn(40, 30, |x, y| image::Rgb([x as u8 * 6, y as u8 * 8, 90]));
        let mut out = io::Cursor::new(Vec::new());
        pixels.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    fn sha1(bytes: &[u8]) -> [u8; 20] {
        let mut hash = Sha1Stream::default();
        hash.update(bytes);
        hash.finish()
    }

    fn mark(content: &[u8]) -> Result<(Vec<u8>, Marker), MarkerError> {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        std::fs::write(&a, content).unwrap();
        let marker = write_marked_copy(&a, &b, "test:0123")?;
        let marked = std::fs::read(&b).unwrap();
        assert_eq!(prove_marked(&b, marker, sha1(content)).unwrap(), (sha1(&marked), marked.len() as u64));
        assert!(prove_marked(&b, marker, sha1(b"other")).is_err());
        assert!(prove_marked(&b, Marker { len: marker.len - 1, ..marker }, sha1(content)).is_err());
        Ok((marked, marker))
    }

    #[test]
    fn images_decode_to_the_same_pixels() {
        for format in [image::ImageFormat::Jpeg, image::ImageFormat::Png, image::ImageFormat::Gif] {
            let original = image(format);
            let (marked, marker) = mark(&original).unwrap();
            assert_eq!(marked.len(), original.len() + marker.len as usize);
            let decode = |bytes: &[u8]| image::load_from_memory(bytes).unwrap().to_rgb8();
            assert_eq!(decode(&original), decode(&marked));
        }
    }

    #[test]
    fn iso_files_get_a_trailing_free_box_in_place() {
        let plain = [b"\0\0\0\x10ftypisom\0\0\0\0".as_slice(), b"\0\0\0\x0cmdatabcd"].concat();
        let (marked, marker) = mark(&plain).unwrap();
        assert_eq!(marker.offset, plain.len() as u64);
        assert_eq!(&marked[plain.len() + 4..plain.len() + 8], b"free");
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), &plain).unwrap();
        assert_eq!(append_marker(file.path(), "test:0123").unwrap(), marker);
        assert_eq!(std::fs::read(file.path()).unwrap(), marked);
        let open_ended = [b"\0\0\0\x10ftypisom\0\0\0\0".as_slice(), b"\0\0\0\0mdatabcd"].concat();
        assert!(matches!(mark(&open_ended), Err(MarkerError::Unsupported)));
        assert!(matches!(mark(&plain[..plain.len() - 1]), Err(MarkerError::Malformed)));
    }

    #[test]
    fn unsafe_formats_are_refused_and_left_alone() {
        for content in [b"RIFF\0\0\0\0WEBP".as_slice(), b"\x1a\x45\xdf\xa3", b"GIF89a...", b"", b"\xff\xd8\xff"] {
            assert!(mark(content).is_err());
            let file = tempfile::NamedTempFile::new().unwrap();
            std::fs::write(file.path(), content).unwrap();
            assert!(append_marker(file.path(), "test").is_err());
            assert_eq!(std::fs::read(file.path()).unwrap(), content);
        }
    }
}
