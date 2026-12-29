// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! What was sealed under a key epoch whose removal lost its place to another change (SPEC_VAULT_SYNC_WITH_CONSENT 5).
//!
//! What was written under a removal is never sealed under a key that a machine it took out holds or is given while that
//! machine is a member. So what this machine wrote under the lost key is **held back** (`db_sync_waiting`): the rows stay
//! and open here with that key (`KeyDelivery::park`), are sent to nobody, and the floor a peer is told covers them. So is
//! everything this machine writes to the collection once it knows the removal lost, whether or not it wrote anything
//! under it. Once every machine the lost removal took out is removed in the chain held here (`db_sync_waiting_for`),
//! they are sealed again under the key that stands and sent ([`settle`]).
//!
//! A machine that only ever held such a removal beside its chain waits the same way ([`note_beside`]), as long as the
//! machine that signed it is a member.
//!
//! A machine that only the losing branch let in holds the key that stands and is no member, so no removal names it. Where it
//! was also removed there, the writes wait until it is removed again ([`gone_to_remove`], `ops::remove_again`), which starts
//! a key it never had.
//! Where it was not, it is offered to the person again (`Chain::left_out`).
//!
//! What others wrote under the lost key is let go of, with the floor that names the hole (`floor::let_go`), and a record
//! left without a state by that is looked at again (`log::recheck`): its origin sends it again.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{params, Connection};
use zeroize::Zeroizing;

use super::hlc::{Clock, Version};
use super::log::{self, SealAt};
use super::members::{Chain, Change};
use super::ops::{self, Ctx, Me, OpError};
use super::record::{Header, Record};
use super::seal::{self, KeyRing};
use super::{aside, chain_store, floor};

/// A removal that lost its place: the key epoch it started, the machine it took out, the machine that signed it, and the
/// position where its branch left the chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Lost {
    pub epoch: u32,
    pub target: String,
    pub signer: String,
    pub at: u64,
    /// The hash of the removal's entry.
    pub entry: String,
}

/// Records the removals a chain lost while a question is open: what they started stays until the answer says.
pub(super) fn defer(conn: &Connection, collection: &str, lost: &[Lost]) -> rusqlite::Result<()> {
    for l in lost {
        conn.execute(
            "INSERT OR IGNORE INTO db_sync_lost_held (collection, entry, target, signer, epoch, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![collection, l.entry, l.target, l.signer, l.epoch, l.at as i64],
        )?;
    }
    Ok(())
}

/// The removals [`defer`] recorded that `chain` has not brought back. The record is forgotten.
pub(super) fn take_deferred(conn: &Connection, collection: &str, chain: &Chain) -> rusqlite::Result<Vec<Lost>> {
    let mut stmt = conn.prepare("SELECT epoch, target, signer, at, entry FROM db_sync_lost_held WHERE collection = ?1")?;
    let held: Vec<Lost> = stmt
        .query_map(params![collection], |r| Ok(Lost { epoch: r.get(0)?, target: r.get(1)?, signer: r.get(2)?, at: r.get::<_, i64>(3)? as u64, entry: r.get(4)? }))?
        .collect::<Result<_, _>>()?;
    conn.execute("DELETE FROM db_sync_lost_held WHERE collection = ?1", params![collection])?;
    Ok(held.into_iter().filter(|l| !chain.entries.iter().any(|e| e.hash() == l.entry)).collect())
}

