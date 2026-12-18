// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `model` and `effort` of `Agents update` for an agent on an ACP harness (Grok Build, Pi, OpenCode, ...): the choice the
//! pane's Model and Effort menu makes (`frontend/app/view/agent/harness-options.ts`), by an agent.
//!
//! The menu keeps a pick on the pane (`agent:harness-choice`) and moves the open session to it with
//! `session/set_config_option` (`AcpController::switch_harness_option`). This does the same for each of the agent's panes,
//! and remembers the pick for the agent (its remembered runtime), so a pane opened later starts on it.
//!
//! A model or effort is accepted only if the harness itself listed it (`harness_options`): what it reported the last time
//! it ran, or in the pane's session. Anything else is refused naming what it offers. The answer says, for the agent's
//! panes, what was applied to a running session, what waits for the session to open, and what the harness refused, with
//! its own reason.

use axum::http::StatusCode;
use serde_json::{json, Value};

use super::agent_lifecycle::{refuse, Refusal};
use crate::backend::blockcontroller::acp::{AcpController, SESSION_NOT_OPEN};
use crate::backend::harness_options::{self, CHOICE_META_KEY};
use crate::backend::model_catalog::CatalogModel;
use crate::backend::obj::{Block, MetaMapType};
use crate::backend::storage::AgentDefinition;
use crate::server::state::AppState;

fn bad(message: impl Into<String>) -> Refusal {
    refuse(StatusCode::BAD_REQUEST, format!("INVALID_ARG: {}", message.into()))
}

/// What a pick did, for the answer.
pub(super) struct Picked {
    pub(super) model: Option<String>,
    pub(super) effort: Option<String>,
    panes: usize,
    applied: usize,
    pending: usize,
    refused: Vec<String>,
}

impl Picked {
    /// The answer's `applied` object.
    pub(super) fn to_json(&self) -> Value {
        let when = if self.panes == 0 {
            "the agent has no pane open: it opens on this choice"
        } else if self.pending > 0 {
            "pending for a pane whose session is not open yet: the choice applies when it opens"
        } else if self.applied > 0 {
            "applied to the running session: no restart is needed"
        } else {
            "nothing was applied"
        };
        json!({
            "model": self.model,
            "effort": self.effort,
            "panes": self.panes,
            "applied_now": self.applied,
            "pending_until_launch": self.pending,
            "refused": self.refused,
            "when": when,
        })
    }
}

/// Whether the agent runs on an ACP harness, whose model and effort the harness itself lists (Claude and Codex keep their own).
pub(super) fn is_harness(state: &AppState, agent: &AgentDefinition) -> bool {
    harness_id(state, agent).is_some()
}

fn harness_id(state: &AppState, agent: &AgentDefinition) -> Option<&'static str> {
    let canonical = crate::backend::providers::resolve_provider_alias(&state.id_store.resolve_effective_provider_id(agent));
    let provider = crate::backend::providers::get_provider(canonical)?;
    (!matches!(provider.id, "claude" | "codex") && provider.controller_type_str() == "acp").then_some(provider.id)
}

fn ids(offered: &[CatalogModel]) -> String {
    offered.iter().map(|m| m.id.as_str()).collect::<Vec<_>>().join(", ")
}

/// Refuse a model the harness did not list, naming the ones it did.
fn check_model(offered: &[CatalogModel], model: &str) -> Result<(), Refusal> {
    if offered.is_empty() {
        return Err(bad("the harness has not reported its models yet: open the agent once, then choose one it lists"));
    }
    if offered.iter().any(|m| m.id == model) {
        return Ok(());
    }
    Err(bad(format!("the harness does not list {model} as a model; it offers: {}", ids(offered))))
}

/// The pane's reported effort levels (`agent:harness-options`), as values.
fn pane_levels(meta: &MetaMapType) -> Vec<String> {
    let levels = meta.get(harness_options::META_KEY).and_then(|o| o.pointer("/effort/levels")).and_then(Value::as_array);
    levels.map(|l| l.iter().filter_map(|v| v.get("value").and_then(Value::as_str)).map(str::to_string).collect()).unwrap_or_default()
}

/// The model the pane's session runs, as the harness reported it.
fn pane_model(meta: &MetaMapType) -> Option<String> {
    meta.get(harness_options::META_KEY).and_then(|o| o.pointer("/model/current")).and_then(Value::as_str).map(str::to_string)
}

