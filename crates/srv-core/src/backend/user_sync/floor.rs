// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Letting go of what the log no longer needs (SPEC_VAULT_SYNC_WITH_CONSENT section 5). A record's signature covers its body, so a
//! superseded record cannot be blanked and a row cannot be dropped without a hole in its origin's sequence. The hole is named instead:
//! the *floor* of an origin is the highest sequence of it that was let go of, and what a machine holds of an origin (`log::vector`,
//! `log::have`) is the larger of its highest row and its floor.
//!
//! - A row is let go of once it is no record's state and every member of the collection has said (by the vector it asked with) that it
//!   holds it; a deleted record's last row (the tombstone) goes the same way once it is older than the horizon. A removed member's
//!   word is dropped, and a member that has said nothing holds everything back.
//! - A machine that lacks rows below a floor (it joined, or was restored) is told the floor with the records, whether it pulls them or is
//!   sent them: a floor only moves up, and
//!   only as far as records it holds or was sent in the same answer verify to. A floor that claims more is refused and recorded, as a fork
//!   is, and so is one near the top of the number range.
//! - A machine's own origin is the exception to "as far as records reach": it goes on from what the others held of it, but only on the
//!   signed header of its own record that the peer let go of last (a [`FloorProof`], checked against the machine's own key), never on a bare
//!   number, so no member can move its next sequence where it likes.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{params, Connection, OptionalExtension};

use super::log::{self, Pins, Vector};
use super::record::{FloorProof, Record};
use super::vault_keys::overwriting;

pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_sync_floor (
        collection TEXT NOT NULL,
        origin     TEXT NOT NULL,
        floor      INTEGER NOT NULL,
        proof      TEXT,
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

/// The highest floor taken: sequences are stored as signed numbers, and one this high leaves no room to go on.
const MAX_FLOOR: u64 = (i64::MAX as u64) - (1 << 32);

/// The floor of `origin` in `collection`.
pub fn floor(conn: &Connection, collection: &str, origin: &str) -> rusqlite::Result<u64> {
    let n: Option<i64> = conn
        .query_row("SELECT floor FROM db_sync_floor WHERE collection = ?1 AND origin = ?2", params![collection, origin], |r| r.get(0))
        .optional()?;
    Ok(n.unwrap_or(0) as u64)
}

/// The floor of `origin` as another machine is told it: what was let go of, and the rows held back (`reseal`), below `reach`.
fn told(conn: &Connection, collection: &str, origin: &str, reach: u64) -> rusqlite::Result<u64> {
    let held: Option<i64> = conn.query_row(
        "SELECT MAX(seq) FROM db_sync_waiting WHERE collection = ?1 AND origin = ?2 AND seq < ?3",
        params![collection, origin, i64::try_from(reach).unwrap_or(i64::MAX)],
        |r| r.get(0),
    )?;
    Ok(floor(conn, collection, origin)?.max(held.unwrap_or(0) as u64).min(reach))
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

/// Raises the floor of `origin` to the sequence of the record `proof` is of, which this machine has just let go of, and keeps the proof when
/// it is the highest.
fn raise_floor_proved(conn: &Connection, collection: &str, origin: &str, proof: &FloorProof) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO db_sync_floor (collection, origin, floor, proof) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (collection, origin) DO UPDATE SET
             proof = CASE WHEN excluded.floor >= floor THEN excluded.proof ELSE proof END,
             floor = MAX(floor, excluded.floor)",
        params![collection, origin, proof.header.seq as i64, serde_json::to_string(proof).unwrap_or_default()],
    )?;
    Ok(())
}

/// The proof this machine kept of the last record of `origin` it let go of.
fn proof_of(conn: &Connection, collection: &str, origin: &str) -> rusqlite::Result<Option<FloorProof>> {
    let text: Option<Option<String>> = conn
        .query_row("SELECT proof FROM db_sync_floor WHERE collection = ?1 AND origin = ?2", params![collection, origin], |r| r.get(0))
        .optional()?;
    Ok(text.flatten().and_then(|t| serde_json::from_str(&t).ok()))
}

/// The floors to state with `records`, an answer to `caller`: for each other origin among them, its floor as far as the records reach (a
/// floor above the highest sequence sent would claim what the asker cannot check). For the caller's own origin, the proof of its last
/// record this machine let go of, in place of a number.
pub fn floors_for(conn: &Connection, collection: &str, records: &[Record], caller: &str) -> rusqlite::Result<(Vector, Option<FloorProof>)> {
    let mut top = Vector::new();
    for r in records {
        let e = top.entry(r.header.origin.clone()).or_insert(0);
        *e = (*e).max(r.header.seq);
    }
    let mut out = Vector::new();
    for (origin, reach) in &top {
        if origin == caller {
            continue;
        }
        let stated = told(conn, collection, origin, *reach)?;
        if stated > 0 {
            out.insert(origin.clone(), stated);
        }
    }
    Ok((out, proof_of(conn, collection, caller)?))
}

