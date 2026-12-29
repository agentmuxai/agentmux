// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a message written to `name@handle` means on this machine, for the one who sends it
//! (`SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` sections 5.2 and 6).
//!
//! Everything is answered from what this machine holds: its pairings, the names its own computers last had, and the
//! list of agents each paired person shared with it. Nothing is asked of any computer to work out where a message goes.
//! A name with no `@` never goes to another person, and nothing is sent when any of that cannot be read.

use super::classify::classify;
use crate::backend::storage::wan_identity::pairings::{Pairing, Relation};
use crate::backend::storage::wan_identity::WanIdentityStore;
use crate::backend::storage::StoreError;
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

/// `who`'s message as it was shown under `handle`.
fn shown_as(who: &str, handle: &str) -> String {
    format!("{who}|{handle}")
}

/// Keeps that the message `msgid` came from the person `person_id` and was shown under `handle`, so an answer to it goes
/// to that person whatever their handle is by then. The id is the sender's word, so it alone decides nothing: the answer
/// must be addressed to the handle shown, or to the one they go by now.
pub(crate) fn note_from_person(state: &AppState, person_id: &str, handle: &str, msgid: &str) {
    if msgid.is_empty() || person_id.is_empty() {
        return;
    }
    let now = agentmux_common::time::now_secs();
    for who in [person_id.to_string(), shown_as(person_id, handle), shown_as(ANYONE, handle)] {
        if let Err(e) = state.mstore.jekt_seen_record(FROM_PERSON, &who, msgid, now + REMEMBER_SECS, now) {
            tracing::warn!(error = %e, "lan pairing: who a message came from could not be kept");
        }
    }
}

