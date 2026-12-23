// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The sync loop's two calls about a machine that was removed from a shared Vault, kept apart from the loop's rounds because neither is one:
//! - **telling it**: this machine removed it, and it learns that now, from the membership entries offered to it, and not at its next round of
//!   its own (which may be minutes away). Said once for each removal.
//! - **its ask to join again**: this machine was removed and its person asked to be let in (`sharing_rejoin`), so it sends the join to the
//!   machines the chain lists every few seconds until a person on one of them allows it.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::runtime::Handle;

use super::sync_loop::{answer_of, called_back, seen_on_lan, tell_again_after, Mine, Peer, REASON};
use super::{fleet_sync, send, sync_ops};
use crate::backend::storage::store::Store;
use crate::backend::storage::wan_identity::{self, WanIdentityStore};
use crate::backend::user_sync::members::{Change, Kind};
use crate::backend::user_sync::ops::{JoinReq, Joined};
use crate::backend::user_sync::round::{self, Ended, Round};
use crate::backend::user_sync::{chain_store, log};
use crate::backend::vault::{sharing, sharing_rejoin, sync_capture};
use crate::server::reactive::lan_continuity::instance_trust;
use crate::server::AppState;

/// How often the join is sent again to a machine that has not let this one in.
const ASK_EVERY: Duration = Duration::from_secs(10);

/// A removal this machine made, and whether the machine it removed has been told.
#[derive(Debug, Default)]
pub(super) struct Told {
    done: bool,
    retry_at: Option<Instant>,
    failures: u32,
    tried_at: Option<Instant>,
}

/// What the loop keeps between looks for these two calls.
#[derive(Default)]
pub(super) struct Memory {
    /// By collection, machine removed and the hash of the entry that removed it.
    told: HashMap<(String, String, String), Told>,
    /// When the join was last sent to a machine, by collection and machine.
    asked: HashMap<(String, String), Instant>,
    /// The answers not taken that the pane has been told of, by collection and machine.
    not_taken: HashSet<(String, String)>,
}

impl Memory {
    /// A removed computer that calls is told sooner: it is sharing again ([`super::sync_loop::heard`]).
    pub(super) fn call_back(&mut self, calls: &[(String, Option<String>)]) {
        for ((collection, machine, _), told) in self.told.iter_mut().filter(|(_, t)| !t.done) {
            if let Some(at) = told.tried_at.and_then(|tried| called_back(calls, machine, collection, tried)) {
                told.retry_at = told.retry_at.map(|retry| retry.min(at));
                told.failures = 0;
            }
        }
    }
}

/// Whether this install holds any collection at all: one that holds none never asks for the computer's sync lock, which another install of this
/// computer may be the one to hold (as the loop's own plans do).
fn holds_collections(store: &Store) -> bool {
    let Ok(conn) = store.conn().lock() else { return false };
    log::init(&conn).is_ok() && chain_store::load_all(&conn).is_ok_and(|chains| !chains.is_empty())
}

/// The machines this machine removed from a shared Vault it is in, each with the entry that removed it: the ones the chain once listed and
/// does not now.
fn removed_by_this_machine(store: &Store, wan: &WanIdentityStore) -> Vec<(String, String, String)> {
    if !holds_collections(store) {
        return Vec::new();
    }
    sync_ops::with_ctx(store, wan, false, |ctx| {
        if !ctx.active {
            return Vec::new();
        }
        let Ok(unserved) = crate::backend::user_sync::served::unserved(ctx.conn) else { return Vec::new() };
        let mut out = Vec::new();
        for (collection, chain) in ctx.chains.iter().filter(|(collection, _)| !unserved.contains(*collection)) {
            let Ok(state) = chain.state(collection) else { continue };
            if !state.members.get(ctx.me.id).is_some_and(|m| m.kind == Kind::Machine) {
                continue;
            }
            let was: BTreeSet<&str> = chain.entries.iter().filter_map(|e| match &e.change {
                Change::Found { member, .. } | Change::Add { member } if member.kind == Kind::Machine => Some(member.id.as_str()),
                _ => None,
            }).collect();
            let vault = crate::backend::user_sync::ops::kind_of(ctx.conn, collection).is_ok_and(|kind| kind == sync_capture::KIND);
            for id in was.into_iter().filter(|id| vault && *id != ctx.me.id && !state.members.contains_key(*id)) {
                let removal = chain.entries.iter().rev().find(|e| e.change.puts_out().contains(&id));
                out.push((collection.clone(), id.to_string(), removal.map(|e| e.hash()).unwrap_or_default()));
            }
        }
        out
    })
    .unwrap_or_default()
}

