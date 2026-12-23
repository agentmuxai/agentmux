// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which files of the attachment store something still names.
//!
//! A conversation names a sent file by its id, the hash of its bytes: in the list a message ends with, in a path inside
//! the store, in a Chat message's row, in a message that is held. So the id itself is looked for, in everything that
//! keeps text, and not one way of writing it. What cannot be read could name any file: then the answer is not known.

use std::collections::HashSet;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use rusqlite::{types::ValueRef, Connection, OpenFlags};

use crate::backend::storage::error::StoreError;
use crate::backend::storage::filestore::FileStore;
use crate::backend::storage::store::Store;

const ID_LEN: usize = 64;
/// How a SQLite database begins.
const DATABASE: &[u8] = b"SQLite format 3\0";
/// How often a history is listed again for conversations that moved while it was read.
const MAX_ROUNDS: usize = 50;

/// Where conversations are kept.
#[derive(Default)]
pub struct Places<'a> {
    pub histories: Vec<&'a FileStore>,
    pub databases: Vec<&'a Store>,
    /// Folders with conversations in files of their own.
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
        Some(path) => in_database_file(&path, m),
        None => every_text(&store.conn().lock().unwrap(), m),
    }
}

fn in_database_file(path: &Path, m: &mut Mentions) -> Result<(), rusqlite::Error> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    every_text(&conn, m)
}

fn every_text(conn: &Connection, m: &mut Mentions) -> Result<(), rusqlite::Error> {
    // A search index is a virtual table; what it indexes is in an ordinary one, and its module may not be in this build.
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND sql NOT LIKE 'CREATE VIRTUAL%'")?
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

/// Reads every file under `dir`: each tool keeps its sessions in a form of its own (lines of JSON, one JSON document, a
/// database, any of them compressed), and a new version may choose another. A folder that isn't there has none, and a
/// link is not followed.
fn in_folder(dir: &Path, m: &mut Mentions) -> Result<(), StoreError> {
    let entries = match std::fs::read_dir(dir) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        entries => entries.map_err(|e| at(dir, &e))?,
    };
    for entry in entries {
        let entry = entry.map_err(|e| at(dir, &e))?;
        let path = entry.path();
        let kind = entry.file_type().map_err(|e| at(&path, &e))?;
        if kind.is_dir() {
            in_folder(&path, m)?;
        } else if kind.is_file() && !holds_no_text(&entry.file_name().to_string_lossy()) {
            in_file(&path, m).map_err(|e| at(&path, &e))?;
        }
    }
    Ok(())
}

fn at(path: &Path, e: &dyn std::fmt::Display) -> StoreError {
    StoreError::Other(format!("{}: {e}", path.display()))
}

/// Lock files, which their program may keep shut, and the files beside a database, which are read through it.
fn holds_no_text(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name == "lock" || [".lock", "-wal", "-shm", "-journal"].iter().any(|end| name.ends_with(end))
}

/// Reads one file, through its compression, or table by table when it is a database.
fn in_file(path: &Path, m: &mut Mentions) -> Result<(), StoreError> {
    let read = |e: std::io::Error| StoreError::Other(e.to_string());
    let mut file = match std::fs::File::open(path) {
        // It ended meanwhile; the history has what it said.
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        file => file.map_err(read)?,
    };
    let mut head = Vec::new();
    file.by_ref().take(DATABASE.len() as u64).read_to_end(&mut head).map_err(read)?;
    if head.is_empty() {
        return Ok(());
    }
    if head == DATABASE {
        return Ok(in_database_file(path, m)?);
    }
    let called = |ends: &[&str]| path.extension().is_some_and(|e| ends.iter().any(|x| e.eq_ignore_ascii_case(x)));
    // By the name as well: one that is damaged from its first byte on must fail, not pass for text.
    let (gz, zst) = (head.starts_with(&[0x1f, 0x8b]) || called(&["gz"]), head.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) || called(&["zst", "zstd"]));
    let whole = std::io::BufReader::new(head.as_slice().chain(file));
    let done = match (gz, zst) {
        (true, _) => in_reader(flate2::read::MultiGzDecoder::new(whole), m),
        (_, true) => zstd::stream::read::Decoder::with_buffer(whole).and_then(|plain| in_reader(plain, m)),
        _ => in_reader(whole, m),
    };
    done.map_err(read)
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
