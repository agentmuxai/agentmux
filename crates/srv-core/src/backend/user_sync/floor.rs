// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Letting go of what the log no longer needs (SPEC_VAULT_SYNC_WITH_CONSENT section 5). A record's signature covers its body, so a
//! superseded record cannot be blanked and a row cannot be dropped without a hole in its origin's sequence. The hole is named instead:
//! the *floor* of an origin is the highest sequence of it that was let go, and what a machine holds of an origin (`log::vector`,
//! `log::have`) is the larger of its highest row and its floor.
//!
//! - A row is let go of once it is no record's state and every member of the collection has said (by the vector it asked with) that it
//!   holds it; a deleted record's last row (the tombstone) goes the same way once it is older than the horizon. A removed member's
//!   word is dropped, and a member that has said nothing holds everything back.
//! - A machine that lacks rows below a floor (it joined, or was restored) is told the floor with the records: a floor only moves up, and
//!   only as far as records it holds or was sent in the same answer verify to. A floor that claims more is refused and recorded, as a fork
//!   is. A machine's own origin is the exception: it is the only writer of it, so it may go on from what the others held.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{params, Connection, OptionalExtension};

use super::log::{self, Pins, Vector};
use super::record::Record;
use super::vault_keys::overwriting;

pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_sync_floor (
        collection TEXT NOT NULL,
        origin     TEXT NOT NULL,
        floor      INTEGER NOT NULL,
        PRIMARY KEY (collection, origin)
    );
    CREATE TABLE IF NOT EXISTS db_sync_peer_ack (
        collection TEXT NOT NULL,
        machine    TEXT NOT NULL,
        vector     TEXT NOT NULL,
        seen_ms    INTEGER NOT NULL,
        PRIMARY KEY (collection, machine)
    );";

/// The most rows one sweep lets go of.
const SWEEP_ROWS: usize = 500;

/// The floor of `origin` in `collection`.
pub fn floor(conn: &Connection, collection: &str, origin: &str) -> rusqlite::Result<u64> {
    let n: Option<i64> = conn
        .query_row("SELECT floor FROM db_sync_floor WHERE collection = ?1 AND origin = ?2", params![collection, origin], |r| r.get(0))
        .optional()?;
    Ok(n.unwrap_or(0) as u64)
}

/// Raises the floor of `origin` to `to`; a floor never moves down.
pub fn raise_floor(conn: &Connection, collection: &str, origin: &str, to: u64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO db_sync_floor (collection, origin, floor) VALUES (?1, ?2, ?3)
         ON CONFLICT (collection, origin) DO UPDATE SET floor = MAX(floor, excluded.floor)",
        params![collection, origin, to as i64],
    )?;
    Ok(())
}

/// The floors to state with `records`, an answer to `caller`: for each origin among them, its floor as far as the records reach (a floor
/// above the highest sequence sent would claim what the asker cannot check), and the caller's own whole.
pub fn floors_for(conn: &Connection, collection: &str, records: &[Record], caller: &str) -> rusqlite::Result<Vector> {
    let mut top = Vector::new();
    for r in records {
        let e = top.entry(r.header.origin.clone()).or_insert(0);
        *e = (*e).max(r.header.seq);
    }
    let mut origins: BTreeSet<&str> = top.keys().map(String::as_str).collect();
    origins.insert(caller);
    let mut out = Vector::new();
    for origin in origins {
        let f = floor(conn, collection, origin)?;
        let stated = if origin == caller { f } else { f.min(top.get(origin).copied().unwrap_or(0)) };
        if stated > 0 {
            out.insert(origin.to_string(), stated);
        }
    }
    Ok(out)
}

/// What an answer's floors come to once checked.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Claims {
    /// The floors that may be used while the answer's records are applied, each no higher than what this machine holds or was sent of
    /// its origin, with signatures that check.
    pub usable: Vector,
    /// What the answer says of this machine's own origin: used once its records are in, and only from a last page.
    pub own: Option<u64>,
    /// The origins whose floor claimed more than that: refused and recorded.
    pub inflated: Vec<String>,
}

/// Checks the floors an answer states against the records it sends. An inflated one is recorded (as a fork is) and not used.
pub fn check_claims(conn: &Connection, collection: &str, records: &[Record], claimed: &Vector, pins: &Pins, me: &str, now_ms: i64) -> rusqlite::Result<Claims> {
    let mut sent = Vector::new();
    for r in records {
        if pins.get(&r.header.origin).is_some_and(|key| r.verify(key).is_ok()) {
            let e = sent.entry(r.header.origin.clone()).or_insert(0);
            *e = (*e).max(r.header.seq);
        }
    }
    let mut out = Claims::default();
    for (origin, stated) in claimed {
        if origin == me {
            // The only writer of its origin may go on from what the others held of it, so it is used as the records are applied.
            out.own = Some(*stated);
            out.usable.insert(origin.clone(), *stated);
            continue;
        }
        let reach = sent.get(origin).copied().unwrap_or(0).max(log::have(conn, collection, origin)?);
        if *stated > reach {
            log::record_floor_refused(conn, collection, origin, *stated, now_ms)?;
            out.inflated.push(origin.clone());
        } else {
            out.usable.insert(origin.clone(), *stated);
        }
    }
    Ok(out)
}

