// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which agents dream, and under which group (docs/specs/SPEC_DREAMS_ANY_RUNNER_HARNESS_MODEL_CREDENTIAL_2026_12_20.md
//! §3.2, §3.4, §3.7). A **group** is a name and a **selector**: include clauses (united) minus exclude clauses. A clause is a
//! set of predicates that must all hold for an agent. An agent that two groups match dreams under **one** of them: the group
//! whose clause is most specific (an explicit id list, then any other predicate, then `all`), then the one listed first.
//!
//! The selector has the shape the drone engine's Agents node will take, so a group later becomes a dream drone's selector as
//! it stands. Pure: the caller reads an agent's facts and passes them in, so every rule is tested without a server.
//!
//! No `dreams:groups` setting means one implicit group that matches every agent: nothing changes for a person who has set
//! none. An agent the person marked "never dream" dreams under no group.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::dream_runners::{validate_lists, RunnerConfig, MODES, ORDERS};
#[cfg(test)]
use crate::privacy::Privacy;

/// The app setting that holds the groups: a list of [`Group`].
pub const SETTING_GROUPS: &str = "dreams:groups";
/// The app setting that holds the ids of the agents that never dream: a list of strings.
pub const SETTING_NEVER: &str = "dreams:never";

pub use crate::agent_selector::{Clause, Facts, Selector};

/// One dream group.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub selector: Selector,
    /// The proposers, in the order they are tried. Empty: the pass's own runner as before.
    #[serde(default)]
    pub proposers: Vec<RunnerConfig>,
    /// The checkers: the first whose maker differs from the proposer's and whose level allows the notes checks the pass.
    #[serde(default)]
    pub checkers: Vec<RunnerConfig>,
    /// One of [`MODES`]; left out, the setting `dreams:mode` applies.
    #[serde(default)]
    pub mode: Option<String>,
    /// One of [`ORDERS`].
    #[serde(default = "fixed_order")]
    pub order: String,
}

fn fixed_order() -> String {
    "fixed".to_string()
}

/// The groups in a setting's value, in the order the person listed them (which is their rank). `None` or null is no groups. A
/// value that is not usable is refused with the reason, whole: a half-read list would silently change who dreams.
pub fn parse_groups(value: Option<&Value>) -> Result<Vec<Group>, String> {
    let Some(value) = value.filter(|v| !v.is_null()) else { return Ok(Vec::new()) };
    let groups: Vec<Group> = serde_json::from_value(value.clone()).map_err(|e| format!("{SETTING_GROUPS}: {e}"))?;
    let mut seen: Vec<&str> = Vec::new();
    for g in &groups {
        let id = g.id.trim();
        if id.is_empty() {
            return Err(format!("{SETTING_GROUPS}: a group has no id"));
        }
        if seen.contains(&id) {
            return Err(format!("{SETTING_GROUPS}: two groups have the id {id:?}"));
        }
        seen.push(id);
        if g.selector.include.is_empty() {
            return Err(format!("{SETTING_GROUPS}: group {id:?} includes no agents"));
        }
        validate_lists(id, &g.proposers, &g.checkers).map_err(|e| format!("{SETTING_GROUPS}: {e}"))?;
        if let Some(mode) = g.mode.as_deref().filter(|m| !MODES.contains(m)) {
            return Err(format!("{SETTING_GROUPS}: group {id:?}: mode {mode:?} is not one of {}", MODES.join(", ")));
        }
        if !ORDERS.contains(&g.order.as_str()) {
            return Err(format!("{SETTING_GROUPS}: group {id:?}: order {:?} is not one of {}", g.order, ORDERS.join(", ")));
        }
        for (side, clauses) in [("include", &g.selector.include), ("exclude", &g.selector.exclude)] {
            for (i, c) in clauses.iter().enumerate() {
                c.validate().map_err(|e| format!("{SETTING_GROUPS}: group {id:?}, {side} clause {}: {e}", i + 1))?;
                if c.needs_live_facts() {
                    return Err(format!("{SETTING_GROUPS}: group {id:?}, {side} clause {}: state, account and group are not read for dream groups yet", i + 1));
                }
            }
        }
    }
    Ok(groups)
}

/// The ids in the "never dream" setting.
pub fn never_ids(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|ids| ids.iter().filter_map(Value::as_str).map(str::trim).filter(|id| !id.is_empty()).map(str::to_string).collect())
        .unwrap_or_default()
}

/// Where an agent dreams.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// No groups are set: every agent dreams, as before.
    Implicit,
    /// It dreams under this group; `also` are the ids of the other groups that match it and do not win.
    Group { id: String, also: Vec<String> },
    /// Groups are set and none includes it (or one excludes it).
    Outside,
    /// The person marked it "never dream".
    Never,
}

impl Place {
    /// Whether a trigger may queue a dream for the agent.
    pub fn dreams(&self) -> bool {
        matches!(self, Place::Implicit | Place::Group { .. })
    }
}

/// The group an agent dreams under. The most specific match wins, then the one listed first; the others that match are named in
/// `also`, so an overlap is never silent.
pub fn place(groups: &[Group], f: &Facts) -> Place {
    if f.never {
        return Place::Never;
    }
    if groups.is_empty() {
        return Place::Implicit;
    }
    let mut matched: Vec<(usize, u8)> = groups.iter().enumerate().filter_map(|(i, g)| g.selector.specificity_for(f).map(|s| (i, s))).collect();
    // Most specific first, then the earlier group.
    matched.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let Some(&(win, _)) = matched.first() else { return Place::Outside };
    Place::Group { id: groups[win].id.clone(), also: matched.iter().skip(1).map(|&(i, _)| groups[i].id.clone()).collect() }
}

#[cfg(test)]
#[path = "dream_groups_tests.rs"]
mod tests;
