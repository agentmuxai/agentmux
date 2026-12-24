// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How much the files sent to agents take, and the clean-up a person asks for (Settings > Advanced).
//!
//! The sweep never takes a sent file (`Store::sweep_counted`): a conversation names it for as long as the conversation
//! exists. Here two things can go, and only when a person says so, after they were shown the number and the size:
//! - **a file nothing names any more** (`mentions`), unless it was used in the last week: a draft or a message on its way
//!   may hold it, and using a file dates it;
//! - **the agent's second copy** (`Store::named_link`) of a file that stays, when the original is there, the copy still has
//!   the same bytes and both are older than a month.
//!
//! A copy the agent changed is its own work and always stays. A removal takes only what was shown and still qualifies.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use sha2::{Digest, Sha256};

use super::store::{owner_of, walk_files, Store, UNSENT_MAX_AGE};
use super::Service;
use crate::backend::rpc_types::{SentFilesPart, SentFilesUsage};

/// The age from which an unchanged second copy may go.
const COPY_MAX_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// A file as it was when it was measured.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Measured {
    path: PathBuf,
    bytes: u64,
    modified: SystemTime,
}

impl Measured {
    fn at(path: PathBuf) -> Option<Self> {
        let meta = std::fs::metadata(&path).ok()?;
        Some(Self { bytes: meta.len(), modified: meta.modified().ok()?, path })
    }

    fn is_as_it_was(&self) -> bool {
        Self::at(self.path.clone()).as_ref() == Some(self)
    }
}

/// What the store holds for one sent file.
#[derive(Default)]
struct SentFile {
    originals: Vec<Measured>,
    /// What was derived from it and the marks beside it; the mark that it was sent last.
    others: Vec<Measured>,
    copies: Vec<Measured>,
    sent: bool,
}

impl SentFile {
    fn files(&self) -> impl Iterator<Item = &Measured> {
        self.originals.iter().chain(&self.others).chain(&self.copies)
    }
}

/// An unchanged second copy, and the original it is a copy of.
#[derive(Debug, Clone)]
struct SecondCopy {
    id: String,
    file: Measured,
    originals: Vec<Measured>,
}

/// What a clean-up would remove, and the numbers a person is shown for it.
#[derive(Debug, Clone)]
pub struct Plan {
    /// Files nothing names: the id, and what goes with it, the original first.
    gone: Vec<(String, Vec<Measured>)>,
    /// Second copies of files that stay.
    copies: Vec<SecondCopy>,
    pub usage: SentFilesUsage,
}

/// What a clean-up did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Removed {
    pub files: u64,
    pub bytes: u64,
    /// Shown to the person and still there: used again meanwhile, or held open by a program.
    pub left: u64,
}

fn sent_files(store: &Store) -> BTreeMap<String, SentFile> {
    let mut out: BTreeMap<String, SentFile> = BTreeMap::new();
    for sub in ["blobs", "derived", "unread", "named"] {
        for path in walk_files(&store.root().join(sub)).unwrap_or_default() {
            let Some(id) = owner_of(sub, &path) else { continue };
            let is_mark = sub == "derived" && path.extension().is_some_and(|e| e == "sent");
            let Some(file) = Measured::at(path) else { continue };
            let of = out.entry(id).or_default();
            of.sent |= is_mark || sub == "named";
            match sub {
                "blobs" => of.originals.push(file),
                "named" => of.copies.push(file),
                _ if is_mark => of.others.push(file),
                _ => of.others.insert(0, file),
            }
        }
    }
    out.retain(|_, f| f.sent);
    out
}

/// The ids of the files sent to agents.
pub fn sent_ids(store: &Store) -> HashSet<String> {
    sent_files(store).into_keys().collect()
}

fn has_bytes_of(id: &str, copy: &Measured) -> bool {
    let hash = || -> std::io::Result<String> {
        let mut hasher = Sha256::new();
        std::io::copy(&mut std::fs::File::open(&copy.path)?, &mut hasher)?;
        Ok(hex::encode(hasher.finalize()))
    };
    hash().is_ok_and(|h| h == id)
}

