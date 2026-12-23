// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which agents a selector names: one engine for every surface that picks agents (SPEC_DREAMS_ANY_RUNNER_HARNESS_MODEL_CREDENTIAL
//! §3.2). A selector is include clauses (united) minus exclude clauses; a clause is a set of predicates that must all hold.
//! The dream groups read it today, and the drone engine's Agents node reads the same one, so a group becomes a dream
//! drone's selector as it stands and the two cannot disagree about who a predicate matches.
//!
//! Pure: the caller reads an agent's facts and passes them in, so every rule is tested without a server.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::privacy::Privacy;

/// What a selector reads of one agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    /// The id the agent goes by (its slug, as the Agents tool shows it).
    pub id: String,
    /// The agent definition's id. `ids` names an agent by either.
    pub definition_id: String,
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
    /// Its state now: `running` or `stopped`; empty when not known.
    pub state: String,
    /// The signed-in account it runs on, as its stable id and its label; both empty when it has none.
    pub account_id: String,
    pub account_label: String,
    /// The agent groups it belongs to (the groups `Tasks` takes as `target_group`).
    pub groups: Vec<String>,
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
    /// These agents, by id or definition id.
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
    /// `running` or `stopped`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// Part of the account's stable id or label, case-insensitive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// An agent group the agent belongs to, by name (case-insensitive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

/// Whether `hay` contains `needle`, in any case. The one text match every selector predicate uses (seat, model, account).
pub fn contains_ci(hay: &str, needle: &str) -> bool {
    hay.to_ascii_lowercase().contains(&needle.trim().to_ascii_lowercase())
}

/// Whether an agent that is (`container`) or is not a container agent is the `want`ed runtime (`native` or `container`).
pub fn runtime_is(want: &str, container: bool) -> bool {
    want.trim().eq_ignore_ascii_case(if container { "container" } else { "native" })
}

/// Whether the account (its stable id and its label) is the one `want` names: part of either.
pub fn account_has(stable_id: &str, label: &str, want: &str) -> bool {
    contains_ci(stable_id, want) || contains_ci(label, want)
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
            && self.state.is_none()
            && self.account.is_none()
            && self.group.is_none()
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
        if let Some(s) = self.state.as_deref() {
            if !s.eq_ignore_ascii_case("running") && !s.eq_ignore_ascii_case("stopped") {
                return Err(format!("`state` is running or stopped, not {s:?}"));
            }
        }
        for (name, value) in [
            ("provider", &self.provider),
            ("model", &self.model),
            ("seat", &self.seat),
            ("host", &self.host),
            ("account", &self.account),
            ("group", &self.group),
        ] {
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
            && (self.ids.is_empty() || self.ids.iter().any(|id| id == &f.id || id == &f.definition_id))
            && self.provider.as_deref().is_none_or(|p| f.provider.eq_ignore_ascii_case(p.trim()))
            && self.seat.as_deref().is_none_or(|s| contains_ci(&f.seat, s))
            && self.runtime.as_deref().is_none_or(|r| runtime_is(r, f.container))
            && self.host.as_deref().is_none_or(|h| f.host.eq_ignore_ascii_case(h.trim()))
            && self.privacy.as_deref().is_none_or(|p| f.privacy.as_str().eq_ignore_ascii_case(p.trim()))
            && self.state.as_deref().is_none_or(|s| f.state.eq_ignore_ascii_case(s.trim()))
            && self.account.as_deref().is_none_or(|a| account_has(&f.account_id, &f.account_label, a))
            && self.group.as_deref().is_none_or(|g| f.groups.iter().any(|have| have.eq_ignore_ascii_case(g.trim())))
    }

    /// Whether the clause asks about what is only known of a live agent (its state, its account, its agent groups). A caller
    /// that reads an agent's record alone cannot answer these and must refuse the clause, not let it match nothing.
    pub fn needs_live_facts(&self) -> bool {
        self.state.is_some() || self.account.is_some() || self.group.is_some()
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
            || self.state.is_some()
            || self.account.is_some()
            || self.group.is_some()
        {
            2
        } else {
            1
        }
    }
}

/// What a selector says about one agent, with the clause that decided it (its position in the list, from 0), so a preview can
/// show why an agent is in or out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// The first include clause that matches it.
    Included { clause: usize },
    /// An include clause matches it, and this exclude clause (the first that matches) removes it.
    Excluded { clause: usize },
    /// No include clause matches it.
    Outside,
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
    /// Whether the agent is selected, and which clause decided it.
    pub fn decide(&self, f: &Facts) -> Decision {
        let Some(included) = self.include.iter().position(|c| c.matches(f)) else { return Decision::Outside };
        match self.exclude.iter().position(|c| c.matches(f)) {
            Some(clause) => Decision::Excluded { clause },
            None => Decision::Included { clause: included },
        }
    }

    /// The specificity of the most specific include clause that matches the agent, or `None` when none does or an exclude
    /// clause matches it.
    pub fn specificity_for(&self, f: &Facts) -> Option<u8> {
        if self.exclude.iter().any(|c| c.matches(f)) {
            return None;
        }
        self.include.iter().filter(|c| c.matches(f)).map(Clause::specificity).max()
    }
}

#[cfg(test)]
#[path = "agent_selector_tests.rs"]
mod tests;
