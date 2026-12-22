// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The dream groups as the Dreams settings panel and the `Dreams` tool read them (SPEC_DREAMS_ANY_RUNNER_HARNESS_MODEL_CREDENTIAL
//! §3.6): each group with the agents its selector picks now, who of them dreams under it, and every runner with its privacy
//! level. The list is the saved `dreams:groups`, or a `draft` the panel is still editing, so the preview shows a change before it
//! is saved. It reads and calls no model and changes nothing.

use serde_json::{json, Value};

use super::agents_selection::{answer, resolve};
use super::dream_walk::runner_of;
use super::AppState;
use crate::backend::memory::dream_groups::{never_ids, parse_groups, place, Group, Place, SETTING_GROUPS, SETTING_NEVER};

/// The answer for `draft` when given, else for the saved setting. A list that cannot be read is answered with the reason and no
/// groups, because the panel shows the fault beside what the person typed.
pub(crate) fn view(state: &AppState, draft: Option<&Value>, now_ms: i64) -> Value {
    let now_ms = now_ms.max(0) as u64;
    let settings = state.config_watcher.get_settings().extra.clone();
    let source = draft.or_else(|| settings.get(SETTING_GROUPS));
    let groups = match parse_groups(source) {
        Ok(groups) => groups,
        Err(error) => return json!({ "groups": [], "never": never_ids(settings.get(SETTING_NEVER)), "error": error, "draft": draft.is_some() }),
    };
    let rows: Vec<Value> = groups.iter().map(|g| group_row(state, &groups, g, &settings, now_ms)).collect();
    json!({ "groups": rows, "never": never_ids(settings.get(SETTING_NEVER)), "error": Value::Null, "draft": draft.is_some() })
}

fn group_row(state: &AppState, groups: &[Group], g: &Group, settings: &std::collections::HashMap<String, Value>, now_ms: u64) -> Value {
    let chosen = resolve(state, &g.selector, now_ms);
    let mut preview = answer(&chosen);
    // The agents that dream under this group (it is the most specific match, or listed first), and the groups that also match them.
    let mut dreams: Vec<Value> = Vec::new();
    for c in &chosen {
        if let Place::Group { id, also } = place(groups, &c.facts) {
            if id == g.id {
                dreams.push(json!({ "id": c.facts.id, "also": also }));
            }
        }
    }
    preview["dreams_here"] = Value::Array(dreams);
    let runners = |list: &[crate::backend::memory::dream_runners::RunnerConfig]| -> Vec<Value> {
        list.iter()
            .map(|cfg| {
                let mut v = serde_json::to_value(cfg).unwrap_or(Value::Null);
                v["level"] = json!(runner_of(settings, cfg, false).level.as_str());
                v
            })
            .collect()
    };
    json!({
        "id": g.id,
        "name": g.name,
        "selector": g.selector,
        "mode": g.mode,
        "order": g.order,
        "proposers": runners(&g.proposers),
        "checkers": runners(&g.checkers),
        "preview": preview,
    })
}

#[cfg(test)]
#[path = "tests/dream_groups_view_tests.rs"]
mod tests;
