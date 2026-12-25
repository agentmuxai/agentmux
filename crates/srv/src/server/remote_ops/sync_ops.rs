// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! `sync.hello`, `sync.offers`, `sync.pull`, `sync.push`, `sync.members`, `sync.join` and `sync.keys`: the transport's thin handlers over the sync layer's op
//! bodies (`backend::user_sync::ops`, SPEC_USER_DATA_SYNC_LAYER). Each is a write op, so the transport has already
//! required a certificate from an install this machine trusts. The caller the layer sees is that install's id: the
//! member of a collection is the install that holds this computer's sync lock, so a request is answered only while this
//! install holds it, and only for a caller that is a current member of the collection it names. Nothing here
//! sends anything or reaches the relay. A collection is served from the store that holds it: the shared store for the Kanban, the
//! identity store (where the Vault lives) for a Vault. A join waits for a person unless the collection allows it; the collection's keys
//! reach a member sealed to its box key and never otherwise.

use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{AppState, RemoteCaller, RemoteRefusal, RemoteResult};
use crate::backend::storage::store::Store;
use crate::backend::storage::wan_identity::{self, WanIdentityStore};
use crate::backend::user_sync::adapter::AdapterSource;
use crate::backend::user_sync::kanban::KanbanAdapter;
use crate::backend::user_sync::members::{Subject, RULES};
use crate::backend::vault::seal;
use crate::backend::vault::sharing::{self, Offer};
use crate::backend::vault::sync_adapter::VaultSource;
use crate::backend::vault::sync_capture;
use crate::backend::user_sync::ops::{self, Ctx, Held, JoinReq, Joined, KeysAns, KeysReq, MembersAns, MembersReq, OpError, PullAns, PullReq, PushAns, PushReq, Trust};
use crate::backend::user_sync::within::{within, Identity};
use crate::server::reactive::lan_continuity::{instance_trust, Path};

/// Whether the install that vouches for a caller is the person's own by a proof that names the person: the signed-in
/// account's directory, or a pairing as their own machine (by code or by hand). A pin that was merely seen, or held for
/// a while, proves nothing about who owns the machine, so it never counts, for any kind of collection
/// (docs/specs/SPEC_VAULT_SYNC_WITH_CONSENT_2026_11_21.md section 2.1).
pub(super) fn proves_the_person(trust: &Result<Path, String>) -> bool {
    trust_of(trust).proves()
}

/// How the caller was proven: by the account's directory, by a pairing as the person's own machine, or not at all.
pub(super) fn trust_of(trust: &Result<Path, String>) -> Trust {
    match trust {
        Ok(Path::Paired) => Trust::Paired,
        Ok(Path::AccountDirectory) => Trust::Account,
        _ => Trust::Unproven,
    }
}



#[derive(Deserialize)]
struct HelloReq {
    collections: Vec<String>,
    /// [`RULES`] as the caller has it. A version that says none is from before them.
    #[serde(default)]
    rules: u32,
}

#[derive(Serialize, Deserialize)]
pub(super) struct HelloAns {
    pub(super) held: Vec<Held>,
}

/// Whether this machine shares Vaults on the LAN at all: off unless `network:vault_sync` is `true`. While it is off no Vault gets a
/// collection or a key here, none is offered or taken, and the sync ops answer nothing about a Vault's collection.
pub(crate) fn vault_sync_on(state: &AppState) -> bool {
    state.config_watcher.get_settings().network_vault_sync
}

/// What decides whether a Vault's collection is served now: Vault sync is turned on, and this run has read the Vault key (a collection's
/// key is kept sealed under it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct VaultGate {
    pub(super) on: bool,
    pub(super) unlocked: bool,
}

pub(super) fn vault_gate(state: &AppState) -> VaultGate {
    VaultGate { on: vault_sync_on(state), unlocked: seal::cached().is_some() }
}

/// `Err` for a Vault's collection while it is not served. With Vault sync off the caller is told what it is told of a collection this
/// machine does not hold; with the Vault key not read yet it is told "locked", which asks it to come back later and says nothing about
/// whether it is a member.
fn closed_to_vaults(ctx: &Ctx, gate: VaultGate, collection: &str) -> Result<(), OpError> {
    if gate.on && gate.unlocked {
        return Ok(());
    }
    if ops::kind_of(ctx.conn, collection).is_ok_and(|kind| kind == sync_capture::KIND) {
        return Err(if gate.on { OpError::Locked } else { OpError::NotMember });
    }
    Ok(())
}

