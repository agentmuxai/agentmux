// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What an update carried of the move folders (`DATA_ROOT_DIRS`), so that the originals can be retired even after the new
//! version's copy is gone: a move resumed or brought back deletes it.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::Path;

use super::carry_forward::DATA_ROOT_DIRS;
use super::carry_missed::same_bytes;

/// In a version's `data/db/`: one `<sha256> <folder>/<file>` a line.
const CARRIED_FILES: &str = "carried-files";

/// Records in `db_dir` which files of the older data root `from` the new one, `to`, now holds with the same bytes.
pub(super) fn write(from: &Path, to: &Path, db_dir: &Path) {
    let mut carried = String::new();
    for name in DATA_ROOT_DIRS {
        let Ok(entries) = std::fs::read_dir(from.join(name)) else { continue };
        for entry in entries.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file())) {
            let dst = to.join(name).join(entry.file_name());
            if !same_bytes(&entry.path(), &dst) {
                continue;
            }
            if let Some(digest) = digest_of(&dst) {
                carried.push_str(&line(&digest, name, &entry.file_name()));
                carried.push('\n');
            }
        }
    }
    // Without the record an original whose copy is gone stays, which loses nothing.
    if let Err(e) = std::fs::write(db_dir.join(CARRIED_FILES), carried) {
        tracing::warn!(error = %e, "carry-forward: couldn't record what was carried");
    }
}

/// Removes from the older data root `older` each file that the data root `data_dir` holds with the same bytes, or that was
/// carried into it and is still as it was then.
pub(super) fn retire(older: &Path, data_dir: &Path) {
    let carried = std::fs::read_to_string(data_dir.join("db").join(CARRIED_FILES)).unwrap_or_default();
    let carried: HashSet<&str> = carried.lines().collect();
    for name in DATA_ROOT_DIRS {
        let Ok(entries) = std::fs::read_dir(older.join(name)) else { continue };
        for entry in entries.flatten() {
            let src = entry.path();
            let held = same_bytes(&src, &data_dir.join(name).join(entry.file_name()));
            let was_carried = || digest_of(&src).is_some_and(|d| carried.contains(line(&d, name, &entry.file_name()).as_str()));
            if held || was_carried() {
                let _ = std::fs::remove_file(src);
            }
        }
    }
}

/// A line of [`CARRIED_FILES`].
fn line(digest: &str, folder: &str, file: &OsStr) -> String {
    format!("{digest} {folder}/{}", file.to_string_lossy())
}

/// The SHA-256 of a file's content, read a piece at a time: an archive can be gigabytes.
fn digest_of(path: &Path) -> Option<String> {
    use sha2::Digest as _;
    let mut file = std::fs::File::open(path).ok()?;
    let mut hasher = sha2::Sha256::new();
    std::io::copy(&mut file, &mut hasher).ok()?;
    Some(hex::encode(hasher.finalize()))
}

#[cfg(test)]
#[path = "carry_record_tests.rs"]
mod tests;
