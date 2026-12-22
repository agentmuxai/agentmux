// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Records dated by a clock that was ahead (SPEC_VAULT_SYNC_WITH_CONSENT 5, "Clocks disagree"). A peer refuses one, and with it
//! every later record of the same origin, because an origin's sequence may not be skipped. Once the origin's clock is right, told
//! by a peer that its records are dated ahead and seeing the same by its own clock, it writes what they hold again, dated now.
//!
//! One rule decides what counts: a record counts for nothing once its own origin has signed a later one (a higher sequence) with a
//! lower version, which only a clock that was put back makes. The log alone decides it, not the time, so every machine that holds
//! both decides the same, in whatever order and whenever it got them.
//!
//! A record set aside is kept, so its origin's sequence is unbroken, and changes nothing: it is never a record's state, never
//! merged again and never raises a clock. A peer that would refuse one for its date takes it in set aside when the same batch
//! holds the later one. A machine whose own clock is slow sees records that are not ahead by their origin's, so nothing is
//! written again: it takes them as they are once its clock is put right.

use std::collections::BTreeSet;

use rusqlite::{params, Connection, OptionalExtension};

use super::adapter::Adapter;
use super::hlc::{Clock, MAX_SKEW_MS};
use super::log::{self, Outcome, Pins, Refused, Signer, SyncError, Vector};
use super::record::{Header, Record};
use super::seal::{self, KeyRing};

/// The most records of one origin that are set aside and still taken in from a peer refusing their date, and the most bytes:
/// as many as are kept from beyond an epoch's end.
#[cfg(not(test))]
pub(super) const MAX_ASIDE_RECORDS: i64 = log::MAX_VOID_RECORDS;
#[cfg(test)]
pub(super) const MAX_ASIDE_RECORDS: i64 = 250;

/// The rows of `collection` that are set aside, each by its origin and sequence.
pub(super) fn all(conn: &Connection, collection: &str) -> rusqlite::Result<BTreeSet<(String, u64)>> {
    let mut stmt = conn.prepare("SELECT origin, seq FROM db_sync_aside WHERE collection = ?1")?;
    let rows = stmt.query_map(params![collection], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u64)))?;
    rows.collect()
}

/// Whether the row of `origin` at `seq` is set aside.
pub fn is_aside(conn: &Connection, collection: &str, origin: &str, seq: u64) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM db_sync_aside WHERE collection = ?1 AND origin = ?2 AND seq = ?3)",
        params![collection, origin, seq as i64],
        |r| r.get(0),
    )
}

/// Sets aside what the origin of `h` signed before it with a higher version, and notes each so that what it was the state of is
/// settled again (`log::recheck`). Answers how many were newly set aside.
pub(super) fn supersede(conn: &Connection, h: &Header) -> rusqlite::Result<usize> {
    const EARLIER_AND_HIGHER: &str = "SELECT collection, origin, seq FROM db_sync_log l
        WHERE collection = ?1 AND origin = ?2 AND seq < ?3 AND (wall_ms, counter, machine) > (?4, ?5, ?6)
          AND NOT EXISTS (SELECT 1 FROM db_sync_aside a WHERE a.collection = l.collection AND a.origin = l.origin AND a.seq = l.seq)";
    let mut set_aside = 0;
    // Noted first, while the rows to note can still be told apart.
    for table in ["db_sync_recheck", "db_sync_aside"] {
        set_aside = conn.execute(
            &format!("INSERT OR IGNORE INTO {table} (collection, origin, seq) {EARLIER_AND_HIGHER}"),
            params![h.collection, h.origin, h.seq as i64, h.version.wall_ms, h.version.counter, h.version.machine],
        )?;
    }
    Ok(set_aside)
}