fn parse<T: DeserializeOwned>(op: &str, params: Value) -> Result<T, RemoteRefusal> {
    serde_json::from_value(params).map_err(|e| RemoteRefusal::new("bad_params", format!("{op}: {e}")))
}

fn refusal(e: OpError) -> RemoteRefusal {
    let message = match &e {
        OpError::NotActive => "this install does not hold the computer's sync lock".to_string(),
        OpError::NotMember => "not a member of that collection".to_string(),
        OpError::Locked => "this machine has not unlocked its Vault yet: ask again later".to_string(),
        OpError::TooBig => "over the size a sync op takes or gives".to_string(),
        OpError::Bad => "not a request this machine can take".to_string(),
        OpError::NoKey => "no key to give".to_string(),
        OpError::Paused => "paused until this machine's person answers a question about the members".to_string(),
        OpError::Db(m) => m.clone(),
    };
    RemoteRefusal::new(e.code(), message)
}

fn failed(what: impl std::fmt::Display) -> RemoteRefusal {
    RemoteRefusal::failed(what.to_string())
}

/// Everything an op needs from this machine, then `f`: this install's identity, the computer's lock, the chains read
/// back from the store and the caller's proof. The store stays locked for as long as `f` runs and no longer, so `f`
/// never waits on another machine (that one may be asking this one for the same store).
pub(crate) fn with_ctx<R>(store: &Store, wan: &WanIdentityStore, proven: impl Into<Trust>, f: impl FnOnce(&mut Ctx) -> R) -> Result<R, RemoteRefusal> {
    let me = wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).map_err(failed)?;
    let id = Identity { instance_id: &me.instance_id, public_key: me.public_key, private_key: me.private_key };
    within(store, &id, proven, agentmux_common::time::now_ms(), f).map_err(failed)
}

fn exec<Req, Ans>(
    store: &Store,
    wan: &WanIdentityStore,
    machine: &str,
    proven: Trust,
    req: Req,
    run: impl FnOnce(&mut Ctx, &str, Req) -> Result<Ans, OpError>,
) -> Result<Ans, RemoteRefusal> {
    with_ctx(store, wan, proven, |ctx| run(ctx, machine, req).map_err(refusal))?
}

/// The stores a collection can live in: the shared store, which holds the Kanban's, and the identity store, which holds the
/// Vault (and its sync log, because a Vault's merge reads the log over the Vault's own connection). One entry when they are the
/// same store.
pub(super) fn stores(state: &AppState) -> Vec<Arc<Store>> {
    let mut out = vec![state.id_store.clone()];
    if !Arc::ptr_eq(&state.id_store, &state.identity_store) {
        out.push(state.identity_store.clone());
    }
    out
}

/// Whether `store` has the sync layer's tables at all: a store that never held a collection is not asked about one.
pub(super) fn has_sync_tables(store: &Store) -> bool {
    let Ok(conn) = store.conn().lock() else { return false };
    conn.query_row("SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'db_sync_collections')", [], |r| r.get(0)).unwrap_or(false)
}

/// Whether `store` holds the collection `id`.
fn holds(store: &Store, id: &str) -> bool {
    has_sync_tables(store) && store.conn().lock().is_ok_and(|conn| conn.query_row("SELECT EXISTS (SELECT 1 FROM db_sync_collections WHERE id = ?1)", [id], |r| r.get(0)).unwrap_or(false))
}

/// The store that holds `collection`: the one a request names it in. A collection no store holds is answered by the shared
/// store, as a collection it does not have.
fn store_for(stores: &[Arc<Store>], collection: Option<&str>) -> Arc<Store> {
    collection.and_then(|c| stores.iter().find(|s| holds(s, c))).unwrap_or(&stores[0]).clone()
}

/// What every op reads before it runs: a caller with a certificate, the request, this machine's identity, whether the caller is
/// proven to be the person's own machine, and the caller's id.
async fn prelude<Req: DeserializeOwned>(state: &AppState, caller: &RemoteCaller, op: &'static str, params: Value) -> Result<(Req, Arc<WanIdentityStore>, Trust, String), RemoteRefusal> {
    if caller.instance_id.is_empty() {
        return Err(RemoteRefusal::new("needs_certificate", format!("{op} is answered only for an install that showed a certificate")));
    }
    let req: Req = parse(op, params)?;
    let wan = state.mstore.wan_identity().or_else(wan_identity::global).ok_or_else(|| failed("this install has no identity yet"))?;
    let proven = trust_of(&instance_trust(state, &caller.instance_id).await);
    Ok((req, wan, proven, caller.instance_id.clone()))
}

