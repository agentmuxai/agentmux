// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The sync layer's loop on the LAN (SPEC_USER_DATA_SYNC_LAYER §4.2): the sending half of the `sync.*` ops. Every few
//! seconds (or at once when something calls [`wake`]) this machine looks at the collections it is a member of and, for
//! each other member it can see on the LAN, runs one round (`backend::user_sync::round`) when something changed here
//! since the last round with it, when it has not been synced for a while (to heal a lost push), or when it was never
//! synced. A peer that is offline, unproven or without the ops is left alone until a retry time. Nothing is sent when
//! nothing changed, so the audit trails carry only real work.
//!
//! Only an install that holds the computer's sync lock plans anything, and a round lends the store to the sync layer
//! one step at a time (never across a call to the peer), so this machine keeps answering the peer's own requests
//! while its round is running.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use tokio::runtime::Handle;

use super::op::{OpStatus, RemoteOpResult};
use super::sync_ops::{self, HelloAns, OffersAns};
use super::sync_rejoin;
use super::sync_rewind;
use super::vault_cloud;
use super::{enabled, fleet_sync, send};
use crate::backend::storage::store::Store;
use crate::backend::storage::wan_identity::{self, WanIdentityStore};
use crate::backend::user_sync::members::{Kind, RULES};
use crate::backend::user_sync::rewind::Marks;
use crate::backend::user_sync::ops::{self, Ctx, Held, JoinReq, Joined, KeysAns, KeysReq, MembersAns, MembersReq, PullAns, PullReq, PushAns, PushReq};
use crate::backend::user_sync::round::{self, CallError, Ended, PeerCalls, Round, Session};
use crate::backend::user_sync::{chain_store, log, served, status};
use crate::backend::vault::seal;
use crate::backend::vault::sharing::{self, Offer};
use crate::backend::vault::sync_capture;
use crate::server::reactive::lan_continuity::instance_trust;
use crate::server::AppState;

/// How often this machine checks whether it has something new for its peers.
const TICK: Duration = Duration::from_secs(15);
/// A peer is synced again after this long even if nothing here changed, to heal a lost push.
const RESYNC: Duration = Duration::from_secs(10 * 60);
/// A machine on the LAN is asked what Vaults it offers when it appears, when it says it has something (`knock`), and
/// otherwise this often.
const OFFER_EVERY: Duration = Duration::from_secs(5 * 60);
/// A peer that failed is left alone this long at most.
const RETRY: Duration = Duration::from_secs(5 * 60);
/// A peer that failed is left alone this long the first time, then twice as long each time it fails again, up to [`RETRY`]: a machine that
/// came back after a restart or a cable is asked again within the minute, and one that stays away is not asked every few seconds.
const RETRY_FIRST: Duration = Duration::from_secs(30);

/// The longest wait before a removed computer that answers it is in no such Vault is tried again: it has stopped sharing it.
const RETRY_STOPPED: Duration = Duration::from_secs(6 * 60 * 60);
/// The longest wait before a round is run again with a member that answers it is in no such Vault. It may share it again
/// without being able to call this computer, so this is not hours.
const RETRY_LEFT_OUT: Duration = Duration::from_secs(15 * 60);

/// The wait after `failures` failures in a row (this one included): twice as long each time, up to `longest`.
fn growing(failures: u32, longest: Duration) -> Duration {
    RETRY_FIRST.saturating_mul(1u32 << failures.saturating_sub(1).min(10)).min(longest)
}

/// How long a peer is left alone after it failed `failures` times in a row.
pub(super) fn retry_after(failures: u32) -> Duration {
    growing(failures, RETRY)
}

/// How long until a round is run again with a member that did not finish one. One that answers that it is in no such Vault
/// (`left_out`) waits longer; a call or a knock from it brings the next try forward ([`heard`]).
pub(super) fn member_again_after(failures: u32, left_out: bool) -> Duration {
    growing(failures, if left_out { RETRY_LEFT_OUT } else { RETRY })
}

/// How long until a removed computer that was not told is tried again. One that answers that it is in no such Vault
/// (`stopped`) is still tried, in case it hears of its removal later, with waits that grow to hours; a call or a knock from
/// it brings the next try forward.
pub(super) fn tell_again_after(failures: u32, stopped: bool) -> Duration {
    growing(failures, if stopped { RETRY_STOPPED } else { RETRY })
}
pub(super) const REASON: &str = "sync layer";

static WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();
/// The machines that said they offer something: asked at the next look, whenever they were last asked.
static KNOCKS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// A machine proven to be the person's own says it offers a Vault: it is asked now, not at the next five-minute look.
pub(super) fn knock(install_id: &str) {
    keep_knock(install_id);
    heard(install_id, None);
    WAKE.notify_one();
}