fn older_than(file: &Measured, age: Duration, now: SystemTime) -> bool {
    now.duration_since(file.modified).is_ok_and(|a| a > age)
}

fn add(part: &mut SentFilesPart, files: u64, bytes: u64) {
    part.files += files;
    part.bytes += bytes;
}

/// Measures the sent files. `named` holds the ids something still names, `None` when that is not known: then no file is
/// said to be gone.
pub fn measure(store: &Store, named: Option<&HashSet<String>>, now: SystemTime) -> Plan {
    let mut plan = Plan { gone: Vec::new(), copies: Vec::new(), usage: SentFilesUsage::default() };
    let usage = &mut plan.usage;
    usage.measured_at_ms = now.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    for (id, f) in sent_files(store) {
        let all: u64 = f.files().map(|x| x.bytes).sum();
        let nothing_names_it = named.is_some_and(|n| !n.contains(&id)) && f.files().all(|x| older_than(x, UNSENT_MAX_AGE, now));
        let may_go = |copy: &&Measured| {
            nothing_names_it || (!f.originals.is_empty() && f.originals.iter().chain([*copy]).all(|x| older_than(x, COPY_MAX_AGE, now)))
        };
        let copies: Vec<Measured> = f.copies.iter().filter(may_go).filter(|c| has_bytes_of(&id, c)).cloned().collect();
        if nothing_names_it {
            let files: Vec<Measured> = f.originals.iter().chain(&copies).chain(&f.others).cloned().collect();
            let bytes: u64 = files.iter().map(|x| x.bytes).sum();
            if !files.is_empty() {
                add(&mut usage.gone, 1, bytes);
                plan.gone.push((id, files));
            }
            if copies.len() < f.copies.len() {
                add(&mut usage.kept, 1, all - bytes);
            }
        } else {
            let bytes: u64 = copies.iter().map(|x| x.bytes).sum();
            add(&mut usage.kept, 1, all - bytes);
            add(&mut usage.copies, copies.len() as u64, bytes);
            plan.copies.extend(copies.into_iter().map(|file| SecondCopy { id: id.clone(), file, originals: f.originals.clone() }));
        }
    }
    plan
}

/// Removes `files`, or none of them when one is not as it was measured. The bytes that went, and whether all did.
fn take(files: &[Measured]) -> (u64, bool) {
    if !files.iter().all(Measured::is_as_it_was) {
        return (0, false);
    }
    let mut bytes = 0;
    for file in files {
        if std::fs::remove_file(&file.path).is_err() {
            return (bytes, false);
        }
        bytes += file.bytes;
        // The folder of a file's copies goes with the last one; one that still holds a copy stays.
        if file.path.parent().and_then(Path::parent).is_some_and(|p| p.ends_with("named")) {
            let _ = file.path.parent().map(std::fs::remove_dir);
        }
    }
    (bytes, true)
}

impl Service {
    /// Removes what `shown` listed and `now` still lists.
    pub fn remove_sent_files(&self, now: &Plan, shown: &Plan) -> Removed {
        let gone: HashSet<&String> = shown.gone.iter().map(|(id, _)| id).collect();
        let copies: HashSet<&PathBuf> = shown.copies.iter().map(|c| &c.file.path).collect();
        // Sending a file again dates its original, and makes its copy again.
        let still_copies = now.copies.iter().filter(|c| copies.contains(&c.file.path) && c.originals.iter().all(Measured::is_as_it_was));
        let still_copies = still_copies.map(|c| (&c.id, std::slice::from_ref(&c.file)));
        let still_gone = now.gone.iter().filter(|(id, _)| gone.contains(id)).map(|(id, files)| (id, files.as_slice()));
        let mut removed = Removed::default();
        for (id, files) in still_gone.chain(still_copies) {
            // A file that is being added is placed under this lock, and is dated by it.
            let adding = self.inflight.lock().unwrap();
            if adding.contains_key(id) {
                continue;
            }
            let (bytes, all) = take(files);
            removed.bytes += bytes;
            removed.files += u64::from(all);
        }
        removed.left = (gone.len() + copies.len()) as u64 - removed.files;
        removed
    }
}

#[cfg(test)]
#[path = "cleanup_tests.rs"]
mod tests;