/// Whether `origin` has as many records set aside in the collection as may be taken in, or this one of `size` bytes would take
/// it over the bytes they may be.
fn is_full(conn: &Connection, collection: &str, origin: &str, size: i64) -> rusqlite::Result<bool> {
    let (count, bytes): (i64, i64) = conn.query_row(
        "SELECT COUNT(*), COALESCE(SUM(l.size), 0) FROM db_sync_aside a
         JOIN db_sync_log l ON l.collection = a.collection AND l.origin = a.origin AND l.seq = a.seq
         WHERE a.collection = ?1 AND a.origin = ?2",
        params![collection, origin],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(count >= MAX_ASIDE_RECORDS || bytes + size > log::MAX_VOID_BYTES)
}

/// [`log::apply_remote_floored`] for one record of a batch, `later` being the records that came after it in the same batch: one
/// refused only for its date is taken in set aside when its origin has since signed one with a lower version.
#[allow(clippy::too_many_arguments)]
pub fn apply_in_batch(
    conn: &Connection,
    rec: &Record,
    later: &[Record],
    pins: &Pins,
    clock: &mut Clock,
    now_ms: i64,
    adapter: &dyn Adapter,
    floors: &Vector,
) -> Result<Outcome, SyncError> {
    match log::apply_remote_floored(conn, rec, pins, clock, now_ms, adapter, floors) {
        // The date is checked last: this record's signature, epoch and place in its origin's sequence are already good.
        Err(SyncError::Refused(Refused::Skew(_))) if put_right(rec, later, pins) => {
            let h = &rec.header;
            if is_full(conn, &h.collection, &h.origin, h.size as i64)? {
                return Err(Refused::Capped { origin: h.origin.clone() }.into());
            }
            log::keep_aside(conn, rec, clock, now_ms, adapter)?;
            Ok(Outcome::Void)
        }
        other => other,
    }
}

/// Whether the origin of `rec` signed a later record with a lower version: its own word that the date on `rec` was wrong.
fn put_right(rec: &Record, later: &[Record], pins: &Pins) -> bool {
    let h = &rec.header;
    let Some(key) = pins.get(&h.origin) else { return false };
    later.iter().any(|r| {
        let l = &r.header;
        l.collection == h.collection && l.origin == h.origin && l.seq > h.seq && l.version < h.version && r.verify(key).is_ok()
    })
}

/// Writes again what this machine wrote while its clock was ahead. A peer holding `peer_has` of this machine's records refused
/// for their date: if this machine's clock also puts one of the ones after those ahead, everything it wrote that is dated after
/// now is set aside, whatever that peer holds, since another may hold it and it would beat what is written next; and each that
/// is still a record's state is written again now, on the newest version of the record that counts. Answers how many were newly
/// set aside: none means this machine's clock does not say they are ahead, and nothing is changed.
pub fn restamp(
    conn: &Connection,
    signer: &mut Signer,
    ring: &KeyRing,
    collection: &str,
    peer_has: u64,
    now_ms: i64,
) -> Result<usize, SyncError> {
    if log::is_held(conn, collection)? {
        return Ok(0);
    }
    let too_far: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM db_sync_log l WHERE collection = ?1 AND origin = ?2 AND seq > ?3 AND wall_ms > ?4
           AND NOT EXISTS (SELECT 1 FROM db_sync_aside a WHERE a.collection = l.collection AND a.origin = l.origin AND a.seq = l.seq))",
        params![collection, signer.machine, peer_has as i64, now_ms.saturating_add(MAX_SKEW_MS)],
        |r| r.get(0),
    )?;
    let marked = if too_far {
        conn.execute(
            "INSERT OR IGNORE INTO db_sync_aside (collection, origin, seq)
             SELECT collection, origin, seq FROM db_sync_log WHERE collection = ?1 AND origin = ?2 AND wall_ms > ?3",
            params![collection, signer.machine, now_ms],
        )?
    } else {
        0
    };
    // Set aside and still a record's state: what is to be written again, with any whose writing did not happen before.
    let states: Vec<u64> = {
        let mut stmt = conn.prepare(
            "SELECT s.seq FROM db_sync_state s
             JOIN db_sync_aside a ON a.collection = s.collection AND a.origin = s.origin AND a.seq = s.seq
             WHERE s.collection = ?1 AND s.origin = ?2 ORDER BY s.seq",
        )?;
        let rows = stmt.query_map(params![collection, signer.machine], |r| Ok(r.get::<_, i64>(0)? as u64))?;
        rows.collect::<Result<_, _>>()?
    };
    if marked > 0 || !states.is_empty() {
        signer.clock.settle(now_ms);
    }
    for seq in states {
        let Some(rec) = log::get(conn, collection, signer.machine, seq)? else { continue };
        let h = &rec.header;
        let base = log::counted_version(conn, collection, &h.record)?;
        if h.tombstone {
            log::append_local_after(conn, signer, collection, &h.record, true, now_ms, base, |_| Ok(Vec::new()))?;
        } else {
            let plain = seal::open(ring, h, &rec.body).map_err(|e| SyncError::Seal(format!("{e:?}")))?;
            log::append_local_after(conn, signer, collection, &h.record, false, now_ms, base, seal::sealer(ring, &plain))?;
        }
    }
    Ok(marked)
}

/// A batch of this machine's records that holds one set aside, and not the later word that sets it aside, ends with that word:
/// the peer refuses it as out of sequence, and keeps the others.
pub(super) fn proof(conn: &Connection, collection: &str, me: &str, records: &[Record]) -> rusqlite::Result<Option<Record>> {
    let set_aside = all(conn, collection)?;
    let mine = || records.iter().map(|r| &r.header).filter(|h| h.origin == me);
    let unshown: Vec<&Header> = mine()
        .filter(|h| set_aside.contains(&(me.to_string(), h.seq)) && !mine().any(|l| l.seq > h.seq && l.version < h.version))
        .collect();
    let (Some(last), Some(lowest)) = (unshown.iter().map(|h| h.seq).max(), unshown.iter().map(|h| &h.version).min()) else {
        return Ok(None);
    };
    let seq: Option<i64> = conn
        .query_row(
            "SELECT seq FROM db_sync_log l WHERE collection = ?1 AND origin = ?2 AND seq > ?3
               AND NOT EXISTS (SELECT 1 FROM db_sync_waiting w WHERE w.collection = l.collection AND w.origin = l.origin AND w.seq = l.seq)
             ORDER BY wall_ms, counter, machine LIMIT 1",
            params![collection, me, last as i64],
            |r| r.get(0),
        )
        .optional()?;
    let Some(seq) = seq else { return Ok(None) };
    Ok(log::get(conn, collection, me, seq as u64)?.filter(|r| r.header.version < *lowest))
}
