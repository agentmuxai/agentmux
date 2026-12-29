// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which state a peer install is in (`SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` sections 3.2, 5.4, 5.5 and 10).
//!
//! The order matters and is the whole rule:
//!
//! 1. An install this machine knows to be revoked is `unpaired`, whatever else holds.
//! 2. The signed-in account's directory lists it live: `account`. The answer is kept ten minutes; an answer that cannot
//!    be had never removes what a paired install or a recently listed one already has.
//! 3. A pairing is stored for it: `paired-own` or `paired-person`.
//! 4. It was unpaired here: `unpaired`.
//! 5. A pin of this machine is bound to it and its grace has not ended, and the directory has not said it is not the
//!    account's: `legacy`.
//! 6. Otherwise `unpaired`.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{LazyLock, Mutex};

use crate::backend::lan::gate::PeerState;
use crate::backend::storage::wan_identity::pairings::Pairing;
use crate::backend::storage::wan_identity::WanIdentityStore;
use crate::server::AppState;

/// How long a peer the directory listed live stays `account` while the directory cannot be reached (an error or a timeout). A definite
/// answer, "not listed" or "revoked", applies at once.
pub(crate) const STALE_LIVE_SECS: i64 = 24 * 3600;
/// How long a pin made before pairing existed keeps working with no pairing and no account (section 10).
pub(crate) const GRACE_SECS: i64 = 7 * 24 * 3600;
/// How long the directory's answer for an install is kept.
const ANSWER_TTL_SECS: i64 = 600;
/// How long "the directory could not be asked" is kept, so a peer cannot make this machine ask on every request.
const UNKNOWN_TTL_SECS: i64 = 30;
const MAX_ANSWERS: usize = 512;
/// How many installs this machine has no record of one address may make it ask the directory about in a minute, and how many such
/// questions are out at once. Past either, the answer is "could not be asked" (kept 30 s), which gives such an install nothing.
const LOOKUPS_PER_MINUTE: u32 = 10;
const MAX_SOURCES: usize = 1024;
static LOOKUPS_OUT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
/// How long the directory may take to answer a check of a request from another machine. The sender gives up on its forward
/// after 10 s, so a longer wait only ends in a lost message (task #2512).
const DIRECTORY_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// Why an install is refused while this machine can't read its own sign-in. The refused computer is sent it, and it
/// may be one nobody here knows: it says who has to act and that a new pairing would not help, and nothing about why
/// the sign-in can't be read. App health and the status on this machine say that.
pub(crate) const SIGN_IN_UNREADABLE: &str = "the computer that refused this can't check the account just now: pairing again won't help, someone has to look at the sign-in on that computer";

/// What the directory's answer is with no token to ask it with. A sign-in that can't be READ says nothing about the
/// account: the directory could not be asked, and what it listed lately still stands. A sign-in the server refused, or
/// none at all (signed out, deleted), ends that at once.
pub(crate) fn without_a_token(refused: bool, unreadable: bool) -> Dir {
    if unreadable && !refused {
        Dir::Unknown
    } else {
        Dir::NoSignIn
    }
}

/// What the account's directory said of an install.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dir {
    /// Listed live and not revoked.
    Live,
    /// Not listed, or listed and not live.
    NotLive,
    /// Holds a revocation the install signed itself.
    Revoked,
    /// Signed in, and the directory did not answer.
    Unknown,
    /// Not signed in: there is no directory to ask.
    NoSignIn,
}

/// The answer to "which state, and why".
#[derive(Clone, Debug)]
pub(crate) struct Classified {
    pub state: PeerState,
    /// A sentence for the person when the state is `unpaired`.
    pub why: String,
    pub pairing: Option<Pairing>,
}

impl Classified {
    fn of(state: PeerState) -> Self {
        Classified { state, why: String::new(), pairing: None }
    }

    fn unpaired(why: impl Into<String>) -> Self {
        Classified { state: PeerState::Unpaired, why: why.into(), pairing: None }
    }
}

static ANSWERS: LazyLock<Mutex<HashMap<String, (i64, Dir)>>> = LazyLock::new(Default::default);

fn answers() -> std::sync::MutexGuard<'static, HashMap<String, (i64, Dir)>> {
    ANSWERS.lock().unwrap_or_else(|e| e.into_inner())
}