/// The efforts the model the agent will run takes: the model's own list when the harness gives one per model, else the
/// levels a pane's session reported.
fn known_efforts(offered: &[CatalogModel], panes: &[Block], model: Option<&str>, remembered_model: Option<&str>) -> Vec<String> {
    let running = panes.iter().find_map(|p| pane_model(&p.meta));
    let named = model.map(str::to_string).or(running).or_else(|| remembered_model.map(str::to_string));
    let own = named.and_then(|n| offered.iter().find(|m| m.id == n)).map(|m| m.efforts.clone()).unwrap_or_default();
    if !own.is_empty() {
        return own;
    }
    panes.iter().map(|p| pane_levels(&p.meta)).find(|l| !l.is_empty()).unwrap_or_default()
}

fn check_effort(levels: &[String], effort: &str) -> Result<(), Refusal> {
    if levels.is_empty() {
        return Err(bad("the harness has not reported the effort levels it takes: open the agent once, then choose one it lists"));
    }
    if levels.iter().any(|l| l == effort) {
        return Ok(());
    }
    Err(bad(format!("the harness does not list {effort} as an effort for this model; it offers: {}", levels.join(", "))))
}

/// How one pane took the pick.
enum Took {
    Applied,
    Pending,
    Refused(String),
}

/// Move the pane's open session to `model` and `effort`, as the menu does. No controller, or one whose session is not open
/// yet, is a pick that waits.
fn switch(pane: &Block, model: Option<&str>, effort: Option<&str>) -> Took {
    let Some(controller) = crate::backend::blockcontroller::get_controller(&pane.oid) else { return Took::Pending };
    let Some(acp) = controller.as_any().downcast_ref::<AcpController>() else {
        return Took::Refused("this agent's harness has no model to switch".to_string());
    };
    let runtime = tokio::runtime::Handle::current();
    for (kind, value) in [("model", model), ("effort", effort)].into_iter().filter_map(|(k, v)| v.map(|v| (k, v))) {
        match runtime.block_on(acp.switch_harness_option(kind, value)) {
            Ok(()) => {}
            Err(why) if why == SESSION_NOT_OPEN => return Took::Pending,
            Err(why) => return Took::Refused(why),
        }
    }
    Took::Applied
}

/// The pane's saved choice with `model` and `effort` laid over it.
fn choice_with(meta: &MetaMapType, model: Option<&str>, effort: Option<&str>) -> Value {
    let mut choice = meta.get(CHOICE_META_KEY).and_then(Value::as_object).cloned().unwrap_or_default();
    for (key, value) in [("model", model), ("effort", effort)] {
        if let Some(value) = value {
            choice.insert(key.to_string(), json!(value));
        }
    }
    Value::Object(choice)
}

/// Make the pick. The harness's list is checked before anything is written; a pane whose harness refuses keeps its choice.
pub(super) fn pick(state: &AppState, agent: &AgentDefinition, model: Option<&str>, effort: Option<&str>) -> Result<Picked, Refusal> {
    let provider = harness_id(state, agent).ok_or_else(|| bad("this agent does not run on an ACP harness"))?;
    pick_from(state, agent, &harness_options::models_for(provider), model, effort)
}

