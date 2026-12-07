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
use std::sync::{LazyLock, Mutex};

use crate::backend::lan::gate::PeerState;
use crate::backend::storage::wan_identity::pairings::Pairing;
use crate::backend::storage::wan_identity::WanIdentityStore;
use crate::server::AppState;

/// How long a pin made before pairing existed keeps working with no pairing and no account (section 10).
pub(crate) const GRACE_SECS: i64 = 7 * 24 * 3600;
/// How long the directory's answer for an install is kept.
const ANSWER_TTL_SECS: i64 = 600;
/// How long "the directory could not be asked" is kept, so a peer cannot make this machine ask on every request.
const UNKNOWN_TTL_SECS: i64 = 30;
const MAX_ANSWERS: usize = 512;
/// How long the directory may take to answer a check of a request from another machine. The sender gives up on its forward
/// after 10 s, so a longer wait only ends in a lost message (task #2512).
const DIRECTORY_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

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

fn cached(id: &str, now: i64) -> Option<Dir> {
    let (at, dir) = *answers().get(id)?;
    let ttl = if dir == Dir::Unknown { UNKNOWN_TTL_SECS } else { ANSWER_TTL_SECS };
    (now - at < ttl).then_some(dir)
}

fn remember(id: &str, dir: Dir, now: i64) {
    if dir == Dir::NoSignIn {
        return; // nothing was asked
    }
    let mut seen = answers();
    if seen.len() >= MAX_ANSWERS && !seen.contains_key(id) {
        seen.retain(|_, (at, d)| now - *at < if *d == Dir::Unknown { UNKNOWN_TTL_SECS } else { ANSWER_TTL_SECS });
    }
    if seen.len() < MAX_ANSWERS || seen.contains_key(id) {
        seen.insert(id.to_string(), (now, dir));
    }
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
    let token = match crate::broker::get_global() {
        Some(scheduler) => crate::muxbus::cloud_subscriber::load_valid_token(&state.id_store, &scheduler).await,
        None => None,
    };
    let Some(token) = token.as_ref() else { return Dir::NoSignIn };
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
    let pinned = pinned_installs(state, &wan).iter().any(|p| p == install_id);
    let dir = directory(state, install_id, pairing.is_some() || pinned).await;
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
    if pinned {
        // A directory that says "not the account's" decides at once; one that could not be asked, or no account, leaves the grace.
        if dir == Dir::NotLive {
            return Classified::unpaired("it was pinned before pairing existed and is not on this account: pair it, or forget it");
        }
        if grace_open(&wan, now) {
            return Classified::of(PeerState::Legacy);
        }
        return Classified::unpaired("it was pinned before pairing existed and its grace has ended: pair it");
    }
    Classified::unpaired("")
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
    pinned_installs(state, &wan).iter().any(|id| {
        wan.lan_pairing_get(id).ok().flatten().is_none()
            && wan.lan_pairing_revoked_get(id).ok().flatten().is_none()
            && !wan.known_instance_get(id).ok().flatten().is_some_and(|k| k.revoked_at.is_some())
            && !matches!(cached(id, now), Some(Dir::Live | Dir::NotLive | Dir::Revoked))
    })
}

/// A directory answer a test needs to stand in for the network.
#[cfg(test)]
pub(crate) fn seed_directory_for_test(install_id: &str, dir: Dir) {
    remember(install_id, dir, agentmux_common::time::now_secs());
}

#[cfg(test)]
pub(crate) async fn answer_for_test(install_id: &str, wait: std::time::Duration, asking: impl std::future::Future<Output = Dir>) -> Dir {
    answer(install_id, wait, asking).await
}

#[cfg(test)]
pub(crate) fn forget_directory_for_test(install_id: &str) {
    answers().remove(install_id);
}
