// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The folders an update takes into a version's data, one entry at a time and each whole, and what did not arrive: that is
//! recorded there ([`CARRY_MISSED_FILE`]), tried again at every start, and read by the cleanup of old version folders.

use std::fs::FileType;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::Duration;

use super::carry_forward::{
    carried_from_name, copy_private, make_dir_private, CARRY_MISSED_FILE, DATA_ROOT_COPIED_DIRS, DATA_ROOT_DIRS,
    PRE_VERSIONING, WRITE_ONCE_DIRS,
};

/// Folders under a data root that are not taken whole: their own entries are. An agent's Antigravity folder is
/// `agy-keys/agents/<agent>`.
const HOLDS_ENTRIES: [&str; 1] = ["agy-keys/agents"];

/// The extension of a name that is still being copied.
const PART: &str = "carrying";

/// How long the try of a normal start runs before the supervisor is told to wait: well inside the 30 s it gives srv, and far
/// longer than it takes to find that there is nothing it can copy.
const SLOW_RETRY: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct Missed {
    /// The older version that has it: the name of its folder, or [`PRE_VERSIONING`]. Looked for beside this one, so that a
    /// folder of versions that is moved as a whole is still found.
    from: String,
    /// Where it is under that version's data folder: an entry, or a whole folder that could not be read.
    path: String,
}