/// When the directory last answered that an install is listed live. Unlike `lan_live_at`, which moves on every request
/// that reads a kept answer, this is the time of the answer itself; "not listed" and "revoked" drop it.
static LIVE_ANSWERS: LazyLock<Mutex<HashMap<String, i64>>> = LazyLock::new(Default::default);

fn note_answer(id: &str, dir: Dir, now: i64) {
    let mut live = LIVE_ANSWERS.lock().unwrap_or_else(|e| e.into_inner());
    match dir {
        Dir::Live => {
            if live.len() >= MAX_ANSWERS && !live.contains_key(id) {
                live.retain(|_, at| now - *at < ANSWER_TTL_SECS);
            }
            live.insert(id.to_string(), now);
        }
        Dir::NotLive | Dir::Revoked => {
            live.remove(id);
        }
        Dir::Unknown | Dir::NoSignIn => {}
    }
}

/// Whether the directory's own answer listing `id` live is at most ten minutes old (the time an answer is kept).
pub(crate) fn listed_within_answer_ttl(id: &str, now: i64) -> bool {
    LIVE_ANSWERS.lock().unwrap_or_else(|e| e.into_inner()).get(id).is_some_and(|at| now - at <= ANSWER_TTL_SECS)
}

/// Whether an answer about `id` is still kept, so that classifying it again asks nobody.
pub(crate) fn answer_kept(id: &str) -> bool {
    cached(id, agentmux_common::time::now_secs()).is_some()
}

/// Whether this machine has its own record of `id`: the account listed it before, or it is paired, pinned or ticked
/// here. Being announced on the network makes none of these.
pub(crate) fn recorded(wan: &WanIdentityStore, pins: &[String], id: &str) -> bool {
    wan.lan_live_at(id).ok().flatten().is_some()
        || wan.lan_pairing_get(id).ok().flatten().is_some()
        || wan.lan_grant_get(id).is_ok_and(|g| g.watch)
        || pins.iter().any(|p| p == id)
}

/// From this age on, a listing that something open rests on is asked about again, so it does not run out between two
/// answers.
const RENEW_AFTER_SECS: i64 = 480;

/// Ask about `id` again when the answer that listed it is getting old. A definite answer takes its place at once; when
/// the directory cannot be reached, the old listing still counts until it is ten minutes old.
pub(crate) async fn renew(state: &AppState, id: &str) {
    let now = agentmux_common::time::now_secs();
    let old = LIVE_ANSWERS.lock().unwrap_or_else(|e| e.into_inner()).get(id).is_some_and(|at| now - at >= RENEW_AFTER_SECS);
    if old {
        let mut seen = answers();
        if matches!(seen.get(id), Some((_, Dir::Live))) {
            seen.remove(id);
        }
    }
    let _ = classify(state, id).await;
}

/// Whether the directory's latest answer for `id`, still kept, is that it is not listed or is revoked.
pub(crate) fn answered_not_listed(id: &str, now: i64) -> bool {
    matches!(cached(id, now), Some(Dir::NotLive | Dir::Revoked))
}

fn cached(id: &str, now: i64) -> Option<Dir> {
    let (at, dir) = *answers().get(id)?;
    let ttl = if dir == Dir::Unknown { UNKNOWN_TTL_SECS } else { ANSWER_TTL_SECS };
    (now - at < ttl).then_some(dir)
}

fn remember(id: &str, dir: Dir, now: i64) {
    if dir == Dir::NoSignIn {
        return; // nothing was asked
    }
    note_answer(id, dir, now);
    let mut seen = answers();
    if seen.len() >= MAX_ANSWERS && !seen.contains_key(id) {
        seen.retain(|_, (at, d)| now - *at < if *d == Dir::Unknown { UNKNOWN_TTL_SECS } else { ANSWER_TTL_SECS });
        // Still full: the oldest "not listed" or "could not be asked" goes, never a listing or a revocation. What a flood of unknown
        // installs makes is those, and it must not push out what real peers need.
        let oldest = seen.iter().filter(|(_, (_, d))| !matches!(d, Dir::Live | Dir::Revoked)).min_by_key(|(_, (at, _))| *at).map(|(k, _)| k.clone());
        if let Some(k) = oldest {
            seen.remove(&k);
        }
    }
    if seen.len() < MAX_ANSWERS || seen.contains_key(id) {
        seen.insert(id.to_string(), (now, dir));
    }
}

