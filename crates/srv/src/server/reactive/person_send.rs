// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A send to `name@handle`: an agent of a person this machine is paired with, on that person's computer
//! (`SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` section 6.1). It goes to that pairing's install and nowhere else: never to an
//! agent of the bare name here or on the network, never to the relay, and it is not kept to be sent later.
//!
//! Both agents must be shared: theirs with this machine, and the sender with them, so that each person chose which of their
//! agents talk and the answer has a way back. Everything that can be known here is said before anything leaves.
//!
//! Nothing that person or their computer writes is said as AgentMux's own words: they are called by their handle, and
//! what their computer answers is replaced by [`own_answer`] before anything reads it.

use super::{flow_notes, forward_inject_to_peer, lan_v2, replay, EchoTrust, ForwardOutcome, ForwardPeer};
use crate::backend::message_flow::MessageFlowVia;
use crate::backend::reactive::types::InjectionRequest;
use crate::backend::storage::wan_identity::pairings::{Pairing, Relation};
use crate::server::lan_gate::people;
use crate::server::AppState;

/// The forward kind of a send to another person's computer (`envelope_send::is_lan_forward_kind` knows it).
pub(super) const KIND: &str = "lan-person";

/// What the sender is told in place of `theirs`, the answer of another person's computer. They choose every byte of it and
/// a tool's answer carries no TRUST mark, so this reads only yes-or-no facts and reason codes on our own list, and writes
/// the rest itself, under our own message id. The sender's echo is made from this too.
pub(super) fn own_answer(req: &InjectionRequest, theirs: &serde_json::Value) -> serde_json::Value {
    let yes = |key: &str| theirs.get(key).and_then(|v| v.as_bool()) == Some(true);
    let request_id = req.request_id.clone().unwrap_or_default();
    if yes("held") {
        return serde_json::json!({ "success": false, "held": true, "held_reason": "their_computer", "request_id": request_id });
    }
    let reason = theirs.get("refused_reason").and_then(|v| v.as_str());
    if reason.is_some() || yes("refused") {
        let (code, why) = match reason {
            Some("not_paired") => ("not_paired", "their computer doesn't take it for that agent: check that you both still share these agents"),
            Some("not_running_here") => ("not_running_here", "that agent isn't running on their computer"),
            _ => ("refused_by_peer", "their computer refused it"),
        };
        return serde_json::json!({ "success": false, "refused": true, "refused_reason": code, "request_id": request_id, "error": why });
    }
    if yes("success") {
        // `block_id` only says it was written to an agent; theirs is not passed on. Another person's is never above `coord`.
        return serde_json::json!({ "success": true, "request_id": request_id, "block_id": "their-computer", "deferred": yes("deferred"), "effective_tier": "coord", "requires_stop": false });
    }
    serde_json::json!({ "success": false, "request_id": request_id })
}

/// `(name, handle)` when `target` is written as another person's agent.
pub(super) fn address(target: &str) -> Option<(&str, &str)> {
    let (name, handle) = target.trim().rsplit_once('@')?;
    (!name.is_empty() && !handle.is_empty()).then_some((name, handle))
}

/// Where a `name@handle` send goes: the pairing, the person's handle, and the name their computer knows the agent by.
struct Route {
    pairing: Pairing,
    person: String,
    agent: String,
}

/// The route for `name@handle` from `sender`, or the sentence to refuse with. Whether the sender is shared is asked before
/// anything about the other agent, and no sentence says whether an agent that is not shared exists.
fn route(state: &AppState, sender: &str, name: &str, handle: &str) -> Result<Route, String> {
    let Some(wan) = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global) else {
        return Err("this computer has no identity store, so it is paired with nobody".to_string());
    };
    let Ok(pairings) = wan.lan_pairings_list() else { return Err("the pairings could not be read".to_string()) };
    let mut matches = pairings.iter().filter(|p| p.relation == Relation::Other && people::handle_for(state, p, &pairings).eq_ignore_ascii_case(handle));
    let Some(pairing) = matches.next() else {
        return Err(format!("nobody is paired with this computer as @{handle}: Pairing lists the people who are, and what they share. An agent on a computer of your own is reached by its plain name, {name}"));
    };
    if matches.next().is_some() {
        return Err(format!("two paired computers answer to @{handle}: give one of them a different nickname in Pairing"));
    }
    // Their name is their own free text: the handle is what this computer made of it.
    let person = people::handle_for(state, pairing, &pairings);
    if !people::shared_with(state, pairing, sender) {
        return Err(format!("{sender} isn't shared with {person}; share it to message their agents"));
    }
    let wanted = agentmux_common::slug::agent_route_name(name);
    let agent = wan
        .lan_person_agents_list(&pairing.install_id)
        .unwrap_or_default()
        .into_iter()
        .map(|(shared, _)| agentmux_common::slug::agent_route_name(&shared))
        .find(|shared| shared.eq_ignore_ascii_case(&wanted));
    let Some(agent) = agent else { return Err(format!("{person} isn't sharing an agent called {name} with you")) };
    Ok(Route { pairing: pairing.clone(), person, agent })
}

