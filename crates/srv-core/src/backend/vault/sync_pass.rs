// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! One pass of the Vault's own side of sync on this machine (docs/specs/SPEC_VAULT_SYNC_WITH_CONSENT_2026_11_21.md, 2.2 and 4.1),
//! run by the loop before and after its rounds: what a round brought into the log is taken into the Vault, and what changed in
//! the Vault since the last pass is written into the log, so the next round carries it.
//!
//! The order: the capture first, so a change made here is in the log before a record that arrived is put over the entry, then the
//! arrived records (a record taken is marked as seen, so the next capture does not write it back as a change made here) and the
//! ones the store could not take yet (a key that arrived late, a delete that waited a round). A Vault that is not shared, or that this machine has left, is not looked at; a
//! machine that does not hold the computer's sync lock does nothing.
//!
//! The sync layer's own step holds the store's connection, and the take and the capture read and write the store: so each is
//! done outside a step, and only the writing of the log is done inside one ([`sync_capture::write_prepared`]).

use std::collections::BTreeSet;

use rusqlite::Connection;

use super::seal::Key;
use super::sharing::{self, Sharing};
use super::sync_capture::{self, Captured};
use super::sync_record::Profiles;
use super::sync_take::{Effect, Taker};
use crate::backend::storage::store::Store;
use crate::backend::user_sync::log::{self, Signer};
use crate::backend::user_sync::members::Kind;
use crate::backend::user_sync::seal::KeyRing;
use crate::backend::user_sync::within::{within_keyed, Identity};

/// What a pass did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Pass {
    /// Vaults looked at.
    pub vaults: usize,
    /// Records taken into the Vault: an entry written or deleted, a line added, a grant made or ended.
    pub taken: usize,
    /// Records the store could not take yet, or at all, this time (they are noted and taken again).
    pub waiting: usize,
    /// Of the waiting ones, the records this pass put off for the first time: a round may bring what they wait for.
    pub put_off: usize,
    /// What the capture wrote into the log.
    pub captured: Captured,
    /// Entries the capture left out because they cannot be opened.
    pub unreadable: usize,
}

impl Pass {
    /// Whether the pass changed the Vault or the log (the loop looks at its peers again when it did).
    pub fn changed(&self) -> bool {
        let c = &self.captured;
        self.taken > 0 || c.written + c.tombstoned + c.lines + c.grants > 0
    }
}

/// A shared Vault this machine is a member of, with the keys of its collection.
struct Member {
    sharing: Sharing,
    ring: KeyRing,
    /// This machine holds its own writes to the collection (a peer holds more of them than it does).
    held: bool,
    /// The key of the epoch the member list is at has not come here yet.
    keyless: bool,
}

fn has_table(conn: &Connection, name: &str) -> bool {
    conn.query_row("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1", [name], |_| Ok(())).is_ok()
}