fn keep_knock(install_id: &str) {
    if let Ok(mut knocks) = KNOCKS.lock() {
        if !knocks.iter().any(|k| k == install_id) && knocks.len() < 64 {
            knocks.push(install_id.to_string());
        }
    }
}

fn knocked(install_id: &str) -> bool {
    KNOCKS.lock().map(|mut knocks| knocks.iter().position(|k| k == install_id).map(|at| knocks.remove(at)).is_some()).unwrap_or(false)
}

/// The computers that called since the last look, proven the person's own, each with the collection it was answered about
/// (none for a knock).
static HEARD: std::sync::Mutex<Vec<(String, Option<String>)>> = std::sync::Mutex::new(Vec::new());
/// A computer that calls is tried again no sooner than this after the last try, so two that call each other do not go
/// round without end.
const CALL_BACK_AFTER: Duration = Duration::from_secs(30);

/// The computer `install_id` was answered about `collection`, or knocked.
pub(super) fn heard(install_id: &str, collection: Option<&str>) {
    let call = (install_id.to_string(), collection.map(str::to_string));
    if let Ok(mut heard) = HEARD.lock() {
        if !heard.contains(&call) && heard.len() < 256 {
            heard.push(call);
        }
    }
}

fn take_heard() -> Vec<(String, Option<String>)> {
    HEARD.lock().map(|mut heard| std::mem::take(&mut *heard)).unwrap_or_default()
}

/// When the next try of `machine` for `collection` comes forward to, if `calls` holds one of its: `tried` is the last try.
pub(super) fn called_back(calls: &[(String, Option<String>)], machine: &str, collection: &str, tried: Instant) -> Option<Instant> {
    calls.iter().any(|(m, c)| m == machine && c.as_deref().is_none_or(|c| c == collection)).then(|| tried + CALL_BACK_AFTER)
}

/// Brings forward the waits for computers that called: one left alone for long is asked again, and its waits start afresh.
pub(super) fn call_back(last: &mut HashMap<(String, String), Last>, calls: &[(String, Option<String>)]) {
    for ((collection, machine), l) in last.iter_mut().filter(|(_, l)| l.left_out) {
        if let Some(at) = called_back(calls, machine, collection, l.at) {
            l.retry_at = l.retry_at.map(|retry| retry.min(at));
            l.failures = 0;
        }
    }
}

/// Wakes the loop now: something here changed a collection, so its peers should hear of it within a second instead of
/// at the next tick.
pub(crate) fn wake() {
    WAKE.notify_one();
}

/// A collection this machine is a member of, the other machines in it and what this machine holds of it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Plan {
    pub collection: String,
    pub kind: String,
    pub members: Vec<String>,
    /// Changes whenever this machine's chain or records of the collection do.
    pub fingerprint: String,
}

/// A machine seen on the LAN: the install id it advertises (what a chain names it by) and the `host` a send takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Seen {
    pub install_id: String,
    pub host: String,
}

/// One round to run: a collection with one of its members that is reachable now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Target {
    pub collection: String,
    pub kind: String,
    pub machine: String,
    pub host: String,
    pub fingerprint: String,
}

/// What the last round with one peer left behind.
#[derive(Debug, Clone)]
pub(super) struct Last {
    fingerprint: String,
    at: Instant,
    /// Set after a round that did not finish: the peer is skipped until then.
    retry_at: Option<Instant>,
    /// How many rounds in a row did not finish.
    failures: u32,
    /// The peer answered that it does not list this machine.
    left_out: bool,
}