static BUDGET: LazyLock<Mutex<HashMap<IpAddr, (i64, u32)>>> = LazyLock::new(Default::default);

/// Whether the address `ip` may still make this machine ask the directory about an install it has no record of, this minute.
fn lookup_allowed(ip: IpAddr, now: i64) -> bool {
    let mut budget = BUDGET.lock().unwrap_or_else(|e| e.into_inner());
    if budget.len() >= MAX_SOURCES {
        budget.retain(|_, (start, _)| now - *start < 60);
        if budget.len() >= MAX_SOURCES && !budget.contains_key(&ip) {
            return false;
        }
    }
    let entry = budget.entry(ip).or_insert((now, 0));
    if now - entry.0 >= 60 {
        *entry = (now, 0);
    }
    if entry.1 >= LOOKUPS_PER_MINUTE {
        return false;
    }
    entry.1 += 1;
    true
}

/// [`directory`] for a request from `from`, for an install this machine has no record of at all (`limited`): only within the address's budget and
/// with at most a few such questions out at once. Over either it is not asked, and "could not be asked" is kept for a short while so the
/// same install does not ask again.
async fn directory_from(state: &AppState, install_id: &str, known: bool, limited: Option<IpAddr>) -> Dir {
    let now = agentmux_common::time::now_secs();
    let Some(ip) = limited.filter(|_| cached(install_id, now).is_none()) else { return directory(state, install_id, known).await };
    let permit = if lookup_allowed(ip, now) { LOOKUPS_OUT.try_acquire().ok() } else { None };
    let Some(_permit) = permit else {
        remember(install_id, Dir::Unknown, now);
        return Dir::Unknown;
    };
    directory(state, install_id, known).await
}

/// What the directory said of `install_id`, from the cache or by asking (the three-second wait of `lan_continuity`).
/// `known` is an install this machine holds a pin or a pairing for: only then is a "not live" told apart from a
/// revocation, which costs a second question.
pub(crate) async fn directory(state: &AppState, install_id: &str, known: bool) -> Dir {
    answer(install_id, DIRECTORY_WAIT, ask(state, install_id, known)).await
}

/// `asking`, within `wait`, remembered. Past the wait the answer is "the directory could not be asked": it never removes what a
/// paired or recently listed install has, and a peer cannot make this machine wait on every request (the answer is kept 30 s).
async fn answer(install_id: &str, wait: std::time::Duration, asking: impl std::future::Future<Output = Dir>) -> Dir {
    let now = agentmux_common::time::now_secs();
    if let Some(dir) = cached(install_id, now) {
        return dir;
    }
    let asked = tokio::time::timeout(wait, asking).await.unwrap_or_else(|_| {
        tracing::warn!(instance = %install_id, "lan gate: the account's directory did not answer in time; going on without it");
        Dir::Unknown
    });
    remember(install_id, asked, now);
    asked
}

async fn ask(state: &AppState, install_id: &str, known: bool) -> Dir {
    use crate::muxbus::wan_verify::{instance_is_live_install, instance_is_revoked, Directory, GLOBAL_BUDGET};
    #[cfg(test)]
    if let Some(dir) = TEST_DIRECTORY.lock().unwrap_or_else(|e| e.into_inner()).get(install_id) {
        // As the real one: a revocation is only asked about for a known install.
        return match *dir {
            Dir::Revoked if !known => Dir::NotLive,
            said => said,
        };
    }
    let token = match crate::broker::get_global() {
        Some(scheduler) => crate::muxbus::cloud_subscriber::load_valid_token(&state.id_store, &scheduler).await,
        None => None,
    };
    let Some(token) = token.as_ref() else {
        let refused = crate::broker::get_global().is_some_and(|s| s.is_refused(crate::muxbus::CREDENTIAL_ID));
        return without_a_token(refused, state.id_store.muxbus_unreadable().is_some());
    };
    let base_url = crate::muxbus::relay::rest_base_url();
    let dir = Directory { base_url: &base_url, http: &state.http_client, token, budget: &GLOBAL_BUDGET };
    match instance_is_live_install(&dir, install_id).await {
        Some(true) => Dir::Live,
        Some(false) if known && instance_is_revoked(&dir, install_id).await == Some(true) => Dir::Revoked,
        Some(false) => Dir::NotLive,
        None => Dir::Unknown,
    }
}