fn read_missed(data_dir: &Path) -> std::io::Result<Vec<Missed>> {
    match std::fs::read(data_dir.join(CARRY_MISSED_FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| std::io::Error::new(ErrorKind::InvalidData, e)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

/// Writes the record whole or not at all: half of one could be neither tried again nor cleared.
fn write_missed(data_dir: &Path, missed: &[Missed]) -> Result<(), String> {
    use std::io::Write;
    let path = data_dir.join(CARRY_MISSED_FILE);
    let done = if missed.is_empty() {
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    } else {
        let part = path.with_extension("json.part");
        serde_json::to_vec_pretty(missed)
            .map_err(std::io::Error::other)
            .and_then(|bytes| {
                let mut file = std::fs::File::create(&part)?;
                file.write_all(&bytes)?;
                file.sync_all()
            })
            .and_then(|()| std::fs::rename(&part, &path))
    };
    done.map_err(|e| format!("can't record what was not copied in {}: {e}", path.display()))
}

/// Records in `db_dir`'s data what is not there: what this copy from `source` (an older `data/db/`) did not take, and what the
/// source had itself not received. An update that cannot record it stops: nothing else would keep the older copy.
pub(super) fn record_missed(source: &Path, db_dir: &Path, failed: Vec<String>) -> Result<(), String> {
    let (Some(older), Some(data)) = (source.parent(), db_dir.parent()) else { return Ok(()) };
    let Ok(mut missed) = read_missed(older) else {
        // Not readable: taken along as it is, and while it is here no older version is cleared away.
        return std::fs::copy(older.join(CARRY_MISSED_FILE), data.join(CARRY_MISSED_FILE))
            .map(|_| ())
            .map_err(|e| format!("can't take along what was not copied before: {e}"));
    };
    let from = carried_from_name(source);
    for path in failed {
        let entry = Missed { from: from.clone(), path };
        if !missed.contains(&entry) {
            missed.push(entry);
        }
    }
    write_missed(data, &missed)
}

/// [`retry_missed`] for a start that has nothing to prepare, called before anything opens those files. With nothing waited on
/// it costs one look for the record; a copy that fails stays recorded and stops nothing.
pub fn retry_at_start(data: &Path) {
    if !data.join(CARRY_MISSED_FILE).exists() {
        return;
    }
    // What is waited on can be large: this line moves a supervisor's ESTART deadline from 30 s to 30 minutes. It is said only
    // once the try is taking long: a name that stays waited on for good would otherwise have every start say it, and a srv
    // that hangs would be noticed late.
    let say = || eprintln!("{}", agentmux_common::srv_stderr::migrating_line("copying-previous-version", "what the last update left"));
    when_slow(SLOW_RETRY, say, || crate::boot_timing::time("retry_carry_missed", || retry_missed(data)));
}

/// Runs `work`, and calls `say` once, meanwhile, if it is still running after `after`.
fn when_slow(after: Duration, say: impl FnOnce() + Send, work: impl FnOnce()) {
    std::thread::scope(|threads| {
        // Dropped when `work` is over, also by a panic in it, which ends the wait below.
        let (done, over) = channel::<()>();
        threads.spawn(move || {
            if over.recv_timeout(after) == Err(RecvTimeoutError::Timeout) {
                say();
            }
        });
        work();
        drop(done);
    });
}

/// Tries again what an update did not take into `data`.
pub(super) fn retry_missed(data: &Path) {
    let Ok(missed) = read_missed(data) else { return };
    if missed.is_empty() {
        return;
    }
    let mut left = Vec::new();
    // The newest first: where two older versions are waited on for one name, the later one's is the one taken.
    for waiting in missed.iter().rev() {
        let Some(older) = data_of(data, &waiting.from) else {
            left.push(waiting.clone());
            continue;
        };
        left.extend(retry_one(&older, data, &waiting.path).into_iter().map(|path| Missed { from: waiting.from.clone(), path }));
    }
    left.reverse();
    if left != missed {
        if let Err(e) = write_missed(data, &left) {
            tracing::warn!(error = %e, "carry-forward: the record stands");
        }
    }
}

/// The data folder of the older version `from`, beside the one of `data`.
fn data_of(data: &Path, from: &str) -> Option<PathBuf> {
    let versions = data.parent()?.parent()?;
    if from == PRE_VERSIONING {
        Some(versions.parent()?.join("data"))
    } else {
        Some(versions.join(from).join("data"))
    }
}

/// Tries one recorded `path` again. Returns what of it is still not here: a folder that can now be read is replaced by its
/// entries that did not arrive, so that one that did is not copied again after the person deletes it.
fn retry_one(older: &Path, data: &Path, path: &str) -> Vec<String> {
    let mut still = Vec::new();
    if DATA_ROOT_COPIED_DIRS.contains(&path) || DATA_ROOT_DIRS.contains(&path) || HOLDS_ENTRIES.contains(&path) {
        take_folder(older, data, path, false, &mut still);
        return still;
    }
    let (src, dst) = (older.join(path), data.join(path));
    let done = match std::fs::symlink_metadata(&src) {
        // Gone from the older version: nothing is left to wait for.
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
        // A file of the data root itself makes no folder: the data root keeps the access it has.
        Ok(_) => dst.parent().filter(|parent| *parent != data).map_or(Ok(()), make_dir_private).and_then(|()| take_entry(&src, &dst, path, false)),
    };
    if let Err(e) = done {
        tracing::warn!(entry = path, error = %e, "carry-forward: still not copied; the older version keeps it");
        still.push(path.to_string());
    }
    still
}

/// What is in the folder `dir`: `None` when there is no such folder, an error when that, or any one of its entries, cannot be
/// read.
fn list(dir: &Path) -> std::io::Result<Option<Vec<(std::ffi::OsString, FileType)>>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry?;
        found.push((entry.file_name(), entry.file_type()?));
    }
    Ok(Some(found))
}

/// Takes the entries of `folder` (a path under a data root) from the data root `from` into `to`, each whole or not at all,
/// and adds to `missed` what did not arrive. With `replace_older` a file here gives way to one the older version has changed
/// since. A symbolic link is neither followed nor copied: what it points at is not this folder's.
pub(super) fn take_folder(from: &Path, to: &Path, folder: &str, replace_older: bool, missed: &mut Vec<String>) {
    let entries = match list(&from.join(folder)) {
        Ok(Some(entries)) => entries,
        Ok(None) => return,
        Err(e) => {
            tracing::warn!(folder, error = %e, "carry-forward: couldn't read the folder; the older version keeps it");
            missed.push(folder.to_string());
            return;
        }
    };
    if let Err(e) = make_dir_private(&to.join(folder)) {
        tracing::warn!(folder, error = %e, "carry-forward: couldn't make the folder; this version starts without it");
        missed.push(folder.to_string());
        return;
    }
    for (name, kind) in entries {
        // A name still being copied is half of something: the whole of it is elsewhere.
        if kind.is_symlink() || Path::new(&name).extension().is_some_and(|e| e == PART) {
            continue;
        }
        // A name that is not text cannot be recorded by itself: its folder is.
        let path = name.to_str().map_or_else(|| folder.to_string(), |name| format!("{folder}/{name}"));
        if kind.is_dir() && HOLDS_ENTRIES.contains(&path.as_str()) {
            take_folder(from, to, &path, replace_older, missed);
            continue;
        }
        if let Err(e) = take_entry(&from.join(folder).join(&name), &to.join(folder).join(&name), &path, replace_older) {
            tracing::warn!(entry = %path, error = %e, "carry-forward: couldn't carry it forward; it stays in the older version's folder");
            if !missed.contains(&path) {
                missed.push(path);
            }
        }
    }
}

/// Puts the file or folder `src` at `dst` whole, through a temporary name, and only where nothing has that name. What is there
/// already counts as arrived when it has all that `src` holds with the same bytes; anything else by that name stays as it is,
/// and is an error. `path` is where it is under the data root.
fn take_entry(src: &Path, dst: &Path, path: &str, replace_older: bool) -> Result<(), String> {
    let write_once = WRITE_ONCE_DIRS.iter().any(|folder| Path::new(path).starts_with(folder));
    let source = std::fs::symlink_metadata(src).map_err(|e| e.to_string())?;
    match std::fs::symlink_metadata(dst) {
        Ok(_) if holds_all(src, dst) => return Ok(()),
        Ok(there) if replace_older && there.is_file() && changed_after(src, dst) => return copy_private(src, dst),
        Ok(_) => return Err("this version has something else by that name".to_string()),
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e.to_string()),
    }
    if source.is_file() {
        if write_once && std::fs::hard_link(src, dst).is_ok() {
            return Ok(());
        }
        return copy_private(src, dst);
    }
    let mut name = dst.file_name().ok_or("a folder with no name")?.to_os_string();
    name.push(".");
    name.push(PART);
    let part = dst.with_file_name(name);
    remove_part(&part);
    let done = copy_private_dir(src, &part, write_once).and_then(|()| std::fs::rename(&part, dst).map_err(|e| e.to_string()));
    if done.is_err() {
        remove_part(&part);
    }
    done
}

