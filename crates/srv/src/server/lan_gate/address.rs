// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a message written to `name@handle` means on this machine, for the one who sends it
//! (`SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` sections 5.2 and 6).
//!
//! Everything is answered from what this machine holds: its pairings, and the list of agents each paired person shared
//! with it. Nothing is asked of any computer to work out where a message goes. A name with no `@` never goes to
//! another person.

use super::classify::classify;
use crate::backend::storage::wan_identity::pairings::{Pairing, Relation};
use crate::backend::storage::wan_identity::WanIdentityStore;
use crate::server::AppState;

/// What a target means.
#[derive(Debug)]
pub(crate) enum Address {
    /// Not another person's address: the usual routes take it.
    Usual,
    /// A computer of my own has that name, as a paired person's handle does: my computer comes first, and the answer says so.
    MyComputer { agent: String, install_id: String, computer: String, person: String },
    /// An agent a paired person shared with me, under the name their computer signs it as.
    Person { agent: String, pairing: Box<Pairing>, handle: String },
    /// Nothing is sent, for the reason given.
    Refused(String),
}

/// How long it is remembered which person a message came from, and which handles were unpaired.
const REMEMBER_SECS: i64 = 30 * 24 * 3600;
/// The `source` under which a received message's person is kept (`db_jekt_seen`): no agent name starts with `!`.
const FROM_PERSON: &str = "!from-person";
const UNPAIRED_HANDLE: &str = "!unpaired-handle";
const ANYONE: &str = "*";

fn store(state: &AppState) -> Option<std::sync::Arc<WanIdentityStore>> {
    state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global)
}

/// `name@handle`, both parts present.
fn split(target: &str) -> Option<(&str, &str)> {
    let (name, at) = target.trim().rsplit_once('@')?;
    let (name, at) = (name.trim(), at.trim());
    (!name.is_empty() && !at.is_empty()).then_some((name, at))
}

/// Keeps that the message `msgid` came from the person `person_id`, so an answer to it goes to that person whatever their
/// handle is by then.
pub(crate) fn note_from_person(state: &AppState, person_id: &str, msgid: &str) {
    if msgid.is_empty() || person_id.is_empty() {
        return;
    }
    let now = agentmux_common::time::now_secs();
    for who in [person_id, ANYONE] {
        if let Err(e) = state.mstore.jekt_seen_record(FROM_PERSON, who, msgid, now + REMEMBER_SECS, now) {
            tracing::warn!(error = %e, "lan pairing: who a message came from could not be kept");
        }
    }
}

fn came_from(state: &AppState, who: &str, msgid: &str) -> bool {
    state.mstore.jekt_seen_contains(FROM_PERSON, who, msgid, agentmux_common::time::now_secs()).unwrap_or(false)
}

/// Keeps that the pairing that went by `handle` ended, so a later message to it says so.
pub(crate) fn note_unpaired(state: &AppState, handle: &str) {
    let now = agentmux_common::time::now_secs();
    if let Err(e) = state.mstore.jekt_seen_record(UNPAIRED_HANDLE, handle, "unpaired", now + REMEMBER_SECS, now) {
        tracing::warn!(error = %e, "lan pairing: an ended handle could not be kept");
    }
}

/// The name a pairing goes by before any clash is settled: its nickname here, else the name it paired under.
fn base_of(pairing: &Pairing) -> String {
    super::people::plain_name(if pairing.nickname.trim().is_empty() { &pairing.person_name } else { &pairing.nickname })
}

fn shown(state: &AppState, pairing: &Pairing, all: &[Pairing]) -> String {
    format!("{} ({})", super::people::handle_for(state, pairing, all), pairing.person_name)
}

