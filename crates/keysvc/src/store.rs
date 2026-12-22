// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where the service keeps each user's key file: one file per account in one folder. A write goes to a temporary file
//! and is renamed over the old one, so a power cut leaves the old key or the new one, never half of either. The folder is
//! made, and locked to the system and administrators, by the install; the store never makes it, so a missing folder is an
//! error and not one with the default access list of its parent.

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static WRITES: AtomicU64 = AtomicU64::new(0);

/// A user's key file, by the text of the account's SID.
pub trait Store {
    fn read(&self, user: &str) -> Result<Option<Vec<u8>>, String>;
    fn write(&self, user: &str, bytes: &[u8]) -> Result<(), String>;
    fn delete(&self, user: &str) -> Result<bool, String>;
}

/// Whether `user` is the text of a SID (`S-1-5-21-...`) and nothing that could name another file.
pub fn valid_user(user: &str) -> bool {
    let mut parts = user.split('-');
    parts.next() == Some("S")
        && user.len() <= 184
        && user.split('-').skip(1).count() >= 3
        && user
            .split('-')
            .skip(1)
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

pub struct FileStore {
    dir: PathBuf,
}

impl FileStore {
    pub fn new(dir: PathBuf) -> FileStore {
        FileStore { dir }
    }

    fn path(&self, user: &str) -> Result<PathBuf, String> {
        if !valid_user(user) {
            return Err("not an account".into());
        }
        Ok(self.dir.join(format!("{user}.key")))
    }
}

impl Store for FileStore {
    fn read(&self, user: &str) -> Result<Option<Vec<u8>>, String> {
        match std::fs::read(self.path(user)?) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("could not read the key file: {}", e.kind())),
        }
    }

    fn write(&self, user: &str, bytes: &[u8]) -> Result<(), String> {
        let path = self.path(user)?;
        let n = WRITES.fetch_add(1, Ordering::Relaxed);
        let tmp = self
            .dir
            .join(format!("{user}.{}.{n}.tmp", std::process::id()));
        let fail =
            |what: &str, e: std::io::Error| format!("could not {what} the key file: {}", e.kind());
        let written = (|| {
            let mut file = std::fs::File::create_new(&tmp).map_err(|e| fail("start", e))?;
            file.write_all(bytes)
                .and_then(|_| file.sync_all())
                .map_err(|e| fail("write", e))?;
            drop(file);
            std::fs::rename(&tmp, &path).map_err(|e| fail("replace", e))
        })();
        if written.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        written
    }

    fn delete(&self, user: &str) -> Result<bool, String> {
        match std::fs::remove_file(self.path(user)?) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(format!("could not remove the key file: {}", e.kind())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const USER: &str = "S-1-5-21-1-2-3-1001";

    #[test]
    fn only_the_text_of_an_account_names_a_file() {
        assert!(valid_user(USER));
        for bad in [
            "",
            "S-1",
            "..\\x",
            "S-1-5-21-..",
            "S-1-5-a",
            "S-1-5-21/1",
            "X-1-5-21-1",
            "S-1--5-21",
        ] {
            assert!(!valid_user(bad), "{bad}");
        }
    }

    #[test]
    fn a_key_file_is_written_read_replaced_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        let store = FileStore::new(dir.path().to_path_buf());
        assert_eq!(store.read(USER).unwrap(), None);
        store.write(USER, b"one").unwrap();
        store.write(USER, b"two").unwrap();
        assert_eq!(store.read(USER).unwrap().as_deref(), Some(&b"two"[..]));
        assert!(store.delete(USER).unwrap());
        assert!(!store.delete(USER).unwrap());
        assert_eq!(store.read(USER).unwrap(), None);
    }

    #[test]
    fn a_missing_folder_is_an_error_and_is_not_made() {
        let dir = tempfile::tempdir().unwrap();
        let store = FileStore::new(dir.path().join("keys"));
        assert!(store.write(USER, b"x").is_err());
        assert!(!dir.path().join("keys").exists());
    }

    #[test]
    fn a_failed_write_leaves_no_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let store = FileStore::new(dir.path().to_path_buf());
        std::fs::create_dir(dir.path().join(format!("{USER}.key"))).unwrap();
        assert!(store.write(USER, b"x").is_err());
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from(format!("{USER}.key"))]);
    }

    #[test]
    fn a_name_that_is_not_an_account_touches_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let store = FileStore::new(dir.path().to_path_buf());
        assert!(store.write("..\\evil", b"x").is_err());
        assert!(store.read("../x").is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