fn remove_part(part: &Path) {
    let _ = std::fs::remove_dir_all(part).or_else(|_| std::fs::remove_file(part));
}

/// Whether `there` has everything `src` holds, each file with the same bytes. No when that cannot be read.
fn holds_all(src: &Path, there: &Path) -> bool {
    let (Ok(a), Ok(b)) = (std::fs::symlink_metadata(src), std::fs::symlink_metadata(there)) else { return false };
    if a.is_file() {
        return b.is_file() && same_bytes(src, there);
    }
    if !a.is_dir() || !b.is_dir() {
        return false;
    }
    let Ok(Some(entries)) = list(src) else { return false };
    entries.iter().all(|(name, kind)| kind.is_symlink() || holds_all(&src.join(name), &there.join(name)))
}

/// `src`'s files and folders under `dst`, owner-only. A symbolic link is neither followed nor copied. With `write_once` a
/// file is hard-linked (it keeps the access it had), and copied where it cannot be.
fn copy_private_dir(src: &Path, dst: &Path, write_once: bool) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dst, std::fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    for entry in std::fs::read_dir(src).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        let to = dst.join(entry.file_name());
        if kind.is_dir() {
            copy_private_dir(&entry.path(), &to, write_once)?;
        } else if kind.is_file() && !(write_once && std::fs::hard_link(entry.path(), &to).is_ok()) {
            copy_private(&entry.path(), &to)?;
        }
    }
    Ok(())
}

/// Whether `a` was written after `b`; `false` when either cannot be asked.
fn changed_after(a: &Path, b: &Path) -> bool {
    let at = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    matches!((at(a), at(b)), (Some(a), Some(b)) if a > b)
}

/// Whether two files hold the same bytes, read a piece at a time: an archive can be gigabytes.
pub(super) fn same_bytes(a: &Path, b: &Path) -> bool {
    use std::io::{BufRead, BufReader};
    let size = |p: &Path| std::fs::metadata(p).map(|m| m.len()).ok();
    if size(a).is_none() || size(a) != size(b) {
        return false;
    }
    let (Ok(a), Ok(b)) = (std::fs::File::open(a), std::fs::File::open(b)) else { return false };
    let (mut a, mut b) = (BufReader::with_capacity(1 << 16, a), BufReader::with_capacity(1 << 16, b));
    loop {
        let (Ok(x), Ok(y)) = (a.fill_buf(), b.fill_buf()) else { return false };
        let n = x.len().min(y.len());
        if n == 0 {
            return x.len() == y.len();
        }
        if x[..n] != y[..n] {
            return false;
        }
        a.consume(n);
        b.consume(n);
    }
}

/// The names of the version folders that hold something not yet in `data`. `None` when the record cannot be read.
pub(crate) fn missed_from(data: &Path) -> Option<Vec<String>> {
    read_missed(data).ok().map(|missed| missed.into_iter().map(|m| m.from).collect())
}

#[cfg(test)]
#[path = "carry_missed_tests.rs"]
mod tests;