/// Every install a pin of this machine is bound to: a WAN name pin's install, or a LAN name pin's.
pub(crate) fn pinned_installs(state: &AppState, wan: &WanIdentityStore) -> Vec<String> {
    let mut ids: Vec<String> = wan.agent_instance_pins_list().unwrap_or_default().into_iter().map(|p| p.instance_id).collect();
    ids.extend(state.mstore.lan_pin_installs_list().unwrap_or_default().into_iter().map(|p| p.instance_id));
    ids.sort();
    ids.dedup();
    ids
}

/// Whether the grace of section 10 is still running: seven days from the first time the gate ran here.
pub(crate) fn grace_open(wan: &WanIdentityStore, now: i64) -> bool {
    wan.lan_gate_started_at(now).is_ok_and(|started| now - started < GRACE_SECS)
}

/// The state of `install_id`.
pub(crate) async fn classify(state: &AppState, install_id: &str) -> Classified {
    classify_from(state, install_id, None).await
}

/// [`classify`] for a request that came from the address `from`: an install nobody here has any record of is asked of the directory only within
/// that address's budget (`directory_from`).
pub(crate) async fn classify_from(state: &AppState, install_id: &str, from: Option<IpAddr>) -> Classified {
    let classified = decide(state, install_id, from).await;
    if classified.state.is_own_fleet() {
        keep_own_name(state, install_id);
    }
    classified
}

/// Keeps the name a computer of my own is announced under, so it is still known as mine when it is off (`address`).
fn keep_own_name(state: &AppState, install_id: &str) {
    let Some(wan) = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global) else { return };
    let announced = state.lan_discovery.get_all_instances().into_iter().find(|p| p.install_id == install_id && !p.hostname.trim().is_empty());
    if let Some(Err(e)) = announced.map(|p| wan.lan_own_name_set(install_id, p.hostname.trim())) {
        tracing::warn!(instance = %install_id, error = %e, "lan gate: the name of a computer of my own could not be kept");
    }
}

/// [`classify_from`], without what is kept of the answer.
async fn decide(state: &AppState, install_id: &str, from: Option<IpAddr>) -> Classified {
    let now = agentmux_common::time::now_secs();
    let Some(wan) = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global) else {
        // No identity store: nothing can be paired or pinned, and nothing is told apart. The directory still can.
        return match directory(state, install_id, false).await {
            Dir::Live => Classified::of(PeerState::Account),
            _ => Classified::unpaired("this machine has no identity store to keep a pairing in"),
        };
    };
    match wan.known_instance_get(install_id) {
        Ok(Some(k)) if k.revoked_at.is_some() => return Classified::unpaired(crate::server::reactive::lan_continuity::REVOKED),
        Err(e) => return Classified::unpaired(format!("the known installs could not be read: {e}")),
        _ => {}
    }
    let pairing = wan.lan_pairing_get(install_id).ok().flatten();
    let unpaired_here = wan.lan_pairing_revoked_get(install_id).ok().flatten();
    let pins = pinned_installs(state, &wan);
    // Taken once, the first time the gate runs: the pins that exist then are the ones from before pairing.
    let _ = wan.lan_legacy_snapshot(&pins, now);
    let pinned = pins.iter().any(|p| p == install_id);
    // A computer with a list counts as known too, so a revocation is told apart from "not listed".
    let ticked = wan.lan_grant_get(install_id).is_ok_and(|g| g.watch);
    let known = pairing.is_some() || pinned || ticked;
    let mut dir = directory_from(state, install_id, known, from.filter(|_| !known && unpaired_here.is_none())).await;
    match dir {
        Dir::Live => {
            let _ = wan.lan_live_seen(install_id, now);
        }
        Dir::NotLive | Dir::Revoked => {
            let _ = wan.lan_live_forget(install_id);
        }
        // The directory could not be reached: what it listed live in the last 24 hours still stands.
        Dir::Unknown if wan.lan_live_at(install_id).ok().flatten().is_some_and(|at| now - at < STALE_LIVE_SECS) => dir = Dir::Live,
        Dir::Unknown | Dir::NoSignIn => {}
    }
    match dir {
        Dir::Live => return Classified::of(PeerState::Account),
        Dir::Revoked => {
            crate::server::reactive::lan_continuity::remember_revoked(&wan, install_id, now);
            return Classified::unpaired(crate::server::reactive::lan_continuity::REVOKED);
        }
        Dir::NotLive | Dir::Unknown | Dir::NoSignIn => {}
    }
    if let Some(p) = pairing {
        let state = match p.relation {
            crate::backend::storage::wan_identity::pairings::Relation::Own => PeerState::PairedOwn,
            crate::backend::storage::wan_identity::pairings::Relation::Other => PeerState::PairedPerson,
        };
        return Classified { state, why: String::new(), pairing: Some(p) };
    }
    if let Some((_, by)) = unpaired_here {
        return Classified::unpaired(if by == "peer" { "it unpaired this machine" } else { "unpaired here" });
    }
    let unread = dir == Dir::Unknown && state.id_store.muxbus_unreadable().is_some();
    if pinned {
        // An install this machine pinned before it took the gate keeps its grace whatever the directory says, even "not the account's": a
        // machine the person trusted before pairing existed (an install of another account, a host not signed in) stays usable for the 7 days
        // of section 10, and the Swarm tells the person to pair it before they end. A pin made after the gate began has no grace: the
        // directory's "not the account's" decides at once. A revocation never reaches here (it is decided above).
        let from_before = wan.lan_legacy_has(install_id).unwrap_or(false);
        if from_before && grace_open(&wan, now) {
            return Classified::of(PeerState::Legacy);
        }
        if unread {
            return Classified::unpaired(SIGN_IN_UNREADABLE);
        }
        if dir == Dir::NotLive {
            return Classified::unpaired("it was pinned before pairing existed and is not on this account: pair it, or forget it");
        }
        return Classified::unpaired(if from_before { "it was pinned before pairing existed and its grace has ended: pair it" } else { "it was pinned after pairing existed and is not paired: pair it, or forget it" });
    }
    Classified::unpaired(if unread { SIGN_IN_UNREADABLE } else { "" })
}

