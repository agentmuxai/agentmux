// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who an Agents node selects (SPEC_DREAMS_ANY_RUNNER_HARNESS_MODEL_CREDENTIAL §3.2): the shared `agent_selector` read
//! against what is true of each agent on this machine now. It reads and calls no model and starts no agent, so the
//! drone's `app_query` block and a builder's preview give one answer.

use std::collections::HashMap;

use serde_json::{json, Value};

use super::AppState;
use crate::backend::agent_runtime_state::AgentRuntimeState;
use agentmux_srv_core::agent_selector::{Decision, Facts, Selector};

/// The most agents one answer lists; the count says how many matched.
pub(crate) const MAX_LISTED: usize = 200;

/// One agent of this machine and what the selector says about it.
pub(crate) struct Chosen {
    pub facts: Facts,
    pub name: String,
    pub decision: Decision,
}

/// The selector a node carries, or why it cannot be used. `account` and `group` are not read by the node yet, and a
/// clause that asked would match nothing, so they are refused rather than left to select no one.
pub(crate) fn parse(raw: &Value) -> Result<Selector, String> {
    if raw.to_string().contains("{{") {
        return Err("the selector is fixed in the graph: a {{reference}} cannot choose which agents it picks".to_string());
    }
    let selector: Selector = serde_json::from_value(raw.clone()).map_err(|e| format!("the selector is not understood: {e}"))?;
    if selector.include.is_empty() {
        return Err("the selector has no `include` clause: give `{\"all\": true}` or a predicate".to_string());
    }
    for (side, clauses) in [("include", &selector.include), ("exclude", &selector.exclude)] {
        for (i, clause) in clauses.iter().enumerate() {
            clause.validate().map_err(|e| format!("{side} clause {}: {e}", i + 1))?;
            if clause.account.is_some() || clause.group.is_some() {
                return Err(format!("{side} clause {}: `account` and `group` are not read by this node yet", i + 1));
            }
        }
    }
    Ok(selector)
}

/// Every agent of this machine with the selector's decision. Blocking: reads the store. Agents are in id order, so
/// two answers to the same question are the same list.
pub(crate) fn resolve(state: &AppState, selector: &Selector, now_ms: u64) -> Vec<Chosen> {
    let settings = state.config_watcher.get_settings().extra.clone();
    // Whether each agent runs, and the model it is on as `Agents list` shows it.
    let live: HashMap<String, (bool, String)> = crate::server::agent_runtime::list(state, now_ms)
        .into_iter()
        .map(|r| (r.agent_id, (!matches!(r.state, AgentRuntimeState::Stopped | AgentRuntimeState::Error), r.model_id.or(r.model_label).unwrap_or_default())))
        .collect();
    let mut chosen: Vec<Chosen> = state
        .mstore
        .agent_def_list()
        .unwrap_or_default()
        .iter()
        .filter(|d| d.is_seeded != 1 && d.user_hidden == 0)
        .map(|def| {
            let mut facts = super::dream_scope::facts_of(state, &settings, def);
            let (running, model) = live.get(&def.id).cloned().unwrap_or_default();
            facts.state = if running { "running" } else { "stopped" }.to_string();
            // An agent on its harness's own sign-in has no route model of its own to read.
            if facts.model.is_empty() {
                facts.model = model;
            }
            let decision = selector.decide(&facts);
            Chosen { facts, name: def.name.clone(), decision }
        })
        .collect();
    chosen.sort_by(|a, b| a.facts.id.cmp(&b.facts.id));
    chosen
}

/// The answer: the agents picked, each with the include clause that picked it, and the agents an exclude clause removed.
pub(crate) fn answer(chosen: &[Chosen]) -> Value {
    let row = |c: &Chosen| {
        json!({
            "id": c.facts.id,
            "name": c.name,
            "host": c.facts.host,
            "seat": c.facts.seat,
            "provider": c.facts.provider,
            "model": c.facts.model,
            "runtime": if c.facts.container { "container" } else { "native" },
            "privacy_level": c.facts.privacy.as_str(),
        })
    };
    let picked: Vec<&Chosen> = chosen.iter().filter(|c| matches!(c.decision, Decision::Included { .. })).collect();
    let agents: Vec<Value> = picked
        .iter()
        .take(MAX_LISTED)
        .map(|c| {
            let mut v = row(c);
            if let Decision::Included { clause } = c.decision {
                v["matched_by"] = json!(clause);
            }
            v
        })
        .collect();
    let excluded: Vec<Value> = chosen
        .iter()
        .filter_map(|c| match c.decision {
            Decision::Excluded { clause } => Some(json!({ "id": c.facts.id, "name": c.name, "excluded_by": clause })),
            _ => None,
        })
        .take(MAX_LISTED)
        .collect();
    json!({ "count": picked.len(), "truncated": picked.len() > MAX_LISTED, "agents": agents, "excluded": excluded })
}

#[cfg(test)]
#[path = "tests/agents_selection_tests.rs"]
mod tests;
