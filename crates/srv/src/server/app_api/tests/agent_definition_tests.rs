// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Agents update`, `bundles`, `hide` and `unhide`, through the handlers.

use super::*;
use crate::backend::reactive::handler::get_global_handler;
use crate::backend::storage::agents::test_agent_def;
use crate::backend::storage::AgentDefinition;
use crate::server::tests::test_state;

fn agent(state: &AppState, name: &str) -> AgentDefinition {
    let id = uuid::Uuid::new_v4().to_string();
    let mut def = test_agent_def(&id, name, "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    state.mstore.agent_def_get(&id).unwrap().unwrap()
}

fn caller_of(d: Option<&AgentDefinition>) -> Option<Extension<Caller>> {
    d.map(|d| Extension(Caller::Agent { uid: d.id.clone() }))
}

async fn body_of(resp: Response) -> (StatusCode, Value) {
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn update_call(state: &AppState, by: Option<&AgentDefinition>, req: Value) -> (StatusCode, Value) {
    body_of(handle_agent_update(State(state.clone()), caller_of(by), Json(serde_json::from_value(req).unwrap())).await).await
}

async fn bundles_call(state: &AppState, by: Option<&AgentDefinition>, req: Value) -> (StatusCode, Value) {
    body_of(handle_agent_bundles(State(state.clone()), caller_of(by), Json(serde_json::from_value(req).unwrap())).await).await
}

fn audited(by: &AgentDefinition) -> Vec<crate::backend::reactive::AuditLogEntry> {
    get_global_handler().get_audit_log(usize::MAX).into_iter().filter(|e| e.source_agent.as_deref() == Some(by.slug.as_str())).collect()
}

#[tokio::test]
async fn an_update_changes_only_the_fields_given_and_is_recorded_under_the_caller() {
    let state = test_state();
    let (me, target) = (agent(&state, "Editor"), agent(&state, "Edited"));
    let (status, body) = update_call(&state, Some(&me), json!({ "agent": target.slug, "description": "Reviews diffs", "auto_start": true, "idle_timeout_minutes": 30 })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["changed"], json!(["description", "auto_start", "idle_timeout_minutes"]));
    let after = state.mstore.agent_def_get(&target.id).unwrap().unwrap();
    assert_eq!((after.description.as_str(), after.auto_start, after.idle_timeout_minutes), ("Reviews diffs", 1, 30));
    assert_eq!((after.name.as_str(), after.slug.as_str(), after.provider.as_str()), (target.name.as_str(), target.slug.as_str(), "claude"));
    assert_eq!(after.working_directory, target.working_directory, "a field not given stays");
    let log = audited(&me);
    assert!(log.iter().any(|e| e.success && e.reason.as_deref().is_some_and(|r| r.contains("changed description, auto_start, idle_timeout_minutes"))), "{log:?}");
}

#[tokio::test]
async fn an_update_switches_an_agents_message_digest_on_and_off() {
    let state = test_state();
    let (me, target) = (agent(&state, "Editor"), agent(&state, "Edited"));
    let enabled = || crate::backend::message_digest::enabled(&state.mstore, &target.id);
    assert!(!enabled(), "off by default");
    let (status, body) = update_call(&state, Some(&me), json!({ "agent": target.slug, "message_digest": true })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["changed"], json!(["message_digest"]));
    assert!(body["note"].as_str().unwrap().contains("applies at once"), "{body}");
    assert!(enabled());
    let (status, body) = update_call(&state, Some(&me), json!({ "agent": target.slug, "message_digest": false })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!enabled());
}

#[tokio::test]
async fn an_update_with_nothing_to_change_or_a_bad_value_is_refused_and_recorded() {
    let state = test_state();
    let (me, target) = (agent(&state, "Editor"), agent(&state, "Edited"));
    let (status, body) = update_call(&state, Some(&me), json!({ "agent": target.slug })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("nothing to change"), "{body}");
    let (status, _) = update_call(&state, Some(&me), json!({ "agent": target.slug, "idle_timeout_minutes": -2 })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = update_call(&state, Some(&me), json!({ "agent": "no-such-agent", "icon": "x" })).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(audited(&me).iter().filter(|e| !e.success).count(), 3);
}

#[test]
fn a_field_that_decides_what_runs_or_where_traffic_goes_is_not_taken() {
    for field in ["shell", "provider_flags", "working_directory", "model_vendor_base_url"] {
        let parsed = serde_json::from_value::<UpdateRequest>(json!({ "agent": "a", field: "x" }));
        assert!(parsed.is_err(), "{field} must be refused by name");
    }
}

#[tokio::test]
async fn a_request_without_an_agent_token_is_refused() {
    let state = test_state();
    let target = agent(&state, "Edited");
    let (status, body) = update_call(&state, None, json!({ "agent": target.slug, "icon": "x" })).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert_eq!(state.mstore.agent_def_get(&target.id).unwrap().unwrap().icon, target.icon);
}

#[tokio::test]
async fn bundles_are_read_set_in_order_and_an_unknown_or_blank_one_is_refused() {
    let state = test_state();
    let (me, target) = (agent(&state, "Editor"), agent(&state, "Edited"));
    for (id, blank) in [("b1", false), ("b2", false), ("blank", true)] {
        let mut b: crate::backend::storage::bundles::Bundle =
            serde_json::from_value(json!({ "id": id, "name": id, "mcp_servers": "[]", "skills": "[]" })).unwrap();
        b.is_blank = blank;
        state.id_store.bundle_upsert(&b).unwrap();
    }
    let (status, body) = bundles_call(&state, Some(&me), json!({ "agent": target.slug, "bundle_ids": ["b2", "b1", "b2"] })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["bundle_ids"], json!(["b2", "b1"]));
    let (_, read) = bundles_call(&state, Some(&me), json!({ "agent": target.slug })).await;
    assert_eq!(read["bundle_ids"], json!(["b2", "b1"]));
    let (status, _) = bundles_call(&state, Some(&me), json!({ "agent": target.slug, "bundle_ids": ["nope"] })).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = bundles_call(&state, Some(&me), json!({ "agent": target.slug, "bundle_ids": ["blank"] })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let rules = serde_json::from_value(json!({ "id": "g1", "name": "Rules", "is_global": true })).unwrap();
    state.id_store.bundle_upsert_with_version(&rules, "armory-ui", "", "human", "{}").unwrap();
    assert!(state.id_store.bundle_delete("g1").unwrap());
    let (status, body) = bundles_call(&state, Some(&me), json!({ "agent": target.slug, "bundle_ids": ["g1"] })).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "a deleted entry is not one to pick: {body}");
    assert_eq!(state.mstore.agent_bundle_ids(&target.id).unwrap(), ["b2", "b1"], "a refused list leaves the stored one");
}

#[tokio::test]
async fn only_a_seeded_template_can_be_hidden() {
    let state = test_state();
    let (me, mine) = (agent(&state, "Lead"), agent(&state, "Mine"));
    let req = json!({ "template": mine.slug });
    let (status, body) = body_of(handle_agent_hide(State(state.clone()), caller_of(Some(&me)), Json(serde_json::from_value(req).unwrap())).await).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(body["error"].as_str().unwrap().contains("delete"), "{body}");
    assert_eq!(state.mstore.agent_def_get(&mine.id).unwrap().unwrap().user_hidden, 0);
}

// ---- route and model on a model route ----

fn on_route(state: &AppState, who: &AgentDefinition) {
    crate::backend::model_gateway::launch::set_choice(&state.mstore, &who.id, "claude", "openrouter", "").unwrap();
}

/// The route's key, in the Vault.
fn with_route_key(state: &AppState) {
    crate::backend::vault::seal::use_test_key();
    let entry: crate::backend::vault::NewEntry = serde_json::from_value(json!({ "kind": "api-key", "label": "OpenRouter API key", "parts": { "value": "sk-or-test" } })).unwrap();
    crate::backend::vault::create(&state.identity_store, entry).unwrap();
}

#[tokio::test]
async fn the_model_changes_on_the_route_the_agent_is_on_and_the_agent_can_leave_the_route() {
    let state = test_state();
    let (me, target) = (agent(&state, "Editor"), agent(&state, "Routed"));
    on_route(&state, &target);
    with_route_key(&state);
    let token = crate::backend::model_gateway::token::token_for(&target.slug, &target.id, "openrouter");

    let (status, body) = update_call(&state, Some(&me), json!({ "agent": target.slug, "model": "deepseek/deepseek-v4-pro-0813" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["changed"], json!(["model"]));
    let saved = crate::backend::model_gateway::launch::choice_of(&state.mstore, &target.id).unwrap();
    assert_eq!((saved.route.as_str(), saved.model.as_str()), ("openrouter", "deepseek/deepseek-v4-pro-0813"));
    let back = crate::backend::model_gateway::switch::previous_of(&state.mstore, &target.id).unwrap();
    assert_eq!((back.route.as_str(), back.model.as_str()), ("openrouter", "deepseek/deepseek-v4.1-flash-1017"), "the panel's Back row");

    let (status, body) = update_call(&state, Some(&me), json!({ "agent": target.slug, "model": "gpt-5" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("does not serve"), "{body}");

    let (status, body) = update_call(&state, Some(&me), json!({ "agent": target.slug, "route": "" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["changed"], json!(["route"]));
    assert!(crate::backend::model_gateway::launch::choice_of(&state.mstore, &target.id).is_none());
    assert!(crate::backend::model_gateway::token::grant_for(&token).is_none(), "its token stops working at once");
}

#[tokio::test]
async fn a_stopped_agent_that_leaves_its_route_leaves_the_refusal_of_the_routes_key() {
    let state = test_state();
    let (me, target) = (agent(&state, "Editor"), agent(&state, "Refused"));
    on_route(&state, &target);
    let mut pane = crate::backend::obj::Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    let failed = crate::backend::blockcontroller::core::META_LAST_FAILURE;
    for (key, value) in [("agentId", json!(target.id)), (crate::persist_subscriber::parked::PARKED_META_KEY, json!(true)), (failed, json!({ "code": "route_refused", "title": "Refused" }))] {
        pane.meta.insert(key.to_string(), value);
    }
    state.mstore.insert(&mut pane).unwrap();
    let (status, body) = update_call(&state, Some(&me), json!({ "agent": target.slug, "route": "" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!state.mstore.get::<crate::backend::obj::Block>(&pane.oid).unwrap().unwrap().meta.contains_key(failed), "the route's refusal stays with the route");
}

#[tokio::test]
async fn an_update_does_not_put_an_agent_on_a_route_because_that_spends_the_persons_key() {
    let state = test_state();
    let (me, target) = (agent(&state, "Editor"), agent(&state, "Plain"));
    let (status, body) = update_call(&state, Some(&me), json!({ "agent": target.slug, "route": "openrouter" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("not on a model route"), "{body}");
    // A model that is not Claude's is no pick for a Claude agent on its own login, and no way onto a route.
    let (status, body) = update_call(&state, Some(&me), json!({ "agent": target.slug, "model": "deepseek/deepseek-v4-pro-0813" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("not a Claude model"), "{body}");
    assert!(crate::backend::model_gateway::launch::choice_of(&state.mstore, &target.id).is_none());
    let (status, body) = update_call(&state, Some(&me), json!({ "agent": target.slug, "route": "" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn an_agent_changing_its_model_is_limited_to_six_an_hour() {
    let state = test_state();
    let (me, target) = (agent(&state, "Editor"), agent(&state, "Thrasher"));
    on_route(&state, &target);
    with_route_key(&state);
    let models = ["deepseek/deepseek-v4-pro-0813", "deepseek/deepseek-v4.1-flash-1017"];
    for _ in 0..8 {
        let (status, _) = update_call(&state, Some(&me), json!({ "agent": target.slug, "model": "gpt-5" })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "a refused change is not one of the six");
    }
    for i in 0..crate::backend::model_gateway::switch::AGENT_SWITCHES_PER_HOUR {
        let (status, body) = update_call(&state, Some(&me), json!({ "agent": target.slug, "model": models[i % 2] })).await;
        assert_eq!(status, StatusCode::OK, "{i}: {body}");
    }
    let (status, body) = update_call(&state, Some(&me), json!({ "agent": target.slug, "model": models[0] })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("times an hour"), "{body}");
}

#[tokio::test]
async fn a_leader_sets_and_resets_a_workers_spend_cap_and_a_worker_may_only_lower_its_own() {
    use crate::backend::model_gateway::cap::{self, DEFAULT_AGENT_CAP_USD};
    let state = test_state();
    let (leader, worker, stranger) = (agent(&state, "Lead"), agent(&state, "Work"), agent(&state, "Stranger"));
    crate::backend::model_gateway::launch::set_choice(&state.mstore, &worker.id, "claude", "openrouter", "").unwrap();
    state
        .mstore
        .agent_content_set(&crate::backend::storage::content::AgentContent {
            agent_id: worker.id.clone(),
            content_type: crate::backend::agent_seat::WORKER_OF_CONTENT.to_string(),
            content: json!({ "agent": leader.slug, "id": leader.id }).to_string(),
            updated_at: 1,
        })
        .unwrap();
    assert_eq!(cap::agent_cap(&state.mstore, &state.config_watcher.get_settings().extra, &worker.id), Some(DEFAULT_AGENT_CAP_USD));

    let (status, body) = update_call(&state, Some(&leader), json!({ "agent": worker.slug, "spend_cap_usd": 40 })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(cap::agent_cap(&state.mstore, &state.config_watcher.get_settings().extra, &worker.id), Some(40.0));
    let log = audited(&leader);
    assert!(log.iter().any(|e| e.success && e.reason.as_deref().is_some_and(|r| r.contains(&format!("spend cap ${DEFAULT_AGENT_CAP_USD:.2} to $40.00")))), "the audit row says from and to: {log:?}");

    let (status, body) = update_call(&state, Some(&stranger), json!({ "agent": worker.slug, "spend_cap_usd": 5 })).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, _) = update_call(&state, Some(&worker), json!({ "agent": worker.slug, "spend_cap_usd": 80 })).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "an agent does not raise its own cap");
    let (status, _) = update_call(&state, Some(&worker), json!({ "agent": worker.slug, "spend_cap_usd": "none" })).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "nor lift it");
    let (status, _) = update_call(&state, Some(&worker), json!({ "agent": worker.slug, "reset_spend_today": true })).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "nor reset its day");
    let (status, body) = update_call(&state, Some(&worker), json!({ "agent": worker.slug, "spend_cap_usd": 10 })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(cap::agent_cap(&state.mstore, &state.config_watcher.get_settings().extra, &worker.id), Some(10.0));

    let (status, body) = update_call(&state, Some(&leader), json!({ "agent": worker.slug, "reset_spend_today": true })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = update_call(&state, Some(&leader), json!({ "agent": worker.slug, "spend_cap_usd": "lots" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn an_agent_on_its_own_login_has_no_spend_cap_to_set_or_reset() {
    let state = test_state();
    let (leader, worker) = (agent(&state, "Lead"), agent(&state, "Login"));
    state
        .mstore
        .agent_content_set(&crate::backend::storage::content::AgentContent {
            agent_id: worker.id.clone(),
            content_type: crate::backend::agent_seat::WORKER_OF_CONTENT.to_string(),
            content: json!({ "agent": leader.slug, "id": leader.id }).to_string(),
            updated_at: 1,
        })
        .unwrap();
    for body in [json!({ "spend_cap_usd": 40 }), json!({ "reset_spend_today": true })] {
        let mut req = body;
        req["agent"] = json!(worker.slug);
        let (status, answer) = update_call(&state, Some(&leader), req).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
        assert!(answer["error"].as_str().unwrap().contains("not on a model route"), "{answer}");
    }
}

#[tokio::test]
async fn a_refused_spend_change_leaves_the_rest_of_the_request_unapplied() {
    let state = test_state();
    let (stranger, target) = (agent(&state, "Stranger"), agent(&state, "Target"));
    let (status, _) = update_call(&state, Some(&stranger), json!({ "agent": target.slug, "description": "changed", "spend_cap_usd": 5 })).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let after = state.mstore.agent_def_get(&target.id).unwrap().unwrap();
    assert_eq!(after.description, target.description, "the description was not applied");
    let (status, _) = update_call(&state, Some(&stranger), json!({ "agent": stranger.slug, "spend_cap_usd": 0.004 })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "a cap under a cent is refused, not read back as none");
}

// Agents update model / effort for an agent on its own login: the choice the pane's picker makes.
mod runtime_pick {
    use super::*;
    use crate::sagas::park_agents_tests::{seed_block, seed_workspace};

    async fn pane_of(state: &AppState, agent: &AgentDefinition, extra: Value) -> String {
        let (_ws, tabs) = seed_workspace(state, 1).await;
        let mut meta = json!({
            "view": "agent",
            "agentId": agent.id,
            "agentProvider": "claude",
            "cmd:args": ["-p", "--model", "sonnet", "--effort", "high", "--verbose"],
            "agent:runtime": { "model": "sonnet", "effort": "high", "permissionMode": "plan" },
        });
        for (k, v) in extra.as_object().unwrap() {
            meta[k] = v.clone();
        }
        seed_block(state, &tabs[0], meta).await
    }

    fn block_meta(state: &AppState, block: &str) -> crate::backend::obj::MetaMapType {
        state.mstore.must_get::<crate::backend::obj::Block>(block).unwrap().meta
    }

    #[tokio::test]
    async fn a_model_pick_sets_what_the_panes_picker_sets_and_the_next_launch_runs_on_it() {
        let state = test_state();
        let (me, target) = (agent(&state, "Asker"), agent(&state, "Maop"));
        let block = pane_of(&state, &target, json!({})).await;
        let (status, body) = update_call(&state, Some(&me), json!({ "agent": target.slug, "model": "claude-fable-5-2" })).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["changed"], json!(["model"]));
        assert_eq!(body["applied"]["panes"], 1);
        assert_eq!(body["applied"]["model"], "claude-fable-5-2");
        let meta = block_meta(&state, &block);
        assert_eq!(meta["agent:runtime"], json!({ "model": "claude-fable-5-2", "effort": "high", "permissionMode": "plan" }), "the rest of the runtime stays");
        let args: Vec<String> = meta["cmd:args"].as_array().unwrap().iter().map(|a| a.as_str().unwrap().to_string()).collect();
        assert_eq!(args, ["-p", "--verbose"], "the stored argv no longer carries its own model or effort");
        // What the next launch is given: the new model, and the effort the runtime says.
        let launched = crate::backend::agent_runtime::with_runtime_flags(&meta, args);
        assert_eq!(launched, ["-p", "--verbose", "--model", "claude-fable-5-2", "--effort", "high"]);
        // A closed agent opens on it too.
        assert!(state.mstore.agent_last_runtime_get(&target.id).unwrap().contains("claude-fable-5-2"));
        let log = audited(&me);
        assert!(log.iter().any(|e| e.success && e.reason.as_deref().is_some_and(|r| r.contains("changed model of"))), "{log:?}");
    }

    #[tokio::test]
    async fn an_effort_pick_changes_only_the_effort() {
        let state = test_state();
        let (me, target) = (agent(&state, "Asker"), agent(&state, "Lowly"));
        let block = pane_of(&state, &target, json!({})).await;
        let (status, body) = update_call(&state, Some(&me), json!({ "agent": target.slug, "effort": "max" })).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["changed"], json!(["effort"]));
        assert_eq!(block_meta(&state, &block)["agent:runtime"]["model"], "sonnet");
        assert_eq!(block_meta(&state, &block)["agent:runtime"]["effort"], "max");
    }

    #[tokio::test]
    async fn what_cannot_be_picked_is_refused_by_name_and_changes_nothing() {
        let state = test_state();
        let (me, target) = (agent(&state, "Asker"), agent(&state, "Fixed"));
        let block = pane_of(&state, &target, json!({})).await;
        let before = block_meta(&state, &block);
        for (req, wants) in [
            (json!({ "model": "gpt-9" }), "not a Claude model"),
            (json!({ "model": "claude opus" }), "not a Claude model"),
            (json!({ "effort": "ultra" }), "not an effort"),
        ] {
            let mut req = req;
            req["agent"] = json!(target.slug);
            let (status, body) = update_call(&state, Some(&me), req).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
            assert!(body["error"].as_str().unwrap().contains(wants), "{body}");
        }
        assert_eq!(block_meta(&state, &block), before);
        assert!(state.mstore.agent_last_runtime_get(&target.id).unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_model_the_definition_fixes_or_a_model_server_of_its_own_is_not_overridden() {
        let state = test_state();
        let me = agent(&state, "Asker");
        let pinned = agent(&state, "Pinned");
        pane_of(&state, &pinned, json!({ "agent:provider_flags": "--model opus" })).await;
        let (status, body) = update_call(&state, Some(&me), json!({ "agent": pinned.slug, "model": "sonnet" })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(body["error"].as_str().unwrap().contains("provider flags"), "{body}");
        // Its effort is still the agent's to change.
        let (status, body) = update_call(&state, Some(&me), json!({ "agent": pinned.slug, "effort": "low" })).await;
        assert_eq!(status, StatusCode::OK, "{body}");

        let served = agent(&state, "Served");
        pane_of(&state, &served, json!({ "cmd:env": { "ANTHROPIC_BASE_URL": "http://192.0.2.64:11434", "ANTHROPIC_MODEL": "flint:40b-a2b" } })).await;
        let (status, body) = update_call(&state, Some(&me), json!({ "agent": served.slug, "model": "sonnet" })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(body["error"].as_str().unwrap().contains("env_set"), "{body}");
    }

    #[tokio::test]
    async fn another_harness_than_claude_is_refused_with_where_its_model_is_set() {
        let state = test_state();
        let me = agent(&state, "Asker");
        let mut def = test_agent_def(&uuid::Uuid::new_v4().to_string(), "Gem", "gemini", "host", 1, "");
        state.mstore.agent_def_insert(&mut def).unwrap();
        let (status, body) = update_call(&state, Some(&me), json!({ "agent": def.slug, "model": "sonnet" })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(body["error"].as_str().unwrap().contains("picker"), "{body}");
    }

    // An empty model or effort names nothing: refused by name before any pane is rewritten or restarted, not
    // after a pick that changed nothing and then "nothing to change" (#2626).
    #[tokio::test]
    async fn an_empty_model_or_effort_is_refused_by_name_before_anything_is_written() {
        let state = test_state();
        let (me, target) = (agent(&state, "Asker"), agent(&state, "Blank"));
        let block = pane_of(&state, &target, json!({})).await;
        let before = block_meta(&state, &block);
        for (req, wants) in [
            (json!({ "model": "" }), "model is empty"),
            (json!({ "model": "   " }), "model is empty"),
            (json!({ "effort": " " }), "effort is empty"),
            (json!({ "model": "opus", "effort": "" }), "effort is empty"),
        ] {
            let mut req = req;
            req["agent"] = json!(target.slug);
            let (status, body) = update_call(&state, Some(&me), req).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
            assert!(body["error"].as_str().unwrap().contains(wants), "{body}");
        }
        assert_eq!(block_meta(&state, &block), before, "no pane was rewritten");
        assert!(state.mstore.agent_last_runtime_get(&target.id).unwrap().is_empty());
    }

    // A custom server in the definition (its saved environment or its model vendor URL) is what the next open
    // restores, with no pane open as well as with one: the pick would be saved and then ignored (#2626).
    #[tokio::test]
    async fn a_model_pick_is_refused_for_a_definition_pointed_at_a_server_of_its_own() {
        let state = test_state();
        let me = agent(&state, "Asker");
        let in_env = agent(&state, "EnvServed");
        state
            .mstore
            .agent_content_set(&crate::backend::storage::store::AgentContent {
                agent_id: in_env.id.clone(),
                content_type: crate::backend::agent_env::CONTENT_TYPE.to_string(),
                content: "ANTHROPIC_BASE_URL=http://192.0.2.64:11434\nANTHROPIC_MODEL=flint:40b-a2b\n".to_string(),
                updated_at: 1,
            })
            .unwrap();
        let mut structured = test_agent_def(&uuid::Uuid::new_v4().to_string(), "UrlServed", "claude", "host", 1, "");
        structured.model_vendor_base_url = "http://192.0.2.64:11434".to_string();
        state.mstore.agent_def_insert(&mut structured).unwrap();
        for target in [&in_env, &structured] {
            let (status, body) = update_call(&state, Some(&me), json!({ "agent": target.slug, "model": "sonnet" })).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
            assert!(body["error"].as_str().unwrap().contains("env_set"), "{body}");
            assert!(state.mstore.agent_last_runtime_get(&target.id).unwrap().is_empty(), "nothing was remembered");
            // Its effort is not the server's to decide.
            let (status, body) = update_call(&state, Some(&me), json!({ "agent": target.slug, "effort": "low" })).await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
    }

    #[tokio::test]
    async fn the_definitions_own_flags_are_checked_when_no_pane_is_open() {
        let state = test_state();
        let me = agent(&state, "Asker");
        let mut def = test_agent_def(&uuid::Uuid::new_v4().to_string(), "Fixed Flags", "claude", "host", 1, "");
        def.provider_flags = "--model opus --effort high".to_string();
        state.mstore.agent_def_insert(&mut def).unwrap();
        for req in [json!({ "model": "sonnet" }), json!({ "effort": "low" })] {
            let mut req = req;
            req["agent"] = json!(def.slug);
            let (status, body) = update_call(&state, Some(&me), req).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
            assert!(body["error"].as_str().unwrap().contains("provider flags"), "{body}");
        }
        assert!(state.mstore.agent_last_runtime_get(&def.id).unwrap().is_empty(), "nothing was remembered over the operator's flag");
    }
}

// `fresh` on a model change: a new session on the new model, not the old conversation resumed.
mod fresh_on_a_model_change {
    use super::*;
    use crate::backend::obj::{meta_get_string, Block};
    use crate::sagas::park_agents_tests::{seed_block, seed_workspace};

    const PRO: &str = "deepseek/deepseek-v4-pro-0813";

    /// A pane of `who` that holds a saved session, on the host or in a container.
    async fn pane_of(state: &AppState, who: &AgentDefinition, mode: &str) -> String {
        let (_ws, tabs) = seed_workspace(state, 1).await;
        seed_block(state, &tabs[0], json!({ "view": "agent", "agentId": who.id, "agentProvider": "claude", "agentMode": mode, "agent:sessionid": "sess-old" })).await
    }

    fn session_of(state: &AppState, block: &str) -> String {
        meta_get_string(&state.mstore.must_get::<Block>(block).unwrap().meta, "agent:sessionid", "")
    }

    fn model_of(state: &AppState, who: &AgentDefinition) -> String {
        crate::backend::model_gateway::launch::choice_of(&state.mstore, &who.id).unwrap().model
    }

    #[tokio::test]
    async fn a_change_without_fresh_warns_that_the_conversation_is_resumed() {
        let state = test_state();
        let (me, target) = (agent(&state, "Editor"), agent(&state, "Routed"));
        on_route(&state, &target);
        with_route_key(&state);
        let (status, body) = update_call(&state, Some(&me), json!({ "agent": target.slug, "model": PRO })).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let warning = body["warning"].as_str().unwrap_or_default();
        assert!(warning.contains("resumed") && warning.contains("fresh: true"), "{body}");
    }

    #[tokio::test]
    async fn fresh_changes_the_model_and_a_stopped_pane_forgets_the_session_it_would_resume() {
        let state = test_state();
        let (me, target) = (agent(&state, "Editor"), agent(&state, "Routed"));
        on_route(&state, &target);
        with_route_key(&state);
        let block = pane_of(&state, &target, "host").await;
        let (status, body) = update_call(&state, Some(&me), json!({ "agent": target.slug, "model": PRO, "fresh": true, "handoff": "Task 31427: the next step is the card." })).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["changed"], json!(["model"]));
        assert!(body.get("warning").is_none(), "a fresh session has no conversation to warn about: {body}");
        assert_eq!(model_of(&state, &target), PRO);
        assert_eq!(session_of(&state, &block), "", "nothing is left for its next start to resume");
    }

    #[tokio::test]
    async fn a_container_pane_starts_fresh_on_a_model_change_as_a_host_pane_does() {
        let state = test_state();
        let (me, target) = (agent(&state, "Editor"), agent(&state, "Routed"));
        on_route(&state, &target);
        with_route_key(&state);
        let block = pane_of(&state, &target, "container").await;
        let (status, body) = update_call(&state, Some(&me), json!({ "agent": target.slug, "model": PRO, "fresh": true, "handoff": "Task 48260: the next step is the card." })).await;
        assert_eq!(status, StatusCode::OK, "a container agent is no longer refused: {body}");
        assert_eq!(body["changed"], json!(["model"]));
        assert!(body.get("warning").is_none(), "a fresh session has no conversation to warn about: {body}");
        assert_eq!(model_of(&state, &target), PRO);
        assert_eq!(session_of(&state, &block), "", "a stopped container pane forgets the session it would resume");
    }

    #[tokio::test]
    async fn a_handoff_over_the_limit_is_refused_before_the_model_changes() {
        let state = test_state();
        let (me, target) = (agent(&state, "Editor"), agent(&state, "Routed"));
        on_route(&state, &target);
        with_route_key(&state);
        let before = model_of(&state, &target);
        let long = "x".repeat(4_001);
        let (status, body) = update_call(&state, Some(&me), json!({ "agent": target.slug, "model": PRO, "fresh": true, "handoff": long })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(body["error"].as_str().unwrap().contains("4000") || body["error"].as_str().unwrap().contains("4,000"), "{body}");
        assert_eq!(model_of(&state, &target), before);
    }
}

#[tokio::test]
async fn compact_at_is_set_by_an_acp_agent_itself_and_is_refused_where_it_does_nothing() {
    let state = test_state();
    let other = agent(&state, "Bystander");
    let id = uuid::Uuid::new_v4().to_string();
    let mut def = test_agent_def(&id, "Compactor", "agy", "host", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    let target = state.mstore.agent_def_get(&id).unwrap().unwrap();
    let own = || crate::backend::compact_point::own(&state.mstore, &target.id);
    let set = |by: &AgentDefinition, agent: &AgentDefinition, value: Value| {
        let (state, by, req) = (state.clone(), by.clone(), json!({ "agent": agent.slug, "compact_at": value }));
        async move { update_call(&state, Some(&by), req).await }
    };

    let (status, body) = set(&target, &target, json!(150_000)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["changed"], json!(["compact_at"]));
    assert!(body["note"].as_str().unwrap().contains("/compact"), "{body}");
    assert_eq!(own(), Some(150_000));

    for bad in [json!(20_000), json!("150K"), json!(-1)] {
        let (status, body) = set(&target, &target, bad.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {body}");
    }
    let (status, body) = set(&other, &target, json!(200_000)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "not its leader: {body}");
    let (status, body) = set(&other, &other, json!(200_000)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "a Claude agent: {body}");
    assert_eq!(own(), Some(150_000), "a refusal changes nothing");

    let (status, body) = set(&target, &target, json!("default")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(own(), None);
}