/// `pick`, against the models the harness reported (`offered`).
fn pick_from(state: &AppState, agent: &AgentDefinition, offered: &[CatalogModel], model: Option<&str>, effort: Option<&str>) -> Result<Picked, Refusal> {
    if let Some(model) = model {
        check_model(offered, model)?;
    }
    let panes = crate::server::account_episodes::panes_of(state, &agent.id);
    let remembered = super::agent_runtime_pick::remembered_with(state, agent, model, effort)?;
    if let Some(effort) = effort {
        let before = state.mstore.agent_last_runtime_get(&agent.id).unwrap_or_default();
        let before_model = serde_json::from_str::<Value>(&before).ok().and_then(|v| v.get("model").and_then(Value::as_str).map(str::to_string));
        check_effort(&known_efforts(offered, &panes, model, before_model.as_deref()), effort)?;
    }
    let (mut applied, mut pending, mut refused) = (0, 0, Vec::new());
    for pane in &panes {
        match switch(pane, model, effort) {
            Took::Refused(why) => refused.push(why),
            took => {
                if matches!(took, Took::Applied) { applied += 1 } else { pending += 1 }
                crate::server::prep::set_block_meta(state, &[pane.oid.as_str()], &[(CHOICE_META_KEY, choice_with(&pane.meta, model, effort))]);
            }
        }
    }
    if !panes.is_empty() && refused.len() == panes.len() {
        return Err(bad(format!("the harness refused it: {}", refused.join("; "))));
    }
    state
        .mstore
        .agent_last_runtime_set(&agent.id, &remembered)
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents update: {e}")))?;
    Ok(Picked { model: model.map(str::to_string), effort: effort.map(str::to_string), panes: panes.len(), applied, pending, refused })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog(id: &str, efforts: &[&str]) -> CatalogModel {
        CatalogModel { id: id.into(), display_name: id.into(), efforts: efforts.iter().map(|e| e.to_string()).collect(), default_effort: None }
    }

    fn pane_with(levels: &[&str], model: &str) -> Block {
        let mut block = Block::default();
        block.oid = "pane-1".into();
        let levels: Vec<Value> = levels.iter().map(|l| json!({ "value": l, "label": l })).collect();
        block.meta.insert(
            harness_options::META_KEY.into(),
            json!({ "model": { "config_id": "model", "current": model }, "effort": { "config_id": "effort", "current": "low", "levels": levels } }),
        );
        block
    }

    #[test]
    fn a_model_the_harness_did_not_list_is_refused_naming_the_ones_it_did() {
        let offered = [catalog("grok-4.7", &[]), catalog("grok-4.6", &[])];
        assert!(check_model(&offered, "grok-4.6").is_ok());
        let why = check_model(&offered, "grok-9").unwrap_err().message;
        assert!(why.contains("does not list grok-9") && why.contains("grok-4.7, grok-4.6"), "{why}");
    }

    #[test]
    fn with_no_list_reported_yet_a_model_is_refused_with_what_to_do() {
        let why = check_model(&[], "grok-4.7").unwrap_err().message;
        assert!(why.contains("open the agent once"), "{why}");
    }

    #[test]
    fn an_effort_is_checked_against_the_models_own_levels_before_the_panes() {
        let offered = [catalog("grok-4.7", &["low", "high"])];
        let panes = [pane_with(&["low", "medium", "high", "max"], "grok-4.7")];
        let levels = known_efforts(&offered, &panes, Some("grok-4.7"), None);
        assert_eq!(levels, ["low", "high"]);
        assert!(check_effort(&levels, "high").is_ok());
        assert!(check_effort(&levels, "max").unwrap_err().message.contains("it offers: low, high"));
    }

    #[test]
    fn a_model_that_lists_no_efforts_takes_the_levels_its_session_reported() {
        let offered = [catalog("grok-4.7", &[])];
        let panes = [pane_with(&["low", "max"], "grok-4.7")];
        assert_eq!(known_efforts(&offered, &panes, None, None), ["low", "max"]);
    }

    #[test]
    fn an_effort_with_no_levels_reported_is_refused() {
        let levels = known_efforts(&[catalog("grok-4.7", &[])], &[], None, Some("grok-4.7"));
        assert!(check_effort(&levels, "high").unwrap_err().message.contains("has not reported the effort levels"));
    }

    #[test]
    fn a_pick_is_laid_over_the_choice_the_pane_already_has() {
        let mut meta = MetaMapType::new();
        meta.insert(CHOICE_META_KEY.into(), json!({ "model": "grok-4.6", "effort": "low" }));
        assert_eq!(choice_with(&meta, None, Some("high")), json!({ "model": "grok-4.6", "effort": "high" }));
        assert_eq!(choice_with(&meta, Some("grok-4.7"), None), json!({ "model": "grok-4.7", "effort": "low" }));
    }

    #[test]
    fn a_pane_with_no_running_harness_takes_the_pick_as_pending() {
        let pane = pane_with(&["low"], "grok-4.7");
        assert!(matches!(switch(&pane, Some("grok-4.7"), None), Took::Pending));
    }

    #[test]
    fn the_answer_says_when_the_choice_takes_effect() {
        let said = |panes, applied, pending| Picked { model: Some("m".into()), effort: None, panes, applied, pending, refused: vec![] }.to_json()["when"].as_str().unwrap().to_string();
        assert!(said(0, 0, 0).contains("opens on this choice"));
        assert!(said(1, 1, 0).contains("applied to the running session"));
        assert!(said(2, 1, 1).contains("pending"));
    }

    fn pi_agent(state: &AppState, name: &str) -> AgentDefinition {
        let id = uuid::Uuid::new_v4().to_string();
        let mut def = crate::backend::storage::agents::test_agent_def(&id, name, "pi", "host", 1, "");
        state.mstore.agent_def_insert(&mut def).unwrap();
        state.mstore.agent_def_get(&id).unwrap().unwrap()
    }

    #[tokio::test]
    async fn a_listed_model_is_kept_on_the_pane_and_remembered_for_the_agent() {
        let state = crate::server::tests::test_state();
        let agent = pi_agent(&state, "Piper");
        let (_ws, tabs) = crate::sagas::park_agents_tests::seed_workspace(&state, 1).await;
        let block = crate::sagas::park_agents_tests::seed_block(&state, &tabs[0], json!({ "view": "agent", "agentId": agent.id })).await;
        let offered = [catalog("model-a", &["low", "high"]), catalog("model-b", &["low", "high"])];
        let picked = pick_from(&state, &agent, &offered, Some("model-b"), Some("high")).map_err(|r| r.message).unwrap();
        assert_eq!((picked.model.as_deref(), picked.pending), (Some("model-b"), 1), "no session is open, so it waits");
        let meta = state.mstore.must_get::<Block>(&block).unwrap().meta;
        assert_eq!(meta[CHOICE_META_KEY], json!({ "model": "model-b", "effort": "high" }));
        let remembered = state.mstore.agent_last_runtime_get(&agent.id).unwrap();
        assert!(remembered.contains("model-b") && remembered.contains("high"), "{remembered}");
    }

    #[tokio::test]
    async fn an_unlisted_model_changes_nothing() {
        let state = crate::server::tests::test_state();
        let agent = pi_agent(&state, "Piper2");
        let (_ws, tabs) = crate::sagas::park_agents_tests::seed_workspace(&state, 1).await;
        let block = crate::sagas::park_agents_tests::seed_block(&state, &tabs[0], json!({ "view": "agent", "agentId": agent.id })).await;
        let before = state.mstore.must_get::<Block>(&block).unwrap().meta;
        let why = pick_from(&state, &agent, &[catalog("model-a", &[])], Some("model-z"), None).err().unwrap().message;
        assert!(why.contains("it offers: model-a"), "{why}");
        assert_eq!(state.mstore.must_get::<Block>(&block).unwrap().meta, before);
        assert!(state.mstore.agent_last_runtime_get(&agent.id).unwrap().is_empty());
    }

    #[tokio::test]
    async fn an_agent_with_no_pane_remembers_the_pick_and_a_pane_opened_later_starts_on_it() {
        let state = crate::server::tests::test_state();
        let agent = pi_agent(&state, "Piper3");
        let picked = pick_from(&state, &agent, &[catalog("model-a", &[])], Some("model-a"), None).map_err(|r| r.message).unwrap();
        assert_eq!(picked.panes, 0);
        let mut meta = MetaMapType::new();
        super::super::agent_open_steps::seed_harness_choice(&mut meta, &state.mstore, &agent, "acp");
        assert_eq!(meta[CHOICE_META_KEY], json!({ "model": "model-a" }));
        let mut other = MetaMapType::new();
        super::super::agent_open_steps::seed_harness_choice(&mut other, &state.mstore, &agent, "persistent");
        assert!(other.is_empty(), "only an ACP harness takes it");
    }

    #[tokio::test]
    async fn a_muse_pane_opened_later_starts_on_the_remembered_model_alone() {
        let state = crate::server::tests::test_state();
        let agent = pi_agent(&state, "Piper4");
        state.mstore.agent_last_runtime_set(&agent.id, r#"{"model":"muse-spark-1.3","effort":"high"}"#).unwrap();
        let mut meta = MetaMapType::new();
        super::super::agent_open_steps::seed_harness_choice(&mut meta, &state.mstore, &agent, "msp");
        assert_eq!(meta[CHOICE_META_KEY], json!({ "model": "muse-spark-1.3" }), "Muse takes the model, not an effort");
    }
}
