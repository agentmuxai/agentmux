// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Another person, as this machine names them (`SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` sections 3.1 and 6.1): the handle
//! their agents are addressed by (`name@handle`), which must never read as an agent of mine or as a service, and the
//! person record that rides on a message from them.

use crate::backend::message_origin::OriginRelation;
use crate::backend::reactive::types::LanPerson;
use crate::backend::storage::{AgentDefinition, StoreError};
use crate::backend::storage::wan_identity::pairings::{Pairing, Relation};
use crate::server::AppState;

/// Names a handle may never be: the names of services and roles, and the words the marker and the Swarm already use.
const RESERVED: &[&str] = &[
    "user", "swarm", "broadcast", "operator", "system", "supervisor", "cron", "loop", "agentmux", "agentmux-cloud", "github-consumer", "muxreview", "muxbus",
    "relay", "everyone", "all", "me", "self", "unknown", "local-program",
];

/// The longest handle.
const MAX_LEN: usize = 24;

/// Why `handle` cannot be a person's handle here, or `Ok`. A reserved name, a name of any agent on this machine (in any
/// letter case, by display name or by id), or a string that is not a short plain name is refused with a reason.
pub(crate) fn handle_ok(state: &AppState, handle: &str) -> Result<(), &'static str> {
    if handle.is_empty() || handle.len() > MAX_LEN || !handle.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') || handle.starts_with('-') || handle.ends_with('-') {
        return Err("a handle is 1 to 24 letters, digits and hyphens");
    }
    if is_reserved(handle) {
        return Err("that name is reserved for a service or a role");
    }
    if names_a_local_agent(state, handle) {
        return Err("that is the name of an agent on this machine");
    }
    Ok(())
}

/// Whether `handle` is a name no person may take.
pub(crate) fn is_reserved(handle: &str) -> bool {
    let lower = handle.to_ascii_lowercase();
    RESERVED.contains(&lower.as_str()) || lower.ends_with("-consumer") || lower.starts_with("swarm-")
}

fn names_a_local_agent(state: &AppState, handle: &str) -> bool {
    // Fail closed: a store that cannot be read counts as a clash.
    state.mstore.agent_def_list().map_or(true, |defs| defs.iter().any(|d| d.name.eq_ignore_ascii_case(handle) || d.slug.eq_ignore_ascii_case(handle) || d.id.eq_ignore_ascii_case(handle)))
}

/// `name`, as a handle: lower case letters, digits and hyphens, cut short; `person` when nothing is left.
pub(crate) fn plain_name(name: &str) -> String {
    let mut out: String = name.to_ascii_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    while out.contains("--") {
        out = out.replace("--", "-");
    }
    let out: String = out.trim_matches('-').chars().take(MAX_LEN - 5).collect();
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() { "person".to_string() } else { out }
}

/// The handle for a pairing: the nickname the person gave it, else the name it paired under, cleaned. When that would be a
/// name `handle_ok` refuses, or another pairing already has it, the first characters of the install id are added, so
/// the handle is unique on this machine and never an agent's.
pub(crate) fn handle_for(state: &AppState, pairing: &Pairing, others: &[Pairing]) -> String {
    let base = plain_name(if pairing.nickname.trim().is_empty() { &pairing.person_name } else { &pairing.nickname });
    let taken = |h: &str| others.iter().any(|o| o.install_id != pairing.install_id && plain_name(if o.nickname.trim().is_empty() { &o.person_name } else { &o.nickname }).eq_ignore_ascii_case(h));
    if handle_ok(state, &base).is_ok() && !taken(&base) {
        return base;
    }
    let suffix: String = pairing.install_id.chars().take(4).collect();
    format!("{base}-{suffix}")
}

/// The person record for a message from a paired install.
pub(crate) fn person_of(state: &AppState, pairing: &Pairing) -> LanPerson {
    let others = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global).and_then(|w| w.lan_pairings_list().ok()).unwrap_or_default();
    LanPerson {
        id: pairing.person_id.clone(),
        name: pairing.person_name.clone(),
        handle: handle_for(state, pairing, &others),
        relation: match pairing.relation {
            Relation::Own => OriginRelation::Own,
            Relation::Other => OriginRelation::Other,
        },
        paired: true,
    }
}

/// The kind of share the agents I share with a person are stored under (`lan_person_shares`).
pub(crate) const SHARE_AGENT: &str = "agent";

/// Which of my agents a name means.
pub(crate) enum Meant {
    One(Box<AgentDefinition>),
    /// No agent is defined under it: it is only a name.
    NoDefinition,
    /// More than one agent goes by it, or the definitions cannot be read: it means none of them.
    Several,
}

/// The one agent `asked` means: by its id or the name it signs as, which always win, else by a display name that only one
/// agent has.
pub(crate) fn meant(state: &AppState, asked: &str) -> Meant {
    try_meant(state, asked).unwrap_or(Meant::Several)
}

fn try_meant(state: &AppState, asked: &str) -> Result<Meant, StoreError> {
    let fold = |s: &str| s.trim().to_lowercase();
    let want = fold(asked);
    if let Some(def) = state.mstore.agent_def_get(asked.trim())? {
        return Ok(Meant::One(Box::new(def)));
    }
    let defs = state.mstore.agent_def_list()?;
    if let Some(def) = defs.iter().find(|d| fold(&d.slug) == want) {
        return Ok(Meant::One(Box::new(def.clone())));
    }
    let mut found: Vec<AgentDefinition> = defs
        .into_iter()
        .filter(|d| d.is_seeded == 0 && (fold(&d.name) == want || fold(&agentmux_common::slug::agent_route_name(&d.name)) == want))
        .collect();
    if found.is_empty() {
        // A name it went by before.
        found = state.mstore.agent_defs_for_target(asked)?;
        found.retain(|d| d.is_seeded == 0);
    }
    Ok(match found.len() {
        0 => Meant::NoDefinition,
        1 => Meant::One(Box::new(found.remove(0))),
        _ => Meant::Several,
    })
}

/// Whether `target` (a name, a slug or an id of one of my agents) is shared with the person behind `pairing`: a share
/// covers the one agent it means, and no other. Fails closed: a store that cannot be read shares nothing.
pub(crate) fn shared_with(state: &AppState, pairing: &Pairing, target: &str) -> bool {
    try_shared_with(state, pairing, target).unwrap_or(false)
}

/// [`shared_with`], or that it cannot be read now.
pub(crate) fn try_shared_with(state: &AppState, pairing: &Pairing, target: &str) -> Result<bool, StoreError> {
    let Some(wan) = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global) else { return Ok(false) };
    let shared = wan.lan_shares_get(&pairing.person_id, SHARE_AGENT)?;
    let wanted = try_meant(state, target)?;
    for share in &shared {
        let covers = match (&wanted, try_meant(state, share)?) {
            (Meant::One(wanted), Meant::One(one)) => wanted.id == one.id,
            (Meant::NoDefinition, Meant::NoDefinition) => share.eq_ignore_ascii_case(target.trim()),
            _ => false,
        };
        if covers {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The shares with `person_id` that mean no one agent, because more than one goes by the name: they cover nothing until
/// the person chooses again.
pub(crate) fn unclear_shares(state: &AppState, person_id: &str) -> Vec<String> {
    let Some(wan) = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global) else { return Vec::new() };
    let mut shared = wan.lan_shares_get(person_id, SHARE_AGENT).unwrap_or_default();
    shared.retain(|s| matches!(meant(state, s), Meant::Several));
    shared
}
