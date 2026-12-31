//! Everything the application knows about media files on this computer.
//! Originals are only ever read; changes are written to copies.

mod dates;
mod format;
mod hash;
mod marker;
mod metadata;
mod order;
mod organize;
mod rewrite;
mod scan;
mod served;
mod similar;
mod takeout;

pub use dates::date_from_file_name;
pub use format::{Format, kind_from_extension, sniff};
pub use hash::{Hashes, Interrupted, Sha1Stream, hash_file};
pub use marker::{Marker, MarkerError, append_marker, prove_marked, write_marked_copy};
pub use metadata::{LocalMetadata, audit, export_csv, export_json, read_metadata};
pub use order::sort_files;
pub use organize::{claim_unique_path, output_folder, safe_file_name, set_modified};
pub use rewrite::{Correction, Privacy, RewriteError, write_corrected_copy, write_private_copy};
pub use scan::{Scan, ScannedFile, is_stable, scan};
pub use served::{ServedError, Shape, add_place, better_extension, read_shape, video_has_place};
pub use similar::{DuplicateGroup, DuplicateKind, LocalImage, group_duplicates, perceptual_hash};
pub use takeout::{TakeoutMetadata, find_takeout_sidecar, read_takeout};
