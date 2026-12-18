// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `model` of `Agents update` for a Muse Code agent: the model its `session/start` asks Muse for (`modelId`).
//!
//! It writes the model where the launch reads it: `agent:runtime` on each of the agent's panes, and the agent's remembered
//! runtime, so a pane opened later starts on it. Then its panes restart at the end of their turn, with their session, which is
//! moved to the model when it is resumed. A model is accepted when it is a Muse catalog id; which models the plan offers is Muse's
//! to say (each agent may be signed in to another plan), and a session that cannot open on the model opens on Muse's default,
//! with a note in the pane. Effort is not set here: Muse takes it per model, in its own pane.

use axum::http::StatusCode;
use serde_json::{json, Value};

use super::agent_lifecycle::{refuse, Refusal};
use super::agent_runtime_pick::Picked;
use crate::backend::blockcontroller::msp_protocol::is_muse_model_id;
use crate::backend::storage::AgentDefinition;
use crate::server::state::AppState;

fn bad(message: impl Into<String>) -> Refusal {
    refuse(StatusCode::BAD_REQUEST, format!("INVALID_ARG: {}", message.into()))
}

/// Whether the agent runs Muse Code.
pub(super) fn is_muse(state: &AppState, agent: &AgentDefinition) -> bool {
    crate::backend::providers::resolve_provider_alias(&state.id_store.resolve_effective_provider_id(agent)) == "muse"
}

/// Why `model` cannot be given to a Muse agent, or none: it is not a Muse catalog id.
fn check_model(model: &str) -> Result<(), Refusal> {
    if is_muse_model_id(model) {
        return Ok(());
    }
    Err(bad(format!("{model} is not a Muse model id: use one Muse lists for the plan, such as muse-spark-1.3")))
}

/// Make the pick.
pub(super) fn pick(state: &AppState, agent: &AgentDefinition, model: Option<&str>, effort: Option<&str>) -> Result<Picked, Refusal> {
    if effort.is_some() {
        return Err(bad("a Muse Code agent's effort is set in Muse's own pane, not here: give the model alone"));
    }
    let model = model.ok_or_else(|| bad("give the model"))?;
    check_model(model)?;
    let panes = crate::server::account_episodes::panes_of(state, &agent.id);
    let remembered = super::agent_runtime_pick::remembered_with(state, agent, Some(model), None)?;
    for pane in &panes {
        let mut runtime = pane.meta.get("agent:runtime").and_then(Value::as_object).cloned().unwrap_or_default();
        runtime.insert("model".to_string(), json!(model));
        let updates = vec![("agent:runtime", Value::Object(runtime))];
        crate::server::prep::set_block_meta(state, &[pane.oid.as_str()], &updates);
    }
    state
        .mstore
        .agent_last_runtime_set(&agent.id, &remembered)
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents update: {e}")))?;
    let (restarted, next_turn, failed) = crate::server::account_episodes::restart_panes_of(state, &agent.id);
    for why in &failed {
        tracing::warn!(agent = %agent.slug, why, "Agents update: a Muse pane was not restarted on the new model");
    }
    Ok(Picked { model: Some(model.to_string()), effort: None, panes: panes.len(), restarted, next_turn, failed })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_claude_alias_is_not_a_muse_model() {
        for alias in ["sonnet", "opus", "claude-fable-5-2", "muse-", ""] {
            assert!(check_model(alias).is_err(), "{alias}");
        }
    }

    #[test]
    fn a_muse_catalog_id_is_accepted() {
        assert!(check_model("muse-spark-1.3").is_ok());
        assert!(check_model("muse-wonder-1.0").is_ok());
    }
}