/// Holds back what this machine wrote under the `lost` epochs and lets go of what others did. The epochs whose keys are
/// still needed to open what is held back. Several statements and no transaction of its own: the caller makes them one
/// change, with the chain that lost the epochs.
pub(super) fn carry_over(conn: &Connection, ring: &KeyRing, me: &Me, collection: &str, lost: &[Lost]) -> rusqlite::Result<BTreeSet<u32>> {
    let mut waiting = BTreeSet::new();
    if lost.is_empty() {
        return Ok(waiting);
    }
    let epochs: Vec<u32> = lost.iter().map(|l| l.epoch).collect();
    let set_aside = aside::all(conn, collection)?;
    let mut gone = Vec::new();
    let mut stateless = BTreeSet::new();
    for rec in log::at_epochs(conn, collection, &epochs)? {
        let h = &rec.header;
        let row = (h.origin.clone(), h.seq);
        if h.origin == me.id && !set_aside.contains(&row) {
            conn.execute(
                "INSERT OR IGNORE INTO db_sync_waiting (collection, origin, seq) VALUES (?1, ?2, ?3)",
                params![collection, h.origin, h.seq as i64],
            )?;
            waiting.insert(h.epoch);
            continue;
        }
        // A delete is read without a key, and a row the lost key does not open was not sealed under it: both stay.
        if h.origin != me.id && (h.tombstone || (ring.get(h.epoch).is_some() && seal::open(ring, h, &rec.body).is_err())) {
            continue;
        }
        if is_state(conn, h)? {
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
    // A removal of this machine itself keeps nothing from it, so it waits on none.
    for l in lost.iter().filter(|l| l.target != me.id) {
        conn.execute(
            "INSERT INTO db_sync_waiting_for (collection, target, signer, at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (collection, target, signer) DO UPDATE SET at = MAX(at, excluded.at), beside = 0",
            params![collection, l.target, l.signer, l.at as i64],
        )?;
    }
    Ok(waiting)
}

/// Records the removals this machine holds only beside its chain ([`Chain::removals_beside`]), so that what it writes
/// waits for them as it does on a machine that had them. Such a record counts only while its signer is a member
/// ([`still_in`]).
pub(super) fn note_beside(conn: &Connection, me: &Me, collection: &str, chain: &Chain) -> rusqlite::Result<()> {
    for (target, signer, at) in chain.removals_beside(collection, me.id).into_iter().filter(|(target, ..)| target != me.id) {
        conn.execute(
            "INSERT INTO db_sync_waiting_for (collection, target, signer, at, beside) VALUES (?1, ?2, ?3, ?4, 1)
             ON CONFLICT (collection, target, signer) DO UPDATE SET at = MAX(at, excluded.at)",
            params![collection, target, signer, at as i64],
        )?;
    }
    Ok(())
}

/// Holds back a row this machine just wrote while a machine that was to be removed is still in: the key the row is
/// sealed under is one that machine holds. Also when the record already has a row held back: it carries what that one did.
pub(super) fn hold_if_waiting(conn: &Connection, h: &Header) -> rusqlite::Result<()> {
    if waits_on_a_removal(conn, &h.collection)? {
        conn.execute("INSERT OR IGNORE INTO db_sync_waiting (collection, origin, seq) VALUES (?1, ?2, ?3)", params![h.collection, h.origin, h.seq as i64])?;
        return Ok(());
    }
    conn.execute(
        "INSERT OR IGNORE INTO db_sync_waiting (collection, origin, seq)
         SELECT ?1, ?2, ?3 WHERE EXISTS (
             SELECT 1 FROM db_sync_waiting w JOIN db_sync_log l ON l.collection = w.collection AND l.origin = w.origin AND l.seq = w.seq
             WHERE w.collection = ?1 AND w.origin = ?2 AND l.record = ?4)",
        params![h.collection, h.origin, h.seq as i64, h.record],
    )?;
    Ok(())
}

/// Whether anything of `collection` is held back here.
pub(super) fn any_waiting(conn: &Connection, collection: &str) -> rusqlite::Result<bool> {
    conn.query_row("SELECT EXISTS (SELECT 1 FROM db_sync_waiting WHERE collection = ?1)", params![collection], |r| r.get(0))
}

/// Whether a removal of `collection` that lost its place is recorded here and not yet settled.
fn has_lost_removals(conn: &Connection, collection: &str) -> rusqlite::Result<bool> {
    conn.query_row("SELECT EXISTS (SELECT 1 FROM db_sync_waiting_for WHERE collection = ?1)", params![collection], |r| r.get(0))
}

/// Whether there is anything to settle here: rows held back, or a lost removal that new writes wait on.
pub(super) fn waiting(conn: &Connection, collection: &str) -> rusqlite::Result<bool> {
    Ok(any_waiting(conn, collection)? || has_lost_removals(conn, collection)?)
}

/// Whether a machine a lost removal took out is still in the chain held here. A chain that can't be read counts as yes.
fn waits_on_a_removal(conn: &Connection, collection: &str) -> rusqlite::Result<bool> {
    if !has_lost_removals(conn, collection)? {
        return Ok(false);
    }
    let chains = chain_store::load_all(conn).ok();
    match chains.as_ref().and_then(|c| c.get(collection)) {
        Some(chain) => Ok(!still_in(conn, collection, chain)?.is_empty()),
        None => Ok(true),
    }
}

/// The machines that were to be removed and are not shut out yet. A member is shut out by a removal of it since; a machine
/// that is no member holds no key made since, whichever removal made it. A chain that can't be read counts each as a member.
fn still_in(conn: &Connection, collection: &str, chain: &Chain) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT target, signer, at, beside FROM db_sync_waiting_for WHERE collection = ?1")?;
    let rows = stmt.query_map(params![collection], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)? as u64, r.get::<_, bool>(3)?)))?;
    let members = chain.state(collection).ok().map(|s| s.members);
    let mut targets = BTreeMap::new();
    for row in rows {
        let (target, signer, at, beside) = row?;
        if beside && members.as_ref().is_some_and(|m| !m.contains_key(&signer)) {
            continue;
        }
        let latest = targets.entry(target).or_insert(at);
        *latest = at.max(*latest);
    }
    let mut out = Vec::new();
    for (target, at) in targets {
        let member = members.as_ref().is_none_or(|m| m.contains_key(&target));
        if !chain.entries.iter().any(|e| e.n >= at && e.change.ends_epoch().is_some() && (!member || e.change.puts_out().contains(&target.as_str()))) {
            out.push(target);
        }
    }
    Ok(out)
}

