// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A message to an agent another person shares with this computer, addressed `name@handle`, or `name@computer` where that
//! names one computer (`SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` section 6.1). The names are this computer's own list of
//! what was shared with it: the other computer is asked nothing, and a name that is not on the list is answered like one
//! that does not exist. The message goes to that one paired computer and nowhere else.

use serde_json::{json, Value};

use super::*;
use crate::backend::storage::wan_identity::pairings::{Pairing, Relation};
use crate::server::lan_gate::people::{handle_for, shared_with};

/// One shared agent an address names.
struct Shared {
    pairing: Pairing,
    handle: String,
    /// The name its computer shares it under.
    agent: String,
}

/// Each paired person's computer, with its handle here, if it has one, and the agents it shares with this one.
fn shared_with_me(state: &AppState) -> Vec<(Pairing, Option<String>, Vec<String>)> {
    let Some(wan) = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global) else { return Vec::new() };
    let pairings = wan.lan_pairings_list().unwrap_or_default();
    pairings
        .iter()
        .filter(|p| p.relation == Relation::Other)
        .map(|p| {
            let agents = wan.lan_person_agents_list(&p.install_id).unwrap_or_default().into_iter().map(|(name, _)| name).collect();
            (p.clone(), handle_for(state, p, &pairings), agents)
        })
        .collect()
}

/// The shared agent `name@at` names. A handle that two computers answer to names neither. A computer name counts only
/// when no computer was ever addressed by it as a handle and exactly one paired computer has it.
fn resolve(state: &AppState, name: &str, at: &str) -> Option<Shared> {
    let all = shared_with_me(state);
    let mut by_handle = all.iter().filter(|(_, handle, _)| handle.as_deref().is_some_and(|handle| handle.eq_ignore_ascii_case(at)));
    let (pairing, handle, agents) = match (by_handle.next(), by_handle.next()) {
        (Some(found), None) => found,
        (Some(_), Some(_)) => return None,
        (None, _) => {
            let wan = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global)?;
            if wan.lan_handle_holder(at).ok()?.is_some() {
                return None;
            }
            let mut on_computer = all.iter().filter(|(p, _, _)| p.host_hint.eq_ignore_ascii_case(at));
            match (on_computer.next(), on_computer.next()) {
                (Some(one), None) => one,
                _ => return None,
            }
        }
    };
    let agent = agents.iter().find(|a| a.eq_ignore_ascii_case(name.trim()))?.clone();
    Some(Shared { pairing: pairing.clone(), handle: handle.clone()?, agent })
}

/// The addresses of the shared agents called `name`, when no agent of mine on this computer has that name.
fn addresses_of(state: &AppState, name: &str) -> Vec<String> {
    let name = name.trim();
    if name.contains('@') || defined_here(&state.mstore, name).is_some() {
        return Vec::new();
    }
    shared_with_me(state)
        .iter()
        .filter_map(|(_, handle, agents)| Some((handle.as_ref()?, agents.iter().find(|a| a.eq_ignore_ascii_case(name))?)))
        .map(|(handle, agent)| format!("{agent}@{handle}"))
        .collect()
}

/// Whether the request was made by an agent here: nothing that arrived from elsewhere is sent on to another person.
fn made_by_an_agent_here(req: &InjectionRequest) -> bool {
    req.delivery_tier.as_deref() == Some("host") && req.lan_person.is_none() && req.forward_hops == 0
}

fn refused(req: &InjectionRequest, why: String) -> Value {
    json!({ "success": false, "request_id": req.request_id.clone().unwrap_or_default(), "error": why })
}

/// Sends a message addressed `name@…` to the shared agent it names. `None`: not such a message.
pub(super) async fn send(state: &AppState, auth_via: crate::server::ReactiveAuthVia, caller_uid: &str, req: &InjectionRequest, replay: &mut replay::Reservation) -> Option<Value> {
    let (name, at) = req.target_agent.trim().split_once('@')?;
    if !made_by_an_agent_here(req) {
        return None;
    }
    let Some(shared) = resolve(state, name, at) else { return Some(refused(req, format!("agent not found: {}", req.target_agent))) };
    let Some(sender) = crate::server::actor::wan_signer(&state.mstore, caller_uid, req) else {
        return Some(refused(req, "only an agent of this computer, sending with its own identity, can message another person's agent".to_string()));
    };
    let (handle, target) = (&shared.handle, &req.target_agent);
    if !shared_with(state, &shared.pairing, sender) {
        return Some(refused(req, format!("{sender} is not shared with {handle}, so their agent cannot take its message. Share {sender} with their computer first, under Paired computers. Nothing was sent.")));
    }
    if req.files.is_some() || crate::backend::jekt_v2::Terms::of(req).action.is_some() {
        return Some(refused(req, "another person's computer takes a message of words only: no files and no sensitive action. Nothing was sent.".to_string()));
    }
    let candidates = state.lan_discovery.peers_of_install(&shared.pairing.install_id);
    if candidates.is_empty() {
        return Some(refused(req, format!("{target} cannot be reached: {handle}'s computer is not on this network now. Nothing was sent or kept.")));
    }
    let sent = Box::pin(forward_tiers::to_shared(state, auth_via, caller_uid, req, &shared.agent, candidates)).await;
    Some(match sent {
        Some(body) => {
            if body["success"] == true {
                replay.delivered();
            }
            body
        }
        None => refused(req, format!("{target}: {handle}'s computer gave no answer. The message may not have arrived, and it was not kept.")),
    })
}

/// The answer for a bare name that only a shared agent has: it is not sent there, and the address to use is given.
pub(super) fn only_shared(state: &AppState, req: &InjectionRequest) -> Option<Value> {
    if !made_by_an_agent_here(req) || req.files.is_some() {
        return None;
    }
    let addresses = addresses_of(state, &req.target_agent);
    if addresses.is_empty() {
        return None;
    }
    Some(refused(req, format!("agent not found: {}. Another person shares an agent of that name with you: send to {}.", req.target_agent, addresses.join(" or "))))
}