fn came_from(state: &AppState, who: &str, msgid: &str) -> Result<bool, StoreError> {
    state.mstore.jekt_seen_contains(FROM_PERSON, who, msgid, agentmux_common::time::now_secs())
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

/// The computer of my own that goes by `at`, if one does: its install id and name. One that is off is still mine.
async fn my_computer(state: &AppState, wan: &WanIdentityStore, all: &[Pairing], at: &str) -> Result<Option<(String, String)>, StoreError> {
    let paired = all.iter().filter(|p| p.relation == Relation::Own).find(|p| label(&p.host_hint).eq_ignore_ascii_case(at) || p.nickname.trim().eq_ignore_ascii_case(at));
    if let Some(p) = paired {
        return Ok(Some((p.install_id.clone(), p.host_hint.clone())));
    }
    for peer in state.lan_discovery.get_all_instances() {
        if !peer.install_id.is_empty() && label(&peer.hostname).eq_ignore_ascii_case(at) && classify(state, &peer.install_id).await.state.is_own_fleet() {
            return Ok(Some((peer.install_id, peer.hostname)));
        }
    }
    was_my_computer(state, wan, all, at)
}

/// [`my_computer`] for one that is not on the network now: the name it last had as a computer of mine, else the name a
/// pin of this machine has for an install my account has listed. One revoked, or paired as another person's since, is
/// no longer mine.
fn was_my_computer(state: &AppState, wan: &WanIdentityStore, all: &[Pairing], at: &str) -> Result<Option<(String, String)>, StoreError> {
    let mut known = wan.lan_own_names_list()?;
    for pin in state.mstore.lan_pin_installs_list()? {
        if wan.lan_live_at(&pin.instance_id)?.is_some() {
            known.push((pin.instance_id, pin.host_hint));
        }
    }
    for (install_id, host) in known {
        if !label(&host).eq_ignore_ascii_case(at) || all.iter().any(|p| p.relation == Relation::Other && p.install_id == install_id) {
            continue;
        }
        if !wan.known_instance_get(&install_id)?.is_some_and(|k| k.revoked_at.is_some()) {
            return Ok(Some((install_id, host)));
        }
    }
    Ok(None)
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
    read_address(state, &wan, name, at, in_reply_to).await.unwrap_or_else(|(what, e)| {
        tracing::warn!(error = %e, "lan pairing: {what} could not be read to work out where a message goes");
        Address::Refused(format!("{what} cannot be read, so it is not known who {name}@{at} is: nothing was sent"))
    })
}

/// [`resolve`], or what could not be read.
async fn read_address(state: &AppState, wan: &WanIdentityStore, name: &str, at: &str, in_reply_to: Option<&str>) -> Result<Address, (&'static str, StoreError)> {
    // Handles are lower case: whatever case it was typed in, it is looked up as one.
    let lowered = at.to_ascii_lowercase();
    let at = lowered.as_str();
    let all = wan.lan_pairings_list().map_err(|e| ("your pairings", e))?;
    let others: Vec<Pairing> = all.iter().filter(|p| p.relation == Relation::Other).cloned().collect();
    // An answer goes to the person the message came from, not to whoever goes by the handle now.
    if let Some(msg) = in_reply_to.map(str::trim).filter(|m| !m.is_empty()) {
        if let Some(address) = answer_to_person(state, wan, &others, &all, name, at, msg).await.map_err(|e| ("who you are answering", e))? {
            return Ok(address);
        }
    }
    let found = named(state, &others, &all, at);
    let Some(first) = found.first() else {
        let unpaired = state.mstore.jekt_seen_contains(UNPAIRED_HANDLE, at, "unpaired", agentmux_common::time::now_secs()).map_err(|e| ("your pairings", e))?;
        if unpaired {
            return Ok(Address::Refused(format!("you are no longer paired with {at}: nothing was sent")));
        }
        return not_by_handle(state, wan, &others, &all, name, at).await.map_err(|e| ("your computers", e));
    };
    if label(&state.hostname).eq_ignore_ascii_case(at) {
        return Ok(Address::Refused(format!("{at} is the name of this computer: write to {name} without it. Nothing was sent")));
    }
    if let Some((install_id, computer)) = my_computer(state, wan, &all, at).await.map_err(|e| ("your computers", e))? {
        return Ok(Address::MyComputer { agent: name.to_string(), install_id, computer, person: first.person_name.clone() });
    }
    Ok(match found.as_slice() {
        [pairing] => their_agent(state, wan, pairing, &all, name),
        several => {
            let which: Vec<String> = several.iter().map(|p| shown(state, p, &all)).collect();
            Address::Refused(format!("more than one person you paired with goes by {at}: {}. Use one of those handles, or give one a nickname. Nothing was sent", which.join(" and ")))
        }
    })
}

/// What `name@at` means when no one goes by `at`: the usual routes take it, unless `at` is a paired person's name as it
/// is written (with its spaces, or without the suffix their handle has), which is answered with the address that works. A
/// name of this computer or of one of mine is not read as a person's.
async fn not_by_handle(state: &AppState, wan: &WanIdentityStore, others: &[Pairing], all: &[Pairing], name: &str, at: &str) -> Result<Address, StoreError> {
    let meant: Vec<&Pairing> = others
        .iter()
        .filter(|p| [base_of(p).as_str(), p.nickname.trim(), p.person_name.trim()].iter().any(|n| !n.is_empty() && n.eq_ignore_ascii_case(at)))
        .collect();
    if meant.is_empty() || label(&state.hostname).eq_ignore_ascii_case(at) || my_computer(state, wan, all, at).await?.is_some() {
        return Ok(Address::Usual);
    }
    let write: Vec<String> = meant.iter().map(|p| format!("{name}@{}", super::people::handle_for(state, p, all))).collect();
    Ok(Address::Refused(format!("{at} is not the address of a person you paired with: write {}. Nothing was sent", write.join(" or "))))
}

/// Why an answer to `pairing`'s person is not sent when `at` is also the name of this computer or of a computer of mine:
/// it means two places, and the id being answered is the other side's to choose, so it does not settle which.
async fn two_places(state: &AppState, wan: &WanIdentityStore, pairing: &Pairing, all: &[Pairing], name: &str, at: &str) -> Result<Option<String>, StoreError> {
    let computer = if label(&state.hostname).eq_ignore_ascii_case(at) {
        "this computer"
    } else if my_computer(state, wan, all, at).await?.is_some() {
        "your computer"
    } else {
        return Ok(None);
    };
    let handle = super::people::handle_for(state, pairing, all);
    let next = if handle.eq_ignore_ascii_case(at) {
        ": give the person a nickname, then answer".to_string()
    } else {
        format!(", who now goes by {handle}: answer {name}@{handle}")
    };
    Ok(Some(format!("\"{at}\" is both {computer} and a person you paired with{next}. Nothing was sent")))
}

/// Where an answer to the message `msg` goes, when `at` is the handle a person's message of that id was shown under, or
/// the one they go by now. `None` when it is no such answer: the address is then read as any other.
async fn answer_to_person(state: &AppState, wan: &WanIdentityStore, others: &[Pairing], all: &[Pairing], name: &str, at: &str, msg: &str) -> Result<Option<Address>, StoreError> {
    let mut from = Vec::new();
    for p in others {
        if came_from(state, &p.person_id, msg)? && (super::people::handle_for(state, p, all).eq_ignore_ascii_case(at) || came_from(state, &shown_as(&p.person_id, at), msg)?) {
            from.push(p);
        }
    }
    Ok(match from.as_slice() {
        [pairing] => Some(match two_places(state, wan, pairing, all, name, at).await? {
            Some(why) => Address::Refused(why),
            None => their_agent(state, wan, pairing, all, name),
        }),
        [] if came_from(state, &shown_as(ANYONE, at), msg)? => Some(Address::Refused("the message you are answering came from someone you are no longer paired with: nothing was sent".to_string())),
        [] => None,
        _ => Some(Address::Refused("more than one person sent a message under the id you are answering: nothing was sent".to_string())),
    })
}