/// What an answer's floors come to once checked.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Claims {
    /// The floors that may be used while the answer's records are applied: each other origin's, no higher than what this machine holds or
    /// was sent of it with signatures that check, and this machine's own as far as its proof reaches.
    pub usable: Vector,
    /// How far the proof of this machine's own origin reaches: used once its records are in, and only from a last page.
    pub own: Option<u64>,
    /// The origins whose floor was refused (and recorded): it claimed more than the above, or was near the top of the number range, or
    /// this machine's own origin came without a proof of its own signature.
    pub inflated: Vec<String>,
}

/// Checks the floors and the proof an answer states against the records it sends. A refused one is recorded (as a fork is) and not used.
/// `own_private` is the seed of this machine's own signing key, which its own origin's proof is checked against.
#[allow(clippy::too_many_arguments)]
pub fn check_claims(
    conn: &Connection,
    collection: &str,
    records: &[Record],
    claimed: &Vector,
    proof: Option<&FloorProof>,
    pins: &Pins,
    me: &str,
    own_private: &[u8; 32],
    now_ms: i64,
) -> rusqlite::Result<Claims> {
    let mut sent = Vector::new();
    for r in records {
        if r.header.collection == collection && pins.get(&r.header.origin).is_some_and(|key| r.verify(key).is_ok()) {
            let e = sent.entry(r.header.origin.clone()).or_insert(0);
            *e = (*e).max(r.header.seq);
        }
    }
    let mut out = Claims::default();
    let refuse = |origin: &str, stated: u64, out: &mut Claims| -> rusqlite::Result<()> {
        log::record_floor_refused(conn, collection, origin, stated, now_ms)?;
        out.inflated.push(origin.to_string());
        Ok(())
    };
    for (origin, stated) in claimed {
        // Its own origin is only ever taken on a proof, never on a number.
        let reach = sent.get(origin).copied().unwrap_or(0).max(log::have(conn, collection, origin)?);
        if origin == me || *stated > MAX_FLOOR || *stated > reach {
            refuse(origin, *stated, &mut out)?;
        } else {
            out.usable.insert(origin.clone(), *stated);
        }
    }
    if let Some(p) = proof {
        let own_public = ed25519_dalek::SigningKey::from_bytes(own_private).verifying_key().to_bytes();
        if p.header.origin == me && p.header.collection == collection && p.header.seq <= MAX_FLOOR && p.verify(&own_public) {
            out.own = Some(p.header.seq);
            out.usable.insert(me.to_string(), p.header.seq);
        } else {
            refuse(me, p.header.seq, &mut out)?;
        }
    }
    Ok(out)
}