/// Start the loop. Does nothing while remote operations are off.
pub(crate) fn install(state: AppState) {
    tokio::spawn(async move {
        // What the last round with each peer left behind, one map for each store a collection can live in.
        let stores = sync_ops::stores(&state);
        let mut last: Vec<HashMap<(String, String), Last>> = stores.iter().map(|_| HashMap::new()).collect();
        // When each machine on the LAN was last asked what Vaults it offers, and how that went.
        let mut asked: HashMap<String, Asked> = HashMap::new();
        // The collections a round with a peer has finished in since this machine started: a Vault's changes are written into its log only
        // after one, so a machine restored from a backup does not write over sequences its peers hold.
        let mut verified: BTreeSet<String> = BTreeSet::new();
        let mut contacted: BTreeSet<(String, String)> = BTreeSet::new();
        // What this machine last kept of its own records, outside the data folder (`user_sync::rewind`): a collection whose log is not
        // behind it may be written to without every member having been heard.
        let mut marks: Option<Marks> = None;
        // What this machine has told the machines it removed, and which join it has asked for again.
        let mut removals = sync_rejoin::Memory::default();
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = tick.tick() => {}
                _ = WAKE.notified() => {}
            }
            if enabled(&state) {
                let calls = take_heard();
                last.iter_mut().for_each(|last| call_back(last, &calls));
                removals.call_back(&calls);
                // Vault sync is off unless the person turned it on: then no Vault is looked at, offered or taken.
                let vaults = sync_ops::vault_sync_on(&state);
                let heard: BTreeSet<String> = contacted.iter().map(|(collection, _)| collection.clone()).collect();
                // What stands for a round where a collection is served to no machine: the collections whose cloud copy this
                // run has read.
                let cloud_read = vault_cloud::read_collections();
                let (clean, unserved) = sync_rewind::clean(&state, &stores, &verified, &heard, &cloud_read, &mut marks).await;
                // A round finished before a collection stopped being served says nothing once it is served again.
                contacted.retain(|(collection, _)| !unserved.contains(collection));
                verified.retain(|collection| !unserved.contains(collection));
                // What changed in the shared Vaults is written into the log before the rounds, so they carry it; what the rounds bring
                // is taken into the Vaults after them.
                // A record that is put off (a delete, in case its entry moved to another Vault) is taken only after a round has
                // finished since, with every round run again for it.
                if vaults && vault_pass(&state, false, &verified.union(&clean).cloned().collect()).await {
                    last.iter_mut().for_each(HashMap::clear);
                }
                let mut finished = 0;
                for (store, last) in stores.iter().zip(last.iter_mut()) {
                    // A store that holds no collection is left alone: the shared store is always looked at, as before.
                    if Arc::ptr_eq(store, &state.id_store) || sync_ops::has_sync_tables(store) {
                        finished += sync_once(&state, store, last, &mut contacted, &mut verified).await;
                    }
                }
                // A change the pass writes here reaches the peers at the next look, which this makes the next moment.
                if vaults && vault_pass(&state, finished > 0, &verified.union(&clean).cloned().collect()).await {
                    last.iter_mut().for_each(HashMap::clear);
                    WAKE.notify_one();
                }
                if vaults {
                    take_offers(&state, &mut asked).await;
                    sync_rejoin::tell_removed(&state, &mut removals).await;
                    sync_rejoin::ask_rejoins(&state, &mut removals).await;
                }
                vault_cloud::run_due(&state, &verified.union(&clean).cloned().collect());
            } else {
                // A cloud copy needs no other computer. A Vault that other computers hold waits for the rounds.
                vault_cloud::run_due(&state, &BTreeSet::new());
            }
        }
    });
}

/// A pass of the Vault's side of sync, told to the pane and the loop when it changed something. Whether it put a record off.
async fn vault_pass(state: &AppState, after_round: bool, verified: &BTreeSet<String>) -> bool {
    let (changed, put_off) = super::vault_share::pass(state, after_round, verified).await;
    if changed {
        WAKE.notify_one();
        crate::server::vault_handlers::publish_event(&state.broker);
    }
    put_off
}

/// The collections to sync, read from this machine's state under the lock: none unless this install holds it.
fn plans(store: &Store, wan: &WanIdentityStore) -> Result<Vec<Plan>, String> {
    // An install with no collection never asks for the computer's sync lock: another install of this computer may be
    // the one that holds collections, and the lock is theirs to keep.
    let any = {
        let conn = store.conn().lock().map_err(|_| "the store is busy".to_string())?;
        log::init(&conn).map_err(|e| e.to_string())?;
        !chain_store::load_all(&conn).map_err(|e| format!("{e:?}"))?.is_empty()
    };
    if !any {
        return Ok(Vec::new());
    }
    sync_ops::with_ctx(store, wan, false, |ctx: &mut Ctx| {
        if !ctx.active {
            return Vec::new();
        }
        // No round is started for a collection served to no machine; if that cannot be told, for none at all.
        let Ok(unserved) = served::unserved(ctx.conn) else { return Vec::new() };
        let mut out = Vec::new();
        for (collection, chain) in ctx.chains.iter().filter(|(collection, _)| !unserved.contains(*collection)) {
            let Ok(state) = chain.state(collection) else { continue };
            if !state.members.get(ctx.me.id).is_some_and(|m| m.kind == Kind::Machine) {
                continue;
            }
            let members: Vec<String> = state.members.values().filter(|m| m.kind == Kind::Machine && m.id != ctx.me.id).map(|m| m.id.clone()).collect();
            if members.is_empty() {
                continue;
            }
            let (Ok(kind), Ok(vector)) = (ops::kind_of(ctx.conn, collection), log::vector(ctx.conn, collection)) else { continue };
            let fingerprint = format!("{}:{}:{}:{}", state.n, state.epoch, state.head.clone().unwrap_or_default(), json!(vector));
            out.push(Plan { collection: collection.clone(), kind, members, fingerprint });
        }
        out
    })
    .map_err(|e| e.message)
}

