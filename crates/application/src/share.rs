use crate::error::HubError;
use crate::hub::Hub;
use crate::tools::{background, write_beside};
use media_engine::Privacy;
use std::path::PathBuf;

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
        background(move || {
            let mut outcome = ShareOutcome::default();
            for file in files {
                match write_beside(&file, &folder, |target| media_engine::write_private_copy(&file, target, privacy)) {
                    Ok(copy) => outcome.written.push(copy),
                    Err(code) => outcome.refused.push((file, code)),
                }
            }
            outcome
        })
        .await
    }
}
