// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where the service keeps each user's key file: one file per account in one folder. A write goes to a temporary file
//! and is renamed over the old one, so a power cut leaves the old key or the new one, never half of either.

use std::io::Write;
use std::path::PathBuf;

/// A user's key file, by the text of the account's SID.
pub trait Store {
    fn read(&self, user: &str) -> Result<Option<Vec<u8>>, String>;
    fn write(&self, user: &str, bytes: &[u8]) -> Result<(), String>;
    /// Whether a file was there to remove.
    fn delete(&self, user: &str) -> Result<bool, String>;
}

/// Whether `user` is the text of a SID (`S-1-5-21-...`) and nothing that could name another file.
pub fn valid_user(user: &str) -> bool {
    let mut parts = user.split('-');
    parts.next() == Some("S")
        && user.len() <= 184
        && user.split('-').skip(1).count() >= 3
        && user.split('-').skip(1).all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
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
        let tmp = self.dir.join(format!("{user}.tmp"));
        let fail = |what: &str, e: std::io::Error| format!("could not {what} the key file: {}", e.kind());
        std::fs::create_dir_all(&self.dir).map_err(|e| fail("make the folder of", e))?;
        let mut file = std::fs::File::create(&tmp).map_err(|e| fail("start", e))?;
        file.write_all(bytes).and_then(|_| file.sync_all()).map_err(|e| fail("write", e))?;
        drop(file);
        std::fs::rename(&tmp, &path).map_err(|e| fail("replace", e))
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
        for bad in ["", "S-1", "..\\x", "S-1-5-21-..", "S-1-5-a", "S-1-5-21/1", "X-1-5-21-1", "S-1--5-21"] {
            assert!(!valid_user(bad), "{bad}");
        }
    }

    #[test]
    fn a_key_file_is_written_read_replaced_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        let store = FileStore::new(dir.path().join("keys"));
        assert_eq!(store.read(USER).unwrap(), None);
        store.write(USER, b"one").unwrap();
        store.write(USER, b"two").unwrap();
        assert_eq!(store.read(USER).unwrap().as_deref(), Some(&b"two"[..]));
        assert!(store.delete(USER).unwrap());
        assert!(!store.delete(USER).unwrap());
        assert_eq!(store.read(USER).unwrap(), None);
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
