// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! When a machine may write its own records before it has heard from every other member (docs/specs/SPEC_VAULT_SYNC_WITH_CONSENT_2026_11_21.md,
//! section 5). The log keeps a number for each collection, the highest sequence of the machine's own records. A copy of that number is kept
//! somewhere the data folder does not hold ([`MarkStore`]), written as the log moves on. At each look, a collection whose log holds less than
//! the mark says has lost some of its own records: its writes are held until they are back, or until every member has been heard and none
//! of them holds more. A collection whose log holds the mark or more is free to write once one round with a member has finished since the run
//! began ([`after_a_round`]): a member that is switched off while another answers does not stop it.
//!
//! A machine with no mark kept (the first run, or no store the data folder leaves alone) is not known to be clean: it writes only after every
//! member has been heard in a round, as before, and that round is when its mark is first made. The hold is the log's own (`log::hold`), so
//! every kind of collection is stopped by it, the board's included.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use rusqlite::Connection;

use super::log;

/// Where the marks are kept, outside the database.
pub trait MarkStore {
    /// The marks kept (none yet is an empty map); `None` when they cannot be read, or when there is no store that a restore of the data folder
    /// leaves alone.
    fn read(&self) -> Option<BTreeMap<String, u64>>;
    /// Keeps the marks: false if they could not be kept.
    fn write(&self, marks: &BTreeMap<String, u64>) -> bool;
}

/// How often at most the marks are written to the store they are kept in: a few seconds of the log's moving on is not worth a write each.
const SAVE_EVERY: Duration = Duration::from_secs(10);

/// The marks as this run knows them.
#[derive(Debug, Clone, Default)]
pub struct Marks {
    map: BTreeMap<String, u64>,
    usable: bool,
    dirty: bool,
    saved_at: Option<Instant>,
}

impl Marks {
    pub fn load(store: &dyn MarkStore) -> Marks {
        match store.read() {
            Some(map) => Marks { map, usable: true, dirty: false, saved_at: None },
            None => Marks::default(),
        }
    }

    /// The marks to keep for the rest of the run: `None` when they are to be read again, which is when a locked keyring is
    /// why they could not be.
    pub fn kept(self, keyring_locked: bool) -> Option<Marks> {
        (self.usable || !keyring_locked).then_some(self)
    }

    fn set(&mut self, collection: &str, seq: u64) {
        if self.map.get(collection) != Some(&seq) {
            self.map.insert(collection.to_string(), seq);
            self.dirty = true;
        }
    }

    /// What is to be kept now, if the marks changed since the last time and the last keeping was not just now. It counts as kept: a write that
    /// fails leaves the store with a lower mark, which only makes the next look less sure, and the next change makes the marks dirty again.
    pub fn due(&mut self) -> Option<BTreeMap<String, u64>> {
        if !self.usable || !self.dirty || self.saved_at.is_some_and(|at| at.elapsed() < SAVE_EVERY) {
            return None;
        }
        self.dirty = false;
        self.saved_at = Some(Instant::now());
        Some(self.map.clone())
    }

    /// Keeps what is due in `store`.
    pub fn save(&mut self, store: &dyn MarkStore) {
        if let Some(due) = self.due() {
            store.write(&due);
        }
    }
}

/// What a look found for one collection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// The log holds the mark or more: free to write (after one round with a member, if it has any).
    Clean,
    /// The log holds less than the mark: writes are held.
    Behind,
    /// No mark is kept for it: free to write only once every member has been heard.
    Unknown,
}

/// Looks at each of `collections` (the ones `me` is a member of) in `conn`. `verified` names the collections every member of which has been
/// heard in a finished round since this run began.
pub fn look(conn: &Connection, me: &str, collections: &[String], marks: &mut Marks, verified: &BTreeSet<String>, now_ms: i64) -> rusqlite::Result<BTreeMap<String, Look>> {
    let mut out = BTreeMap::new();
    for collection in collections {
        let mine = log::vector(conn, collection)?.get(me).copied().unwrap_or(0);
        let found = match (marks.usable, marks.map.get(collection).copied()) {
            (false, _) => Look::Unknown,
            (true, None) if verified.contains(collection) => {
                marks.set(collection, mine);
                Look::Clean
            }
            (true, None) => Look::Unknown,
            (true, Some(kept)) if mine >= kept => {
                marks.set(collection, mine);
                Look::Clean
            }
            (true, Some(kept)) => behind(conn, collection, kept, mine, marks, verified.contains(collection), now_ms)?,
        };
        out.insert(collection.clone(), found);
    }
    Ok(out)
}

/// The collections free to write to now: the ones found clean (the log holds the mark or more) that either have no other machine in them
/// (`others` names the ones that have) or have had one round finished with a peer since this run began (`heard`). A machine restored from a
/// whole-disk or snapshot copy brings the mark back with the log, so the mark alone does not say the log is complete: until a peer has been
/// heard, its changes are saved in the Vault and not written into the log.
pub fn after_a_round(clean: BTreeSet<String>, others: &BTreeSet<String>, heard: &BTreeSet<String>) -> BTreeSet<String> {
    clean.into_iter().filter(|c| !others.contains(c) || heard.contains(c)).collect()
}

/// A collection whose log holds `mine`, less than the `kept` mark. Before every member has been heard, its writes are held until `kept` of its
/// own records are back. Once they have, the hold is let go and the mark comes down to what the log holds only if no member has shown that it
/// holds more of this machine's records than the log does: then the records are not anywhere. A member that has shown it keeps the hold, whatever
/// number it showed, until they are back, because writing before then would reuse the sequences it holds.
fn behind(conn: &Connection, collection: &str, kept: u64, mine: u64, marks: &mut Marks, heard: bool, now_ms: i64) -> rusqlite::Result<Look> {
    if heard {
        if log::peer_need(conn, collection)?.is_none_or(|shown| shown <= mine) {
            log::release(conn, collection)?;
            marks.set(collection, mine);
            return Ok(Look::Clean);
        }
        return Ok(Look::Behind);
    }
    log::hold(conn, collection, now_ms, kept)?;
    Ok(Look::Behind)
}
