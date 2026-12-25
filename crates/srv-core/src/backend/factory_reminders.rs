// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The one line a tool's answer carries when an agent strays from the factory rules
//! (`docs/specs/SPEC_FACTORY_RULES_2026_12_24.md` section 5). It goes to the agent, in the answer to the call it just
//! made, and refuses nothing. A reminder names the agents there are, or is not given, and nothing is said while no
//! agent has a seat.

use std::collections::HashSet;

use crate::backend::agent_seat::{all_leads, is_remote_lead, primary_lead};
use crate::backend::factory_rules::seated_defs;
use crate::backend::reactive::sanitize::quote_in_system_note;
use crate::backend::storage::store::Store;
use crate::backend::storage::AgentDefinition;

/// The kind of a task that is built (the second half of a feature filed with its spec).
const BUILD_KIND: &str = "build";

/// The most agents a reminder names.
const MAX_NAMED: usize = 4;

/// A claim that took.
pub struct Claim<'a> {
    /// The claimer's UID or name.
    pub agent: &'a str,
    pub kind: &'a str,
    /// Whether the task starts after another: its spec, or what else had to be done first.
    pub starts_after_something: bool,
    /// The agents that hold another task, each by the UID or the name its claim was recorded with.
    pub busy: &'a HashSet<String>,
}

pub fn on_claim(mstore: &Store, claim: &Claim<'_>) -> Option<String> {
    claim_line(&seated_defs(mstore)?, claim)
}

/// `filer` filed a task for `target` (an agent's UID or name; empty for anyone).
pub fn on_filing(mstore: &Store, filer: &str, target: &str) -> Option<String> {
    filing_line(&seated_defs(mstore)?, filer, target)
}

/// A message one agent has just sent another.
pub struct Sent<'a> {
    /// The sender's and the recipient's UID or name.
    pub from: &'a str,
    pub to: &'a str,
    /// Whether it says which message it answers.
    pub answers: bool,
    /// Who has written to whom lately, as `(from, to)`; asked only when a reminder would otherwise be given.
    pub heard: &'a dyn Fn() -> Vec<(String, String)>,
}

pub fn on_message(mstore: &Store, sent: &Sent<'_>) -> Option<String> {
    message_line(&seated_defs(mstore)?, sent)
}

/// The definition `who` names: by UID, else by slug or name.
fn find<'a>(defs: &'a [AgentDefinition], who: &str) -> Option<&'a AgentDefinition> {
    let who = who.trim();
    if who.is_empty() {
        return None;
    }
    defs.iter()
        .find(|d| d.id == who)
        .or_else(|| defs.iter().find(|d| d.slug.eq_ignore_ascii_case(who) || d.name.eq_ignore_ascii_case(who)))
}

fn role(def: &AgentDefinition) -> &str {
    def.seat.as_ref().map_or("", |s| s.role.as_str())
}

/// Those on this computer who answer to `lead`.
fn reports<'a>(defs: &'a [AgentDefinition], lead: &AgentDefinition) -> Vec<&'a AgentDefinition> {
    defs.iter().filter(|d| d.seat.as_ref().is_some_and(|s| all_leads(s).any(|l| l == lead.id))).collect()
}

fn names(agents: &[&AgentDefinition]) -> String {
    let named = agents.iter().take(MAX_NAMED).map(|d| quote_in_system_note(&d.name)).collect::<Vec<_>>().join(", ");
    match agents.len().saturating_sub(MAX_NAMED) {
        0 => named,
        more => format!("{named} and {more} more"),
    }
}

/// Who a foreman has to hand a build to: the leaders, else whoever answers to it, else the other agents with a seat
/// that takes work. Empty when it is alone.
fn foremans_team<'a>(defs: &'a [AgentDefinition], me: &AgentDefinition) -> Vec<&'a AgentDefinition> {
    let others: Vec<&'a AgentDefinition> = defs.iter().filter(|d| d.id != me.id).collect();
    let leaders: Vec<_> = others.iter().copied().filter(|d| role(d) == "leader").collect();
    if !leaders.is_empty() {
        return leaders;
    }
    let mine = reports(defs, me);
    if !mine.is_empty() {
        return mine;
    }
    others.into_iter().filter(|d| matches!(role(d), "worker" | "specialist")).collect()
}

fn claim_line(defs: &[AgentDefinition], claim: &Claim<'_>) -> Option<String> {
    let me = find(defs, claim.agent)?;
    if claim.kind != BUILD_KIND {
        return None;
    }
    let mut lines = Vec::new();
    match role(me) {
        "foreman" => {
            let team = foremans_team(defs, me);
            if !team.is_empty() {
                lines.push(format!("You're the foreman: hand a build to your team ({}) rather than build it yourself.", names(&team)));
            }
        }
        "leader" => {
            let busy: HashSet<&str> = claim.busy.iter().filter_map(|who| find(defs, who)).map(|d| d.id.as_str()).collect();
            let free: Vec<_> = reports(defs, me).into_iter().filter(|d| !busy.contains(d.id.as_str())).collect();
            if !free.is_empty() {
                let (answer, hold) = if free.len() == 1 { ("answers", "holds") } else { ("answer", "hold") };
                lines.push(format!("{} {answer} to you and {hold} no task: hand this on, unless that costs more than doing it.", names(&free)));
            }
        }
        _ => {}
    }
    if !claim.starts_after_something {
        lines.push("This build starts after no spec: for more than a quick fix, write a short spec first and have it approved.".to_string());
    }
    (!lines.is_empty()).then(|| format!("Reminder: {}", lines.join(" ")))
}

fn filing_line(defs: &[AgentDefinition], filer: &str, target: &str) -> Option<String> {
    let me = find(defs, filer)?;
    let target = target.trim();
    if role(me) != "worker" || target.is_empty() {
        return None;
    }
    let lead = me.seat.as_ref().and_then(primary_lead)?;
    // A lead on another computer is known by the name it was set with.
    let lead_name = match find(defs, lead) {
        Some(d) => d.name.clone(),
        None if is_remote_lead(lead) => lead.to_string(),
        None => return None,
    };
    let to = find(defs, target);
    let to_self_or_lead = to.is_some_and(|d| d.id == me.id || d.id == lead) || target.eq_ignore_ascii_case(&lead_name);
    (!to_self_or_lead).then(|| {
        format!("Reminder: your lead is {}. Work that isn't yours goes to them, not to someone else's list.", quote_in_system_note(&lead_name))
    })
}

/// Nothing for an answer: whoever wrote first is answered where they are, and an agent told off for it stops answering.
pub(crate) fn message_line(defs: &[AgentDefinition], sent: &Sent<'_>) -> Option<String> {
    let me = find(defs, sent.from)?;
    if sent.answers || !matches!(role(me), "worker" | "specialist") {
        return None;
    }
    let seat = me.seat.as_ref()?;
    let lead = find(defs, primary_lead(seat)?)?;
    let to = find(defs, sent.to)?;
    // Past the lead: to someone who leads, and isn't one of this agent's leads.
    let past = matches!(role(to), "foreman" | "leader") && to.id != me.id && !all_leads(seat).any(|l| l == to.id);
    if !past {
        return None;
    }
    let is = |who: &str, def: &AgentDefinition| find(defs, who).is_some_and(|d| d.id == def.id);
    if (sent.heard)().iter().any(|(from, at)| is(from, to) && is(at, me)) {
        return None;
    }
    Some(format!("Reminder: your lead is {}. Work and questions go through them.", quote_in_system_note(&lead.name)))
}

#[cfg(test)]
#[path = "factory_reminders_tests.rs"]
mod tests;