/// Whether an unproven request (one with no envelope at all) is still covered by `legacy`: only while the grace runs and
/// only where this machine has a pinned install nobody has classified yet (a host from before envelopes existed can
/// only be told apart by what it carries). A machine with no such install, a fresh one, has no one to be lenient to.
pub(crate) fn compat_open(state: &AppState) -> bool {
    let now = agentmux_common::time::now_secs();
    let Some(wan) = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global) else { return false };
    if !grace_open(&wan, now) {
        return false;
    }
    let pins = pinned_installs(state, &wan);
    let _ = wan.lan_legacy_snapshot(&pins, now);
    pins.iter().any(|id| {
        wan.lan_legacy_has(id).unwrap_or(false)
            && wan.lan_pairing_get(id).ok().flatten().is_none()
            && wan.lan_pairing_revoked_get(id).ok().flatten().is_none()
            && !wan.known_instance_get(id).ok().flatten().is_some_and(|k| k.revoked_at.is_some())
            && !matches!(cached(id, now), Some(Dir::Live | Dir::NotLive | Dir::Revoked))
    })
}

/// Whether the peer at `ip` is a host from before install ids: some announcement is found at that address, and none of the ones
/// found there carries an install id. A sender that announces one is never excused, whatever else holds.
pub(crate) fn old_host_in(peers: &[crate::backend::lan::discovery::LanInstance], ip: Option<std::net::IpAddr>) -> bool {
    let Some(ip) = ip.map(|i| i.to_canonical().to_string()) else { return false };
    let mut here = peers.iter().filter(|p| p.address == ip).peekable();
    here.peek().is_some() && here.all(|p| p.install_id.is_empty())
}

/// Whether a request with no envelope, from `ip`, is a host from before envelopes still within its grace: decided per sender, by what
/// that address announces, and only while [`compat_open`]. Anyone else with no envelope is unproven.
pub(crate) fn old_host(state: &AppState, ip: Option<std::net::IpAddr>) -> bool {
    old_host_in(&state.lan_discovery.get_all_instances(), ip) && compat_open(state)
}

