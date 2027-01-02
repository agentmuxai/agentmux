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

use crate::backend::agent_seat::{all_leads, apply_effective_seats, is_remote_lead, primary_lead};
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
}

fn rules() -> Option<&'static Rules> {
    static RULES: OnceLock<Option<Rules>> = OnceLock::new();
    RULES.get_or_init(|| serde_json::from_str(SHIPPED).ok()).as_ref()
}

/// The factory rules for agent `agent_id`, ready for its startup file; `""` while no agent has been given a seat, or
/// for an agent this computer has no definition of. They carry the jobs its factory seats give it. `with_area` is false
/// for an agent that is not to be told what other people wrote about its work (a limited recipient): neither its area
/// nor those jobs.
pub fn block_for(mstore: &Store, agent_id: &str, with_area: bool) -> String {
    let asked = [(agent_id, with_area)];
    // Factories that can't be read leave the rest of the rules: an agent starting now is still given those.
    let blocks = blocks_for(mstore, &asked).or_else(|| blocks_with(mstore, None, &asked));
    blocks.and_then(|blocks| blocks.into_values().next()).unwrap_or_default()
}

/// [`block_for`] for several agents from one reading of the definitions, by agent id. `None` when they can't be read,
/// so a caller watching for changes does not take that for the rules having gone.
pub fn blocks_for(mstore: &Store, agents: &[(&str, bool)]) -> Option<BTreeMap<String, String>> {
    let work = crate::backend::work_store_handle::get();
    blocks_with(mstore, work.as_deref(), agents)
}

/// [`blocks_for`] with the store the factories' records are in.
pub fn blocks_with(mstore: &Store, work: Option<&Store>, agents: &[(&str, bool)]) -> Option<BTreeMap<String, String>> {
    let (defs, started) = defs_with_seats(mstore)?;
    let block = |id: &str, with_area: bool| {
        if !started {
            return Some(String::new());
        }
        let block = block_from(&defs, id, with_area);
        let seat = defs.iter().find(|d| d.id == id).and_then(|d| d.seat.as_ref());
        match (work, seat) {
            (Some(work), Some(seat)) if with_area => Some(with_jobs(block, &crate::backend::factory::jobs::jobs_of(work, id, seat)?)),
            _ => Some(block),
        }
    };
    agents.iter().map(|&(id, with_area)| Some((id.to_string(), block(id, with_area)?))).collect()
}

/// `block` with `jobs` before its last paragraph, the line that names the seat, which stays last.
fn with_jobs(block: String, jobs: &str) -> String {
    match block.rfind("\n\n") {
        Some(at) if !jobs.is_empty() => format!("{}\n\n{jobs}{}", &block[..at], &block[at..]),
        _ => block,
    }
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

/// The factory rules a startup file holds, as [`block_for`] composed them: from their heading through the line that names
/// the seat.
pub fn section_of(file: &str) -> Option<&str> {
    let rules = &file[file.find(HEADING)?..];
    let line = rules.find("\n\nYou are **")? + 2;
    Some(&rules[..line + rules[line..].find('\n').unwrap_or(rules.len() - line)])
}

/// The role the seat line of a rules block gives, as it words it (`a **worker**`, `the **foreman**`).
pub fn role_in(rules: &str) -> Option<&str> {
    let line = rules.rsplit("\n\n").next()?.strip_prefix("You are **")?;
    line.split_once(". You answer to ")?.0.split_once("**, ").map(|(_, role)| role)
}

/// [`block_for`] over definitions that carry their effective seats, once the rules have started.
fn block_from(defs: &[AgentDefinition], agent_id: &str, with_area: bool) -> String {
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
        Some(seat) => parts.extend(rules.roles.get(&seat.role).map(String::as_str)),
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
