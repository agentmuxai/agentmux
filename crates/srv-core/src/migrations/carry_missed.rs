// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What an update could not copy into a version's data: recorded there, tried again at every start, and read by the
//! cleanup of old version folders ([`CARRY_MISSED_FILE`]).

use std::path::{Path, PathBuf};

use super::carry_forward::{copy_private, make_dir_private, CARRY_MISSED_FILE, WRITE_ONCE_DIRS};

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct Missed {
    /// The older version's data folder.
    source: PathBuf,
    /// The folder in it.
    name: String,
}

fn read_missed(data_dir: &Path) -> std::io::Result<Vec<Missed>> {
    match std::fs::read(data_dir.join(CARRY_MISSED_FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

fn write_missed(data_dir: &Path, missed: &[Missed]) -> Result<(), String> {
    let path = data_dir.join(CARRY_MISSED_FILE);
    let done = if missed.is_empty() {
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    } else {
        serde_json::to_vec_pretty(missed).map_err(std::io::Error::other).and_then(|bytes| std::fs::write(&path, bytes))
    };
    done.map_err(|e| format!("can't record what was not copied in {}: {e}", path.display()))
}

/// Records in `db_dir`'s data what is not there: the folders this copy failed on, and what the source had itself not
/// received. An update that cannot record it stops: nothing else would keep the older copy.
pub(super) fn record_missed(source: &Path, db_dir: &Path, failed: Vec<&str>) -> Result<(), String> {
    let (Some(from), Some(to)) = (source.parent(), db_dir.parent()) else { return Ok(()) };
    let Ok(mut missed) = read_missed(from) else {
        // Not readable: taken along as it is, and while it is here no older version is cleared away.
        return std::fs::copy(from.join(CARRY_MISSED_FILE), to.join(CARRY_MISSED_FILE)).map(|_| ()).map_err(|e| format!("can't take along what was not copied before: {e}"));
    };
    for name in failed {
        let entry = Missed { source: from.to_path_buf(), name: name.to_string() };
        if !missed.contains(&entry) {
            missed.push(entry);
        }
    }
    write_missed(to, &missed)
}

/// Tries again what an update could not copy into `data`. A file that is here already stays as it is.
pub(super) fn retry_missed(data: &Path) {
    let Ok(missed) = read_missed(data) else { return };
    let before = missed.len();
    let left: Vec<Missed> = missed
        .into_iter()
        .filter(|m| match copy_what_is_missing(&m.source.join(&m.name), &data.join(&m.name), WRITE_ONCE_DIRS.contains(&m.name.as_str())) {
            Ok(()) => false,
            Err(e) => {
                tracing::warn!(folder = %m.name, error = %e, "carry-forward: still not copied; the older version keeps it");
                true
            }
        })
        .collect();
    if left.len() != before {
        if let Err(e) = write_missed(data, &left) {
            tracing::warn!(error = %e, "carry-forward: the record stands");
        }
    }
}

/// Copies into `dst` every file of `src` that `dst` does not have. A `src` that is gone leaves nothing to wait for.
fn copy_what_is_missing(src: &Path, dst: &Path, write_once: bool) -> Result<(), String> {
    let entries = match std::fs::read_dir(src) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    make_dir_private(dst)?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        let to = dst.join(entry.file_name());
        if kind.is_dir() {
            copy_what_is_missing(&entry.path(), &to, write_once)?;
        } else if kind.is_file() && !to.exists() && !(write_once && std::fs::hard_link(entry.path(), &to).is_ok()) {
            copy_private(&entry.path(), &to)?;
        }
    }
    Ok(())
}

/// The names of the version folders that hold something not yet copied into `data`. `None` when the record cannot be read.
pub(crate) fn missed_from(data: &Path) -> Option<Vec<String>> {
    let missed = read_missed(data).ok()?;
    Some(missed.iter().filter_map(|m| Some(m.source.parent()?.file_name()?.to_str()?.to_string())).collect())
}
