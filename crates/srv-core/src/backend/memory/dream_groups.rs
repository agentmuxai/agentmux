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
use crate::privacy::Privacy;

/// The app setting that holds the groups: a list of [`Group`].
pub const SETTING_GROUPS: &str = "dreams:groups";
/// The app setting that holds the ids of the agents that never dream: a list of strings.
pub const SETTING_NEVER: &str = "dreams:never";

/// What a selector reads of one agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    /// The agent definition's id (what `ids` names).
    pub id: String,
    pub provider: String,
    /// Runs in a container (`runtime: container`) rather than on the host.
    pub container: bool,
    /// What the seat says, as words: role, qualifier and area.
    pub seat: String,
    /// The model the agent chose on a model route; empty when it runs on its own harness sign-in and none is known.
    pub model: String,
    /// The machine the agent lives on.
    pub host: String,
    pub privacy: Privacy,
    /// The person marked it "never dream".
    pub never: bool,
}

/// One set of predicates: all that are set must hold. An empty clause matches nothing (and is refused when read).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Clause {
    /// Every agent.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub all: bool,
    /// These agents, by definition id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ids: Vec<String>,
    /// The harness, exactly (case-insensitive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// Part of the model id, case-insensitive; a leading `!` means "not this model" (an agent with no known model passes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Part of the seat's role, qualifier or area, case-insensitive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seat: Option<String>,
    /// `native` or `container`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<String>,
    /// The machine, by name (case-insensitive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// The agent's privacy level: `private`, `trusted` or `limited`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub privacy: Option<String>,
}

fn contains_ci(hay: &str, needle: &str) -> bool {
    hay.to_ascii_lowercase().contains(&needle.trim().to_ascii_lowercase())
}

impl Clause {
    fn is_empty(&self) -> bool {
        !self.all
            && self.ids.is_empty()
            && self.provider.is_none()
            && self.model.is_none()
            && self.seat.is_none()
            && self.runtime.is_none()
            && self.host.is_none()
            && self.privacy.is_none()
    }

    /// Why this clause cannot be used, or `Ok`.
    pub fn validate(&self) -> Result<(), String> {
        if self.is_empty() {
            return Err("a clause names nothing: give `all` or at least one predicate".to_string());
        }
        if self.ids.iter().any(|id| id.trim().is_empty()) {
            return Err("`ids` has a blank id".to_string());
        }
        if let Some(r) = self.runtime.as_deref() {
            if !r.eq_ignore_ascii_case("native") && !r.eq_ignore_ascii_case("container") {
                return Err(format!("`runtime` is native or container, not {r:?}"));
            }
        }
        if let Some(p) = self.privacy.as_deref() {
            if Privacy::parse(&Value::String(p.to_string())).is_none() {
                return Err(format!("`privacy` is private, trusted or limited, not {p:?}"));
            }
        }
        for (name, value) in [("provider", &self.provider), ("model", &self.model), ("seat", &self.seat), ("host", &self.host)] {
            if value.as_deref().is_some_and(|v| v.trim().is_empty()) {
                return Err(format!("`{name}` is blank"));
            }
        }
        if self.model.as_deref().is_some_and(|m| m.trim().strip_prefix('!').is_some_and(|rest| rest.trim().is_empty())) {
            return Err("`model` is blank after the `!`".to_string());
        }
        Ok(())
    }

    /// Whether every predicate that is set holds for the agent.
    pub fn matches(&self, f: &Facts) -> bool {
        if self.is_empty() {
            return false;
        }
        let model_ok = match self.model.as_deref() {
            None => true,
            Some(m) => match m.trim().strip_prefix('!') {
                Some(not) => f.model.is_empty() || !contains_ci(&f.model, not),
                None => contains_ci(&f.model, m),
            },
        };
        model_ok
            && (self.ids.is_empty() || self.ids.iter().any(|id| id == &f.id))
            && self.provider.as_deref().is_none_or(|p| f.provider.eq_ignore_ascii_case(p.trim()))
            && self.seat.as_deref().is_none_or(|s| contains_ci(&f.seat, s))
            && self.runtime.as_deref().is_none_or(|r| r.eq_ignore_ascii_case(if f.container { "container" } else { "native" }))
            && self.host.as_deref().is_none_or(|h| f.host.eq_ignore_ascii_case(h.trim()))
            && self.privacy.as_deref().is_none_or(|p| f.privacy.as_str().eq_ignore_ascii_case(p.trim()))
    }

    /// How specifically the clause names its agents: 3 for an explicit id list, 2 for any other predicate, 1 for `all` alone.
    pub fn specificity(&self) -> u8 {
        if !self.ids.is_empty() {
            3
        } else if self.provider.is_some()
            || self.model.is_some()
            || self.seat.is_some()
            || self.runtime.is_some()
            || self.host.is_some()
            || self.privacy.is_some()
        {
            2
        } else {
            1
        }
    }
}

/// Include clauses (united) minus exclude clauses.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selector {
    #[serde(default)]
    pub include: Vec<Clause>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<Clause>,
}

impl Selector {
    /// The specificity of the most specific include clause that matches the agent, or `None` when none does or an exclude
    /// clause matches it.
    pub fn specificity_for(&self, f: &Facts) -> Option<u8> {
        if self.exclude.iter().any(|c| c.matches(f)) {
            return None;
        }
        self.include.iter().filter(|c| c.matches(f)).map(Clause::specificity).max()
    }
}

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