/// Keeps of `records` (about to be pushed to a peer holding `theirs`) what follows on from what the peer holds of its origin, for an origin
/// that has a floor here: the rest would be refused as a skipped sequence, and the peer takes it from its own pull, with the floor.
pub fn keep_contiguous(conn: &Connection, collection: &str, records: &mut Vec<Record>, theirs: &Vector) -> rusqlite::Result<()> {
    let mut next: BTreeMap<String, u64> = BTreeMap::new();
    let mut kept = Vec::with_capacity(records.len());
    for r in records.drain(..) {
        let origin = &r.header.origin;
        let want = *next.entry(origin.clone()).or_insert_with(|| theirs.get(origin).copied().unwrap_or(0) + 1);
        if r.header.seq == want || floor(conn, collection, origin)? == 0 {
            next.insert(origin.clone(), r.header.seq + 1);
            kept.push(r);
        }
    }
    *records = kept;
    Ok(())
}

/// What a member said it holds, the last time it asked this machine for records. A member's word that is older than its restore is no
/// better than none, so it is replaced and not merged.
pub fn record_ack(conn: &Connection, collection: &str, machine: &str, vector: &Vector, now_ms: i64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO db_sync_peer_ack (collection, machine, vector, seen_ms) VALUES (?1, ?2, ?3, ?4)",
        params![collection, machine, serde_json::to_string(vector).unwrap_or_else(|_| "{}".into()), now_ms],
    )?;
    Ok(())
}

fn acks(conn: &Connection, collection: &str) -> rusqlite::Result<BTreeMap<String, Vector>> {
    let mut stmt = conn.prepare("SELECT machine, vector FROM db_sync_peer_ack WHERE collection = ?1")?;
    let rows = stmt.query_map(params![collection], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut out = BTreeMap::new();
    for row in rows {
        let (machine, vector) = row?;
        out.insert(machine, serde_json::from_str(&vector).unwrap_or_default());
    }
    Ok(out)
}

/// Lets go of the rows of `collection` that nothing needs: those that are no record's state, and the tombstones past the horizon, once
/// every one of `members` (the other machines in it) has said it holds them. A row waiting to be looked at again stays. Returns how many
/// rows went. A member that has said nothing holds everything back; the word of a machine that is not a member any more is dropped.
pub fn compact(conn: &Connection, collection: &str, members: &[String], now_ms: i64) -> rusqlite::Result<usize> {
    let mut said = acks(conn, collection)?;
    for gone in said.keys().filter(|m| !members.contains(m)).cloned().collect::<Vec<_>>() {
        conn.execute("DELETE FROM db_sync_peer_ack WHERE collection = ?1 AND machine = ?2", params![collection, gone])?;
        said.remove(&gone);
    }
    let mut peers = Vec::new();
    for member in members {
        match said.get(member) {
            Some(v) => peers.push(v),
            None => return Ok(0),
        }
    }
    let expired: BTreeSet<String> = log::expired_tombstones(conn, collection, now_ms)?.into_iter().collect();
    let mut stmt = conn.prepare(
        "SELECT l.origin, l.seq, l.record, s.record IS NOT NULL
         FROM db_sync_log l LEFT JOIN db_sync_state s ON s.collection = l.collection AND s.origin = l.origin AND s.seq = l.seq
         WHERE l.collection = ?1 AND (s.record IS NULL OR l.tombstone = 1)
           AND NOT EXISTS (SELECT 1 FROM db_sync_recheck r WHERE r.collection = l.collection AND r.origin = l.origin AND r.seq = l.seq)
         ORDER BY l.origin, l.seq",
    )?;
    let rows = stmt.query_map(params![collection], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u64, r.get::<_, String>(2)?, r.get::<_, bool>(3)?)))?;
    let mut doomed: Vec<(String, u64, String, bool)> = Vec::new();
    for row in rows {
        let (origin, seq, record, is_state) = row?;
        let held_by_all = peers.iter().all(|v| v.get(&origin).copied().unwrap_or(0) >= seq);
        if held_by_all && (!is_state || expired.contains(&record)) {
            doomed.push((origin, seq, record, is_state));
            if doomed.len() >= SWEEP_ROWS {
                break;
            }
        }
    }
    drop(stmt);
    if doomed.is_empty() {
        return Ok(0);
    }
    // What is deleted is overwritten, so an old value does not stay on a free page.
    overwriting(conn, || {
        let tx = conn.unchecked_transaction()?;
        let mut tops: BTreeMap<&str, u64> = BTreeMap::new();
        for (origin, seq, record, is_state) in &doomed {
            tx.execute("DELETE FROM db_sync_log WHERE collection = ?1 AND origin = ?2 AND seq = ?3", params![collection, origin, *seq as i64])?;
            if *is_state {
                tx.execute("DELETE FROM db_sync_state WHERE collection = ?1 AND record = ?2", params![collection, record])?;
            }
            let top = tops.entry(origin.as_str()).or_insert(0);
            *top = (*top).max(*seq);
        }
        for (origin, top) in tops {
            raise_floor(&tx, collection, origin, top)?;
        }
        tx.commit()
    })?;
    Ok(doomed.len())
}