/// The rounds to run: each collection with each of its members that is on the LAN now.
pub(super) fn targets(plans: &[Plan], seen: &[Seen]) -> Vec<Target> {
    let mut out = Vec::new();
    for plan in plans {
        for member in &plan.members {
            if let Some(peer) = seen.iter().find(|p| !p.install_id.is_empty() && &p.install_id == member) {
                out.push(Target { collection: plan.collection.clone(), kind: plan.kind.clone(), machine: member.clone(), host: peer.host.clone(), fingerprint: plan.fingerprint.clone() });
            }
        }
    }
    out
}

/// Whether a round with this peer is due: it never ran, or its retry time has come, or what this machine holds changed,
/// or it has been a while.
pub(super) fn due(last: Option<&Last>, fingerprint: &str, now: Instant) -> bool {
    match last {
        None => true,
        Some(l) => match l.retry_at {
            Some(at) => now >= at,
            None => l.fingerprint != fingerprint || now.duration_since(l.at) >= RESYNC,
        },
    }
}

/// What to remember of a round: a peer that answered is left alone until something changes; one that did not is left
/// alone for a while. A round that changed what this machine holds is looked at again at the next tick, so what it
/// took goes on to the other members.
pub(super) fn remember(round: &Round, fingerprint: &str, now: Instant, failed_before: u32) -> Last {
    let finished = matches!(round.ended, Ended::Synced);
    if finished && !round.changed() {
        Last { fingerprint: fingerprint.to_string(), at: now, retry_at: None, failures: 0, left_out: false }
    } else if finished {
        Last { fingerprint: String::new(), at: now, retry_at: None, failures: 0, left_out: false }
    } else {
        let failures = failed_before.saturating_add(1);
        let left_out = matches!(round.ended, Ended::NotAMemberThere);
        Last { fingerprint: String::new(), at: now, retry_at: Some(now + member_again_after(failures, left_out)), failures, left_out }
    }
}

pub(super) fn seen_on_lan(state: &AppState) -> Vec<Seen> {
    state
        .lan_discovery
        .get_instances()
        .into_iter()
        .map(|p| {
            let name = p.hostname.trim().to_string();
            let host = if p.channel.is_empty() { name } else { format!("{name}/{}", p.channel) };
            Seen { install_id: p.install_id, host }
        })
        .collect()
}

/// How long the maker of a Vault has to answer when a stop here asks it.
const NAMES_WITHIN: Duration = Duration::from_secs(5);

/// Whether `machine`, on the network now and proven the person's own, names `collection` to this one, asked now. Anything
/// but a yes within [`NAMES_WITHIN`] is a no. The call runs on a thread of its own, so it can be given up on.
pub(super) fn still_names(state: &AppState, machine: &str, collection: &str) -> bool {
    let (Some(slug), Ok(handle)) = (fleet_sync::signer(state), Handle::try_current()) else { return false };
    let Some(seen) = seen_on_lan(state).into_iter().find(|p| p.install_id == machine) else { return false };
    let mut peer = Peer { state: state.clone(), slug, host: seen.host, handle };
    let (say, heard) = std::sync::mpsc::channel();
    let (machine, collection) = (machine.to_string(), collection.to_string());
    std::thread::spawn(move || {
        let trust = peer.handle.block_on(instance_trust(&peer.state, &machine));
        let _ = say.send(sync_ops::proves_the_person(&trust) && round::still_names(&mut peer, &collection));
    });
    heard.recv_timeout(NAMES_WITHIN).unwrap_or(false)
}

