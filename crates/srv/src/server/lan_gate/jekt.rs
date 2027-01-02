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
use crate::backend::storage::StoreError;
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
    if may_message(state, &person.id, &req.target_agent).unwrap_or(false) { Ok(()) } else { Err(refusal("", NOT_PAIRED)) }
}

/// Whether the other person `person_id` is paired here and `target`, one of my agents, is shared with them; an error when that
/// cannot be read now.
pub(crate) fn may_message(state: &AppState, person_id: &str, target: &str) -> Result<bool, StoreError> {
    let Some(wan) = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global) else { return Ok(false) };
    for pairing in wan.lan_pairings_list()?.iter().filter(|p| p.relation == Relation::Other && p.person_id == person_id) {
        if super::people::try_shared_with(state, pairing, target)? {
            return Ok(true);
        }
    }
    Ok(false)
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

/// What another person is answered about a message of theirs: our agent by the name they wrote, and no id of this computer's.
/// Every answer passes here once, so it holds for each refusal there is. A pane is not named, and an error that still
/// holds an id of something else here says only that the message was not taken.
pub(crate) fn for_another_person(req: &InjectionRequest, answer: &mut Value) {
    if !req.person_other() {
        return;
    }
    let written = req.target_for_sender();
    if written != req.target_agent {
        name_instead(answer, &req.target_agent, written);
    }
    let Some(fields) = answer.as_object_mut() else { return };
    // Kept as a fixed word: a sender's AgentMux calls a success that names no pane "queued at the cloud relay".
    if let Some(pane) = fields.get_mut("block_id") {
        *pane = THEIR_PANE.into();
    }
    let asked = req.request_id.as_deref().unwrap_or_default();
    if fields.get("error").and_then(Value::as_str).is_some_and(|error| holds_an_id(&if asked.is_empty() { error.to_string() } else { error.replace(asked, " ") })) {
        fields.insert("error".into(), format!("agent {written} could not take the message").into());
    }
}

/// What another person is told in place of the id of the pane that took their message.
const THEIR_PANE: &str = "their-pane";

/// Every `id` in the strings of `value` replaced by `written`.
fn name_instead(value: &mut Value, id: &str, written: &str) {
    match value {
        Value::String(text) if text.contains(id) => *text = text.replace(id, written),
        Value::Array(items) => items.iter_mut().for_each(|item| name_instead(item, id, written)),
        Value::Object(fields) => fields.values_mut().for_each(|field| name_instead(field, id, written)),
        _ => {}
    }
}

/// Whether `text` holds something shaped like the ids agents and panes go by.
fn holds_an_id(text: &str) -> bool {
    text.split(|c: char| !(c.is_ascii_hexdigit() || c == '-')).any(|word| word.len() == 36 && uuid::Uuid::parse_str(word).is_ok())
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
    // Who it came from, kept with the delivery so that acting on it later can look the sender up again.
    let verified = req.lan_verified == Some(true);
    if let (Some(install), Some(agent)) = (&install, &claimed) {
        req.sender_proof = Some(Box::new(crate::server::jekt_standing::lan_proof(state, install, None, agent, verified)));
    }
    if classified.state != PeerState::PairedPerson {
        return Ok(());
    }
    // Another person's agent. It must have signed, as an agent of the very install that sent the request, and the agent it
    // writes to must be one shared with that person.
    let Some(pairing) = classified.pairing else { return Err(refusal(id, NOT_PAIRED)) };
    // TRUST-5: On the local network, a message from an agent of a person you paired with is refused unless that agent signed it.
    if req.lan_verified != Some(true) || signer_install.as_deref() != Some(id) {
        return Err(refusal(id, "another person's message must be signed by one of its own agents"));
    }
    if !super::people::shared_with(state, &pairing, &req.target_agent) {
        return Err(refusal(id, "that agent is not shared with you"));
    }
    let person = super::people::person_of(state, &pairing);
    req.sender_proof = claimed.as_deref().map(|agent| Box::new(crate::server::jekt_standing::lan_proof(state, id, Some(person.id.clone()), agent, true)));
    super::address::note_from_person(state, &person.id, &person.handle, req.request_id.as_deref().unwrap_or(""));
    // Shown as `name@handle`, never by the bare name, so it cannot be taken for an agent of mine with the same name.
    req.source_agent = claimed.map(|name| format!("{name}@{}", person.handle));
    // TRUST-4: A message from another person's agent is never labelled as coming from one of your own.
    req.lan_person = Some(person);
    // Nothing that needs my own fleet's proof reads this as proof: the label is `person-verified` and the tier is capped.
    req.lan_verified = None;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::message_origin::OriginRelation;
    use crate::backend::reactive::types::LanPerson;

    #[test]
    fn an_error_holding_any_other_id_of_this_computer_says_only_that_the_message_was_not_taken() {
        let person = LanPerson { id: "loc:person".into(), name: "Bea".into(), handle: "bea".into(), relation: OriginRelation::Other, paired: true };
        let (mine, pane, other, asked) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4(), uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
        let req = InjectionRequest { target_agent: mine.to_string(), marker_target: Some("bo".into()), lan_person: Some(person), request_id: Some(asked.to_string()), ..Default::default() };
        let told = |error: String| {
            let mut answer = json!({ "success": false, "request_id": asked.to_string(), "block_id": pane.to_string(), "error": error });
            for_another_person(&req, &mut answer);
            assert_eq!(answer["block_id"], THEIR_PANE, "a pane took it, and theirs is not to know which: {answer}");
            answer["error"].as_str().unwrap().to_string()
        };
        assert_eq!(told(format!("identity mismatch: block {pane} resolved for uid '{mine}' but its own uid is '{other}'")), "agent bo could not take the message");
        assert_eq!(told(format!("agent {mine} is not running")), "agent bo is not running");
        assert_eq!(told(format!("message {asked} expired")), format!("message {asked} expired"), "their own id is theirs to see");
    }
}
