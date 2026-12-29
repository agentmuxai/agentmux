// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The first-start panel of `SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` section 10: the machines this one pinned before pairing existed, and what the person
//! says of each, by hand and with no code: **Mine** (`paired-own`), **Someone else's** (`paired-person`) or **Unpair**.
//!
//! A pairing made this way is marked "confirmed by hand" and carries no key of the peer's (no code was used to learn it), so a sealed message to it
//! waits for a pairing by code. Nothing is deleted: the pins stay, and bind to a later pairing.

use axum::http::StatusCode;
use axum::response::Response;
use serde_json::json;
use sha2::{Digest, Sha256};

use super::{no, now, ok, peer_on_network, publish, wan, Me};
use crate::backend::lan::gate::PeerState;
use crate::backend::storage::people::PersonRow;
use crate::backend::storage::wan_identity::pairings::{Made, Pairing, Relation};
use crate::server::lan_gate::classify;
use crate::server::AppState;

/// The agents pinned for `install_id`, from the two kinds of pin.
fn pinned_agents(state: &AppState, wan: &crate::backend::storage::wan_identity::WanIdentityStore, install_id: &str) -> Vec<String> {
    let mut names: Vec<String> = wan.agent_instance_pins_list().unwrap_or_default().into_iter().filter(|p| p.instance_id == install_id).map(|p| p.agent_id).collect();
    names.extend(state.mstore.lan_pin_agents_of(install_id).unwrap_or_default());
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup_by_key(|n| n.to_lowercase());
    names
}

/// The host a pinned install was last known by: the network's word for it now, else the pin's hint.
fn host_of(state: &AppState, wan: &crate::backend::storage::wan_identity::WanIdentityStore, install_id: &str) -> String {
    if let Some(peer) = peer_on_network(state, install_id) {
        return peer.hostname;
    }
    let from_pins = wan.agent_instance_pins_list().unwrap_or_default().into_iter().find(|p| p.instance_id == install_id).map(|p| p.host_hint);
    from_pins.or_else(|| state.mstore.lan_pin_installs_list().unwrap_or_default().into_iter().find(|p| p.instance_id == install_id).map(|p| p.host_hint)).unwrap_or_default()
}

/// Every install pinned before pairing existed that is neither paired nor already forgotten and not the account's: what the person is asked about.
pub(crate) async fn list(state: &AppState) -> Vec<serde_json::Value> {
    let Some(wan) = wan(state) else { return Vec::new() };
    let now = now();
    let ends_at = wan.lan_gate_started_at(now).unwrap_or(now) + classify::GRACE_SECS;
    let mut out = Vec::new();
    for id in classify::pinned_installs(state, &wan) {
        if !wan.lan_legacy_has(&id).unwrap_or(false) || wan.lan_pairing_get(&id).ok().flatten().is_some() || wan.lan_pairing_revoked_get(&id).ok().flatten().is_some() {
            continue;
        }
        let c = classify::classify(state, &id).await;
        let word = match c.state {
            PeerState::Legacy => "legacy",
            PeerState::Unpaired => "unpaired",
            _ => continue,
        };
        out.push(json!({ "install_id": id, "host": host_of(state, &wan, &id), "agents": pinned_agents(state, &wan, &id), "state": word, "why": c.why, "ends_at": ends_at }));
    }
    out
}

/// A person id for a machine confirmed by hand as someone else's: it carries no claim of the peer's, so it is made from the install id alone.
fn hand_person_id(install_id: &str) -> String {
    let mut h = Sha256::new();
    h.update(b"agentmux-lan-hand-person-v1");
    h.update(install_id.as_bytes());
    format!("loc:{}", &hex::encode(h.finalize())[..32])
}

/// The person said "mine" or "someone else's" of a machine still `legacy`.
pub(crate) async fn confirm(state: &AppState, me: &Me, install_id: &str, relation: Relation) -> Response {
    let Some(wan) = wan(state) else { return no(StatusCode::SERVICE_UNAVAILABLE, "this machine has no identity store to keep a pairing in") };
    if classify::classify(state, install_id).await.state != PeerState::Legacy {
        return no(StatusCode::CONFLICT, "that machine is not waiting to be confirmed");
    }
    let now = now();
    let host = host_of(state, &wan, install_id);
    let (person_id, person_name) = if relation == Relation::Own {
        (me.person_id.clone(), me.name.clone())
    } else {
        match super::ops::id_before(&wan, me, install_id) {
            Ok(before) => (before.unwrap_or_else(|| hand_person_id(install_id)), host.clone()),
            Err(why) => return no(StatusCode::INTERNAL_SERVER_ERROR, &why),
        }
    };
    let pairing = Pairing {
        install_id: install_id.to_string(),
        public_key: String::new(),
        host_hint: host,
        person_id: person_id.clone(),
        person_name: person_name.clone(),
        nickname: String::new(),
        relation,
        made: Made::Hand,
        paired_at: now,
        last_seen_at: now,
        seal: String::new(),
    };
    if let Err(e) = wan.lan_pairing_put(&pairing) {
        return no(StatusCode::INTERNAL_SERVER_ERROR, &format!("the choice could not be kept: {e}"));
    }
    if relation == Relation::Other {
        let row = PersonRow { person_id: person_id.clone(), name: person_name, nickname: String::new(), sources: vec!["lan".to_string()], added_ms: 0 };
        if let Err(e) = state.work_store.people_person_upsert(&row, now * 1000) {
            tracing::warn!(error = %e, "lan pairing: the person could not be added to People");
        }
    }
    publish(state, install_id, &person_id, "paired", if relation == Relation::Own { "confirmed by hand as my own machine" } else { "confirmed by hand as another person's machine" });
    ok(json!({ "install_id": install_id }))
}

/// The person said "unpair" (or "forget") of a pinned machine that is not paired: it is `unpaired`, its pins kept and inert.
pub(crate) fn forget(state: &AppState, install_id: &str) -> Response {
    let Some(wan) = wan(state) else { return no(StatusCode::SERVICE_UNAVAILABLE, "this machine has no identity store to keep a pairing in") };
    if wan.lan_pairing_get(install_id).ok().flatten().is_some() {
        return no(StatusCode::CONFLICT, "that machine is paired: unpair it from its row");
    }
    if !classify::pinned_installs(state, &wan).iter().any(|p| p == install_id) {
        return no(StatusCode::NOT_FOUND, "no pin of this machine is bound to that one");
    }
    crate::server::lan_computers::end_list(state, install_id, "operator", "forgotten here");
    if let Err(e) = wan.lan_pairing_end(install_id, now(), "me") {
        return no(StatusCode::INTERNAL_SERVER_ERROR, &format!("the choice could not be kept: {e}"));
    }
    publish(state, install_id, "", "unpaired", "you unpaired it");
    ok(json!({ "install_id": install_id }))
}
