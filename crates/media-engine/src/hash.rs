use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hashes {
    pub sha1: [u8; 20],
    pub sha256: [u8; 32],
    pub size: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum Interrupted {
    #[error("stopped")]
    Stopped,
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// Incremental SHA-1 for data hashed while it is written.
#[derive(Clone, Default)]
pub struct Sha1Stream(Sha1);

impl Sha1Stream {
    pub fn update(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }

    pub fn finish(self) -> [u8; 20] {
        self.0.finalize().into()
    }
}

/// Reads the file once, in constant memory. `keep_going` is asked per chunk.
pub fn hash_file(path: &Path, mut keep_going: impl FnMut(u64) -> bool) -> Result<Hashes, Interrupted> {
    let mut file = File::open(path)?;
    let (mut sha1, mut sha256, mut size) = (Sha1::new(), Sha256::new(), 0);
    let mut buffer = vec![0; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok(Hashes { sha1: sha1.finalize().into(), sha256: sha256.finalize().into(), size });
        }
        sha1.update(&buffer[..read]);
        sha256.update(&buffer[..read]);
        size += read as u64;
        if !keep_going(size) {
            return Err(Interrupted::Stopped);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_vectors_and_interruption() {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), b"abc").unwrap();
        let hashes = hash_file(file.path(), |_| true).unwrap();
        assert_eq!(hashes.sha1[..4], [0xa9, 0x99, 0x3e, 0x36]);
        assert_eq!(hashes.sha256[..4], [0xba, 0x78, 0x16, 0xbf]);
        assert_eq!(hashes.size, 3);
        assert!(matches!(hash_file(file.path(), |_| false), Err(Interrupted::Stopped)));
    }
}
