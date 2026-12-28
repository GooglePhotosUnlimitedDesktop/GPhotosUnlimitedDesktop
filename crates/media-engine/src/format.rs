use domain::MediaKind;
use std::path::Path;

/// Container recognized from the first bytes of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Jpeg,
    Png,
    Gif,
    WebP,
    Tiff,
    Bmp,
    /// HEIC, HEIF and AVIF.
    Heif,
    /// MP4, MOV, M4V and 3GP.
    IsoVideo,
    Matroska,
    Avi,
    Other,
}

const PHOTO: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "webp", "heic", "heif", "avif", "tif", "tiff", "bmp", "ico", "dng", "cr2", "cr3", "crw", "nef", "nrw",
    "arw", "srf", "sr2", "orf", "raf", "raw", "rw2", "pef", "srw",
];
const VIDEO: &[&str] = &[
    "mp4", "mov", "m4v", "3gp", "3g2", "mkv", "webm", "avi", "wmv", "asf", "mpg", "mpeg", "mts", "m2ts", "mod", "mmv", "tod", "divx", "m2t",
];

pub fn kind_from_extension(path: &Path) -> MediaKind {
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    if PHOTO.contains(&extension.as_str()) {
        MediaKind::Photo
    } else if VIDEO.contains(&extension.as_str()) {
        MediaKind::Video
    } else {
        MediaKind::Unknown
    }
}

pub fn sniff(head: &[u8]) -> Format {
    match head {
        [0xff, 0xd8, 0xff, ..] => Format::Jpeg,
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Format::Png,
        [b'G', b'I', b'F', b'8', ..] => Format::Gif,
        [b'B', b'M', ..] => Format::Bmp,
        [b'I', b'I', 0x2a, 0, ..] | [b'M', b'M', 0, 0x2a, ..] => Format::Tiff,
        [0x1a, 0x45, 0xdf, 0xa3, ..] => Format::Matroska,
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Format::WebP,
        [b'R', b'I', b'F', b'F', _, _, _, _, b'A', b'V', b'I', b' ', ..] => Format::Avi,
        [_, _, _, _, b'f', b't', b'y', b'p', a, b, c, _, ..] => match &[*a, *b, *c] {
            b"hei" | b"hev" | b"mif" | b"msf" | b"avi" => Format::Heif,
            _ => Format::IsoVideo,
        },
        _ => Format::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_by_content_and_by_name() {
        assert_eq!(sniff(b"\xff\xd8\xff\xe0"), Format::Jpeg);
        assert_eq!(sniff(b"\0\0\0\x18ftypheic\0\0"), Format::Heif);
        assert_eq!(sniff(b"\0\0\0\x18ftypisom\0\0"), Format::IsoVideo);
        assert_eq!(sniff(b""), Format::Other);
        assert_eq!(kind_from_extension(Path::new("a.JPG")), MediaKind::Photo);
        assert_eq!(kind_from_extension(Path::new("a.txt")), MediaKind::Unknown);
    }
}
