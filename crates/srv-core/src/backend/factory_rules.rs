// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Factory rules: the short text that tells an agent how work runs, what its role does and whom it answers to
//! (`docs/specs/SPEC_FACTORY_RULES_2026_12_24.md`). It is composed into the startup file from the agent's seat, and
//! from nothing until someone on this computer has been given a seat.
//!
//! The text ships in `factory-rules.json` and is not a Global Memory row: a build that shares the store and doesn't
//! know these parts would give every one of them to every agent.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;

use crate::backend::agent_seat::{all_leads, apply_effective_seats, is_remote_lead, primary_lead, steward_holder};
use crate::backend::reactive::sanitize::quote_in_system_note;
use crate::backend::storage::store::Store;
use crate::backend::storage::AgentDefinition;
use crate::registry::AgentSeat;

const SHIPPED: &str = include_str!("../../factory-rules.json");

/// The heading the block carries in a startup file, as the operator instructions' sections do.
const HEADING: &str = "# [AgentMux System] Factory rules";

/// The most agents the seat line names as answering to one.
const MAX_NAMED_REPORTS: usize = 8;

#[derive(Debug, Deserialize)]
struct Rules {
    /// For everyone the rules reach.
    common: String,
    /// By the seat's role.
    roles: BTreeMap<String, String>,
    /// For an agent with no seat that no one answers to.
    no_seat: String,
    /// Added after the role's part for the agent that looks after this computer ([`is_the_steward`]).
    steward: String,
}

fn rules() -> Option<&'static Rules> {
    static RULES: OnceLock<Option<Rules>> = OnceLock::new();
    RULES.get_or_init(|| serde_json::from_str(SHIPPED).ok()).as_ref()
}

/// Whether the agent is told it is this computer's steward: it holds the duty (`holder`, from [`steward_holder`]), or,
/// while nobody does, its seat says so in so many words ([`named_steward`]).
fn is_the_steward(holder: Option<&str>, id: &str, seat: &AgentSeat) -> bool {
    match holder {
        Some(holder) => holder == id,
        None => named_steward(seat),
    }
}

/// Whether a seat says in so many words that its agent is the steward: the word itself in its qualifier or area. A
/// longer word ("stewards", for who leads them) is not it, since a wrong match here tells an agent what it is.
fn named_steward(seat: &AgentSeat) -> bool {
    [seat.qualifier.as_deref(), seat.area.as_deref()]
        .into_iter()
        .flatten()
        .any(|text| text.split(|c: char| !c.is_alphanumeric()).any(|word| word.eq_ignore_ascii_case("steward")))
}

/// The factory rules for agent `agent_id`, ready for its startup file; `""` while no agent has been given a seat, or
/// for an agent this computer has no definition of. `with_area` is false for an agent that is not to be told what
/// other people wrote about its work (a limited recipient).
pub fn block_for(mstore: &Store, agent_id: &str, with_area: bool) -> String {
    blocks_for(mstore, &[(agent_id, with_area)]).and_then(|blocks| blocks.into_values().next()).unwrap_or_default()
}

/// [`block_for`] for several agents from one reading of the definitions, by agent id. `None` when they can't be read,
/// so a caller watching for changes does not take that for the rules having gone.
pub fn blocks_for(mstore: &Store, agents: &[(&str, bool)]) -> Option<BTreeMap<String, String>> {
    let (defs, started) = defs_with_seats(mstore)?;
    let holder = steward_holder(mstore, &defs);
    let block = |id: &str, with_area| if started { block_from(&defs, holder.as_deref(), id, with_area) } else { String::new() };
    Some(agents.iter().map(|&(id, with_area)| (id.to_string(), block(id, with_area))).collect())
}

/// The definitions with their effective seats, and whether the rules have started: a spawned worker's seat is worked
/// out, not given, so it does not start them by itself.
fn defs_with_seats(mstore: &Store) -> Option<(Vec<AgentDefinition>, bool)> {
    let mut defs = mstore.agent_def_list().ok()?;
    let started = defs.iter().any(|d| d.seat.is_some());
    if started {
        apply_effective_seats(mstore, &mut defs);
    }
    Some((defs, started))
}