async fn run<Req, Ans>(
    state: &AppState,
    caller: &RemoteCaller,
    op: &'static str,
    params: Value,
    f: impl FnOnce(&mut Ctx, &str, Req) -> Result<Ans, OpError> + Send + 'static,
) -> RemoteResult
where
    Req: DeserializeOwned + Send + 'static,
    Ans: Serialize + Send + 'static,
{
    let collection = params.get("collection").and_then(Value::as_str).map(str::to_string);
    let (req, wan, proven, machine) = prelude::<Req>(state, caller, op, params).await?;
    let stores = stores(state);
    let (theirs, who, about) = (proven.proves(), machine.clone(), collection.clone());
    let answer = tokio::task::spawn_blocking(move || exec(&store_for(&stores, collection.as_deref()), &wan, &machine, proven, req, f))
        .await
        .map_err(|e| failed(format!("{op} did not finish: {e}")))??;
    if theirs {
        super::sync_loop::heard(&who, about.as_deref());
    }
    serde_json::to_value(answer).map_err(failed)
}

/// Where a collection's kind gets its adapter, or none for a kind this build does not merge. A Vault's adapter reads the
/// store a step holds, so it is built by the step (`AdapterSource`), not here.
pub(super) fn source_for(kind: &str) -> Option<Box<dyn AdapterSource>> {
    match kind {
        "kanban" => Some(Box::new(KanbanAdapter)),
        sync_capture::KIND => Some(Box::new(VaultSource)),
        _ => None,
    }
}

/// What this machine holds of the named collections, from every store that can hold one.
pub(super) async fn hello(state: &AppState, caller: &RemoteCaller, params: Value) -> RemoteResult {
    let (req, wan, proven, machine) = prelude::<HelloReq>(state, caller, "sync.hello", params).await?;
    // Two machines that settle the member list by other rules could end with different members: nothing is told.
    if req.rules != RULES {
        return Err(RemoteRefusal::new("other_rules", format!("sync.hello: the member list is settled here by rules {RULES}, by the caller by {}", req.rules)));
    }
    let gate = vault_gate(state);
    let stores = stores(state);
    let (theirs, who) = (proven.proves(), machine.clone());
    let answer = tokio::task::spawn_blocking(move || -> Result<HelloAns, RemoteRefusal> {
        let mut held = Vec::new();
        for (at, store) in stores.iter().enumerate() {
            // The shared store is always asked, as it was before; another is asked only if it holds collections.
            if at > 0 && !has_sync_tables(store) {
                continue;
            }
            held.extend(exec(store, &wan, &machine, proven, (), |ctx, who, ()| {
                let mut held = ops::hello(ctx, who, &req.collections)?;
                // While Vault sync is off here, a Vault's collection is not named to anyone. (Locked is not off: what a machine holds is
                // still told, and what needs the Vault key is what is refused.)
                if !gate.on {
                    held.retain(|h| closed_to_vaults(ctx, gate, &h.collection).is_ok());
                }
                Ok(held)
            })?);
        }
        Ok(HelloAns { held })
    })
    .await
    .map_err(|e| failed(format!("sync.hello did not finish: {e}")))??;
    if theirs {
        for h in &answer.held {
            super::sync_loop::heard(&who, Some(&h.collection));
        }
    }
    serde_json::to_value(answer).map_err(failed)
}

#[derive(Deserialize, Default)]
struct OffersReq {
    /// The asker has just turned a Vault on and says so, so that this machine looks now.
    #[serde(default)]
    knock: bool,
}

#[derive(Serialize, Deserialize)]
pub(super) struct OffersAns {
    pub(super) offers: Vec<Offer>,
}

