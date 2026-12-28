use crate::error::HubError;
use crate::hub::Hub;
use media_engine::{Privacy, RewriteError};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShareOutcome {
    pub written: Vec<PathBuf>,
    /// Files without a clean copy, with the reason. None of them is passed on
    /// with its metadata.
    pub refused: Vec<(PathBuf, &'static str)>,
}

impl Hub {
    /// Writes copies without private metadata into `folder`. The originals
    /// are only read, and nothing is uploaded.
    pub async fn share_copies(&self, files: Vec<PathBuf>, folder: PathBuf, privacy: Privacy) -> Result<ShareOutcome, HubError> {
        if !folder.is_dir() {
            return Err(HubError::Refused("folder_missing"));
        }
        let work = move || {
            let mut outcome = ShareOutcome::default();
            for file in files {
                match clean_copy(&file, &folder, privacy) {
                    Ok(copy) => outcome.written.push(copy),
                    Err(error) => outcome.refused.push((file, error)),
                }
            }
            outcome
        };
        tokio::task::spawn_blocking(work).await.map_err(|_| HubError::Refused("internal"))
    }
}

fn clean_copy(file: &Path, folder: &Path, privacy: Privacy) -> Result<PathBuf, &'static str> {
    let part = |part: Option<&std::ffi::OsStr>| part.unwrap_or_default().to_string_lossy().into_owned();
    let (stem, extension) = (part(file.file_stem()), part(file.extension()));
    for number in 0..10_000 {
        let suffix = if number == 0 { String::new() } else { format!(" ({number})") };
        let target = folder.join(format!("{stem}{suffix}.{extension}"));
        match media_engine::write_private_copy(file, &target, privacy) {
            Ok(()) => return Ok(target),
            Err(RewriteError::Exists) => {}
            Err(RewriteError::Unsupported) => return Err("format_not_supported"),
            Err(RewriteError::Io(_)) => return Err("file_unreadable"),
            Err(_) => return Err("file_damaged"),
        }
    }
    Err("file_exists")
}
