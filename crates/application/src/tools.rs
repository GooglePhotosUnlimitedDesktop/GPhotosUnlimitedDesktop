use crate::error::HubError;
use crate::hub::Hub;
use domain::MediaKind;
use media_engine::{Correction, DuplicateGroup, LocalImage, LocalMetadata, RewriteError};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, PoisonError};

/// Largest distance between two visual hashes that still counts as similar.
const SIMILAR: u32 = 6;

/// Follows and stops a long look at local files.
#[derive(Debug, Default)]
pub struct Progress {
    done: AtomicUsize,
    total: AtomicUsize,
    stopped: AtomicBool,
}

impl Progress {
    pub fn stop(&self) {
        self.stopped.store(true, Relaxed);
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Relaxed)
    }

    /// Files looked at, and how many there are.
    pub fn read(&self) -> (usize, usize) {
        (self.done.load(Relaxed), self.total.load(Relaxed))
    }
}

/// A local file to discard and the one that stays in its place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Discard {
    pub file: PathBuf,
    pub kept: PathBuf,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CorrectionOutcome {
    pub written: Vec<PathBuf>,
    pub refused: Vec<(PathBuf, &'static str)>,
}

/// How to correct the metadata of the copies.
#[derive(Clone, Debug, PartialEq)]
pub enum CorrectionPlan {
    /// The same values for every file.
    Fixed(Correction),
    /// Moves the capture date of every file by this many minutes.
    ShiftMinutes(i64),
    /// Takes the date found in the file name.
    DateFromName,
    /// Takes the date and the place from the Google Takeout file next to it.
    Takeout,
}

impl Hub {
    /// Groups the photos and videos of a folder that are equal or, for
    /// photos, look alike. Changes nothing.
    pub async fn find_duplicates(&self, folder: PathBuf, similar: bool, progress: Arc<Progress>) -> Result<Vec<DuplicateGroup>, HubError> {
        if !folder.is_dir() {
            return Err(HubError::Refused("folder_missing"));
        }
        let work = move || {
            let files = media_engine::scan(&folder, true, &Default::default(), || !progress.is_stopped()).files;
            let images = in_parallel(&files, &progress, |file| {
                let hashes = media_engine::hash_file(&file.path, |_| !progress.is_stopped()).ok()?;
                let visual = if similar && file.kind == MediaKind::Photo { media_engine::perceptual_hash(&file.path) } else { None };
                Some(LocalImage {
                    path: file.path.clone(),
                    size: hashes.size,
                    sha256: hashes.sha256,
                    visual: visual.map(|(hash, _)| hash),
                    pixels: visual.map_or(0, |(_, pixels)| pixels),
                })
            });
            if progress.is_stopped() { Vec::new() } else { media_engine::group_duplicates(images, SIMILAR) }
        };
        background(work).await
    }

    /// Moves files to the recycle bin, each one only while the file that
    /// replaces it still exists. Returns how many were moved and how many stay.
    pub async fn recycle_duplicates(&self, discards: Vec<Discard>) -> Result<(usize, usize), HubError> {
        background(move || {
            let discarded = |path: &Path| discards.iter().any(|d| d.file == path);
            let moved = discards.iter().filter(|d| !discarded(&d.kept) && d.kept.is_file() && trash::delete(&d.file).is_ok()).count();
            (moved, discards.len() - moved)
        })
        .await
    }

    /// Reads the metadata of files and, recursively, of folders.
    pub async fn read_local_metadata(&self, paths: Vec<PathBuf>, progress: Arc<Progress>) -> Result<Vec<LocalMetadata>, HubError> {
        background(move || {
            let mut files = Vec::new();
            for path in paths {
                if path.is_dir() {
                    let scan = media_engine::scan(&path, true, &Default::default(), || !progress.is_stopped());
                    files.extend(scan.files.into_iter().map(|file| file.path));
                } else {
                    files.push(path);
                }
            }
            in_parallel(&files, &progress, |path| media_engine::read_metadata(path).ok())
        })
        .await
    }

    /// Writes corrected copies into `folder`. The originals are only read.
    pub async fn write_corrections(
        &self,
        files: Vec<PathBuf>,
        folder: PathBuf,
        plan: CorrectionPlan,
    ) -> Result<CorrectionOutcome, HubError> {
        if !folder.is_dir() {
            return Err(HubError::Refused("folder_missing"));
        }
        background(move || {
            let mut outcome = CorrectionOutcome::default();
            for file in files {
                let written = correction(&file, &plan)
                    .and_then(|fix| write_beside(&file, &folder, |target| media_engine::write_corrected_copy(&file, target, &fix)));
                match written {
                    Ok(copy) => outcome.written.push(copy),
                    Err(code) => outcome.refused.push((file, code)),
                }
            }
            outcome
        })
        .await
    }

    /// Writes a table of local metadata, as JSON or, for any other extension, CSV.
    pub fn export_metadata(&self, rows: &[LocalMetadata], path: &Path) -> Result<(), HubError> {
        let file = std::io::BufWriter::new(std::fs::File::create(path)?);
        let done = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) {
            media_engine::export_json(rows, file).map_err(std::io::Error::from)
        } else {
            media_engine::export_csv(rows, file).map_err(std::io::Error::from)
        };
        Ok(done?)
    }
}

