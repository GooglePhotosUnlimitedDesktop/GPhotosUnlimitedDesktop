//! The first builds had another name, and kept the user's data under it.

use std::path::{Path, PathBuf};

pub const NAME: &str = "Photon Harbor";

/// Moves the data of the former name to `now` once, and says where the data is.
/// While a program of that name has it open it stays there, so that starting
/// this one shows that window instead of an empty library.
pub fn adopt(now: PathBuf, former: &Path) -> PathBuf {
    if now.exists() || !former.is_dir() {
        return now;
    }
    match std::fs::rename(former, &now) {
        Ok(()) => now,
        Err(error) => {
            eprintln!("The data stays in its former folder for now: {error}");
            former.to_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_moves_once_and_is_never_replaced() {
        let base = tempfile::tempdir().unwrap();
        let (now, former) = (base.path().join("now"), base.path().join("former"));
        assert_eq!(adopt(now.clone(), &former), now, "nothing to move");
        std::fs::create_dir(&former).unwrap();
        std::fs::write(former.join("library.db"), "first").unwrap();
        assert_eq!(adopt(now.clone(), &former), now);
        assert!(!former.exists());
        std::fs::create_dir(&former).unwrap();
        std::fs::write(former.join("library.db"), "second").unwrap();
        assert_eq!(adopt(now.clone(), &former), now);
        assert_eq!(std::fs::read_to_string(now.join("library.db")).unwrap(), "first");
        assert!(former.exists());
    }

    #[test]
    fn data_in_use_is_reached_where_it_is() {
        let base = tempfile::tempdir().unwrap();
        let (now, former) = (base.path().join("now"), base.path().join("former"));
        let running = crate::instance::claim(&former).unwrap().unwrap();
        // Some systems move a folder in use, others refuse: either way the
        // running program is found.
        let data = adopt(now, &former);
        assert!(crate::instance::claim(&data).unwrap().is_none());
        drop(running);
    }
}