/// The machines that signed a lost removal of `target`.
fn signers_of(conn: &Connection, collection: &str, target: &str) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT signer FROM db_sync_waiting_for WHERE collection = ?1 AND target = ?2")?;
    let rows = stmt.query_map(params![collection, target], |r| r.get(0))?;
    rows.collect()
}

/// The machines still waited for that nobody can sign a removal of again: none of those who signed the lost one is a member
/// now. The person decides each: a member is removed or kept ([`keep`]); one that is no member can only be removed
/// (`ops::remove_again`). None when the chain can't be read.
fn no_signer_left(conn: &Connection, collection: &str, chain: &Chain) -> rusqlite::Result<Vec<String>> {
    let Ok(state) = chain.state(collection) else { return Ok(Vec::new()) };
    let mut out = Vec::new();
    for target in still_in(conn, collection, chain)? {
        if !signers_of(conn, collection, &target)?.iter().any(|s| state.members.contains_key(s)) {
            out.push(target);
        }
    }
    Ok(out)
}

/// The machines `me` is to take out again: waited for, no member, and `me` signed their lost removal. Each holds the key that
/// stands, and no removal can name it as it is.
pub(super) fn gone_to_remove(conn: &Connection, collection: &str, chain: &Chain, me: &str) -> rusqlite::Result<Vec<String>> {
    let Ok(state) = chain.state(collection) else { return Ok(Vec::new()) };
    let mut out = Vec::new();
    if !state.members.contains_key(me) {
        return Ok(out);
    }
    for target in still_in(conn, collection, chain)? {
        if !state.members.contains_key(&target) && signers_of(conn, collection, &target)?.iter().any(|s| s == me) {
            out.push(target);
        }
    }
    Ok(out)
}

/// Whether a machine waited for is no member and the chain has no room to take it out again (`ops::remove_again`): what
/// waits stays waiting until the collection is started again. Read from the store.
pub fn no_room(conn: &Connection, collection: &str) -> bool {
    let Ok(chains) = chain_store::load_all(conn) else { return false };
    let Some(chain) = chains.get(collection) else { return false };
    let Ok(state) = chain.state(collection) else { return false };
    !ops::room_to_remove_again(chain, ops::MAX_ENTRIES) && still_in(conn, collection, chain).is_ok_and(|t| t.iter().any(|m| !state.members.contains_key(m)))
}

