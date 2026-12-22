// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Replaces a local file's contents so that a failed save leaves the old file whole: a temporary file in the same
//! folder, flushed, then put in the file's place. The file keeps its permissions and owner (on Windows its access
//! list and attributes too). Where a replacement can't keep those, the file is written in place.

use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Writes `bytes` to `path`, which must already be resolved (a symlink's target, not the link).
pub(super) fn save_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    save_whole_with(path, &mut |out| out.write_all(bytes))
}

/// [`save_whole`] with the contents written by `fill`.
fn save_whole_with(path: &Path, fill: &mut dyn FnMut(&mut File) -> io::Result<()>) -> io::Result<()> {
    let old = match std::fs::metadata(path) {
        Ok(meta) => Some(meta),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    if let Some(old) = &old {
        // As a write in place would: a read-only file is refused.
        OpenOptions::new().write(true).open(path)?;
        if has_other_names(old) {
            return write_in_place(path, fill);
        }
    }
    let temp = sibling(path, "tmp");
    let file = match create_temp(&temp, old.as_ref()) {
        Ok(Some(file)) => file,
        // A folder that takes no new file, or an owner a new file can't be given.
        Ok(None) => return write_in_place(path, fill),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => return write_in_place(path, fill),
        Err(e) => return Err(e),
    };
    if let Err(e) = write_and_sync(file, fill) {
        let _ = std::fs::remove_file(&temp);
        return Err(e);
    }
    if put_in_place(&temp, path, old.is_some()).is_ok() {
        return Ok(());
    }
    // Another program holds the file in a way that allows a write but not a replacement.
    let _ = std::fs::remove_file(&temp);
    write_in_place(path, fill)
}

fn write_and_sync(mut file: File, fill: &mut dyn FnMut(&mut File) -> io::Result<()>) -> io::Result<()> {
    fill(&mut file)?;
    file.sync_all()
}

fn write_in_place(path: &Path, fill: &mut dyn FnMut(&mut File) -> io::Result<()>) -> io::Result<()> {
    let file = OpenOptions::new().write(true).create(true).truncate(true).open(path)?;
    write_and_sync(file, fill)
}

/// A name beside `path` that nothing else uses.
fn sibling(path: &Path, kind: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let name: String = path.file_name().map(|n| n.to_string_lossy().chars().take(60).collect()).unwrap_or_default();
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    path.with_file_name(format!(".{name}.amux-{}-{n}.{kind}", std::process::id()))
}

/// Whether another name points at this file: replacing it would leave that name with the old contents.
#[cfg(unix)]
fn has_other_names(meta: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    meta.nlink() > 1
}

#[cfg(not(unix))]
fn has_other_names(_meta: &Metadata) -> bool {
    false
}

/// The temporary file, with the old file's owner and permissions, or None when it can't be given its owner.
#[cfg(unix)]
fn create_temp(temp: &Path, old: Option<&Metadata>) -> io::Result<Option<File>> {
    use std::os::unix::fs::{fchown, MetadataExt, OpenOptionsExt};
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    if old.is_some() {
        options.mode(0o600); // nobody else reads it before it has the old file's permissions
    }
    let file = options.open(temp)?;
    let Some(old) = old else { return Ok(Some(file)) };
    let new = file.metadata()?;
    let owned = (new.uid(), new.gid()) == (old.uid(), old.gid()) || fchown(&file, Some(old.uid()), Some(old.gid())).is_ok();
    // After the owner: changing it clears the set-id bits.
    if !owned || file.set_permissions(old.permissions()).is_err() {
        drop(file);
        let _ = std::fs::remove_file(temp);
        return Ok(None);
    }
    Ok(Some(file))
}

#[cfg(not(unix))]
fn create_temp(temp: &Path, _old: Option<&Metadata>) -> io::Result<Option<File>> {
    OpenOptions::new().write(true).create_new(true).open(temp).map(Some)
}

#[cfg(not(windows))]
fn put_in_place(temp: &Path, path: &Path, _replaces: bool) -> io::Result<()> {
    std::fs::rename(temp, path)
}

/// `ReplaceFileW` keeps the replaced file's access list, attributes and streams, which a rename would not. The
/// backup name keeps the old file reachable if the replacement stops half-way.
#[cfg(windows)]
fn put_in_place(temp: &Path, path: &Path, replaces: bool) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{ReplaceFileW, REPLACEFILE_IGNORE_MERGE_ERRORS};
    if !replaces {
        return std::fs::rename(temp, path);
    }
    let wide = |p: &Path| p.as_os_str().encode_wide().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let backup = sibling(path, "old");
    // SAFETY: the three names are NUL-terminated and live across the call; the two reserved pointers are null.
    let replaced = unsafe {
        ReplaceFileW(
            wide(path).as_ptr(),
            wide(temp).as_ptr(),
            wide(&backup).as_ptr(),
            REPLACEFILE_IGNORE_MERGE_ERRORS,
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    if replaced == 0 {
        let error = io::Error::last_os_error();
        if !path.exists() {
            std::fs::rename(&backup, path)?;
        }
        return Err(error);
    }
    let _ = std::fs::remove_file(&backup);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leftovers(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn a_write_that_fails_part_way_leaves_the_old_file_whole() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("notes.txt");
        std::fs::write(&file, "the old contents").unwrap();
        let failed = save_whole_with(&file, &mut |out| {
            out.write_all(b"the ne")?;
            Err(io::Error::from(io::ErrorKind::StorageFull))
        });
        assert_eq!(failed.unwrap_err().kind(), io::ErrorKind::StorageFull);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "the old contents");
        assert_eq!(leftovers(dir.path()), ["notes.txt"]);
    }

    #[test]
    fn a_save_replaces_the_contents_and_makes_a_new_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("notes.txt");
        save_whole(&file, b"first").unwrap();
        save_whole(&file, b"second").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"second");
        assert_eq!(leftovers(dir.path()), ["notes.txt"]);
    }

    #[test]
    fn a_read_only_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("locked.txt");
        std::fs::write(&file, "kept").unwrap();
        let mut permissions = std::fs::metadata(&file).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&file, permissions.clone()).unwrap();
        // Root writes a read-only file, in place or not: nothing to check then.
        if OpenOptions::new().write(true).open(&file).is_err() {
            assert!(save_whole(&file, b"new").is_err());
            assert_eq!(std::fs::read_to_string(&file).unwrap(), "kept");
        }
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(&file, permissions).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_save_keeps_the_mode_and_a_second_name() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("run.sh");
        std::fs::write(&script, "old").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o750)).unwrap();
        save_whole(&script, b"new").unwrap();
        assert_eq!(std::fs::metadata(&script).unwrap().permissions().mode() & 0o7777, 0o750);

        let other = dir.path().join("other-name");
        std::fs::hard_link(&script, &other).unwrap();
        save_whole(&script, b"both").unwrap();
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "both");
    }
}
