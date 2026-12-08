// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Read-only sharing of one file or one folder of the Editor with a person
//! (docs/specs/SPEC_PEOPLE_2026_12_07.md §3.2, §4.2, §5 PR 5).
//!
//! This is the serving core, and nothing more: [`read_shared`] takes a person id that something else has **already
//! attributed** (the LAN gate's envelope, in the spec's §4.3) and a requested path, and answers with the file's text or
//! a folder's listing, or a refusal. It is plain functions with no route: no transport for a person's request exists
//! yet, and nothing here is reachable from the window's RPC, an agent or the network.
//!
//! **The grant decides, and `Store::people_may` is the only thing that reads it.** The requested path is first
//! resolved to its real path (every link, `..`, case and 8.3 name, see [`super::people_editor_path`]); that resolution
//! reads no file and lists no folder, it only names the target. Then `people_may(person, "editor_path", real path,
//! "read")` is asked, and only if it says yes is the file opened or the folder listed. So a link that leaves a
//! shared folder resolves outside it and is refused, a sibling or a parent is refused, and the requester cannot make
//! the grant match a path it was not written for.
//!
//! **One refusal for everything before the grant**: a path that is not shared, does not exist, is not allowed in
//! text, or cannot be read answers [`SharedReadError::Refused`], so the answer is no oracle for what exists outside
//! what is shared. Only after the grant matched can a request be told it is too large or not text.
//!
//! **Limits**: a file over [`MAX_FILE_BYTES`] (5 MiB) is refused, a file that is not UTF-8 text (a NUL byte, bad
//! UTF-8) is refused as binary, a special file (device, pipe, socket) is refused, a listing is cut at
//! [`MAX_LISTING`] entries. The file is read through the handle that was checked, with the size taken from that
//! handle, and the path is resolved a second time after the read: if it now resolves elsewhere (a link swapped
//! in during the read) the answer is dropped.
//!
//! **Audit**: every successful read adds one row through a [`PersonAccessSink`] (who, what, when, `read`, never the
//! content). The Audit has no store for a person's access yet, so the sink is the seam its first user fills; a caller
//! must pass one, so a read can never be unrecorded by omission.

use std::io::Read;
use std::path::Path;

use serde::Serialize;

use super::people_editor_path::{canonical, spelled, Canonical};
use crate::backend::storage::store::Store;

/// The largest file served, in bytes.
pub(crate) const MAX_FILE_BYTES: u64 = 5 * 1024 * 1024;
/// The most entries one folder listing returns.
pub(crate) const MAX_LISTING: usize = 2000;

const KIND: &str = "editor_path";

/// One access by a person, as the sharer's Audit records it: no content, only that it happened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PersonAccess {
    pub(crate) person_id: String,
    /// The kind of thing shared (`editor_path`).
    pub(crate) kind: &'static str,
    /// What was read: the real path (a folder with its trailing `/`).
    pub(crate) target: String,
    /// `read`.
    pub(crate) mode: &'static str,
    pub(crate) at_ms: i64,
}

/// Where a person's accesses are recorded for the sharer's Audit. Called once for every request that is served,
/// before the answer is returned; never called for a refusal.
pub(crate) trait PersonAccessSink {
    fn record(&self, access: &PersonAccess);
}