/// `sync.offers`: the Vaults this machine would take the caller into at once, named, from every store that can hold one. The
/// caller is answered only if it is proven to be the person's own machine; to any other the list is empty.
pub(super) async fn offers(state: &AppState, caller: &RemoteCaller, params: Value) -> RemoteResult {
    let (req, wan, proven, machine) = prelude::<OffersReq>(state, caller, "sync.offers", params).await?;
    // While Vault sync is off here, nothing is offered and a knock is not looked at.
    if !vault_sync_on(state) {
        return serde_json::to_value(OffersAns { offers: Vec::new() }).map_err(failed);
    }
    // A machine that knocks has a Vault to offer: this one asks it for the list at once, if it is proven to be the person's own.
    if req.knock && proven.proves() {
        super::sync_loop::knock(&machine);
    }
    let stores = stores(state);
    let answer = tokio::task::spawn_blocking(move || -> Result<OffersAns, RemoteRefusal> {
        let mut offers = Vec::new();
        for (at, store) in stores.iter().enumerate() {
            if at > 0 && !has_sync_tables(store) {
                continue;
            }
            offers.extend(exec(store, &wan, &machine, proven, (), |ctx, who, ()| sharing::offers(ctx, who))?);
        }
        Ok(OffersAns { offers })
    })
    .await
    .map_err(|e| failed(format!("sync.offers did not finish: {e}")))??;
    serde_json::to_value(answer).map_err(failed)
}

pub(super) async fn pull(state: &AppState, caller: &RemoteCaller, params: Value) -> RemoteResult {
    let gate = vault_gate(state);
    run(state, caller, "sync.pull", params, move |ctx, who, req: PullReq| -> Result<PullAns, OpError> {
        closed_to_vaults(ctx, gate, &req.collection)?;
        ops::pull(ctx, who, &req)
    })
    .await
}

pub(super) async fn push(state: &AppState, caller: &RemoteCaller, params: Value) -> RemoteResult {
    let gate = vault_gate(state);
    run(state, caller, "sync.push", params, move |ctx, who, req: PushReq| -> Result<PushAns, OpError> {
        closed_to_vaults(ctx, gate, &req.collection)?;
        // The lock and membership first: a caller that fails them is not told what kind of collection it is.
        ops::admit(ctx, &req.collection, who)?;
        let kind = ops::kind_of(ctx.conn, &req.collection).map_err(|_| OpError::NotMember)?;
        let source = source_for(&kind).ok_or(OpError::Bad)?;
        let conn = ctx.conn;
        source.as_ref().using(conn, |adapter| ops::push(ctx, who, &req, adapter))
    })
    .await
}

pub(super) async fn members(state: &AppState, caller: &RemoteCaller, params: Value) -> RemoteResult {
    let gate = vault_gate(state);
    let answer = run(state, caller, "sync.members", params, move |ctx, who, req: MembersReq| -> Result<MembersAns, OpError> {
        closed_to_vaults(ctx, gate, &req.collection)?;
        ops::members(ctx, who, &req)
    })
    .await;
    // Entries offered to this machine may be its own removal: the Vault's form says so now, and not at the next look.
    if answer.as_ref().is_ok_and(|v| v.get("taken").and_then(Value::as_array).is_some_and(|taken| !taken.is_empty())) {
        crate::server::vault_handlers::publish_event(&state.broker);
    }
    answer
}

/// What a machine sends to `sync.join`: the request, and the rules it settles the member list by.
pub(super) fn join_params(collection: String, subject: Subject) -> Result<Value, serde_json::Error> {
    let mut params = serde_json::to_value(JoinReq { collection, subject })?;
    params["rules"] = json!(RULES);
    Ok(params)
}

pub(super) async fn join(state: &AppState, caller: &RemoteCaller, params: Value) -> RemoteResult {
    // As `hello`: a machine that settles the member list by other rules is not let into one settled here.
    if params.get("rules").and_then(Value::as_u64) != Some(u64::from(RULES)) {
        return Err(RemoteRefusal::new("other_rules", format!("sync.join: the member list is settled here by rules {RULES}, not by the caller's")));
    }
    let gate = vault_gate(state);
    let answer = run(state, caller, "sync.join", params, move |ctx, who, req: JoinReq| -> Result<Joined, OpError> {
        closed_to_vaults(ctx, gate, &req.collection)?;
        ops::join(ctx, who, &req)
    })
    .await;
    // A join that waits for a person is shown to the person on the Vault's own pane now.
    if answer.as_ref().is_ok_and(|v| v.as_str() == Some("Pending")) {
        crate::server::vault_handlers::publish_change(&state.broker);
    }
    answer
}

pub(super) async fn keys(state: &AppState, caller: &RemoteCaller, params: Value) -> RemoteResult {
    let gate = vault_gate(state);
    run(state, caller, "sync.keys", params, move |ctx, who, req: KeysReq| -> Result<KeysAns, OpError> {
        closed_to_vaults(ctx, gate, &req.collection)?;
        ops::keys(ctx, who, &req)
    })
    .await
}

#[cfg(test)]
mod tests;
