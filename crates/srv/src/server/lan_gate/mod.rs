// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The gate on what another machine on the LAN may do here
//! (`docs/specs/SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md`): which install a request came from
//! ([`origin`]), which state that install is in ([`classify`]), and what the state allows ([`crate::backend::lan::gate`]).
//!
//! - [`layer`] is the middleware on the LAN routes: it reads the install envelope, gates the routes that need nothing
//!   from the body (remote operations, files, names and status), and hands the origin on.
//! - [`jekt`] is the gate on a jekt, after its signature is checked: unpaired installs are refused and counted, another
//!   person's agents arrive as `person-verified`, for the agents shared with them and nothing else.
//! - [`admit`] is the call Chat and every other caller makes for an install it is about to talk to.

use crate::backend::lan::gate::{verdict, PeerState, Surface, Verdict};
use std::sync::Arc;

use crate::server::AppState;

pub(crate) mod classify;
pub(crate) mod fleet;
pub(crate) mod jekt;
pub(crate) mod layer;
pub(crate) mod origin;
pub(crate) mod people;
pub(crate) mod refusals;
pub(crate) mod replay;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod compat_tests;

/// A LAN peer for the tests of other modules that call a LAN route: a machine with an install key of its own and a peer paired
/// with it as one of its own machines, whose envelope a request can carry.
#[cfg(test)]
pub(crate) mod test_support {
    use std::sync::Arc;

    use crate::backend::reactive::types::LanOrigin;
    use crate::backend::storage::wan_identity::pairings::{Made, Pairing, Relation};
    use crate::backend::storage::wan_identity::WanIdentityStore;
    use crate::server::AppState;

    const SEED: [u8; 32] = [77; 32];

    /// The peer's install id; the machine is given an identity store and the peer is paired as one of its own.
    pub(crate) fn peer_id(state: &AppState) -> String {
        let wan = state.mstore.wan_identity().unwrap_or_else(|| {
            let dir = tempfile::tempdir().unwrap();
            let wan = Arc::new(WanIdentityStore::open(&dir.path().join("wan.db")).unwrap());
            std::mem::forget(dir);
            state.mstore.set_wan_identity(wan.clone());
            wan
        });
        wan.instance_ensure("test-host").unwrap();
        let public = ed25519_dalek::SigningKey::from_bytes(&SEED).verifying_key().to_bytes();
        let id = agentmux_common::jekt_sign::wan_instance_id(&public);
        let now = agentmux_common::time::now_secs();
        wan.lan_pairing_put(&Pairing { install_id: id.clone(), public_key: String::new(), host_hint: "peer".into(), person_id: "loc:test".into(), person_name: "Test".into(), nickname: "test".into(), relation: Relation::Own, made: Made::Hand, paired_at: now, last_seen_at: now, seal: String::new() }).unwrap();
        id
    }

    /// The origin a request from that peer has.
    pub(crate) fn origin(state: &AppState) -> LanOrigin {
        LanOrigin::Install(peer_id(state))
    }

    /// A machine as it is when a phone reads the fleet feed: it has an identity of its own and the grace of the gate (section 10) is running, so a
    /// caller that holds only the `lan_key` is let through to the minimal feed.
    pub(crate) fn fleet_state() -> AppState {
        let state = crate::server::tests::test_state();
        let dir = tempfile::tempdir().unwrap();
        let wan = Arc::new(WanIdentityStore::open(&dir.path().join("wan.db")).unwrap());
        wan.instance_ensure("test-host").unwrap();
        state.mstore.set_wan_identity(wan);
        // The store lives as long as the test process: its folder is not removed under it.
        std::mem::forget(dir);
        state
    }

    /// A request builder that carries that peer's envelope.
    pub(crate) trait LanSigned {
        fn lan_signed(self, state: &AppState, method: &str, path_and_query: &str, body: &[u8]) -> Self;
    }

    impl LanSigned for axum::http::request::Builder {
        fn lan_signed(self, state: &AppState, method: &str, path_and_query: &str, body: &[u8]) -> Self {
            peer_id(state);
            let me = super::origin::own_install_id(state).unwrap();
            crate::backend::lan::envelope::sign(&SEED, method, path_and_query, body, &me, agentmux_common::time::now_secs()).into_iter().fold(self, |b, (k, v)| b.header(k, v))
        }
    }
}

/// Start of the gate, once, when srv starts: the pins that exist now are the ones the grace of section 10 covers, and the outbound half (5.3) is
/// the check [`crate::backend::lan::envelope_send::may_send`] makes for every send and lookup that has no state of its own to ask with.
pub(crate) fn start(state: &AppState) {
    if let Some(wan) = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global) {
        let now = agentmux_common::time::now_secs();
        let _ = wan.lan_gate_started_at(now);
        let _ = wan.lan_legacy_snapshot(&classify::pinned_installs(state, &wan), now);
    }
    crate::server::lan_pairing::presence::start(state);
    let state = state.clone();
    crate::backend::lan::envelope_send::set_outbound_check(Arc::new(move |install_id, surface| {
        let state = state.clone();
        Box::pin(async move { admit_result(&state, &install_id, surface).await })
    }));
}

