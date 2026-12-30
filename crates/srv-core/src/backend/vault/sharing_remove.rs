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

use rusqlite::Connection;

use super::seal::Key;
use super::sharing::{self, clean_label, ShareError};
use crate::backend::storage::store::Store;
use crate::backend::user_sync::members::{Change, Kind};
use crate::backend::user_sync::ops::{self, Ctx, OpError};
use crate::backend::user_sync::within::{within_keyed, Identity};
use crate::backend::user_sync::{chain_store, log, reseal};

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

/// The machine that made the shared Vault `collection`, whether or not it is still in it.
pub fn maker(conn: &Connection, collection: &str) -> Option<String> {
    let chain = chain_store::load(conn, collection).ok()??;
    match &chain.entries.first()?.change {
        Change::Found { member, .. } => Some(member.id.clone()),
        _ => None,
    }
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
        // Only `remove_again` is capped: a member can still be removed.
        OpError::TooBig => ShareError::Layer(
            "this Vault's list of machine changes is full, so that machine can't be taken out again: unpair it, then turn sharing for the Vault off and on again on the computer that made it".into(),
        ),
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
    // One that only a change that lost had let in is taken out here on the person's word: offered to them again and not
    // allowed, or one whose removal nobody signs again.
    let chain = ctx.chains.get(&s.collection).ok_or(ShareError::NotShared)?;
    let offered = chain.left_out(&s.collection).iter().any(|(m, by_a_member)| *by_a_member && m.id == machine);
    let gone = !state.members.contains_key(machine) && (offered || reseal::to_decide(ctx.conn, &s.collection).iter().any(|m| m == machine));
    let target = match state.members.get(machine) {
        Some(member) => Some(member),
        None if gone => ctx.chains.get(&s.collection).and_then(|c| c.subject_of(machine)),
        None => None,
    };
    let name = clean_label(&target.filter(|m| m.kind == Kind::Machine).ok_or(ShareError::NoSuchMachine)?.sealed_label);
    // Not while this machine is catching up with what the others hold of it: the end named for each machine would be wrong. A
    // removal made apart that is still being settled doesn't block this one, which goes on from the chain and so settles it.
    if log::is_held(ctx.conn, &s.collection).map_err(db)? {
        return Err(ShareError::Busy);
    }
    let signed = if gone {
        ops::remove_again(ctx, &s.collection, machine)
    } else {
        ops::removal(ctx, &s.collection, machine).and_then(|change| ops::change(ctx, &s.collection, change).map(drop))
    };
    if let Err(e) = signed {
        // A removal made apart can strike this one as it is signed: while that is open, it did not take.
        let asks = ctx.chains.get(&s.collection).is_some_and(|chain| chain.verdict(&s.collection, ctx.me.id).asks());
        return Err(if asks { ShareError::NotTaken } else { layer(e) });
    }
    if gone {
        ctx.pending.retain(|p| !(p.collection == s.collection && p.subject.id == machine));
    }
    let now = ctx.chains.get(&s.collection).and_then(|c| c.state(&s.collection).ok()).ok_or(ShareError::NotShared)?;
    // A removal made apart can strike this one: a machine is not said to be out while it is still listed.
    if now.members.contains_key(machine) {
        return Err(ShareError::NotTaken);
    }
    Ok((s.collection, name, now.epoch))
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

/// Keeps `machine` in the shared Vault `vault_id` after removing it did not go through and nobody can sign that removal
/// again (`reseal::to_decide`): what was held back for it is shared, and the history says it was kept. Called for the
/// person's own yes only. Refused for any other machine. The machine's name.
pub fn keep_machine(store: &Store, me: &Identity, key: &Key, vault_id: &str, machine: &str, now_ms: i64) -> Result<String, ShareError> {
    within_keyed(store, me, false, now_ms, Some(key.clone()), |ctx| {
        if !ctx.active {
            return Err(ShareError::NotActive);
        }
        let s = sharing::get(ctx.conn, vault_id).map_err(db)?.ok_or(ShareError::NotShared)?;
        let state = ctx.chains.get(&s.collection).and_then(|c| c.state(&s.collection).ok()).ok_or(ShareError::NotShared)?;
        if !state.members.get(ctx.me.id).is_some_and(|m| m.kind == Kind::Machine) {
            return Err(ShareError::Removed);
        }
        let name = state.members.get(machine).map(|m| clean_label(&m.sealed_label)).ok_or(ShareError::NoSuchMachine)?;
        reseal::keep(ctx, &s.collection, machine).map_err(|e| match e {
            OpError::Bad => ShareError::Layer("there is nothing to decide about that machine".into()),
            other => layer(other),
        })?;
        sharing::note_kept(ctx.conn, &s.collection, machine, ctx.now_ms).map_err(db)?;
        Ok(name)
    })
    .map_err(ShareError::Layer)?
}
