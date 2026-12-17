// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! **Remove this machine** (docs/specs/SPEC_VAULT_SYNC_WITH_CONSENT_2026_11_21.md 2.5): the person takes one of their machines out of a
//! shared Vault, from any other machine that is in it. This is what cuts a machine off; Stop syncing on a machine only stops that
//! machine, and the others go on listing it.
//!
//! - The membership chain gets a removal signed here, and the Vault moves to the next key epoch: a new key is made, sealed to the machines
//!   that remain and never to the one removed, and everything written from then on is sealed with it.
//! - The removed machine keeps what it already has. It receives nothing after, and what it sends is refused.
//! - The answer lists the entries the Vault holds now, which that machine could read, so the person can change the ones that matter.
//!
//! Nothing is sent from here: the other members learn of the removal, and get the new key, in their next round.

use std::collections::BTreeMap;

use rusqlite::Connection;

use super::seal::Key;
use super::sharing::{self, clean_label, ShareError};
use crate::backend::storage::store::Store;
use crate::backend::user_sync::members::{Change, Kind};
use crate::backend::user_sync::ops::{self, Ctx, OpError};
use crate::backend::user_sync::within::{within_keyed, Identity};
use crate::backend::user_sync::{chain_store, log};

/// A machine that is in a shared Vault: its install id and what it calls itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    pub id: String,
    pub name: String,
}

/// An entry the Vault held when a machine was removed from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub id: String,
    pub label: String,
}

/// What removing a machine did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    pub collection: String,
    pub machine: String,
    pub name: String,
    /// The key epoch the Vault is at now.
    pub epoch: u32,
    /// The entries the Vault holds, which the machine removed could read.
    pub held: Vec<Held>,
}

/// The machines that are members of the shared Vault `collection` now, as this machine's stored chain lists them.
pub fn machines(conn: &Connection, collection: &str) -> Vec<Machine> {
    let Ok(Some(chain)) = chain_store::load(conn, collection) else { return Vec::new() };
    let Ok(state) = chain.state(collection) else { return Vec::new() };
    state.members.values().filter(|m| m.kind == Kind::Machine).map(|m| Machine { id: m.id.clone(), name: clean_label(&m.sealed_label) }).collect()
}

/// Whether this machine (`me`) was a member of the shared Vault `collection` and has been removed from it.
pub fn was_removed(conn: &Connection, collection: &str, me: &str) -> bool {
    let Ok(Some(chain)) = chain_store::load(conn, collection) else { return false };
    let Ok(state) = chain.state(collection) else { return false };
    if state.members.get(me).is_some_and(|m| m.kind == Kind::Machine) {
        return false;
    }
    chain.entries.iter().any(|e| matches!(&e.change, Change::Found { member, .. } | Change::Add { member } if member.id == me))
}

fn db(e: rusqlite::Error) -> ShareError {
    ShareError::Layer(e.to_string())
}

fn layer(e: OpError) -> ShareError {
    match e {
        OpError::NotActive => ShareError::NotActive,
        OpError::NoKey => ShareError::NoKey,
        other => ShareError::Layer(format!("{other:?}")),
    }
}

/// The removal itself, inside one step of the layer: the checks, then the signed entry. Returns the collection, the machine's name and
/// the epoch the Vault is at after.
fn sign_removal(ctx: &mut Ctx, vault_id: &str, machine: &str) -> Result<(String, String, u32), ShareError> {
    if !ctx.active {
        return Err(ShareError::NotActive);
    }
    let s = sharing::get(ctx.conn, vault_id).map_err(db)?.ok_or(ShareError::NotShared)?;
    if machine == ctx.me.id {
        return Err(ShareError::ThisMachine);
    }
    let state = ctx.chains.get(&s.collection).and_then(|c| c.state(&s.collection).ok()).ok_or(ShareError::NotShared)?;
    if !state.members.get(ctx.me.id).is_some_and(|m| m.kind == Kind::Machine) {
        return Err(ShareError::Removed);
    }
    let target = state.members.get(machine).filter(|m| m.kind == Kind::Machine).ok_or(ShareError::NoSuchMachine)?;
    let name = clean_label(&target.sealed_label);
    // Not while this machine is catching up with what the others hold of it, nor while an earlier removal is still being settled:
    // the end named for each machine would be wrong, and the key made for the epoch might be replaced by another's.
    if log::is_held(ctx.conn, &s.collection).map_err(db)? || !ops::may_seal(ctx, &s.collection) {
        return Err(ShareError::Busy);
    }
    // Each machine that remains, with the last record of it this machine holds: what the removal says each had written at the epoch it ends.
    let held = log::vector(ctx.conn, &s.collection).map_err(db)?;
    let mut ended: BTreeMap<String, u64> = state.members.values().filter(|m| m.kind == Kind::Machine && m.id != machine).map(|m| (m.id.clone(), held.get(&m.id).copied().unwrap_or(0))).collect();
    // The machine removed too: what it wrote that this machine holds stays, and what it writes after is not taken in as a change.
    ended.insert(machine.to_string(), held.get(machine).copied().unwrap_or(0));
    ops::change(ctx, &s.collection, Change::Remove { id: machine.to_string(), ended }).map_err(layer)?;
    let epoch = ctx.chains.get(&s.collection).and_then(|c| c.state(&s.collection).ok()).map_or(0, |st| st.epoch);
    Ok((s.collection, name, epoch))
}

/// Removes the machine `machine` from the shared Vault `vault_id`, from this machine. Refused by an install that does not hold the
/// computer's sync lock, for a Vault that is not shared, for this machine itself (that is Stop syncing), for a machine that is not in the
/// Vault, and while this machine is catching up. `key` is this machine's own Vault key: the new epoch's key is kept sealed under it.
pub fn remove_machine(store: &Store, me: &Identity, key: &Key, vault_id: &str, machine: &str, now_ms: i64) -> Result<Removed, ShareError> {
    let (collection, name, epoch) = within_keyed(store, me, false, now_ms, Some(key.clone()), |ctx| sign_removal(ctx, vault_id, machine)).map_err(ShareError::Layer)??;
    let rows = store.vault_list().map_err(|e| ShareError::Layer(e.to_string()))?;
    let held = rows.into_iter().filter(|r| r.vault_id == vault_id).map(|r| Held { id: r.id, label: r.label }).collect();
    Ok(Removed { collection, machine: machine.to_string(), name, epoch, held })
}
