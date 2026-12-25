// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Another person, as this machine names them (`SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` sections 3.1 and 6.1): the handle
//! their agents are addressed by (`name@handle`), which must never read as an agent of mine or as a service, and the
//! person record that rides on a message from them.

use crate::backend::message_origin::OriginRelation;
use crate::backend::reactive::types::LanPerson;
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
fn plain(name: &str) -> String {
    let mut out: String = name.to_ascii_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    while out.contains("--") {
        out = out.replace("--", "-");
    }
    let out: String = out.trim_matches('-').chars().take(MAX_LEN - 5).collect();
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() { "person".to_string() } else { out }
}

/// The handle for a pairing: the nickname the person gave it, else the name it paired under, cleaned. When that would be a
/// name `handle_ok` refuses, or another computer has it, the start of the install id is added, more of it until the handle
/// is free or already this install's, so the handle is unique on this machine and never an agent's. `None` when the whole
/// id gives none that is: no handle rather than a shared one. A handle stays with the install it was first used for, so
/// an address does not come to name another computer.
pub(crate) fn handle_for(state: &AppState, pairing: &Pairing, others: &[Pairing]) -> Option<String> {
    let base = plain(if pairing.nickname.trim().is_empty() { &pairing.person_name } else { &pairing.nickname });
    let taken = |h: &str| others.iter().any(|o| o.install_id != pairing.install_id && plain(if o.nickname.trim().is_empty() { &o.person_name } else { &o.nickname }).eq_ignore_ascii_case(h));
    let wan = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global);
    let free = |h: &str| match wan.as_ref().and_then(|w| w.lan_handle_holder(h).ok().flatten()) {
        Some(holder) => holder == pairing.install_id,
        None => !taken(h),
    };
    // The id is the other computer's own claim: only what a handle may hold of it goes in.
    let id: String = pairing.install_id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    let cuts = (4..id.len()).step_by(4).chain(std::iter::once(id.len())).filter(|cut| *cut > 0);
    let longer = cuts.map(|cut| format!("{base}-{}", &id[..cut]));
    let handle = std::iter::once(base.clone())
        .filter(|h| handle_ok(state, h).is_ok())
        .chain(longer.filter(|h| !is_reserved(h) && !names_a_local_agent(state, h)))
        .find(|h| free(h))?;
    if let Some(wan) = wan {
        if let Err(e) = wan.lan_handle_claim(&handle, &pairing.install_id) {
            tracing::warn!(error = %e, "lan pairing: the handle could not be kept for its computer");
        }
    }
    Some(handle)
}

/// The person record for a message from a paired install.
pub(crate) fn person_of(state: &AppState, pairing: &Pairing) -> LanPerson {
    let others = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global).and_then(|w| w.lan_pairings_list().ok()).unwrap_or_default();
    LanPerson {
        id: pairing.person_id.clone(),
        name: pairing.person_name.clone(),
        handle: handle_for(state, pairing, &others).unwrap_or_default(),
        relation: match pairing.relation {
            Relation::Own => OriginRelation::Own,
            Relation::Other => OriginRelation::Other,
        },
        paired: true,
    }
}

/// The kind of share the agents I share with a person are stored under (`lan_person_shares`).
pub(crate) const SHARE_AGENT: &str = "agent";

/// Whether `target` (a name, a slug or an id of one of my agents) is shared with the person behind `pairing`. Fails
/// closed: a store that cannot be read shares nothing.
pub(crate) fn shared_with(state: &AppState, pairing: &Pairing, target: &str) -> bool {
    let Some(wan) = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global) else { return false };
    let mut names = vec![target.trim().to_string()];
    if let Ok(defs) = state.mstore.agent_defs_for_target(target) {
        for d in defs {
            names.push(d.slug);
            names.push(d.name);
        }
    }
    names.iter().any(|n| wan.lan_share_has(&pairing.person_id, SHARE_AGENT, n).unwrap_or(false))
}