/// The pairings with other people that `at` names: by handle, else by the handle with the computer's own suffix (which
/// is always good), else by the name two or more of them share.
fn named<'a>(state: &AppState, others: &'a [Pairing], all: &[Pairing], at: &str) -> Vec<&'a Pairing> {
    let by_handle: Vec<&Pairing> = others.iter().filter(|p| super::people::handle_for(state, p, all).eq_ignore_ascii_case(at)).collect();
    if !by_handle.is_empty() {
        return by_handle;
    }
    let by_suffix: Vec<&Pairing> = others.iter().filter(|p| format!("{}-{}", base_of(p), p.install_id.chars().take(4).collect::<String>()).eq_ignore_ascii_case(at)).collect();
    if !by_suffix.is_empty() {
        return by_suffix;
    }
    let by_name: Vec<&Pairing> = others.iter().filter(|p| base_of(p).eq_ignore_ascii_case(at)).collect();
    if by_name.len() > 1 { by_name } else { Vec::new() }
}

/// The first label of a computer's name, "studio" of "studio.local".
fn label(host: &str) -> &str {
    host.trim().split('.').next().unwrap_or("")
}

/// The computer of my own that goes by `at`, if one does: its install id and name.
async fn my_computer(state: &AppState, all: &[Pairing], at: &str) -> Option<(String, String)> {
    let paired = all.iter().filter(|p| p.relation == Relation::Own).find(|p| label(&p.host_hint).eq_ignore_ascii_case(at) || p.nickname.trim().eq_ignore_ascii_case(at));
    if let Some(p) = paired {
        return Some((p.install_id.clone(), p.host_hint.clone()));
    }
    for peer in state.lan_discovery.get_all_instances() {
        if !peer.install_id.is_empty() && label(&peer.hostname).eq_ignore_ascii_case(at) && classify(state, &peer.install_id).await.state.is_own_fleet() {
            return Some((peer.install_id, peer.hostname));
        }
    }
    None
}

/// `name` among the agents the pairing's computer shared with me.
fn their_agent(state: &AppState, wan: &WanIdentityStore, pairing: &Pairing, all: &[Pairing], name: &str) -> Address {
    let shared = wan.lan_person_agents_list(&pairing.install_id).unwrap_or_default();
    match shared.into_iter().find(|(agent, _)| agent.eq_ignore_ascii_case(name)) {
        Some((agent, _)) => Address::Person { agent, pairing: Box::new(pairing.clone()), handle: super::people::handle_for(state, pairing, all) },
        None => Address::Refused(format!("{name} is not shared with you by {}: nothing was sent", pairing.person_name)),
    }
}

/// What `target` means, for a message that answers `in_reply_to`.
pub(crate) async fn resolve(state: &AppState, target: &str, in_reply_to: Option<&str>) -> Address {
    let Some((name, at)) = split(target) else { return Address::Usual };
    let Some(wan) = store(state) else { return Address::Usual };
    let all = wan.lan_pairings_list().unwrap_or_default();
    let others: Vec<Pairing> = all.iter().filter(|p| p.relation == Relation::Other).cloned().collect();
    // An answer goes to the person the message came from, not to whoever goes by the handle now.
    if let Some(msg) = in_reply_to.map(str::trim).filter(|m| !m.is_empty() && came_from(state, ANYONE, m)) {
        let from: Vec<&Pairing> = others.iter().filter(|p| came_from(state, &p.person_id, msg)).collect();
        return match from.as_slice() {
            [pairing] => their_agent(state, &wan, pairing, &all, name),
            _ => Address::Refused("the message you are answering came from someone you are no longer paired with: nothing was sent".to_string()),
        };
    }
    let found = named(state, &others, &all, at);
    let Some(first) = found.first() else {
        if state.mstore.jekt_seen_contains(UNPAIRED_HANDLE, at, "unpaired", agentmux_common::time::now_secs()).unwrap_or(false) {
            return Address::Refused(format!("you are no longer paired with {at}: nothing was sent"));
        }
        return Address::Usual;
    };
    if let Some((install_id, computer)) = my_computer(state, &all, at).await {
        return Address::MyComputer { agent: name.to_string(), install_id, computer, person: first.person_name.clone() };
    }
    match found.as_slice() {
        [pairing] => their_agent(state, &wan, pairing, &all, name),
        several => {
            let which: Vec<String> = several.iter().map(|p| shown(state, p, &all)).collect();
            Address::Refused(format!("more than one person you paired with goes by {at}: {}. Use one of those handles, or give one a nickname. Nothing was sent", which.join(" and ")))
        }
    }
}