/// The definitions with their effective seats; `None` while the rules have not started.
pub(crate) fn seated_defs(mstore: &Store) -> Option<Vec<AgentDefinition>> {
    defs_with_seats(mstore).filter(|(_, started)| *started).map(|(defs, _)| defs)
}

/// [`block_for`] over definitions that carry their effective seats, once the rules have started.
fn block_from(defs: &[AgentDefinition], holder: Option<&str>, agent_id: &str, with_area: bool) -> String {
    let (Some(rules), Some(def)) = (rules(), defs.iter().find(|d| d.id == agent_id)) else { return String::new() };
    let seat = def.seat.as_ref();
    let reports: Vec<String> = defs
        .iter()
        .filter(|d| d.seat.as_ref().is_some_and(|s| all_leads(s).any(|lead| lead == def.id)))
        .map(|d| quote_in_system_note(&d.name))
        .collect();
    // A lead on another computer is named as it was set, `Name@host`.
    let name_of = |lead: &str| {
        let here = defs.iter().find(|d| d.id == lead).map(|d| d.name.as_str());
        here.or_else(|| is_remote_lead(lead).then_some(lead)).map(quote_in_system_note)
    };
    let lead = seat.and_then(primary_lead).and_then(name_of);
    // The further leads assign and unblock its work too.
    let further: Vec<String> = seat
        .map(|s| all_leads(s).filter(|l| Some(*l) != primary_lead(s)).filter_map(name_of).collect())
        .unwrap_or_default();

    let area = seat.and_then(|s| s.area.as_deref()).filter(|_| with_area).map(quote_in_system_note);
    let role = seat.map(|s| s.role.as_str());
    let line = seat_line(&quote_in_system_note(&def.name), role, lead.as_deref(), &further, &reports, area.as_deref());
    let mut parts = vec![HEADING, rules.common.as_str()];
    match seat {
        Some(seat) => {
            parts.extend(rules.roles.get(&seat.role).map(String::as_str));
            if is_the_steward(holder, &def.id, seat) {
                parts.push(rules.steward.as_str());
            }
        }
        // Someone who is answered to is not told to lead no one.
        None if reports.is_empty() => parts.push(rules.no_seat.as_str()),
        None => {}
    }
    parts.push(&line);
    parts.join("\n\n")
}

/// The one line that names the agent's seat. Who answers to it is read from this computer's definitions, and says so.
fn seat_line(name: &str, role: Option<&str>, lead: Option<&str>, further: &[String], reports: &[String], area: Option<&str>) -> String {
    let what = match role {
        None => String::new(),
        Some("foreman") => ", the **foreman**".to_string(),
        Some("super") => ", the **super agent**".to_string(),
        Some("platform_tester") => ", a **tester**".to_string(),
        Some("analyst") => ", an **analyst**".to_string(),
        Some(other) => format!(", a **{other}**"),
    };
    let lead = lead.unwrap_or("the operator");
    let also: String = further.iter().map(|l| format!(", and also to **{l}**")).collect();
    let answered = match reports {
        [] => "No one on this computer answers to you.".to_string(),
        [one] => format!("**{one}** on this computer answers to you."),
        many => {
            let named = many.iter().take(MAX_NAMED_REPORTS).map(|n| format!("**{n}**")).collect::<Vec<_>>().join(", ");
            match many.len().saturating_sub(MAX_NAMED_REPORTS) {
                0 => format!("{named} on this computer answer to you."),
                more => format!("{named} and {more} more on this computer answer to you."),
            }
        }
    };
    let area = area.map(|a| format!(" Your area: {a}.")).unwrap_or_default();
    format!("You are **{name}**{what}. You answer to **{lead}**{also}. {answered}{area}")
}

#[cfg(test)]
#[path = "factory_rules_tests.rs"]
mod tests;