/// Tells each machine this machine removed from a shared Vault, and that is on the network now, that it was (`round::tell_removed`). A machine
/// that cannot be reached is tried again after a while; one that took the news is not told again for the same removal.
pub(super) async fn tell_removed(state: &AppState, memory: &mut Memory) {
    let Some(slug) = fleet_sync::signer(state) else { return };
    let Some(wan) = state.mstore.wan_identity().or_else(wan_identity::global) else { return };
    let store = state.identity_store.clone();
    let removed = {
        let (store, wan) = (store.clone(), wan.clone());
        tokio::task::spawn_blocking(move || removed_by_this_machine(&store, &wan)).await.unwrap_or_default()
    };
    let seen = seen_on_lan(state);
    for (collection, machine, removal) in removed {
        let Some(peer) = seen.iter().find(|p| p.install_id == machine) else { continue };
        let key = (collection.clone(), machine.clone(), removal);
        let now = Instant::now();
        if memory.told.get(&key).is_some_and(|t| t.done || t.retry_at.is_some_and(|at| now < at)) {
            continue;
        }
        let failures = memory.told.get(&key).map_or(0, |t| t.failures);
        let done = run_tell(state.clone(), store.clone(), wan.clone(), slug.clone(), peer.host.clone(), collection.clone()).await;
        // What the call learned here (the peer had removed this machine too) is read by the pane now. An entry that only is held
        // beside the chain can raise a question too and counts for nothing taken, so whatever the call changed tells the pane.
        if done.as_ref().is_some_and(|r| r.changed()) {
            crate::server::vault_handlers::publish_event(&state.broker);
        }
        if done.as_ref().is_some_and(|r| matches!(r.ended, Ended::Synced)) {
            tracing::info!(collection = %collection, peer = %peer.host, "sync: a machine this machine removed from a Vault was told it was removed");
            memory.told.insert(key, Told { done: true, retry_at: None, failures: 0, tried_at: None });
        } else {
            let failures = failures.saturating_add(1);
            let stopped = done.as_ref().is_some_and(|r| matches!(r.ended, Ended::NotAMemberThere));
            let tried = Instant::now();
            memory.told.insert(key, Told { done: false, retry_at: Some(tried + tell_again_after(failures, stopped)), failures, tried_at: Some(tried) });
        }
    }
}

async fn run_tell(state: AppState, store: Arc<Store>, wan: Arc<WanIdentityStore>, slug: String, host: String, collection: String) -> Option<Round> {
    let handle = Handle::current();
    tokio::task::spawn_blocking(move || {
        let mut mine = Mine { store: &store, wan: &wan };
        let mut peer = Peer { state, slug, host, handle };
        round::tell_removed(&mut mine, &mut peer, &collection)
    })
    .await
    .ok()
}

