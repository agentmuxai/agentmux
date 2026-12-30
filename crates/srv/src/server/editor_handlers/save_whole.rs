// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Replaces a local file's contents so that a failed save leaves the old file whole: a temporary file in the same
//! folder, flushed, then put in the file's place. The file keeps its permissions and owner (on Windows its access
//! list and attributes too). Where a replacement can't keep what the file has (another name, an access list or
//! attributes on Unix, an owner that can't be given), it is written in place.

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
        let existing = OpenOptions::new().write(true).open(path)?;
        if has_other_names(&existing, old) || has_access_list_or_attributes(&existing) {
            drop(existing);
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
    // A folder's default access list gives a new file entries the old one did not have, and taking the old file's
    // permissions switches them on: others could then read it.
    if old.is_some() && has_access_list_or_attributes(&file) {
        drop(file);
        let _ = std::fs::remove_file(&temp);
        return write_in_place(path, fill);
    }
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
fn has_other_names(_file: &File, meta: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    meta.nlink() > 1
}

#[cfg(windows)]
fn has_other_names(file: &File, _meta: &Metadata) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION};
    // SAFETY: the struct is plain integers, filled by the call from a handle open for as long as `file`.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    let read = unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) };
    // Not known counts as another name: writing in place is right either way.
    read == 0 || info.nNumberOfLinks > 1
}

/// Whether the file has an access list or an attribute that a new file would not get.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn has_access_list_or_attributes(file: &File) -> bool {
    // On nearly every file where they exist at all, so no reason to write in place.
    const ON_EVERY_FILE: [&[u8]; 5] =
        [b"security.selinux", b"security.ima", b"security.evm", b"com.apple.provenance", b"com.apple.lastuseddate#PS"];
    let names = match attribute_names(file) {
        Ok(names) => names,
        // A filesystem with no attributes has none to lose.
        Err(e) if e.raw_os_error() == Some(libc::ENOTSUP) => Vec::new(),
        Err(_) => return true,
    };
    names.split(|b| *b == 0).any(|name| !name.is_empty() && !ON_EVERY_FILE.contains(&name)) || has_mac_access_list(file)
}

/// Windows keeps them through `ReplaceFileW`.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn has_access_list_or_attributes(_file: &File) -> bool {
    false
}

/// The NUL-separated names of the file's extended attributes (a Linux access list is one of them).
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn attribute_names(file: &File) -> io::Result<Vec<u8>> {
    use std::os::fd::AsRawFd;
    let mut names = vec![0u8; 4096]; // a longer list is an error, and so written in place
    // SAFETY: the buffer is `names`, passed with its length.
    #[cfg(target_os = "linux")]
    let len = unsafe { libc::flistxattr(file.as_raw_fd(), names.as_mut_ptr().cast(), names.len()) };
    #[cfg(target_os = "macos")]
    let len = unsafe { libc::flistxattr(file.as_raw_fd(), names.as_mut_ptr().cast(), names.len(), 0) };
    if len < 0 {
        return Err(io::Error::last_os_error());
    }
    names.truncate(len as usize);
    Ok(names)
}

#[cfg(target_os = "linux")]
fn has_mac_access_list(_file: &File) -> bool {
    false
}

/// A macOS access list is not listed with the attributes.
#[cfg(target_os = "macos")]
fn has_mac_access_list(file: &File) -> bool {
    use std::os::fd::AsRawFd;
    unsafe extern "C" {
        fn acl_get_fd_np(fd: libc::c_int, kind: libc::c_int) -> *mut libc::c_void;
        fn acl_free(object: *mut libc::c_void) -> libc::c_int;
    }
    const ACL_TYPE_EXTENDED: libc::c_int = 0x100;
    // SAFETY: an open descriptor; a result that is not null is freed once.
    unsafe {
        let list = acl_get_fd_np(file.as_raw_fd(), ACL_TYPE_EXTENDED);
        if list.is_null() {
            return false;
        }
        acl_free(list);
    }
    true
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

    #[test]
    fn a_save_keeps_a_second_name_of_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("notes.txt");
        let other = dir.path().join("other-name.txt");
        std::fs::write(&file, "old").unwrap();
        std::fs::hard_link(&file, &other).unwrap();
        save_whole(&file, b"both").unwrap();
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "both");
    }

    /// Stays when a file is written in place and changes when it is replaced.
    #[cfg(unix)]
    fn inode(path: &Path) -> u64 {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path).unwrap().ino()
    }

    #[cfg(unix)]
    #[test]
    fn a_plain_file_is_replaced_not_written_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("plain.txt");
        std::fs::write(&file, "old").unwrap();
        let before = inode(&file);
        save_whole(&file, b"new").unwrap();
        assert_ne!(inode(&file), before);
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_file_with_an_attribute_of_its_own_is_written_in_place() {
        use std::os::fd::AsRawFd;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("tagged.txt");
        std::fs::write(&file, "old").unwrap();
        let handle = OpenOptions::new().write(true).open(&file).unwrap();
        let name = c"user.amux-test";
        // SAFETY: a NUL-terminated name and a one-byte value.
        #[cfg(target_os = "linux")]
        let set = unsafe { libc::fsetxattr(handle.as_raw_fd(), name.as_ptr(), b"1".as_ptr().cast(), 1, 0) };
        #[cfg(target_os = "macos")]
        let set = unsafe { libc::fsetxattr(handle.as_raw_fd(), name.as_ptr(), b"1".as_ptr().cast(), 1, 0, 0) };
        if set != 0 {
            return; // a filesystem that takes no attributes
        }
        drop(handle);
        let before = inode(&file);
        save_whole(&file, b"new").unwrap();
        assert_eq!(inode(&file), before);
        assert!(has_access_list_or_attributes(&File::open(&file).unwrap()));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_file_with_an_access_list_is_written_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("shared.txt");
        std::fs::write(&file, "old").unwrap();
        #[cfg(target_os = "linux")]
        let (tool, args) = ("setfacl", ["-m", "u:nobody:r"]);
        #[cfg(target_os = "macos")]
        let (tool, args) = ("chmod", ["+a", "everyone allow read"]);
        // `setfacl` is not on every Linux, and not every filesystem takes an access list.
        if !std::process::Command::new(tool).args(args).arg(&file).status().is_ok_and(|s| s.success()) {
            return;
        }
        let before = inode(&file);
        save_whole(&file, b"new").unwrap();
        assert_eq!(inode(&file), before);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_folder_with_a_default_access_list_gets_the_file_written_in_place() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("private.txt");
        // Made before the folder has a default list, so it has none of its own.
        std::fs::write(&file, "old").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
        // `setfacl` is not on every Linux, and not every filesystem takes an access list.
        let default_list = std::process::Command::new("setfacl").args(["-d", "-m", "u:nobody:r"]).arg(dir.path()).status();
        if !default_list.is_ok_and(|s| s.success()) {
            return;
        }
        let before = inode(&file);
        save_whole(&file, b"new").unwrap();
        assert_eq!(inode(&file), before);
        assert!(!has_access_list_or_attributes(&File::open(&file).unwrap()));
        assert_eq!(leftovers(dir.path()), ["private.txt"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_save_keeps_the_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("run.sh");
        std::fs::write(&script, "old").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o750)).unwrap();
        save_whole(&script, b"new").unwrap();
        assert_eq!(std::fs::metadata(&script).unwrap().permissions().mode() & 0o7777, 0o750);
    }
}
