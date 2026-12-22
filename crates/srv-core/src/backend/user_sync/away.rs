// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! A machine that comes back after longer than removals are kept for (SPEC_VAULT_SYNC_WITH_CONSENT section 5). The other machines
//! may have let go of a removal it never saw (`floor`), so before it sends anything it looks at every record a peer holds. An entry
//! it has that the peers had and no longer do is listed for its person to keep or delete. Until all are answered it sends nothing,
//! and a peer that asks it for changes is given none; a peer that is away itself may still look ([`super::ops::PullReq::compare`]).

use std::collections::BTreeSet;

use rusqlite::{params, Connection, OptionalExtension};

use super::log::{self, Signer, SyncError, Vector};
use super::ops::{self, PullAns};
use super::seal::KeyRing;

pub(super) const SCHEMA: &str = "
    -- When a round last finished here: up to then this machine has missed no removal.
    CREATE TABLE IF NOT EXISTS db_sync_contact (
        collection TEXT PRIMARY KEY,
        at_ms      INTEGER NOT NULL
    );
    -- Records the other machines had and no longer do, waiting for this machine's person to keep or delete them.
    CREATE TABLE IF NOT EXISTS db_sync_only_here (
        collection TEXT NOT NULL,
        record     TEXT NOT NULL,
        PRIMARY KEY (collection, record)
    );";

/// Notes that a round of `collection` finished, or that a peer's records were all looked at.
pub fn contacted(conn: &Connection, collection: &str, now_ms: i64) -> rusqlite::Result<()> {
    conn.execute("INSERT OR REPLACE INTO db_sync_contact (collection, at_ms) VALUES (?1, ?2)", params![collection, now_ms])?;
    Ok(())
}

/// Whether the last round of the Vault `collection` here finished longer ago than removals are kept. Never for one that has had no
/// round yet, and never for a board.
pub fn is_away(conn: &Connection, collection: &str, now_ms: i64) -> rusqlite::Result<bool> {
    let at: Option<i64> = conn
        .query_row(
            "SELECT c.at_ms FROM db_sync_contact c JOIN db_sync_collections k ON k.id = c.collection WHERE c.collection = ?1 AND k.kind = 'vault'",
            params![collection],
            |r| r.get(0),
        )
        .optional()?;
    Ok(at.is_some_and(|at| log::needs_full_resync(at, now_ms, log::HORIZON_VAULT_DAYS)))
}

/// The records of `collection` still waiting for an answer: listed, and not deleted since.
pub fn pending(conn: &Connection, collection: &str) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT o.record FROM db_sync_only_here o
         JOIN db_sync_state s ON s.collection = o.collection AND s.record = o.record
         JOIN db_sync_log l ON l.collection = s.collection AND l.origin = s.origin AND l.seq = s.seq
         WHERE o.collection = ?1 AND l.tombstone = 0 ORDER BY o.record",
    )?;
    let rows = stmt.query_map(params![collection], |r| r.get(0))?;
    rows.collect()
}

/// Whether this machine sends nothing of `collection`: it has not looked yet after being away, or an answer is waited for.
pub fn holds(conn: &Connection, collection: &str, now_ms: i64) -> rusqlite::Result<bool> {
    Ok(is_away(conn, collection, now_ms)? || !pending(conn, collection)?.is_empty())
}

/// Takes `record` off the list: it was answered, or a peer turned out to have it.
pub fn resolve(conn: &Connection, collection: &str, record: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM db_sync_only_here WHERE collection = ?1 AND record = ?2", params![collection, record])?;
    Ok(())
}

/// The records a peer holds, as far as a walk over its whole log has read it.
#[derive(Debug, Default)]
pub struct Theirs {
    /// The highest sequence of each origin it sent: what to ask on from.
    pub asked: Vector,
    /// The records it holds a version of that counts.
    pub records: BTreeSet<String>,
}

impl Theirs {
    /// Reads one answer of the walk. Nothing of it is applied. Whether it moved the walk on.
    pub fn read(&mut self, conn: &Connection, collection: &str, ans: &PullAns) -> rusqlite::Result<bool> {
        let epoch: u32 = conn.query_row("SELECT epoch FROM db_sync_collections WHERE id = ?1", params![collection], |r| r.get(0))?;
        let mut moved = false;
        for h in ans.records.iter().map(|r| &r.header).filter(|h| h.collection == collection) {
            let at = self.asked.entry(h.origin.clone()).or_default();
            moved |= h.seq > *at;
            *at = (*at).max(h.seq);
            if h.epoch == epoch || log::epoch_end(conn, h)?.is_some_and(|end| h.seq as i64 <= end) {
                self.records.insert(h.record.clone());
            }
        }
        Ok(moved)
    }
}

/// Whether a peer holding `have` had `record`: it holds or let go of the sequence of one of the record's rows here, or the row
/// that made the record is no longer here (it was let go of, once the members held it) and the peer holds something of the
/// collection. A record made here that was never sent is neither.
fn was_theirs(conn: &Connection, collection: &str, record: &str, have: &Vector) -> rusqlite::Result<bool> {
    let mut stmt = conn.prepare("SELECT origin, seq, base_wall IS NULL FROM db_sync_log WHERE collection = ?1 AND record = ?2")?;
    let rows = stmt.query_map(params![collection, record], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u64, r.get::<_, bool>(2)?)))?;
    let mut first_is_here = false;
    for row in rows {
        let (from, seq, first) = row?;
        if seq <= have.get(&from).copied().unwrap_or(0) {
            return Ok(true);
        }
        first_is_here |= first;
    }
    Ok(!first_is_here && have.values().any(|seq| *seq > 0))
}

/// Lists the records this machine holds that a peer had and holds no longer, among those `asks` names (the ones its person can
/// be asked about), and notes the look as done. `have` is what the peer said it holds. Returns how many are listed now.
pub fn list_missing(conn: &Connection, collection: &str, theirs: &Theirs, have: &Vector, asks: impl Fn(&str) -> bool, now_ms: i64) -> rusqlite::Result<usize> {
    let mut stmt = conn.prepare(
        "SELECT s.record FROM db_sync_state s
         JOIN db_sync_log l ON l.collection = s.collection AND l.origin = s.origin AND l.seq = s.seq
         WHERE s.collection = ?1 AND l.tombstone = 0",
    )?;
    let here: Vec<String> = stmt.query_map(params![collection], |r| r.get(0))?.collect::<Result<_, _>>()?;
    drop(stmt);
    let tx = conn.unchecked_transaction()?;
    for record in here.iter().filter(|record| !theirs.records.contains(*record)) {
        if asks(record) && was_theirs(&tx, collection, record, have)? {
            tx.execute("INSERT OR IGNORE INTO db_sync_only_here (collection, record) VALUES (?1, ?2)", params![collection, record])?;
        }
    }
    contacted(&tx, collection, now_ms)?;
    tx.commit()?;
    Ok(pending(conn, collection)?.len())
}

/// The person keeps `record`: it is written again with the time now, on top of what is here, so the others take it as an entry.
pub fn keep(conn: &Connection, signer: &mut Signer, ring: &KeyRing, collection: &str, record: &str, now_ms: i64) -> Result<(), SyncError> {
    if let Some(current) = log::current(conn, collection, record)?.filter(|r| !r.header.tombstone) {
        ops::write_over_counted(conn, signer, ring, collection, &current, now_ms)?;
    }
    Ok(resolve(conn, collection, record)?)
}