/// What another person's computer does not take, said here.
fn not_taken(req: &InjectionRequest) -> Option<&'static str> {
    let terms = crate::backend::jekt_v2::Terms::of(req);
    if req.files.is_some() {
        Some("files aren't sent to another person's agent")
    } else if terms.action.is_some() || crate::server::jekt_terms::asks_for_action(req) {
        Some("a sensitive action isn't asked of another person's agent")
    } else if crate::backend::quiet_remote::is_quiet_note(&req.message) {
        Some("a quiet note isn't sent to another person's agent")
    } else if req.priority.as_deref() == Some("urgent") {
        Some("another person's computer takes no urgent message: send it without urgent")
    } else {
        None
    }
}

/// The request as it leaves: addressed by the bare name, and signed for that name by the sender's key, which is what the
/// other computer checks. What was signed for `name@handle` is dropped, and so is this machine's UID for the sender.
/// `None` when this machine cannot sign for the sender.
fn to_wire(state: &AppState, caller_uid: &str, req: &InjectionRequest, agent: &str, peer_url: &str) -> Option<InjectionRequest> {
    let mut wire = req.clone();
    wire.target_agent = agent.to_string();
    wire.forward_hops = req.forward_hops.saturating_add(1);
    wire.ts_secs = None;
    wire.jekt_sig = None;
    wire.lan_sig = None;
    wire.lan_sig_v2 = None;
    wire.channel_sig = None;
    wire.channel_sig_v2 = None;
    wire.source_channel = None;
    wire.source_uid = None;
    let mut wire = lan_v2::sign_and_log(&state.mstore, caller_uid, wire, peer_url);
    wire.lan_sig_v2 = None;
    wire.source_uid = None;
    wire.lan_sig.is_some().then_some(wire)
}

/// The answer when nothing left this computer.
fn refused(req: &InjectionRequest, why: &str) -> serde_json::Value {
    crate::server::jekt_files::settle(req, false);
    serde_json::json!({ "success": false, "refused": true, "request_id": req.request_id, "error": format!("{why}. Nothing was sent.") })
}

/// The answer when it was sent and nothing says it arrived.
fn failed(req: &InjectionRequest, why: String) -> serde_json::Value {
    crate::server::jekt_files::settle(req, false);
    serde_json::json!({ "success": false, "request_id": req.request_id, "error": why })
}

/// Send `req`, addressed `name@handle`, to that person's computer. Always answers: no other tier is tried for it.
pub(super) async fn send(state: &AppState, caller_uid: &str, req: &InjectionRequest, replay: &mut replay::Reservation, name: &str, handle: &str) -> serde_json::Value {
    let answer = deliver_to_person(state, caller_uid, req, name, handle).await;
    if answer.get("success").and_then(|v| v.as_bool()) == Some(true) {
        replay.delivered();
    }
    flow_notes::note(state, req, MessageFlowVia::Lan, flow_notes::answer_outcome(&answer), None);
    answer
}

async fn deliver_to_person(state: &AppState, caller_uid: &str, req: &InjectionRequest, name: &str, handle: &str) -> serde_json::Value {
    let Some(sender) = req.source_agent.as_deref().filter(|s| !s.is_empty()) else {
        return refused(req, "only an agent of this computer can message another person's agent");
    };
    let route = match route(state, sender, name, handle) {
        Ok(route) => route,
        Err(why) => return refused(req, &why),
    };
    if let Some(why) = not_taken(req) {
        return refused(req, why);
    }
    let person = &route.person;
    let candidates = state.lan_discovery.peers_of_install(&route.pairing.install_id);
    let Some((first_url, _)) = candidates.first() else {
        return refused(req, &format!("{person}'s computer isn't on the network now, and the message isn't kept: send it again when it is back"));
    };
    let Some(wire) = to_wire(state, caller_uid, req, &route.agent, first_url) else {
        return refused(req, &format!("this computer could not sign for {sender}, so {person}'s computer would not take it"));
    };
    let mut unanswered = false;
    for (url, key) in &candidates {
        let peer = ForwardPeer {
            url,
            auth_key: key,
            kind: KIND,
            channel: None,
            trust: EchoTrust { delivery_tier: "lan", sig_verified: None, reagent_verified: None, lan_verified: req.lan_verified, channel_verified: req.channel_verified },
        };
        match forward_inject_to_peer(state, req, &wire, peer).await {
            ForwardOutcome::Delivered(mut body) | ForwardOutcome::Refused(mut body) => {
                if crate::backend::jekt_v2::Terms::of(req).quote_of.is_some() {
                    body["quote_left_off"] = serde_json::Value::Bool(true); // it goes as version 1, which carries no quote
                }
                return body;
            }
            ForwardOutcome::Stale => {}
            ForwardOutcome::NoAnswer | ForwardOutcome::Inconclusive => unanswered = true,
        }
    }
    if unanswered {
        failed(req, format!("{person}'s computer gave no answer that says the message arrived: it may or may not have. It isn't kept to send again."))
    } else {
        failed(req, format!("{person}'s computer didn't take the message. Check that you both still share these agents, then send it again."))
    }
}

#[cfg(test)]
#[path = "../tests/reactive/person_send_tests.rs"]
mod tests;
