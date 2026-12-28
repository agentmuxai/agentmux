// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The gate on a jekt that arrives by a LAN route (`SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` sections 5.2 and 6.3).
//!
//! [`early`] runs before anything is looked up: a request whose envelope proves an unpaired install is refused at once, so
//! a stranger cannot make this machine ask its peers for keys. [`late`] runs after the signature check, when the agent
//! that signed is known, and decides on the install behind it: unpaired is refused and counted, my own fleet is
//! unchanged, and another person's agents arrive as `person-verified`, for the agents shared with them only.

use serde_json::{json, Value};

use super::classify::{classify, Classified};
use crate::backend::lan::gate::{verdict, PeerState, Surface, Verdict, NOT_PAIRED};
use crate::backend::reactive::types::{InjectionRequest, LanOrigin};
use crate::backend::storage::wan_identity::pairings::Relation;
use crate::server::AppState;
use crate::server::ReactiveAuthVia;

/// The answer to a refused jekt: the reason the sender's Swarm can show.
fn refusal(install_id: &str, reason: &str) -> Value {
    super::refusals::note(install_id, reason);
    json!({ "success": false, "error": reason, "reason": "not_paired" })
}

fn by_lan(auth_via: ReactiveAuthVia, req: &InjectionRequest) -> bool {
    auth_via == ReactiveAuthVia::LanKey && req.delivery_tier.as_deref() == Some("lan")
}

fn why(classified: &Classified) -> String {
    if classified.why.is_empty() { NOT_PAIRED.to_string() } else { format!("{NOT_PAIRED}: {}", classified.why) }
}

/// Before any signature or key is looked up: a request that proved an unpaired install is refused.
pub(crate) async fn early(state: &AppState, auth_via: ReactiveAuthVia, req: &InjectionRequest) -> Result<(), Value> {
    if !by_lan(auth_via, req) {
        return Ok(());
    }
    if let LanOrigin::Install(id) = &req.lan_origin {
        let classified = classify(state, id).await;
        if classified.state == PeerState::Unpaired {
            return Err(refusal(id, &why(&classified)));
        }
    }
    Ok(())
}

/// Whether a message that passed [`late`] may still be delivered. Another person's can wait after it (its turn in a
/// conversation, its files): the pairing it came by, and what is shared over it, must still stand.
pub(crate) fn still_stands(state: &AppState, req: &InjectionRequest) -> Result<(), Value> {
    let Some(person) = req.lan_person.as_ref().filter(|p| p.is_other()) else { return Ok(()) };
    let wan = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global);
    let pairings = wan.and_then(|w| w.lan_pairings_list().ok()).unwrap_or_default();
    let stands = pairings.iter().any(|p| p.relation == Relation::Other && p.person_id == person.id && super::people::shared_with(state, p, &req.target_agent));
    if stands { Ok(()) } else { Err(refusal("", NOT_PAIRED)) }
}

/// Another person's message goes to the very agent the share covers. Delivery reads a name from the running panes, where it
/// can mean another agent than the share's, so once there is one definition the message is addressed by its id, and the name
/// the sender wrote is kept for the marker. An agent that is not running under that id is not running.
pub(crate) fn address_shared(state: &AppState, req: &mut InjectionRequest) {
    if !req.person_other() {
        return;
    }
    if let super::people::Meant::One(def) = super::people::meant(state, &req.target_agent) {
        *req = req.addressed_by_uid(&def.id);
    }
}

/// Which surface a jekt is, from what it is.
fn surface_of(req: &InjectionRequest) -> Surface {
    let sender = req.source_agent.as_deref().unwrap_or("");
    if req.files.as_ref().is_some_and(|f| !f.is_empty()) {
        Surface::Files
    } else if crate::backend::quiet_remote::is_quiet_note(&req.message) {
        Surface::QuietNote
    } else if sender.starts_with("swarm-") {
        Surface::Broadcast
    } else if req.priority.as_deref() == Some("urgent") {
        Surface::UrgentAsk
    } else {
        Surface::Jekt
    }
}

/// After the signature check: decide on the install behind the jekt, and mark another person's.
pub(crate) async fn late(state: &AppState, auth_via: ReactiveAuthVia, req: &mut InjectionRequest) -> Result<(), Value> {
    if !by_lan(auth_via, req) {
        return Ok(());
    }
    let claimed = req.source_agent.clone().filter(|s| !s.is_empty());
    // The install: the envelope's, else (only for a jekt whose signature verified) the install behind the agent that signed it.
    let mut install = match &req.lan_origin {
        LanOrigin::Install(id) => Some(id.clone()),
        _ => None,
    };
    let signer_install = match (&claimed, req.lan_verified) {
        (Some(agent), Some(true)) => super::origin::person_signer(state, install.as_deref(), agent).or_else(|| super::origin::install_of_verified_agent(state, agent)),
        _ => None,
    };
    if install.is_none() {
        install = signer_install.clone();
    }
    let classified = match &install {
        Some(id) => classify(state, id).await,
        // Nothing proved an install. Only a host from before envelopes, within its grace, is covered, as the layer told it apart.
        None if req.lan_origin == LanOrigin::OldHost => Classified { state: PeerState::Legacy, why: String::new(), pairing: None },
        None => {
            let reason = match &req.lan_origin {
                LanOrigin::Refused(why) => format!("{NOT_PAIRED}: {why}"),
                _ => NOT_PAIRED.to_string(),
            };
            return Err(refusal("", &reason));
        }
    };
    let id = install.as_deref().unwrap_or("");
    let surface = surface_of(req);
    if let Verdict::Refuse(reason) = verdict(classified.state, surface) {
        return Err(refusal(id, &if classified.state == PeerState::Unpaired { why(&classified) } else { reason.to_string() }));
    }
    if classified.state != PeerState::PairedPerson {
        return Ok(());
    }
    // Another person's agent. It must have signed, as an agent of the very install that sent the request, and the agent it
    // writes to must be one shared with that person.
    let Some(pairing) = classified.pairing else { return Err(refusal(id, NOT_PAIRED)) };
    if req.lan_verified != Some(true) || signer_install.as_deref() != Some(id) {
        return Err(refusal(id, "another person's message must be signed by one of its own agents"));
    }
    if !super::people::shared_with(state, &pairing, &req.target_agent) {
        return Err(refusal(id, "that agent is not shared with you"));
    }
    let person = super::people::person_of(state, &pairing);
    super::address::note_from_person(state, &person.id, &person.handle, req.request_id.as_deref().unwrap_or(""));
    // Shown as `name@handle`, never by the bare name, so it cannot be taken for an agent of mine with the same name.
    req.source_agent = claimed.map(|name| format!("{name}@{}", person.handle));
    req.lan_person = Some(person);
    // Nothing that needs my own fleet's proof reads this as proof: the label is `person-verified` and the tier is capped.
    req.lan_verified = None;
    Ok(())
}