/// The shared Vaults this machine takes part in: none unless it holds the computer's sync lock.
fn members(store: &Store, me: &Identity, key: &Key, now_ms: i64) -> Result<Vec<Member>, String> {
    // An install that shares nothing has no table for it, and a pass does not make one, nor ask for the computer's sync lock
    // (another install of this computer may be the one that holds it).
    {
        let conn = store.conn().lock().map_err(|_| "the store is busy".to_string())?;
        if !has_table(&conn, "db_vault_sharing") || conn.query_row("SELECT COUNT(*) FROM db_vault_sharing", [], |r| r.get::<_, i64>(0)).map_err(|e| e.to_string())? == 0 {
            return Ok(Vec::new());
        }
    }
    within_keyed(store, me, false, now_ms, Some(key.clone()), |ctx| {
        if !ctx.active {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for s in sharing::list(ctx.conn).map_err(|e| e.to_string())? {
            let state = ctx.chains.get(&s.collection).and_then(|c| c.state(&s.collection).ok());
            let here = state.as_ref().is_some_and(|st| st.members.get(ctx.me.id).is_some_and(|m| m.kind == Kind::Machine));
            if let (true, Some(st)) = (here, &state) {
                // A machine that joined since this one first looked is a line of the history of every member.
                let others: Vec<(String, String)> =
                    st.members.values().filter(|m| m.kind == Kind::Machine && m.id != ctx.me.id).map(|m| (m.id.clone(), sharing::clean_label(&m.sealed_label))).collect();
                sharing::note_members(ctx.conn, &s.collection, &others, now_ms).map_err(|e| e.to_string())?;
                let ring = ctx.keys.ring(&s.collection);
                let held = log::is_held(ctx.conn, &s.collection).map_err(|e| e.to_string())?;
                let keyless = ring.get(st.epoch).is_none();
                out.push(Member { sharing: s, ring, held, keyless });
            }
        }
        Ok(out)
    })?
}

/// Runs a pass. `verified` names the collections a round with each member on the LAN has finished in since this machine started: what changed in a
/// Vault is not written into its log before that, because a machine restored from a backup would write over sequences its peers
/// already hold (`None` writes for every shared Vault). `key` is this machine's own Vault key, which opens the entries' values; `profiles` names the person's browser
/// profiles here. `after_round` says that a round has finished since a record was last put off: only then are the records the store
/// could not take yet taken again, so a delete that waits one round (in case its entry moved to another Vault, whose record comes
/// in a round) has had one. An error is the first one met, and what was done before it stays done. An entry that cannot be opened is
/// not an error: it is left out and counted.
pub fn run(store: &Store, me: &Identity, key: &Key, profiles: &dyn Profiles, now_ms: i64, after_round: bool, verified: Option<&BTreeSet<String>>) -> Result<Pass, String> {
    let done = over(store, me, key, profiles, now_ms, after_round, verified);
    // What the pane says of a pass that keeps failing (`sharing_history::sync_line`).
    sync_capture::note_pass(store, done.is_ok());
    done
}

/// The pass [`run`] notes the end of.
fn over(store: &Store, me: &Identity, key: &Key, profiles: &dyn Profiles, now_ms: i64, after_round: bool, verified: Option<&BTreeSet<String>>) -> Result<Pass, String> {
    let shared = members(store, me, key, now_ms)?;
    let mut pass = Pass { vaults: shared.len(), ..Pass::default() };
    if shared.is_empty() {
        return Ok(pass);
    }
    // What changed here goes into the log first: the decision about a record that arrived was made against a log that does not
    // hold it, and a change made here is never overwritten by a record that came before it was written down.
    let writing: Vec<&Member> = shared.iter().filter(|m| !m.held && verified.is_none_or(|v| v.contains(&m.sharing.collection))).collect();
    let mut prepared = Vec::new();
    for m in &writing {
        prepared.push(sync_capture::prepare(store, &m.sharing.vault_id, key, profiles)?);
    }
    pass.unreadable = prepared.iter().map(sync_capture::Prepared::unreadable).sum();
    let written = within_keyed(store, me, false, now_ms, Some(key.clone()), |ctx| {
        if !ctx.active {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for (p, m) in prepared.iter().zip(&writing) {
            let mut signer = Signer { machine: ctx.me.id, private: ctx.me.private, clock: ctx.clock };
            let wrote = match sync_capture::write_prepared(ctx.conn, &mut signer, &m.ring, p, ctx.now_ms) {
                Ok(captured) => Some(captured),
                // A change that cannot be sealed yet: this Vault waits for its key, and the others go on.
                Err(e) if m.keyless => {
                    tracing::warn!(collection = %m.sharing.collection, error = %e, "vault sync: a change waits to be written for want of the key");
                    None
                }
                Err(e) => return Err(e),
            };
            sync_capture::note_no_key(ctx.conn, &m.sharing.collection, wrote.is_none())?;
            if let Some(chain) = ctx.chains.get(&m.sharing.collection) {
                super::sharing_history::note_let_back(ctx.conn, chain, &m.sharing.collection, ctx.me.id, ctx.now_ms).map_err(|e| e.to_string())?;
                super::sharing_question::note_heard(ctx.conn, chain, &m.sharing.collection, ctx.now_ms).map_err(|e| e.to_string())?;
            }
            out.push(wrote);
        }
        Ok::<_, String>(out)
    })??;
    for c in written.iter().flatten() {
        pass.captured.written += c.written;
        pass.captured.tombstoned += c.tombstoned;
        pass.captured.lines += c.lines;
        pass.captured.grants += c.grants;
    }
    // Then what the rounds brought: the records that arrived, and the ones the store could not take yet.
    // Only into the Vaults whose changes are in the log: what changed here in a held or not yet verified one is not, and a
    // record taken into it could replace or delete that change before it is ever sent.
    for (&m, _) in writing.iter().zip(&written).filter(|(_, wrote)| wrote.is_some()) {
        let taker = Taker { machine: me.instance_id, store, ring: &m.ring, key, profiles };
        let collection = &m.sharing.collection;
        // The ones waiting from an earlier pass first: a record this pass defers waits for the next.
        let mut results = if after_round { taker.retake(collection, now_ms)? } else { Vec::new() };
        let arrived = taker.take_arrived(collection, now_ms)?;
        pass.put_off += arrived.iter().filter(|(_, result)| matches!(result, Ok(Effect::Deferred(_)))).count();
        results.extend(arrived);
        for (_, result) in results {
            match result {
                Ok(Effect::Wrote { .. } | Effect::Deleted { .. } | Effect::Line { .. } | Effect::Granted { .. } | Effect::Revoked { .. }) => pass.taken += 1,
                Ok(Effect::Deferred(_)) | Err(_) => pass.waiting += 1,
                Ok(_) => {}
            }
        }
    }
    Ok(pass)
}