/// The Vaults this machine was removed from and asked to join again, each with the machines to ask.
fn asked_for(store: &Store, wan: &WanIdentityStore) -> Vec<(String, Vec<String>)> {
    if !holds_collections(store) {
        return Vec::new();
    }
    sync_ops::with_ctx(store, wan, false, |ctx| {
        if !ctx.active {
            return Vec::new();
        }
        let Ok(unserved) = crate::backend::user_sync::served::unserved(ctx.conn) else { return Vec::new() };
        let collections = sharing_rejoin::still_asking(ctx).into_iter().filter(|c| !unserved.contains(c));
        collections.map(|c| {
            let machines = sharing_rejoin::to_ask(ctx, &c);
            (c, machines)
        }).collect()
    })
    .unwrap_or_default()
}

/// Sends the join to the machines of each Vault this machine asked to join again, and when one has let it in takes the chain and the keys it
/// hands over and keeps the Vault as it is. A machine that has not been allowed yet answers that it waits for a person.
pub(super) async fn ask_rejoins(state: &AppState, memory: &mut Memory) {
    let Some(slug) = fleet_sync::signer(state) else { return };
    let Some(wan) = state.mstore.wan_identity().or_else(wan_identity::global) else { return };
    let store = state.identity_store.clone();
    let wanted = {
        let (store, wan) = (store.clone(), wan.clone());
        tokio::task::spawn_blocking(move || asked_for(&store, &wan)).await.unwrap_or_default()
    };
    let seen = seen_on_lan(state);
    let here = crate::backend::reactive::registry::local_host_label();
    for (collection, machines) in wanted {
        // Said once while it lasts: no machine of the Vault is on the network, so there is nobody to ask yet.
        if !seen.iter().any(|p| machines.contains(&p.install_id)) && memory.asked.insert((collection.clone(), String::new()), Instant::now()).is_none() {
            tracing::info!(collection = %collection, "sync: this machine asked to join a Vault again, and no machine of it is on the network now");
        }
        for peer in seen.iter().filter(|p| machines.contains(&p.install_id)) {
            let key = (collection.clone(), peer.install_id.clone());
            let now = Instant::now();
            if memory.asked.get(&key).is_some_and(|at| now.duration_since(*at) < ASK_EVERY) || !sync_ops::proves_the_person(&instance_trust(state, &peer.install_id).await) {
                continue;
            }
            let first = memory.asked.insert(key.clone(), now).is_none();
            let subject = {
                let (store, wan, here) = (store.clone(), wan.clone(), here.clone());
                match tokio::task::spawn_blocking(move || sync_ops::with_ctx(&store, &wan, false, |ctx| sharing::me(ctx, &here))).await {
                    Ok(Ok(Some(subject))) => subject,
                    _ => continue,
                }
            };
            let Ok(params) = serde_json::to_value(JoinReq { collection: collection.clone(), subject }) else { continue };
            match answer_of::<Joined>(send::call(state, &slug, &peer.host, "sync.join", params, REASON).await) {
                Ok(Joined::Added { entries, keys, sigs }) => {
                    let (store, wan, from, collection) = (store.clone(), wan.clone(), peer.install_id.clone(), collection.clone());
                    let taken = tokio::task::spawn_blocking(move || sync_ops::with_ctx(&store, &wan, false, |ctx| sharing_rejoin::rejoined(ctx, &from, &collection, entries, keys, sigs))).await;
                    match taken {
                        Ok(Ok(Ok(()))) => {
                            tracing::info!(peer = %peer.host, "sync: this machine was let into a Vault again");
                            memory.asked.remove(&key);
                            crate::server::vault_handlers::publish_event(&state.broker);
                            super::sync_loop::wake();
                        }
                        Ok(Ok(Err(e))) => {
                            tracing::warn!(peer = %peer.host, error = %e, "sync: this machine was let into a Vault again, but could not take it");
                            if memory.not_taken.insert(key.clone()) {
                                crate::server::vault_handlers::publish_event(&state.broker);
                            }
                        }
                        _ => {}
                    }
                }
                Ok(Joined::Pending) if first => tracing::info!(peer = %peer.host, "sync: this machine asked to join a Vault again; a person has to allow it on a machine that is in it"),
                _ => {}
            }
        }
    }
}
