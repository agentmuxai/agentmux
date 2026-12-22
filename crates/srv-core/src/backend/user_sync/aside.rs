// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Records dated by a clock that was ahead (SPEC_VAULT_SYNC_WITH_CONSENT 5, "Clocks disagree"). A peer refuses one, and with it
//! every later record of the same origin, because an origin's sequence may not be skipped. Once the origin's clock is right:
//! - the origin, told by a peer that its records are dated ahead and seeing the same by its own clock, sets aside the ones the
//!   peer lacks and writes what they hold again;
//! - a peer given, in one batch, a later record of that origin dated by a right clock keeps the earlier one aside.
//!
//! A record set aside is kept, so its origin's sequence is unbroken, and changes nothing: it is never a record's state, never
//! merged again and never raises a clock. A machine whose own clock is slow sees records that are not ahead by their origin's,
//! so neither happens: it takes them as they are once its clock is put right.

use std::collections::BTreeSet;

use rusqlite::{params, Connection};

use super::adapter::Adapter;
use super::hlc::{Clock, Version, MAX_SKEW_MS};
use super::log::{self, Outcome, Pins, Refused, Signer, SyncError, Vector};
use super::record::Record;
use super::seal::{self, KeyRing};

/// Whether `version` is dated further ahead of `now_ms` than a receiver takes.
pub(super) fn ahead(version: &Version, now_ms: i64) -> bool {
    version.wall_ms.saturating_sub(now_ms) > MAX_SKEW_MS
}

/// The rows of `collection` that are set aside, each by its origin and sequence.
pub(super) fn all(conn: &Connection, collection: &str) -> rusqlite::Result<BTreeSet<(String, u64)>> {
    let mut stmt = conn.prepare("SELECT origin, seq FROM db_sync_aside WHERE collection = ?1")?;
    let rows = stmt.query_map(params![collection], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u64)))?;
    rows.collect()
}

/// [`log::apply_remote_floored`] for one record of a batch, `later` being the records that came after it in the same batch: one
/// refused only for its date is kept aside when its origin has since signed a record dated by a right clock.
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
        Err(SyncError::Refused(Refused::Skew(_))) if put_right(rec, later, pins, now_ms) => {
            let h = &rec.header;
            let tx = conn.unchecked_transaction()?;
            log::insert_log(&tx, rec)?;
            tx.execute("INSERT OR IGNORE INTO db_sync_aside (collection, origin, seq) VALUES (?1, ?2, ?3)", params![h.collection, h.origin, h.seq as i64])?;
            tx.commit()?;
            Ok(Outcome::Void)
        }
        other => other,
    }
}

/// Whether the origin of `rec` signed a later record that is not dated ahead: its own word that its clock was put back since.
fn put_right(rec: &Record, later: &[Record], pins: &Pins, now_ms: i64) -> bool {
    let h = &rec.header;
    let Some(key) = pins.get(&h.origin) else { return false };
    later.iter().any(|r| {
        let l = &r.header;
        l.collection == h.collection && l.origin == h.origin && l.seq > h.seq && !ahead(&l.version, now_ms) && r.verify(key).is_ok()
    })
}

/// Writes again what this machine wrote while its clock was ahead. A peer holding `peer_has` of this machine's records refused
/// for their date: of the ones after those, each that this machine's clock also puts ahead is set aside, and each that is still
/// a record's state is written again now, on the newest version of the record that counts. Answers how many were newly set
/// aside: none means this machine's clock does not say they are ahead, and nothing is changed.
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
    let marked = conn.execute(
        "INSERT OR IGNORE INTO db_sync_aside (collection, origin, seq)
         SELECT collection, origin, seq FROM db_sync_log WHERE collection = ?1 AND origin = ?2 AND seq > ?3 AND wall_ms > ?4",
        params![collection, signer.machine, peer_has as i64, now_ms.saturating_add(MAX_SKEW_MS)],
    )?;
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
    signer.clock.settle(now_ms);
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

/// A batch of this machine's records that holds one set aside and none written since ends with its newest one, which shows the
/// peer that the clock was put back: the peer refuses that one as out of sequence, and keeps the others.
pub(super) fn proof(conn: &Connection, collection: &str, me: &str, records: &[Record], now_ms: i64) -> rusqlite::Result<Option<Record>> {
    let set_aside = all(conn, collection)?;
    let mine = || records.iter().filter(|r| r.header.origin == me);
    let Some(first) = mine().filter(|r| set_aside.contains(&(me.to_string(), r.header.seq))).map(|r| r.header.seq).min() else {
        return Ok(None);
    };
    if mine().any(|r| r.header.seq > first && !ahead(&r.header.version, now_ms)) {
        return Ok(None);
    }
    let newest = log::vector(conn, collection)?.get(me).copied().unwrap_or(0);
    Ok(log::get(conn, collection, me, newest)?.filter(|r| !ahead(&r.header.version, now_ms)))
}