/// `contacted` holds the (collection, machine) pairs a round has finished for since this machine started; a collection is in `verified`
/// while a round has finished for every member of it that is on the LAN now, so a restored machine does not write before it has heard
/// from each peer that may hold more of its own records than it does. A member that appears later takes it out again until it has been heard.
/// Answers how many rounds finished.
async fn sync_once(state: &AppState, store: &Arc<Store>, last: &mut HashMap<(String, String), Last>, contacted: &mut BTreeSet<(String, String)>, verified: &mut BTreeSet<String>) -> usize {
    let Some(slug) = signer_or_say(state) else { return 0 };
    let Some(wan) = state.mstore.wan_identity().or_else(wan_identity::global) else { return 0 };
    let mut finished = 0;
    let store = store.clone();
    let planned = {
        let (store, wan) = (store.clone(), wan.clone());
        match tokio::task::spawn_blocking(move || plans(&store, &wan)).await {
            Ok(Ok(planned)) => planned,
            Ok(Err(e)) => {
                tracing::debug!(error = %e, "sync: could not read what this machine holds");
                return 0;
            }
            Err(_) => return 0,
        }
    };
    // A Vault's collection is not synced while Vault sync is off, nor before this run has read the Vault key: a machine that holds a shared
    // Vault and has not read it yet reads it now.
    let wanted = sync_ops::vault_sync_on(state);
    if wanted && seal::cached().is_none() && planned.iter().any(|p| p.kind == sync_capture::KIND) {
        read_vault_key(state);
    } else if seal::cached().is_some() && status::set_blocked(status::Block::NoKey, false) {
        crate::server::vault_handlers::publish_event(&state.broker);
    }
    let vaults = wanted && seal::cached().is_some();
    let planned: Vec<Plan> = planned.into_iter().filter(|p| vaults || p.kind != sync_capture::KIND).collect();
    last.retain(|(collection, _), _| planned.iter().any(|p| &p.collection == collection));
    let now = Instant::now();
    let all_targets = targets(&planned, &seen_on_lan(state));
    // A member that is not on the network now could not be reached: the pane says so, and it is asked as soon as it is seen.
    for plan in &planned {
        for member in plan.members.iter().filter(|m| !all_targets.iter().any(|t| t.collection == plan.collection && &t.machine == *m)) {
            status::note(&plan.collection, member, agentmux_common::time::now_ms(), &Ended::Unreachable(String::new()), 0);
            last.remove(&(plan.collection.clone(), member.clone()));
        }
    }
    for plan in planned.iter().filter(|p| !p.members.is_empty() && !all_targets.iter().any(|t| t.collection == p.collection)) {
        if status::ended_changed(&plan.collection, "-", "none seen") {
            tracing::info!(collection = %plan.collection, "sync: no machine on the network says it is one of the machines of this collection");
        }
    }
    for target in &all_targets {
        let key = (target.collection.clone(), target.machine.clone());
        if !due(last.get(&key), &target.fingerprint, now) {
            continue;
        }
        let done = run_round(state.clone(), store.clone(), wan.clone(), slug.clone(), target.clone()).await;
        match done {
            Some(r) => {
                report(target, &r);
                status::note(&target.collection, &target.machine, agentmux_common::time::now_ms(), &r.ended, r.behind);
                // A round that had something refused is not in sync, whatever it took.
                status::refused(&target.collection, &target.machine, &r.refused);
                status::unsent(&target.collection, &target.machine, r.unsent);
                if r.peer_asks {
                    status::asking(&target.collection, &target.machine);
                }
                if target.kind == sync_capture::KIND {
                    note_clocks(&store, target, &r);
                }
                if r.rewound {
                    name_the_machine_that_holds_more(&store, target);
                    note_restore(&store, target, &r);
                }
                if matches!(r.ended, Ended::Synced) {
                    contacted.insert((target.collection.clone(), target.machine.clone()));
                    finished += 1;
                }
                // What a round brought into a Vault's membership shows in its form now.
                if target.kind == sync_capture::KIND && (r.changed() || r.rewound || !r.refused.is_empty() || matches!(r.ended, Ended::Removed { .. })) {
                    crate::server::vault_handlers::publish_event(&state.broker);
                }
                let failed_before = last.get(&key).map_or(0, |l| l.failures);
                last.insert(key, remember(&r, &target.fingerprint, Instant::now(), failed_before));
            }
            None => {
                let failures = last.get(&key).map_or(0, |l| l.failures).saturating_add(1);
                last.insert(key, Last { fingerprint: String::new(), at: now, retry_at: Some(now + retry_after(failures)), failures, left_out: false });
            }
        }
    }
    for plan in &planned {
        let members: Vec<&Target> = all_targets.iter().filter(|t| t.collection == plan.collection).collect();
        if !members.is_empty() && members.iter().all(|t| contacted.contains(&(t.collection.clone(), t.machine.clone()))) {
            verified.insert(plan.collection.clone());
        } else {
            verified.remove(&plan.collection);
        }
    }
    let now_ms = agentmux_common::time::now_ms();
    let mut tell = false;
    for plan in planned.iter().filter(|p| p.kind == sync_capture::KIND) {
        tell |= status::changed_since_told(&plan.collection, now_ms, |peer| plan.members.iter().any(|m| m == peer));
    }
    if tell {
        crate::server::vault_handlers::publish_event(&state.broker);
    }
    finished
}

/// An agent of this machine to sign with. Without one nothing is offered, asked for or synced: said once, and shown in a shared Vault's form.
fn signer_or_say(state: &AppState) -> Option<String> {
    let slug = fleet_sync::signer(state);
    if status::set_blocked(status::Block::NoAgent, slug.is_none()) {
        crate::server::vault_handlers::publish_event(&state.broker);
        if slug.is_none() {
            tracing::info!("sync: this machine has no agent to sign its requests with, so nothing is offered, asked for or synced until it has one");
        } else {
            tracing::info!("sync: this machine has an agent to sign with now");
        }
    }
    slug
}

/// When the Vault key was last tried for, so a key that cannot be read is tried again after a while and not at every look.
static KEY_TRIED: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);