/// What an old own host is excused for: a request with no envelope from an address whose announcements all carry an install id that this
/// machine had already seen and trusted before it took the gate (the set `lan_legacy_snapshot` recorded once, at that upgrade), during the
/// same 7-day grace, and that is still part of the person's own fleet (the account lists it, or it is paired as own, or the grace of its pin
/// runs). A new install id that sends no envelope is never excused (spec section 5.1); this is the section 10 promise that an own host
/// which has not upgraded keeps working. The routes it is used for are the ones that were open before the gate: remote operations, files and
/// names (`layer::gate` asks only for those). Returns the announced install and AgentMux version of the first announcement, for the log.
pub(crate) async fn known_old_host(state: &AppState, ip: Option<IpAddr>) -> Option<(String, String)> {
    let ip = ip?.to_canonical().to_string();
    let announced: Vec<_> = state.lan_discovery.get_all_instances().into_iter().filter(|p| p.address == ip).collect();
    let first = announced.first()?;
    let wan = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global)?;
    if !grace_open(&wan, agentmux_common::time::now_secs()) {
        return None;
    }
    for p in &announced {
        // One announcement with no install id, or with one this machine did not know before the upgrade, and the address is not excused.
        if p.install_id.is_empty() || !wan.lan_legacy_has(&p.install_id).unwrap_or(false) {
            return None;
        }
        if !classify(state, &p.install_id).await.state.is_own_fleet() {
            return None;
        }
    }
    Some((first.install_id.clone(), first.version.clone()))
}

static EXCUSED_LOGGED: LazyLock<Mutex<HashMap<String, i64>>> = LazyLock::new(Default::default);

/// Say once per install per day that a request was excused for being from an AgentMux older than the gate, with its version, so the people
/// who run the fleet can see which machines still need the upgrade. Whether it was said (it is not twice in a day).
pub(crate) fn note_excused(install_id: &str, version: &str, now: i64) -> bool {
    let day = now / 86_400;
    let mut seen = EXCUSED_LOGGED.lock().unwrap_or_else(|e| e.into_inner());
    if seen.get(install_id) == Some(&day) {
        return false;
    }
    if seen.len() >= MAX_ANSWERS {
        seen.clear();
    }
    seen.insert(install_id.to_string(), day);
    tracing::info!(instance = %install_id, version = %version, "lan gate: a request with no install envelope was let through for an install trusted before the gate, running AgentMux {version}; it keeps working until the grace ends, then it must upgrade");
    true
}

#[cfg(test)]
static TEST_DIRECTORY: LazyLock<Mutex<HashMap<String, Dir>>> = LazyLock::new(Default::default);

/// What the directory answers about `install_id` from now on, when a test asks it: nothing is kept of earlier answers.
#[cfg(test)]
pub(crate) fn directory_says_for_test(install_id: &str, dir: Dir) {
    TEST_DIRECTORY.lock().unwrap_or_else(|e| e.into_inner()).insert(install_id.to_string(), dir);
    answers().remove(install_id);
}

/// How old the answer that listed `install_id` is, in seconds.
#[cfg(test)]
pub(crate) fn listing_age_for_test(install_id: &str) -> Option<i64> {
    let at = *LIVE_ANSWERS.lock().unwrap_or_else(|e| e.into_inner()).get(install_id)?;
    Some(agentmux_common::time::now_secs() - at)
}

/// A directory answer a test needs to stand in for the network.
#[cfg(test)]
pub(crate) fn seed_directory_for_test(install_id: &str, dir: Dir) {
    remember(install_id, dir, agentmux_common::time::now_secs());
}

/// A listing the directory gave `age` seconds ago.
#[cfg(test)]
pub(crate) fn seed_listing_age_for_test(install_id: &str, age: i64) {
    note_answer(install_id, Dir::Live, agentmux_common::time::now_secs() - age);
}

#[cfg(test)]
pub(crate) async fn answer_for_test(install_id: &str, wait: std::time::Duration, asking: impl std::future::Future<Output = Dir>) -> Dir {
    answer(install_id, wait, asking).await
}

#[cfg(test)]
pub(crate) fn cached_for_test(install_id: &str) -> Option<Dir> {
    cached(install_id, agentmux_common::time::now_secs())
}

#[cfg(test)]
pub(crate) fn lookup_allowed_for_test(ip: IpAddr) -> bool {
    lookup_allowed(ip, agentmux_common::time::now_secs())
}

#[cfg(test)]
pub(crate) fn answers_len_for_test() -> usize {
    answers().len()
}

#[cfg(test)]
pub(crate) fn forget_directory_for_test(install_id: &str) {
    answers().remove(install_id);
}