/// Keeps of `records` (about to be pushed to a peer holding `theirs`, which takes no floors with a push) what follows on from what the peer
/// holds of its origin, for an origin that has a floor here: the rest would be refused as a skipped sequence, and the peer takes it from its
/// own pull, with the floor.
pub fn keep_contiguous(conn: &Connection, collection: &str, records: &mut Vec<Record>, theirs: &Vector) -> rusqlite::Result<()> {
    let mut next: BTreeMap<String, u64> = BTreeMap::new();
    let mut kept = Vec::with_capacity(records.len());
    for r in records.drain(..) {
        let origin = &r.header.origin;
        let want = *next.entry(origin.clone()).or_insert_with(|| theirs.get(origin).copied().unwrap_or(0) + 1);
        if r.header.seq == want || told(conn, collection, origin, u64::MAX)? == 0 {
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

pub(crate) fn acks(conn: &Connection, collection: &str) -> rusqlite::Result<BTreeMap<String, Vector>> {
    let mut stmt = conn.prepare("SELECT machine, vector FROM db_sync_peer_ack WHERE collection = ?1")?;
    let rows = stmt.query_map(params![collection], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut out = BTreeMap::new();
    for row in rows {
        let (machine, vector) = row?;
        out.insert(machine, serde_json::from_str(&vector).unwrap_or_default());
    }
    Ok(out)
}

/// The rows a store has noted as still to be taken from the log, as conditions of the sweep (`l` the log's row, `s` the state
/// it is the row of, if any). Only a store with a shared Vault has these notes. A row let go of before it was taken would
/// leave the store with what that row was to replace, so it stays.
fn still_to_be_taken(conn: &Connection) -> rusqlite::Result<String> {
    let has = |table: &str| conn.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1", params![table], |r| r.get::<_, i64>(0)).map(|n| n > 0);
    let mut out = String::new();
    // A record that arrived is taken row by row.
    if has("db_sync_vault_arrived")? {
        out.push_str(" AND NOT EXISTS (SELECT 1 FROM db_sync_vault_arrived a WHERE a.collection = l.collection AND a.origin = l.origin AND a.seq = l.seq)");
    }
    // One that is taken again is read from the record's current state.
    if has("db_sync_vault_retake")? {
        out.push_str(" AND NOT (s.record IS NOT NULL AND EXISTS (SELECT 1 FROM db_sync_vault_retake t WHERE t.vault = l.collection AND t.record = l.record))");
    }
    Ok(out)
}

/// For each origin, the highest sequence any of `members` has said it holds. What a machine that is not one of them
/// said counts for nothing.
pub fn held_by_peers(conn: &Connection, collection: &str, members: &[String]) -> rusqlite::Result<Vector> {
    let mut out = Vector::new();
    for (machine, vector) in acks(conn, collection)? {
        if !members.contains(&machine) {
            continue;
        }
        for (origin, seq) in vector {
            let highest = out.entry(origin).or_insert(0);
            *highest = (*highest).max(seq);
        }
    }
    Ok(out)
}

/// Lets go of the rows of `collection` that nothing needs: those that are no record's state, and the tombstones past the horizon, once
/// every one of `members` (the other machines in it) has said it holds them. A row held back (`reseal`), or waiting to be looked at again or taken, stays. Returns how many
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
    let mut stmt = conn.prepare(&format!(
        "SELECT l.origin, l.seq, l.record, s.record IS NOT NULL
         FROM db_sync_log l LEFT JOIN db_sync_state s ON s.collection = l.collection AND s.origin = l.origin AND s.seq = l.seq
         WHERE l.collection = ?1 AND (s.record IS NULL OR l.tombstone = 1)
           AND NOT EXISTS (SELECT 1 FROM db_sync_recheck r WHERE r.collection = l.collection AND r.origin = l.origin AND r.seq = l.seq)
           AND NOT EXISTS (SELECT 1 FROM db_sync_waiting w WHERE w.collection = l.collection AND w.origin = l.origin AND w.seq = l.seq){}
         ORDER BY l.origin, l.seq",
        still_to_be_taken(conn)?
    ))?;
    let rows = stmt.query_map(params![collection], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u64, r.get::<_, String>(2)?, r.get::<_, bool>(3)?)))?;
    let mut doomed: BTreeSet<(String, u64)> = BTreeSet::new();
    let mut endings: Vec<((String, u64), String)> = Vec::new();
    for row in rows {
        let (origin, seq, record, is_state) = row?;
        if !peers.iter().all(|v| v.get(&origin).copied().unwrap_or(0) >= seq) {
            continue;
        }
        if !is_state {
            if doomed.len() < SWEEP_ROWS {
                doomed.insert((origin, seq));
            }
        } else if expired.contains(&record) {
            endings.push(((origin, seq), record));
        }
    }
    drop(stmt);
    // A tombstone goes only with, or after, every other row of its record: one that stayed would be sent to a machine that
    // joins, with nothing to say the record was ended.
    let mut of_record = conn.prepare("SELECT origin, seq FROM db_sync_log WHERE collection = ?1 AND record = ?2")?;
    for (ending, record) in endings {
        if doomed.len() >= SWEEP_ROWS {
            break;
        }
        let others: Vec<(String, u64)> = of_record.query_map(params![collection, record], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u64)))?.collect::<rusqlite::Result<_>>()?;
        if others.iter().all(|row| *row == ending || doomed.contains(row)) {
            doomed.insert(ending);
        }
    }
    drop(of_record);
    let doomed: Vec<(String, u64)> = doomed.into_iter().collect();
    if doomed.is_empty() {
        return Ok(0);
    }
    // What is deleted is overwritten, so an old value does not stay on a free page.
    overwriting(conn, || {
        let tx = conn.unchecked_transaction()?;
        let_go(&tx, collection, &doomed)?;
        tx.commit()
    })?;
    Ok(doomed.len())
}

/// Deletes `rows` of `collection`, each an origin and a sequence, and names the holes they leave: each origin's floor rises to
/// the highest of them, with that record's signed header kept as the proof (no body). A record whose state one of them was
/// has none. Several statements: the caller makes them one change.
pub(super) fn let_go(conn: &Connection, collection: &str, rows: &[(String, u64)]) -> rusqlite::Result<()> {
    let mut tops: BTreeMap<&str, u64> = BTreeMap::new();
    for (origin, seq) in rows {
        let top = tops.entry(origin.as_str()).or_insert(0);
        *top = (*top).max(*seq);
    }
    // Read before the rows go.
    let mut proofs: Vec<(&str, FloorProof)> = Vec::new();
    for (origin, top) in &tops {
        if let Some(rec) = log::get(conn, collection, origin, *top)? {
            proofs.push((*origin, FloorProof::of(&rec)));
        }
    }
    for (origin, seq) in rows {
        for table in ["db_sync_log", "db_sync_state", "db_sync_aside", "db_sync_recheck", "db_sync_waiting"] {
            conn.execute(&format!("DELETE FROM {table} WHERE collection = ?1 AND origin = ?2 AND seq = ?3"), params![collection, origin, *seq as i64])?;
        }
    }
    for (origin, proof) in &proofs {
        raise_floor_proved(conn, collection, origin, proof)?;
    }
    Ok(())
}