/// Reads the Vault key (or makes it, on a machine that has no Vault entries yet) for a shared Vault this machine holds, on a thread of its own:
/// a keychain that waits for a person must not stop the loop. Where the key is read only when the Vault is opened, or it cannot be had, that is
/// said once and shown in the form.
fn read_vault_key(state: &AppState) {
    {
        let mut tried = KEY_TRIED.lock().unwrap_or_else(|e| e.into_inner());
        if tried.is_some_and(|at| at.elapsed() < RETRY) {
            return;
        }
        *tried = Some(Instant::now());
    }
    let store = state.identity_store.clone();
    let broker = state.broker.clone();
    tokio::task::spawn_blocking(move || match seal::prime_for_sync(store.vault_count().unwrap_or(1)) {
        Ok(()) => {
            if status::set_blocked(status::Block::NoKey, false) {
                crate::server::vault_handlers::publish_event(&broker);
                tracing::info!("sync: the Vault key was read for a shared Vault");
            }
            WAKE.notify_one();
        }
        Err(e) => {
            if status::set_blocked(status::Block::NoKey, true) {
                crate::server::vault_handlers::publish_event(&broker);
                tracing::warn!(error = %e, "sync: the Vault key could not be read, so a shared Vault is not synced");
            }
        }
    });
}

/// Tells each machine on the LAN that is proven to be the person's own that this machine has a Vault to offer, so that it asks
/// now (`sync.offers` with a knock; nothing is in the answer that it did not already give).
pub(crate) async fn knock_peers(state: &AppState) {
    let Some(slug) = fleet_sync::signer(state) else { return };
    for peer in seen_on_lan(state) {
        if peer.install_id.is_empty() || !sync_ops::proves_the_person(&instance_trust(state, &peer.install_id).await) {
            continue;
        }
        // A machine that does not answer asks at its next look.
        drop(send::call(state, &slug, &peer.host, "sync.offers", json!({ "knock": true }), REASON).await);
    }
}

/// When a machine was last asked what Vaults it offers, and how many asks in a row have failed.
#[derive(Debug, Clone, Copy)]
pub(super) struct Asked {
    pub(super) at: Instant,
    pub(super) failures: u32,
}

/// What is remembered of an ask that did not work: how many in a row, counted afresh from a knock, so its waits start short
/// again.
pub(super) fn failed_ask(before: Option<&Asked>, knocked: bool, now: Instant) -> Asked {
    let failures = if knocked { 1 } else { before.map_or(0, |a| a.failures).saturating_add(1) };
    Asked { at: now, failures }
}

/// Whether a machine is to be asked now. One that knocked is asked at once; after a failed ask it waits as any failed call
/// does, and a knock shortens that to the first wait.
pub(super) fn offers_due(asked: Option<&Asked>, knocked: bool, now: Instant) -> bool {
    let Some(asked) = asked else { return true };
    let wait = match (asked.failures, knocked) {
        (0, true) => Duration::ZERO,
        (0, false) => OFFER_EVERY,
        (_, true) => RETRY_FIRST,
        (failures, false) => retry_after(failures),
    };
    now.duration_since(asked.at) >= wait
}

/// Asks each machine on the LAN that is proven to be the person's own which Vaults it offers (`sync.offers`), and joins the
/// ones this machine takes. A machine that is only on the same network is never asked: it proves nothing.
async fn take_offers(state: &AppState, asked: &mut HashMap<String, Asked>) {
    let Some(slug) = signer_or_say(state) else { return };
    let Some(wan) = state.mstore.wan_identity().or_else(wan_identity::global) else { return };
    let store = state.identity_store.clone();
    let now = Instant::now();
    for peer in seen_on_lan(state) {
        if peer.install_id.is_empty() {
            continue;
        }
        // A knock is used up by the ask it brings: one that does not work is made again by itself, with waits that grow.
        let knock = knocked(&peer.install_id);
        let before = asked.get(&peer.install_id).copied();
        if !offers_due(before.as_ref(), knock, now) {
            if knock {
                keep_knock(&peer.install_id);
            }
            continue;
        }
        asked.insert(peer.install_id.clone(), Asked { at: now, failures: 0 });
        if !sync_ops::proves_the_person(&instance_trust(state, &peer.install_id).await) {
            // One that knocked was proven when it did, so it is asked again as after a failed ask.
            if knock || before.is_some_and(|a| a.failures > 0) {
                asked.insert(peer.install_id.clone(), failed_ask(before.as_ref(), knock, now));
            }
            continue;
        }
        let offers = match answer_of::<OffersAns>(send::call(state, &slug, &peer.host, "sync.offers", json!({}), REASON).await) {
            Ok(OffersAns { offers }) => offers,
            Err(e) => {
                let next = failed_ask(before.as_ref(), knock, now);
                asked.insert(peer.install_id.clone(), next);
                if before.is_none_or(|a| a.failures == 0) {
                    tracing::info!(peer = %peer.host, error = ?e, "sync: a machine could not be asked what Vaults it offers; it is asked again");
                } else {
                    tracing::debug!(peer = %peer.host, error = ?e, failures = next.failures, "sync: still no answer about offered Vaults");
                }
                continue;
            }
        };
        for offer in offers {
            join_offered(state, &store, &wan, &slug, &peer, offer).await;
        }
    }
}

