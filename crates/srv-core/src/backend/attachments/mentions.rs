// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which files of the attachment store something still names.
//!
//! A conversation names a sent file by its id, the hash of its bytes: in the list a message ends with, in a path inside
//! the store, in a Chat message's row, in a message that is held. So the id itself is looked for, in everything that
//! keeps text, and not one way of writing it. What cannot be read could name any file: then the answer is not known.

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};

use rusqlite::{types::ValueRef, Connection, OpenFlags};

use crate::backend::storage::error::StoreError;
use crate::backend::storage::filestore::FileStore;
use crate::backend::storage::store::Store;

const ID_LEN: usize = 64;
/// How often a history is listed again for conversations that moved while it was read.
const MAX_ROUNDS: usize = 50;

/// Where conversations are kept.
#[derive(Default)]
pub struct Places<'a> {
    pub histories: Vec<&'a FileStore>,
    pub databases: Vec<&'a Store>,
    /// Folders with conversations in files of their own (`.jsonl`, `.jsonl.gz`).
    pub folders: Vec<PathBuf>,
}

/// The ids of `known` that something in `places` names, or `None` when a part of it could not be read.
pub fn named(known: &HashSet<String>, places: &Places) -> Option<HashSet<String>> {
    let mut m = Mentions::of(known);
    for history in &places.histories {
        match in_history(history, &mut m) {
            Ok(true) => {}
            Ok(false) => return None,
            Err(e) => return unread("a history", &e),
        }
    }
    for database in &places.databases {
        if let Err(e) = in_database(database, &mut m) {
            return unread("a database", &e);
        }
    }
    for folder in &places.folders {
        if let Err(e) = in_folder(folder, &mut m) {
            return unread("a folder of conversations", &e);
        }
    }
    Some(m.found)
}

fn unread(what: &str, why: &dyn std::fmt::Display) -> Option<HashSet<String>> {
    tracing::warn!(error = %why, "sent files: {what} could not be read, so what it names is not known");
    None
}

/// Finds the ids of `known` in text that comes in pieces.
struct Mentions<'a> {
    known: &'a HashSet<String>,
    found: HashSet<String>,
    /// The hex digits just read: an id may be split between two pieces.
    run: Vec<u8>,
}

impl<'a> Mentions<'a> {
    fn of(known: &'a HashSet<String>) -> Self {
        Self { known, found: HashSet::new(), run: Vec::new() }
    }

    fn feed(&mut self, piece: &[u8]) {
        for &b in piece {
            if !matches!(b, b'0'..=b'9' | b'a'..=b'f') {
                self.run.clear();
                continue;
            }
            self.run.push(b);
            let Some(from) = self.run.len().checked_sub(ID_LEN) else { continue };
            if let Some(id) = std::str::from_utf8(&self.run[from..]).ok().filter(|id| self.known.contains(*id)) {
                self.found.insert(id.to_string());
            }
            if from > 4096 {
                self.run.drain(..=from);
            }
        }
    }

    /// The text ends here: what follows is another one.
    fn end(&mut self) {
        self.run.clear();
    }
}

/// Reads every file of `store`; whether all of it could be read. A conversation that moves to another zone meanwhile (one
/// that is archived) is read there.
fn in_history(store: &FileStore, m: &mut Mentions) -> Result<bool, StoreError> {
    let mut seen = HashSet::new();
    for _ in 0..MAX_ROUNDS {
        let fresh: Vec<_> = store.every_file()?.into_iter().filter(|f| seen.insert(f.clone())).collect();
        if fresh.is_empty() {
            return Ok(true);
        }
        for (zone, name, _) in &fresh {
            // Offsets and times, no text.
            if name.ends_with("idx") {
                continue;
            }
            // A second look: a file that was moved or trimmed under the first one is not a damaged one.
            let whole = scan(store, zone, name, m)? || scan(store, zone, name, m)?;
            // What a terminal showed is no conversation, and its oldest part is dropped as it goes.
            if !whole && name != crate::backend::viewer::feed::TERM_FILE {
                tracing::warn!(zone = %zone, file = %name, "sent files: a part of the history is lost, so what it named is not known");
                return Ok(false);
            }
        }
    }
    Ok(false)
}

fn scan(store: &FileStore, zone: &str, name: &str, m: &mut Mentions) -> Result<bool, StoreError> {
    let whole = store.scan_file(zone, name, |piece| m.feed(piece));
    m.end();
    whole
}

/// Reads every text of every table. On a connection of its own where the store is a file, so nothing waits for it.
fn in_database(store: &Store, m: &mut Mentions) -> Result<(), rusqlite::Error> {
    let path = store.conn().lock().unwrap().path().filter(|p| !p.is_empty()).map(PathBuf::from);
    match path {
        Some(path) => every_text(&Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?, m),
        None => every_text(&store.conn().lock().unwrap(), m),
    }
}

fn every_text(conn: &Connection, m: &mut Mentions) -> Result<(), rusqlite::Error> {
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for table in tables {
        let mut stmt = conn.prepare(&format!("SELECT * FROM \"{}\"", table.replace('"', "\"\"")))?;
        let columns = stmt.column_count();
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            for i in 0..columns {
                if let ValueRef::Text(text) | ValueRef::Blob(text) = row.get_ref(i)? {
                    m.feed(text);
                    m.end();
                }
            }
        }
    }
    Ok(())
}

/// Reads the conversations under `dir`. A folder that isn't there has none, and a link is not followed.
fn in_folder(dir: &Path, m: &mut Mentions) -> std::io::Result<()> {
    let entries = match std::fs::read_dir(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };
    for entry in entries {
        let entry = entry?;
        let (kind, path) = (entry.file_type()?, entry.path());
        if kind.is_dir() {
            in_folder(&path, m)?;
        } else if kind.is_file() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let (plain, packed) = (name.ends_with(".jsonl"), name.ends_with(".jsonl.gz"));
            if !plain && !packed {
                continue;
            }
            let file = match std::fs::File::open(&path) {
                // It ended meanwhile; the history has what it said.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                file => file?,
            };
            if packed {
                in_reader(flate2::read::MultiGzDecoder::new(std::io::BufReader::new(file)), m)?;
            } else {
                in_reader(file, m)?;
            }
        }
    }
    Ok(())
}

fn in_reader(mut from: impl Read, m: &mut Mentions) -> std::io::Result<()> {
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = from.read(&mut buf)?;
        if n == 0 {
            m.end();
            return Ok(());
        }
        m.feed(&buf[..n]);
    }
}

#[cfg(test)]
#[path = "mentions_tests.rs"]
mod tests;