/// [`no_signer_left`], read from the store.
pub fn to_decide(conn: &Connection, collection: &str) -> Vec<String> {
    let Ok(chains) = chain_store::load_all(conn) else { return Vec::new() };
    chains.get(collection).and_then(|chain| no_signer_left(conn, collection, chain).ok()).unwrap_or_default()
}

/// The person keeps `target`, a machine of [`to_decide`]: nothing waits on its removal any more, and what was held back is
/// sent once nothing else holds it. For a person's own yes only, never an agent's. Refused for any other machine, and for
/// one that is no member: there is nothing to keep.
pub fn keep(ctx: &mut Ctx, collection: &str, target: &str) -> Result<usize, OpError> {
    if !ctx.active {
        return Err(OpError::NotActive);
    }
    let chain = ctx.chains.get(collection).ok_or(OpError::NotMember)?;
    let state = chain.state(collection).map_err(|_| OpError::Bad)?;
    if !state.members.contains_key(target) || !no_signer_left(ctx.conn, collection, chain)?.iter().any(|t| t == target) {
        return Err(OpError::Bad);
    }
    // Where the lost removal is still beside the head, its key epoch is in doubt and nothing is sealed (`epoch_contested`).
    // An entry on top ends that. This one changes nothing: the policy stays as it is.
    if chain.epoch_contested() {
        ops::change(ctx, collection, Change::SetPolicy { policy: state.policy })?;
    }
    ctx.conn.execute("DELETE FROM db_sync_waiting_for WHERE collection = ?1 AND target = ?2", params![collection, target])?;
    settle(ctx, collection)
}

/// What the person is told: how many records are held back here, and the machines whose removal they wait on. `None` when
/// nothing waits on a machine.
pub fn held_back(conn: &Connection, collection: &str) -> Option<(usize, Vec<String>)> {
    if !any_waiting(conn, collection).ok()? {
        return None;
    }
    let chains = chain_store::load_all(conn).ok()?;
    let machines = still_in(conn, collection, chains.get(collection)?).ok()?;
    let records: i64 = conn
        .query_row(
            "SELECT COUNT(DISTINCT l.record) FROM db_sync_waiting w
             JOIN db_sync_log l ON l.collection = w.collection AND l.origin = w.origin AND l.seq = w.seq WHERE w.collection = ?1",
            params![collection],
            |r| r.get(0),
        )
        .ok()?;
    (!machines.is_empty()).then_some((records as usize, machines))
}

/// Seals what is held back again under the key that stands, once every machine it waits on is removed: how many rows were
/// written. Not while this machine is taking back what it wrote (its next sequence is not known), while the epoch is
/// contested, or before the key of the epoch is here.
pub(super) fn settle(ctx: &mut Ctx, collection: &str) -> Result<usize, OpError> {
    if !ctx.active || !waiting(ctx.conn, collection)? || log::is_held(ctx.conn, collection)? || ops::paused(ctx, collection) {
        return Ok(0);
    }
    let Some(chain) = ctx.chains.get(collection) else { return Ok(0) };
    if chain.epoch_contested() || !still_in(ctx.conn, collection, chain)?.is_empty() {
        return Ok(0);
    }
    let state = chain.state(collection).map_err(|_| OpError::Bad)?;
    let ring = ctx.keys.ring(collection);
    if !state.members.contains_key(ctx.me.id) || ring.get(state.epoch).is_none() {
        return Ok(0);
    }
    // A removal of this machine's that is still held beside the chain can win again: its key stays.
    let mine: Vec<String> = chain.side().filter(|e| e.signer == ctx.me.id).map(|e| e.hash()).collect();
    let (conn, me, clock, now_ms) = (ctx.conn, &ctx.me, &mut *ctx.clock, ctx.now_ms);
    let written = ops::atomically(conn, |c| Ok(write_again(c, me, clock, &ring, collection, state.epoch, now_ms)?))?;
    // The machines are out: new writes are no longer held, whether or not every held row could be opened.
    conn.execute("DELETE FROM db_sync_waiting_for WHERE collection = ?1", params![collection])?;
    if !any_waiting(conn, collection)? {
        ctx.keys.drop_parked(collection, &mine);
    }
    Ok(written)
}