/// Why nothing was served.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SharedReadError {
    /// Not shared, revoked, not one of your people, bad or missing path, a link out, a special file, unreadable:
    /// all one answer.
    Refused,
    /// Shared, but over [`MAX_FILE_BYTES`].
    TooLarge,
    /// Shared, but not UTF-8 text.
    Binary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SharedFile {
    /// The real path.
    pub(crate) path: String,
    pub(crate) size: u64,
    pub(crate) text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SharedEntry {
    pub(crate) name: String,
    pub(crate) is_dir: bool,
    pub(crate) size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SharedFolder {
    /// The real path, with its trailing `/`.
    pub(crate) path: String,
    /// Folders first, then by name.
    pub(crate) entries: Vec<SharedEntry>,
    /// More entries than [`MAX_LISTING`]: the rest are not listed.
    pub(crate) truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum SharedRead {
    File(SharedFile),
    Folder(SharedFolder),
}

/// Serve `requested` to `person_id` if, and only if, an unrevoked read grant covers its real path.
pub(crate) fn read_shared(
    store: &Store,
    sink: &dyn PersonAccessSink,
    person_id: &str,
    requested: &str,
    now_ms: i64,
) -> Result<SharedRead, SharedReadError> {
    let c = canonical(requested).ok_or(SharedReadError::Refused)?;
    let may = |r: &str| store.people_may(person_id, KIND, r, "read");
    let (file_ok, dir_ok) = (may(&c.file_ref), may(&c.dir_ref));
    if !file_ok && !dir_ok {
        return Err(SharedReadError::Refused);
    }
    // The kind of the thing decides which spelling of the grant must have matched: a file needs a grant that covers
    // the file, a folder one that covers the folder. Metadata of the resolved path is not content.
    let what = std::fs::metadata(&c.os).map_err(|_| SharedReadError::Refused)?;
    let (served, target) = if what.is_file() && file_ok {
        (read_file(&c, requested)?, c.file_ref.clone())
    } else if what.is_dir() && dir_ok {
        (list_folder(store, person_id, &c), c.dir_ref.clone())
    } else {
        return Err(SharedReadError::Refused);
    };
    sink.record(&PersonAccess {
        person_id: person_id.to_string(),
        kind: KIND,
        target,
        mode: "read",
        at_ms: now_ms,
    });
    Ok(served)
}

fn read_file(c: &Canonical, requested: &str) -> Result<SharedRead, SharedReadError> {
    let mut file = open_plain(&c.os).ok_or(SharedReadError::Refused)?;
    let meta = file.metadata().map_err(|_| SharedReadError::Refused)?;
    if !meta.is_file() {
        return Err(SharedReadError::Refused);
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(SharedReadError::TooLarge);
    }
    let mut bytes = Vec::new();
    // One byte past the cap: a file that grew after the size check is still caught.
    (&mut file)
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| SharedReadError::Refused)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(SharedReadError::TooLarge);
    }
    // A link swapped into the path while it was being read is a different file than the one the grant covered.
    if canonical(requested).map(|again| again.file_ref) != Some(c.file_ref.clone()) {
        return Err(SharedReadError::Refused);
    }
    if bytes.contains(&0) {
        return Err(SharedReadError::Binary);
    }
    let size = bytes.len() as u64;
    let text = String::from_utf8(bytes).map_err(|_| SharedReadError::Binary)?;
    Ok(SharedRead::File(SharedFile {
        path: c.file_ref.clone(),
        size,
        text,
    }))
}

/// Open for reading without following a link at the last segment and without blocking on a pipe.
#[cfg(unix)]
fn open_plain(path: &Path) -> Option<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()
}

#[cfg(not(unix))]
fn open_plain(path: &Path) -> Option<std::fs::File> {
    std::fs::OpenOptions::new().read(true).open(path).ok()
}

/// The entries of a folder the grant covers. An entry that is itself a link is listed only if where it really
/// leads is also covered, so a listing never offers a way out of the folder; an entry that is not a file or a folder
/// (a device, a pipe) is left out.
fn list_folder(store: &Store, person_id: &str, c: &Canonical) -> SharedRead {
    let mut entries = Vec::new();
    let mut truncated = false;
    if let Ok(dir) = std::fs::read_dir(&c.os) {
        for entry in dir.flatten() {
            if entries.len() >= MAX_LISTING {
                truncated = true;
                break;
            }
            if let Some(e) = listed(store, person_id, c, &entry) {
                entries.push(e);
            }
        }
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    SharedRead::Folder(SharedFolder {
        path: c.dir_ref.clone(),
        entries,
        truncated,
    })
}

fn listed(
    store: &Store,
    person_id: &str,
    c: &Canonical,
    entry: &std::fs::DirEntry,
) -> Option<SharedEntry> {
    let name = entry.file_name().into_string().ok()?;
    let real = std::fs::canonicalize(entry.path()).ok()?;
    let real_ref = spelled(&real)?;
    let meta = std::fs::metadata(&real).ok()?;
    let is_dir = meta.is_dir();
    if !is_dir && !meta.is_file() {
        return None;
    }
    // Where an ordinary entry really is: right under the folder. Anything else is a link, and goes through the grant.
    let in_place = real_ref == format!("{}{}", c.dir_ref, name);
    if !in_place {
        let asked = if is_dir {
            format!("{real_ref}/")
        } else {
            real_ref
        };
        if !store.people_may(person_id, KIND, &asked, "read") {
            return None;
        }
    }
    Some(SharedEntry {
        name,
        is_dir,
        size: if is_dir { 0 } else { meta.len() },
    })
}

#[cfg(test)]
#[path = "people_editor_tests.rs"]
mod tests;
