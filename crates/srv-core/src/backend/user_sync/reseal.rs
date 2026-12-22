// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! What was sealed under a key epoch whose removal lost its place to another change (SPEC_VAULT_SYNC_WITH_CONSENT 5). That
//! key is forgotten, so such a record could never be opened again. While it is still held (and whether or not the place is
//! still contested: the epoch before the removal is settled either way):
//! - what this machine wrote under it is sealed again under the last epoch both changes had, as the same change (record,
//!   version, base), at this machine's next sequence, so it reaches the others as it was written;
//! - the rows sealed under it are let go of, with the floor that names the hole (`floor::let_go`), and a record left without
//!   a state by that is looked at again (`log::recheck`).

use std::collections::BTreeSet;

use rusqlite::{params, Connection};

use super::ops::{KeyDelivery, Me};
use super::record::{Header, Record};
use super::seal::{self, KeyRing, SealAt};
use super::{aside, floor, log};

/// Carries over and lets go of the rows of `collection` at the epochs `lost`. Several statements and no transaction of its
/// own: the caller makes them one change, with the chain that lost the epochs.
pub(super) fn carry_over(conn: &Connection, keys: &dyn KeyDelivery, me: &Me, collection: &str, lost: &[u32]) -> rusqlite::Result<()> {
    // The epochs before the first lost one are the ones both changes had.
    let Some(stands) = lost.iter().min().and_then(|first| first.checked_sub(1)) else { return Ok(()) };
    let ring = keys.ring(collection);
    let held = log::is_held(conn, collection)?;
    let set_aside = aside::all(conn, collection)?;
    let mut gone = Vec::new();
    let mut stateless = BTreeSet::new();
    for rec in log::at_epochs(conn, collection, lost)? {
        let h = &rec.header;
        let row = (h.origin.clone(), h.seq);
        let mut carried = false;
        let is_state = log::current(conn, collection, &h.record)?.is_some_and(|c| c.header.origin == h.origin && c.header.seq == h.seq);
        if h.origin != me.id {
            // A delete is read without a key, and a row the lost key does not open was not sealed under it: both stay.
            if h.tombstone || (ring.get(h.epoch).is_some() && seal::open(&ring, h, &rec.body).is_err()) {
                continue;
            }
        } else if !set_aside.contains(&row) {
            // Sealed again first, taking the state with it: not while this machine is taking back what it wrote (its next
            // sequence is not known), and not what it cannot seal again. Such a row stays.
            if held || !again(conn, me, &ring, &rec, stands, is_state)? {
                continue;
            }
            carried = true;
        }
        if is_state && !carried {
            stateless.insert(h.record.clone());
        }
        gone.push(row);
    }
    floor::let_go(conn, collection, &gone)?;
    for record in stateless {
        conn.execute(
            "INSERT OR IGNORE INTO db_sync_recheck (collection, origin, seq)
             SELECT collection, origin, seq FROM db_sync_log WHERE collection = ?1 AND record = ?2 LIMIT 1",
            params![collection, record],
        )?;
    }
    Ok(())
}

/// Appends `rec` again as this machine's next record, sealed at `epoch`: the same change, so it keeps its version and base.
/// It becomes the record's state if `rec` was. False when it cannot be opened or sealed here, and nothing is written.
fn again(conn: &Connection, me: &Me, ring: &KeyRing, rec: &Record, epoch: u32, is_state: bool) -> rusqlite::Result<bool> {
    let old = &rec.header;
    let body = if old.tombstone {
        Vec::new()
    } else {
        let Ok(plain) = seal::open(ring, old, &rec.body) else { return Ok(false) };
        let at = SealAt { collection: old.collection.clone(), record: old.record.clone(), version: old.version.clone(), base: old.base.clone(), epoch };
        let Ok(sealed) = seal::seal(ring, &at, &plain) else { return Ok(false) };
        sealed
    };
    let seq = log::have(conn, &old.collection, me.id)? + 1;
    let header = Header { origin: me.id.to_string(), seq, epoch, size: body.len() as u64, ..old.clone() };
    let Some(new) = Record::sign(me.private, header, body) else { return Ok(false) };
    log::insert_log(conn, &new)?;
    if is_state {
        log::point_state(conn, &new.header)?;
    }
    Ok(true)
}