/// Joins one Vault `peer` offers, if this machine takes it: asks to join, and on being added takes the chain and the keys and
/// makes the Vault here.
async fn join_offered(state: &AppState, store: &Arc<Store>, wan: &Arc<WanIdentityStore>, slug: &str, peer: &Seen, offer: Offer) {
    let here = crate::backend::reactive::registry::local_host_label();
    let subject = {
        let (store, wan, offer) = (store.clone(), wan.clone(), offer.clone());
        match tokio::task::spawn_blocking(move || sync_ops::with_ctx(&store, &wan, false, |ctx| sharing::wants(ctx, &offer).then(|| sharing::me(ctx, &here)).flatten())).await {
            Ok(Ok(Some(subject))) => subject,
            _ => return,
        }
    };
    let Ok(params) = serde_json::to_value(JoinReq { collection: offer.collection.clone(), subject }) else { return };
    // A join that waits for a person is left: this machine asks again on the next look.
    let Ok(Joined::Added { entries, keys, sigs }) = answer_of::<Joined>(send::call(state, slug, &peer.host, "sync.join", params, REASON).await) else { return };
    let (store, wan, from, label) = (store.clone(), wan.clone(), peer.install_id.clone(), peer.host.split('/').next().unwrap_or_default().to_string());
    let vault = offer.collection.clone();
    let arrived = tokio::task::spawn_blocking(move || sync_ops::with_ctx(&store, &wan, false, |ctx| sharing::arrive(ctx, &from, &label, &offer, entries, keys, sigs))).await;
    match arrived {
        Ok(Ok(Ok(_))) => {
            tracing::info!(vault = %vault, peer = %peer.host, "sync: a Vault from another machine arrived, with no agent allowed");
            crate::server::vault_handlers::publish_event(&state.broker);
            WAKE.notify_one();
        }
        Ok(Ok(Err(e))) => tracing::warn!(vault = %vault, peer = %peer.host, error = %e, "sync: a Vault from another machine did not arrive"),
        _ => {}
    }
}

/// Notes which machine showed that it holds more of this machine's own records than this machine does, for the pane to name.
fn name_the_machine_that_holds_more(store: &Store, target: &Target) {
    let Ok(conn) = store.conn().lock() else { return };
    if let Err(e) = log::note_peer_who(&conn, &target.collection, &target.machine) {
        tracing::debug!(error = %e, "sync: could not note which machine holds more of this machine's records");
    }
}

/// A round that found this machine restored from a backup and left its writes free again: the pane says how many of its own earlier
/// changes it took back and from which machine. While they are still missing, the held notice says that instead.
fn note_restore(store: &Store, target: &Target, r: &Round) {
    if r.taken_back == 0 {
        return;
    }
    let Ok(conn) = store.conn().lock() else { return };
    if restore_worthy(r, log::is_held(&conn, &target.collection).unwrap_or(true)) {
        status::note_restored(&target.collection, r.taken_back, &target.machine, agentmux_common::time::now_ms());
    }
}

/// Notes in a Vault's history whose changes a round found dated ahead of the clock that was to take them.
fn note_clocks(store: &Store, target: &Target, r: &Round) {
    if r.skewed.is_empty() {
        return;
    }
    let Ok(conn) = store.conn().lock() else { return };
    for machine in &r.skewed {
        tracing::warn!(collection = %target.collection, peer = %target.host, "sync: changes were refused for a date ahead; check the clocks of both computers");
        if let Err(e) = sharing::note_clock(&conn, &target.collection, machine, agentmux_common::time::now_ms()) {
            tracing::debug!(error = %e, "sync: the history could not note it");
        }
    }
}

/// Whether a round's restore is noted: it took its own records back and its writes are free again. The round's
/// ending does not matter: `taken_back` is counted after the pull and the hold's release, while reissue, push
/// and sweep still run after it — a failure there ends the round short of `Synced`, but the restore already
/// happened, and the next round sees nothing rewound to count it by.
fn restore_worthy(r: &Round, held: bool) -> bool {
    r.taken_back > 0 && !held
}

fn report(target: &Target, r: &Round) {
    let first = status::ended_changed(&target.collection, &target.machine, ended_label(&r.ended));
    if let Ended::Removed { by } = &r.ended {
        tracing::warn!(collection = %target.collection, peer = %target.host, removed_by = %by, "sync: this machine was removed from a collection");
    } else if r.rewound {
        tracing::warn!(collection = %target.collection, peer = %target.host, "sync: the peer holds more of this machine's own records than this machine does; it looks restored from a backup");
    } else if r.changed() {
        tracing::info!(collection = %target.collection, peer = %target.host, pulled = r.pulled, pushed = r.pushed, entries = r.entries_taken + r.entries_given, keys = r.keys_taken, "sync: a round with another machine");
    } else if !matches!(r.ended, Ended::Synced) {
        if first {
            tracing::info!(collection = %target.collection, peer = %target.host, ended = ended_label(&r.ended), "sync: a round did not finish; it is tried again");
        } else {
            tracing::debug!(collection = %target.collection, peer = %target.host, ended = ?r.ended, "sync: a round left for later");
        }
    }
}