/// A peer that announces no install id (a host from before install ids): sent to only while the grace of section 10 runs, as a request
/// from one with no envelope is taken only then; its names are asked for always, a lookup needs them.
fn to_unannounced(state: &AppState, surface: Surface) -> Result<(), String> {
    if surface == Surface::Lookup || classify::compat_open(state) {
        Ok(())
    } else {
        Err(crate::backend::lan::gate::NOT_PAIRED.to_string())
    }
}

async fn admit_result(state: &AppState, install_id: &str, surface: Surface) -> Result<(), String> {
    if install_id.is_empty() {
        return to_unannounced(state, surface);
    }
    match admit(state, install_id, surface).await {
        Admit::Allow => Ok(()),
        Admit::Refuse(reason) => Err(reason),
    }
}

/// Before a request of kind `surface` leaves for the LAN peer at `base_url`: the install it is advertised by is looked up among this machine's
/// peers and asked of [`admit`]; one that announces none is sent to only within the grace.
pub(crate) async fn may_send(state: &AppState, base_url: &str, surface: Surface) -> Result<(), String> {
    // An address nobody announces is not one of this machine's peers: nothing to check.
    let Some(id) = crate::backend::lan::envelope_send::announced_among(&state.lan_discovery.get_all_instances(), base_url) else { return Ok(()) };
    admit_result(state, &id, surface).await
}

/// A jekt about to be forwarded to another machine on the LAN (`kind` is the forward's): the answer to give the sender instead when this
/// machine may not send it there. Never for a forward to anything but a LAN peer. Files are a surface of their own.
pub(crate) async fn forward_refusal(state: &AppState, req: &crate::backend::reactive::types::InjectionRequest, kind: &str, base_url: &str, with_files: bool) -> Option<serde_json::Value> {
    if !crate::backend::lan::envelope_send::is_lan_forward_kind(kind) {
        return None;
    }
    let surface = if with_files { Surface::Files } else { Surface::Send };
    let why = match may_send(state, base_url, surface).await {
        Err(why) => why,
        // Another person's machine is sent only to the agents it shares with me.
        Ok(()) => person_target_refusal(state, base_url, &req.target_agent).await?,
    };
    Some(serde_json::json!({ "success": false, "error": why, "refused_reason": "not_paired", "request_id": req.request_id.clone().unwrap_or_default(), "timestamp": agentmux_common::time::now_ms_u64() }))
}

/// The sentence to refuse with when `base_url` is another person's machine and `target` is not an agent it shares with this one.
async fn person_target_refusal(state: &AppState, base_url: &str, target: &str) -> Option<String> {
    let id = crate::backend::lan::envelope_send::announced_among(&state.lan_discovery.get_all_instances(), base_url).filter(|id| !id.is_empty())?;
    let wan = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global)?;
    let pairing = wan.lan_pairing_get(&id).ok().flatten().filter(|p| p.relation == crate::backend::storage::wan_identity::pairings::Relation::Other)?;
    // An install the account lists is my own fleet whatever a pairing record says.
    if classify::classify(state, &id).await.state != PeerState::PairedPerson {
        return None;
    }
    // By the name it was shared under, or the name it is addressed by (`Zed Bot` is addressed as `Zed-Bot`).
    let named = |name: &str| name.eq_ignore_ascii_case(target.trim()) || agentmux_common::slug::agent_route_name(name).eq_ignore_ascii_case(target.trim());
    let shared = wan.lan_person_agents_list(&pairing.install_id).unwrap_or_default().iter().any(|(name, _)| named(name));
    (!shared).then(|| "that agent is not shared with you".to_string())
}

/// The answer of [`admit`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Admit {
    Allow,
    /// Refused, with a sentence the person can read.
    Refuse(String),
}

/// Whether this machine may talk to, or take a request of the kind `surface` from, the install `install_id`: the
/// table of section 5.2 for the state the install is in. Chat calls it for any route that does not go through the jekt
/// path (`Surface::Chat`), and sends nothing to, and takes nothing from, an install that is refused.
pub(crate) async fn admit(state: &AppState, install_id: &str, surface: Surface) -> Admit {
    let classified = classify::classify(state, install_id).await;
    match verdict(classified.state, surface) {
        Verdict::Allow => Admit::Allow,
        Verdict::Refuse(reason) if classified.state == PeerState::Unpaired && !classified.why.is_empty() => Admit::Refuse(format!("{reason}: {}", classified.why)),
        Verdict::Refuse(reason) => Admit::Refuse(reason.to_string()),
    }
}
