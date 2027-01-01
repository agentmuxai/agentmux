// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What hangs off a file or folder besides its contents: extended attributes
//! (on macOS, Finder tags and comments and resource forks) and, on Windows,
//! alternate data streams. A copy carries them over, so a move to another
//! volume, which copies and then deletes, keeps them.
//!
//! Best effort, as for times and permissions: a destination that can't keep
//! one still gets the contents.

use std::path::Path;

#[cfg(unix)]
pub(super) fn carry(from: &Path, to: &Path) {
    let Ok(names) = xattr::list(from) else { return };
    for name in names {
        let kept = xattr::get(from, &name)
            .and_then(|value| value.map_or(Ok(()), |value| xattr::set(to, &name, &value)));
        if let Err(e) = kept {
            tracing::debug!(path = %to.display(), attribute = ?name, error = %e, "fs.op: an extended attribute wasn't kept");
        }
    }
}

#[cfg(windows)]
pub(super) fn carry(from: &Path, to: &Path) {
    for stream in streams(from) {
        let named = |path: &Path| {
            let mut full = path.as_os_str().to_os_string();
            full.push(&stream);
            std::path::PathBuf::from(full)
        };
        let kept = std::fs::File::open(named(from)).and_then(|mut read| {
            std::io::copy(&mut read, &mut std::fs::File::create(named(to))?)
        });
        if let Err(e) = kept {
            tracing::debug!(path = %to.display(), stream = ?stream, error = %e, "fs.op: a data stream wasn't kept");
        }
    }
}

/// The alternate data streams of `path`, each as `:name:$DATA`.
#[cfg(windows)]
fn streams(path: &Path) -> Vec<std::ffi::OsString> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{
        FindClose, FindFirstStreamW, FindNextStreamW, FindStreamInfoStandard, WIN32_FIND_STREAM_DATA,
    };

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut found = Vec::new();
    // SAFETY: all zeros is a valid value of this plain structure.
    let mut data: WIN32_FIND_STREAM_DATA = unsafe { std::mem::zeroed() };
    let out = (&mut data as *mut WIN32_FIND_STREAM_DATA).cast();
    // SAFETY: `wide` ends in NUL and outlives the call; `out` points at the
    // structure this information level fills.
    let search = unsafe { FindFirstStreamW(wide.as_ptr(), FindStreamInfoStandard, out, 0) };
    if search == INVALID_HANDLE_VALUE {
        return found;
    }
    loop {
        let len = data.cStreamName.iter().position(|c| *c == 0).unwrap_or(data.cStreamName.len());
        let name = std::ffi::OsString::from_wide(&data.cStreamName[..len]);
        // `::$DATA` is the contents themselves, copied already.
        if name.as_os_str() != std::ffi::OsStr::new("::$DATA") {
            found.push(name);
        }
        let out = (&mut data as *mut WIN32_FIND_STREAM_DATA).cast();
        // SAFETY: `search` is open, and `out` is as above.
        if unsafe { FindNextStreamW(search, out) } == 0 {
            break;
        }
    }
    // SAFETY: closes the search opened above, once.
    unsafe { FindClose(search) };
    found
}