fn correction(file: &Path, plan: &CorrectionPlan) -> Result<Correction, &'static str> {
    let read = || media_engine::read_metadata(file).map_err(|_| "file_unreadable");
    let only_date = |taken_at| Correction { taken_at: Some(taken_at), location: None };
    match plan {
        CorrectionPlan::Fixed(fix) => Ok(fix.clone()),
        CorrectionPlan::ShiftMinutes(minutes) => {
            let shift = chrono::Duration::try_minutes(*minutes).ok_or("no_date")?;
            read()?.taken_at.and_then(|at| at.checked_add_signed(shift)).map(only_date).ok_or("no_date")
        }
        CorrectionPlan::DateFromName => read()?.date_in_name.map(only_date).ok_or("no_date"),
        CorrectionPlan::Takeout => {
            let sidecar = media_engine::find_takeout_sidecar(file).ok_or("no_sidecar")?;
            let found = media_engine::read_takeout(&sidecar).map_err(|_| "file_unreadable")?;
            // Takeout gives UTC and EXIF holds local time without a zone.
            let taken_at = found.taken_at_s.and_then(|at| chrono::DateTime::from_timestamp(at, 0));
            let taken_at = taken_at.map(|at| at.with_timezone(&chrono::Local).naive_local());
            if taken_at.is_none() && found.location.is_none() {
                return Err("no_date");
            }
            Ok(Correction { taken_at, location: found.location })
        }
    }
}

/// Finds a free name in `folder` for a rewritten copy of `file`.
pub(crate) fn write_beside(file: &Path, folder: &Path, write: impl Fn(&Path) -> Result<(), RewriteError>) -> Result<PathBuf, &'static str> {
    let part = |part: Option<&std::ffi::OsStr>| part.unwrap_or_default().to_string_lossy().into_owned();
    let (stem, extension) = (part(file.file_stem()), part(file.extension()));
    for number in 0..10_000 {
        let suffix = if number == 0 { String::new() } else { format!(" ({number})") };
        let target = folder.join(format!("{stem}{suffix}.{extension}"));
        match write(&target) {
            Ok(()) => return Ok(target),
            Err(RewriteError::Exists) => {}
            Err(RewriteError::Unsupported) => return Err("format_not_supported"),
            Err(RewriteError::Io(_)) => return Err("file_unreadable"),
            Err(_) => return Err("file_damaged"),
        }
    }
    Err("file_exists")
}

pub(crate) async fn background<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, HubError> {
    tokio::task::spawn_blocking(work).await.map_err(|_| HubError::Refused("internal"))
}

/// Applies `work` to every input on all cores, keeping the order.
fn in_parallel<I: Sync, O: Send>(inputs: &[I], progress: &Progress, work: impl Fn(&I) -> Option<O> + Sync) -> Vec<O> {
    progress.total.store(inputs.len(), Relaxed);
    let (next, found) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    let threads = std::thread::available_parallelism().map_or(1, usize::from).min(inputs.len());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some((index, input)) = Some(next.fetch_add(1, Relaxed)).and_then(|i| Some((i, inputs.get(i)?))) {
                    if progress.is_stopped() {
                        break;
                    }
                    if let Some(output) = work(input) {
                        found.lock().unwrap_or_else(PoisonError::into_inner).push((index, output));
                    }
                    progress.done.fetch_add(1, Relaxed);
                }
            });
        }
    });
    let mut found = found.into_inner().unwrap_or_else(PoisonError::into_inner);
    found.sort_by_key(|(index, _)| *index);
    found.into_iter().map(|(_, output)| output).collect()
}