/// Writes each held row again as this machine's next one, sealed at `epoch`, and lets go of the held copy. A row that
/// cannot be opened stays, and one set aside for its date (`aside`) is only let go of. It is the same change (record, version, base), unless this machine has signed
/// something newer meanwhile: then an older version after that one would say the newer one was dated wrong (`aside`), so
/// what the record still holds is written as a new change and what it no longer holds is dropped.
fn write_again(conn: &Connection, me: &Me, clock: &mut Clock, ring: &KeyRing, collection: &str, epoch: u32, now_ms: i64) -> rusqlite::Result<usize> {
    let held: Vec<u64> = {
        let mut stmt = conn.prepare("SELECT seq FROM db_sync_waiting WHERE collection = ?1 AND origin = ?2 ORDER BY seq")?;
        let rows = stmt.query_map(params![collection, me.id], |r| Ok(r.get::<_, i64>(0)? as u64))?;
        rows.collect::<Result<_, _>>()?
    };
    let set_aside = aside::all(conn, collection)?;
    let mut gone = Vec::new();
    let mut open = Vec::new();
    for seq in held {
        let Some(rec) = log::get(conn, collection, me.id, seq)? else { continue };
        if set_aside.contains(&(me.id.to_string(), seq)) {
            gone.push((me.id.to_string(), seq));
            continue;
        }
        let plain = if rec.header.tombstone { Zeroizing::new(Vec::new()) } else { let Ok(plain) = seal::open(ring, &rec.header, &rec.body) else { continue }; plain };
        let state = is_state(conn, &rec.header)?;
        gone.push((me.id.to_string(), seq));
        open.push((rec, plain, state));
    }
    floor::let_go(conn, collection, &gone)?;
    let mut written = 0;
    for (rec, plain, state) in open {
        let old = &rec.header;
        let (version, base) = if newer_signed(conn, collection, me.id, &old.version)? {
            if !state {
                continue;
            }
            if let Some(top) = log::max_version(conn, collection)? {
                clock.raise(&top);
            }
            (clock.tick(now_ms), log::counted_version(conn, collection, &old.record)?)
        } else {
            (old.version.clone(), old.base.clone())
        };
        let body = if old.tombstone {
            Vec::new()
        } else {
            let at = SealAt { collection: old.collection.clone(), record: old.record.clone(), version: version.clone(), base: base.clone(), epoch };
            // Sealing under a key the ring holds does not fail; if it did, the change that let the row go is undone.
            seal::seal(ring, &at, &plain).map_err(|_| rusqlite::Error::InvalidQuery)?
        };
        let seq = log::have(conn, collection, me.id)? + 1;
        let header = Header { origin: me.id.to_string(), seq, epoch, size: body.len() as u64, version, base, ..old.clone() };
        let new = Record::sign(me.private, header, body).ok_or(rusqlite::Error::InvalidQuery)?;
        log::insert_log(conn, &new)?;
        if state {
            log::point_state(conn, &new.header)?;
        }
        written += 1;
    }
    Ok(written)
}

fn is_state(conn: &Connection, h: &Header) -> rusqlite::Result<bool> {
    Ok(log::current(conn, &h.collection, &h.record)?.is_some_and(|c| c.header.origin == h.origin && c.header.seq == h.seq))
}

/// Whether a row of `origin` still in the log has a version above `version`.
fn newer_signed(conn: &Connection, collection: &str, origin: &str, version: &Version) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM db_sync_log WHERE collection = ?1 AND origin = ?2 AND (wall_ms, counter, machine) > (?3, ?4, ?5))",
        params![collection, origin, version.wall_ms, version.counter, version.machine],
        |r| r.get(0),
    )
}
