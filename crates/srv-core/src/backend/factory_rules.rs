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

use crate::backend::agent_seat::{apply_effective_seats, is_remote_lead, is_steward, primary_lead};
use crate::backend::reactive::sanitize::quote_in_system_note;
use crate::backend::storage::store::Store;
use crate::backend::storage::AgentDefinition;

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
    /// Added after the role's part for the agent that looks after this computer ([`is_steward`]).
    steward: String,
}

fn rules() -> Option<&'static Rules> {
    static RULES: OnceLock<Option<Rules>> = OnceLock::new();
    RULES.get_or_init(|| serde_json::from_str(SHIPPED).ok()).as_ref()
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
    let mut defs = mstore.agent_def_list().ok()?;
    // A spawned worker's seat is worked out, not given: it does not start the rules by itself.
    let started = defs.iter().any(|d| d.seat.is_some());
    if started {
        apply_effective_seats(mstore, &mut defs);
    }
    let block = |id: &str, with_area| if started { block_from(&defs, id, with_area) } else { String::new() };
    Some(agents.iter().map(|&(id, with_area)| (id.to_string(), block(id, with_area))).collect())
}

/// [`block_for`] over definitions that carry their effective seats, once the rules have started.
fn block_from(defs: &[AgentDefinition], agent_id: &str, with_area: bool) -> String {
    let (Some(rules), Some(def)) = (rules(), defs.iter().find(|d| d.id == agent_id)) else { return String::new() };
    let seat = def.seat.as_ref();
    let reports: Vec<String> = defs
        .iter()
        .filter(|d| d.seat.as_ref().and_then(primary_lead).is_some_and(|lead| lead == def.id))
        .map(|d| quote_in_system_note(&d.name))
        .collect();
    // A lead on another computer is named as it was set, `Name@host`.
    let lead = seat.and_then(primary_lead).and_then(|lead| {
        let here = defs.iter().find(|d| d.id == lead).map(|d| d.name.as_str());
        here.or_else(|| is_remote_lead(lead).then_some(lead)).map(quote_in_system_note)
    });

    let area = seat.and_then(|s| s.area.as_deref()).filter(|_| with_area).map(quote_in_system_note);
    let line = seat_line(&quote_in_system_note(&def.name), seat.map(|s| s.role.as_str()), lead.as_deref(), &reports, area.as_deref());
    let mut parts = vec![HEADING, rules.common.as_str()];
    match seat {
        Some(seat) => {
            parts.extend(rules.roles.get(&seat.role).map(String::as_str));
            if is_steward(seat) {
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

/// The one line that names the agent's seat.
fn seat_line(name: &str, role: Option<&str>, lead: Option<&str>, reports: &[String], area: Option<&str>) -> String {
    let what = match role {
        None => String::new(),
        Some("foreman") => ", the **foreman**".to_string(),
        Some("super") => ", the **super agent**".to_string(),
        Some("platform_tester") => ", a **tester**".to_string(),
        Some("analyst") => ", an **analyst**".to_string(),
        Some(other) => format!(", a **{other}**"),
    };
    let lead = lead.unwrap_or("the operator");
    let answered = match reports {
        [] => "No one answers to you.".to_string(),
        [one] => format!("**{one}** answers to you."),
        many => {
            let named = many.iter().take(MAX_NAMED_REPORTS).map(|n| format!("**{n}**")).collect::<Vec<_>>().join(", ");
            match many.len().saturating_sub(MAX_NAMED_REPORTS) {
                0 => format!("{named} answer to you."),
                more => format!("{named} and {more} more answer to you."),
            }
        }
    };
    let area = area.map(|a| format!(" Your area: {a}.")).unwrap_or_default();
    format!("You are **{name}**{what}. You answer to **{lead}**. {answered}{area}")
}

#[cfg(test)]
#[path = "factory_rules_tests.rs"]
mod tests;
