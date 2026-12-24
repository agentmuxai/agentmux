// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Changing what is installed so that a stop at any point leaves it wholly as it was or wholly as it was to be.
//!
//! Everything new is written whole into `.swap/new` first. Then a journal is written that names every move and the one
//! write that makes the change count (the approvals of an install, the removal's own record). Then the old is moved to
//! `.swap/old` and the new into place. Whoever next takes the lock and finds the journal looks for that write: there, it
//! finishes; not there, it moves everything back.
//!
//! The lock is the packs folder's, shared by every AgentMux on the computer, so nobody repairs a change another process
//! is still making.

use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

const LOCK_FILE: &str = ".lock";
const SWAP_DIR: &str = ".swap";
const JOURNAL: &str = "journal.json";

pub(super) fn swap_dir(root: &Path) -> PathBuf {
    root.join(SWAP_DIR)
}

/// The packs folder's lock, held while the file this returns lives.
pub(super) fn lock(root: &Path) -> Result<File, String> {
    let file = open_lock(root)?;
    crate::registry::lock_exclusive(&file).map_err(|e| format!("can't lock the packs folder: {e}"))?;
    Ok(file)
}

/// [`lock`], or nothing when another AgentMux holds it.
pub(super) fn try_lock(root: &Path) -> Result<Option<File>, String> {
    let file = open_lock(root)?;
    let held = crate::registry::try_lock_exclusive(&file).map_err(|e| format!("can't lock the packs folder: {e}"))?;
    Ok(held.then_some(file))
}

fn open_lock(root: &Path) -> Result<File, String> {
    std::fs::create_dir_all(root).map_err(|e| format!("can't make the packs folder: {e}"))?;
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join(LOCK_FILE))
        .map_err(|e| format!("can't open the packs folder's lock: {e}"))
}

/// One thing that changes: `at` gives way to `new` (or to nothing), and waits at `old` until the change counts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Move {
    pub at: PathBuf,
    pub old: PathBuf,
    pub new: Option<PathBuf>,
    pub had_old: bool,
}

impl Move {
    pub fn new(at: PathBuf, old: PathBuf, new: Option<PathBuf>) -> Self {
        let had_old = at.exists();
        Self { at, old, new, had_old }
    }
}

/// The write that makes a change count: `file`, a JSON object, then holds every one of these fields.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Commit {
    pub file: PathBuf,
    pub expect: BTreeMap<String, Map<String, Value>>,
}

impl Commit {
    fn made(&self) -> bool {
        let Ok(bytes) = std::fs::read(&self.file) else { return false };
        let Ok(Value::Object(on_disk)) = serde_json::from_slice::<Value>(&bytes) else { return false };
        !self.expect.is_empty()
            && self.expect.iter().all(|(key, fields)| {
                on_disk.get(key).is_some_and(|record| fields.iter().all(|(field, value)| record.get(field) == Some(value)))
            })
    }
}

/// What to do with the version that gave way, once a change counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Finish {
    /// It becomes the one earlier version that can be gone back to.
    KeepAsPrevious,
    /// The same version again: the earlier one stays as it was.
    LeavePrevious,
    /// There is no going back to it.
    DropPrevious,
    /// The pack is gone.
    DropPack,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Journal {
    /// The pack's own folder under the packs folder.
    pub pack_dir: PathBuf,
    pub finish: Finish,
    /// Where the pack's files that gave way wait, when they did.
    pub old_pack: Option<PathBuf>,
    pub moves: Vec<Move>,
    pub commit: Commit,
}

pub(super) fn write_journal(root: &Path, journal: &Journal) -> Result<(), String> {
    let dir = swap_dir(root);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let tmp = dir.join("journal.tmp");
    std::fs::write(&tmp, serde_json::to_vec(journal).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, dir.join(JOURNAL)).map_err(|e| e.to_string())
}

fn rename(from: &Path, to: &Path) -> Result<(), String> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::rename(from, to).map_err(|e| format!("can't move {}: {e}", from.display()))
}

/// Makes every move. `step` is called after each, so a test can stop there.
pub(super) fn apply(journal: &Journal, step: &dyn Fn()) -> Result<(), String> {
    for m in &journal.moves {
        if m.had_old {
            rename(&m.at, &m.old)?;
            step();
        }
        if let Some(new) = &m.new {
            rename(new, &m.at)?;
            step();
        }
    }
    Ok(())
}

/// Puts everything back. What had moved in moves back out rather than being deleted, so this can itself be stopped and
/// run again.
fn undo(journal: &Journal) -> Result<(), String> {
    for m in journal.moves.iter().rev() {
        if let Some(new) = &m.new {
            if !new.exists() && m.at.exists() {
                rename(&m.at, new)?;
            }
        }
        if m.had_old && m.old.exists() {
            rename(&m.old, &m.at)?;
        }
    }
    Ok(())
}

fn finish(journal: &Journal) -> Result<(), String> {
    let previous = journal.pack_dir.join("previous");
    let gone = |dir: &Path| match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("can't remove {}: {e}", dir.display())),
        _ => Ok(()),
    };
    match journal.finish {
        Finish::KeepAsPrevious => {
            if let Some(old) = journal.old_pack.as_ref().filter(|old| old.exists()) {
                gone(&previous)?;
                rename(old, &previous)?;
            }
        }
        Finish::LeavePrevious => {}
        Finish::DropPrevious => gone(&previous)?,
        Finish::DropPack => gone(&journal.pack_dir)?,
    }
    Ok(())
}

/// Ends the change in the journal, if there is one: finished when it counts, taken back when it doesn't. The caller
/// holds the lock.
pub(super) fn repair(root: &Path) -> Result<(), String> {
    let dir = swap_dir(root);
    let path = dir.join(JOURNAL);
    match std::fs::read(&path) {
        Ok(bytes) => {
            let journal: Journal = serde_json::from_slice(&bytes).map_err(|e| format!("can't read the packs journal: {e}"))?;
            if journal.commit.made() {
                finish(&journal)?;
            } else {
                undo(&journal)?;
            }
            std::fs::remove_file(&path).map_err(|e| e.to_string())?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("can't read the packs journal: {e}")),
    }
    // What is left is staging nobody moved, or old files of a change that counts.
    match std::fs::remove_dir_all(&dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("can't clear the packs staging folder: {e}")),
        _ => Ok(()),
    }
}