/// What a round's ending is called in a log line: the kind of it, never what it carried.
fn ended_label(ended: &Ended) -> &'static str {
    match ended {
        Ended::Synced => "synced",
        Ended::NotActive => "this install does not hold the sync lock",
        Ended::PeerIdle => "the peer is not ready (it has not read its Vault key, or does not hold the sync lock)",
        Ended::Unreachable(_) => "the peer could not be reached",
        Ended::NotHere => "this machine does not hold the collection",
        Ended::NotAMemberThere => "the peer does not list this machine",
        Ended::Removed { .. } => "this machine was removed",
        Ended::Paused => "paused until a person answers a question about the members",
        Ended::Distrusted(_) => "the peer sent something this machine will not take",
        Ended::Failed(_) => "a store error stopped the round",
    }
}

/// One round on a blocking thread: its calls to the peer wait on this runtime, and its steps on this machine's state
/// each take the store for their own length.
async fn run_round(state: AppState, store: Arc<Store>, wan: Arc<WanIdentityStore>, slug: String, target: Target) -> Option<Round> {
    let handle = Handle::current();
    tokio::task::spawn_blocking(move || {
        let source = sync_ops::source_for(&target.kind)?;
        let mut mine = Mine { store: &store, wan: &wan };
        let mut peer = Peer { state, slug, host: target.host, handle };
        Some(round::sync_collection(&mut mine, &mut peer, &target.collection, source.as_ref()))
    })
    .await
    .ok()
    .flatten()
}

pub(super) struct Mine<'a> {
    pub(super) store: &'a Store,
    pub(super) wan: &'a WanIdentityStore,
}

impl Session for Mine<'_> {
    fn with<R>(&mut self, f: impl FnOnce(&mut Ctx) -> R) -> Result<R, String> {
        sync_ops::with_ctx(self.store, self.wan, false, f).map_err(|e| e.message)
    }
}

/// The calls to one peer, as signed remote ops sent by one of this machine's agents.
pub(super) struct Peer {
    pub(super) state: AppState,
    pub(super) slug: String,
    pub(super) host: String,
    pub(super) handle: Handle,
}

impl Peer {
    fn call<Ans: DeserializeOwned>(&self, op: &'static str, params: Value) -> Result<Ans, CallError> {
        let answer = self.handle.block_on(send::call(&self.state, &self.slug, &self.host, op, params, REASON));
        answer_of(answer)
    }

    fn params<T: serde::Serialize>(req: &T) -> Result<Value, CallError> {
        serde_json::to_value(req).map_err(|e| CallError::Unreachable(format!("a request that cannot be written: {e}")))
    }
}

impl PeerCalls for Peer {
    fn hello(&mut self, collections: &[String]) -> Result<Vec<Held>, CallError> {
        Ok(self.call::<HelloAns>("sync.hello", json!({ "collections": collections, "rules": RULES }))?.held)
    }
    fn members(&mut self, req: &MembersReq) -> Result<MembersAns, CallError> {
        self.call("sync.members", Self::params(req)?)
    }
    fn keys(&mut self, req: &KeysReq) -> Result<KeysAns, CallError> {
        self.call("sync.keys", Self::params(req)?)
    }
    fn pull(&mut self, req: &PullReq) -> Result<PullAns, CallError> {
        self.call("sync.pull", Self::params(req)?)
    }
    fn push(&mut self, req: &PushReq) -> Result<PushAns, CallError> {
        self.call("sync.push", Self::params(req)?)
    }
}

/// A peer's answer as the round reads it: what it says, a refusal with its code, or the machine not answering.
pub(super) fn answer_of<Ans: DeserializeOwned>(answer: RemoteOpResult) -> Result<Ans, CallError> {
    match answer.status {
        OpStatus::Done => serde_json::from_value(answer.result).map_err(|e| CallError::Refused(format!("bad_answer: {e}"))),
        OpStatus::Refused => Err(CallError::Refused(answer.refused_reason.unwrap_or_else(|| "refused".to_string()))),
        OpStatus::Failed => {
            let why = answer.result.get("error").and_then(Value::as_str).unwrap_or("failed").to_string();
            Err(CallError::Unreachable(why))
        }
        other => Err(CallError::Refused(format!("not_done: {other:?}"))),
    }
}

#[cfg(test)]
mod tests;
