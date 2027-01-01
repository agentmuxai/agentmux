// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The configuration of a dream group's runners (SPEC_DREAMS_ANY_RUNNER §2, §3.3, §3.7): one runner is a harness or a route, a
//! model and a credential, with its own caps. Read from the `dreams:groups` setting and checked whole: a runner that could not
//! be called (a harness with no verified adapter, a model the route does not serve, a credential of the wrong shape) is refused
//! with the reason when the setting is read, never later in the middle of a pass.

use serde::{Deserialize, Serialize};

use super::dream_harness::adapter_for;
use crate::backend::model_gateway::catalog;

/// Which of the three kinds of runner it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A harness run once, on a login.
    Harness,
    /// A model through the gateway, on a Vault key.
    Route,
    /// An outside assistant the person connected (Connectors, Assistants), taking the pass as a task on its own board.
    Assistant,
}

/// Whose credential a runner uses.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Credential {
    /// The dreamed agent's own harness and account.
    #[default]
    Own,
    /// A signed-in account of the machine, by its stable id.
    Account { id: String },
    /// A Vault `api-key` entry by its label; without one, the route's own key.
    Vault { label: Option<String> },
}

/// A credential as written: read strictly, because a misspelled field must never be taken for no field (a `lable` would pick
/// the route's own key instead of the entry meant).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CredentialWire {
    kind: String,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    label: Option<String>,
}

impl<'de> Deserialize<'de> for Credential {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Credential::try_from(CredentialWire::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

impl TryFrom<CredentialWire> for Credential {
    type Error = String;

    fn try_from(w: CredentialWire) -> Result<Self, String> {
        let only = |name: &str, extra: &[(&str, bool)]| match extra.iter().find(|(_, set)| *set) {
            Some((field, _)) => Err(format!("a {name} credential has no {field}")),
            None => Ok(()),
        };
        match w.kind.as_str() {
            "own" => only("own", &[("id", w.id.is_some()), ("label", w.label.is_some())]).map(|()| Credential::Own),
            "account" => only("account", &[("label", w.label.is_some())]).and_then(|()| w.id.ok_or_else(|| "an account credential names no account (id)".to_string())).map(|id| Credential::Account { id }),
            "vault" => only("vault", &[("id", w.id.is_some())]).map(|()| Credential::Vault { label: w.label }),
            other => Err(format!("a credential is own, account or vault, not {other:?}")),
        }
    }
}

/// What one pass, one agent's day and one night may spend on a runner, and how much of the notes it may be given. A cap left
/// out is the build's own.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Caps {
    pub pass_usd: Option<f64>,
    pub agent_day_usd: Option<f64>,
    pub night_usd: Option<f64>,
    pub max_input_tokens: Option<u64>,
}

/// One runner of a group.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunnerConfig {
    pub id: String,
    pub kind: Kind,
    #[serde(default)]
    pub harness: String,
    #[serde(default)]
    pub route: String,
    /// An assistant runner: the connection's id. Empty for the other kinds.
    #[serde(default)]
    pub connection: String,
    pub model: String,
    #[serde(default)]
    pub credential: Credential,
    #[serde(default)]
    pub caps: Caps,
    /// Credit the person wants used up: it may be used past the reserve.
    #[serde(default)]
    pub spend_down: bool,
}

/// The longest runner id.
const MAX_ID: usize = 40;

impl RunnerConfig {
    /// Whether the runner could be called: the reason when it could not.
    pub fn validate(&self) -> Result<(), String> {
        let id = self.id.as_str();
        if id.is_empty() || id.len() > MAX_ID || !id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_') {
            return Err(format!("runner id {id:?} is not 1 to {MAX_ID} lower-case letters, digits, - or _"));
        }
        if self.model.trim().is_empty() {
            return Err(format!("runner {id}: no model"));
        }
        match self.kind {
            Kind::Harness => self.validate_harness()?,
            Kind::Route => self.validate_route()?,
            Kind::Assistant => self.validate_assistant()?,
        }
        self.validate_caps()
    }

    fn validate_harness(&self) -> Result<(), String> {
        let id = self.id.as_str();
        if !self.route.is_empty() {
            return Err(format!("runner {id}: a harness runner names no route"));
        }
        adapter_for(&self.harness).map_err(|e| format!("runner {id}: {e}"))?;
        match &self.credential {
            Credential::Own => Ok(()),
            Credential::Account { id: account } if !account.trim().is_empty() => Ok(()),
            Credential::Account { .. } => Err(format!("runner {id}: an account credential names no account")),
            Credential::Vault { .. } => Err(format!("runner {id}: a harness runner runs on a login, not a Vault key")),
        }
    }

    fn validate_assistant(&self) -> Result<(), String> {
        let id = self.id.as_str();
        if !self.harness.is_empty() || !self.route.is_empty() {
            return Err(format!("runner {id}: an assistant runner names no harness or route"));
        }
        if self.connection.trim().is_empty() {
            return Err(format!("runner {id}: an assistant runner names its connection"));
        }
        match self.credential {
            Credential::Own => Ok(()),
            _ => Err(format!("runner {id}: an assistant runs on its own connection: leave the credential out")),
        }
    }

    fn validate_route(&self) -> Result<(), String> {
        let id = self.id.as_str();
        if !self.harness.is_empty() {
            return Err(format!("runner {id}: a route runner names no harness"));
        }
        let route = catalog::route(&self.route).ok_or_else(|| format!("runner {id}: there is no model route {:?}", self.route))?;
        if route.call_model(&self.model).is_none() {
            return Err(format!("runner {id}: {} does not serve {:?}", route.label, self.model));
        }
        match &self.credential {
            Credential::Vault { label } if label.as_deref().is_some_and(|l| l.trim().is_empty()) => Err(format!("runner {id}: the Vault entry's label is empty")),
            Credential::Vault { .. } => Ok(()),
            _ => Err(format!("runner {id}: a route runner uses a Vault key (leave the label out for the route's own)")),
        }
    }

    fn validate_caps(&self) -> Result<(), String> {
        let id = self.id.as_str();
        for (name, cap) in [("pass_usd", self.caps.pass_usd), ("agent_day_usd", self.caps.agent_day_usd), ("night_usd", self.caps.night_usd)] {
            if cap.is_some_and(|c| !c.is_finite() || c < 0.0) {
                return Err(format!("runner {id}: {name} is not a number of at least 0"));
            }
        }
        if self.caps.max_input_tokens == Some(0) {
            return Err(format!("runner {id}: max_input_tokens is 0"));
        }
        Ok(())
    }
}

/// How a pass is left once checked: applied on its own, or waits for the person.
pub const MODES: [&str; 3] = ["autonomous", "review", "wait"];

/// The orders runners are tried in.
pub const ORDERS: [&str; 2] = ["fixed", "quota"];

/// A group's runners as written: the proposers' and the checkers' lists, with ids that are unique across both.
pub fn validate_lists(group: &str, proposers: &[RunnerConfig], checkers: &[RunnerConfig]) -> Result<(), String> {
    let mut seen: Vec<&str> = Vec::new();
    for r in proposers.iter().chain(checkers) {
        r.validate().map_err(|e| format!("group {group:?}: {e}"))?;
        if seen.contains(&r.id.as_str()) {
            return Err(format!("group {group:?}: two runners have the id {:?}", r.id));
        }
        seen.push(r.id.as_str());
    }
    for r in checkers {
        if r.kind != Kind::Route {
            return Err(format!("group {group:?}: checker {:?} is not a route: a checker is asked for a verdict on a route", r.id));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "dream_runners_tests.rs"]
mod tests;
