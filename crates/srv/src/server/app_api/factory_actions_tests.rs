// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The Factory tool's setup actions through the route an agent's call takes: a container agent makes a factory, changes it
// and undoes it by its own token, everything is recorded as that agent, a board it may not see is not found, and a bad call
// is refused with a status the agent can act on.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde_json::{json, Value};

use crate::backend::storage::agents::test_agent_def;
use crate::server::caller::Caller;
use crate::server::factory_agent::handle_factory;
use crate::server::tests::test_state;
use crate::server::AppState;
use agentmux_common::time::now_ms;

/// An agent of this machine's registry: `(uid, slug)`.
fn agent(state: &AppState, name: &str, agent_type: &str) -> (String, String) {
    let id = uuid::Uuid::new_v4().to_string();
    let mut def = test_agent_def(&id, name, "claude", agent_type, 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    let def = state.mstore.agent_def_get(&id).unwrap().unwrap();
    (def.id, def.slug)
}

/// One call to `POST /api/v1/factory/<action>` as the agent whose token is `uid`, naming itself `slug`.
async fn call(state: &AppState, who: &(String, String), action: &str, mut body: Value) -> (StatusCode, Value) {
    body["agent_id"] = json!(who.1);
    let caller = Some(axum::Extension(Caller::Agent { uid: who.0.clone() }));
    let resp = handle_factory(State(state.clone()), caller, Path(action.to_string()), Json(body)).await;
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test]
async fn a_container_agent_makes_a_factory_changes_it_and_undoes_it_by_its_own_token() {
    let state = test_state();
    let boxed = agent(&state, "Box-agent", "container");

    let (status, listed) = call(&state, &boxed, "templates", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert!(listed["templates"].as_array().unwrap().iter().any(|t| t["id"] == "software"), "{listed}");
    let (status, one) = call(&state, &boxed, "template", json!({ "id": "software" })).await;
    assert_eq!((status, one["template"]["id"].clone()), (StatusCode::OK, json!("software")), "{one}");

    let (status, made) = call(&state, &boxed, "create", json!({ "template": "software", "name": "Box line", "agents": [boxed.1], "staff": "none" })).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let slug = made["board"]["slug"].as_str().unwrap().to_string();
    let created = made["change_set"].as_str().unwrap().to_string();

    let (status, changed) = call(&state, &boxed, "change", json!({ "board": slug, "patch": { "limits": { "progress": { "wip": 2, "enforce": true } } } })).await;
    assert_eq!(status, StatusCode::OK, "{changed}");

    let (status, led) = call(&state, &boxed, "ledger", json!({ "board": slug })).await;
    assert_eq!(status, StatusCode::OK, "{led}");
    let kinds: Vec<&str> = led["changes"].as_array().unwrap().iter().map(|c| c["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, vec!["change", "create"]);
    assert!(led["changes"].as_array().unwrap().iter().all(|c| c["actor"] == boxed.1.as_str() && c["actor_kind"] == "agent"), "every change names the agent, never the person: {led}");

    let (status, out) = call(&state, &boxed, "export", json!({ "board": slug })).await;
    assert_eq!(status, StatusCode::OK, "{out}");

    // It reads the line it made, what is stuck on it, and the boards it sees.
    let (status, line) = call(&state, &boxed, "line", json!({ "board": slug })).await;
    assert_eq!(status, StatusCode::OK, "{line}");
    assert_eq!((line["stages"].as_array().unwrap().len(), line["template"].clone()), (8, json!("software@1")));
    let (status, stuck) = call(&state, &boxed, "bottlenecks", json!({ "board": slug, "limit": 3 })).await;
    assert_eq!((status, stuck["stuck"].clone()), (StatusCode::OK, json!([])), "{stuck}");
    let (status, boards) = call(&state, &boxed, "boards", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{boards}");
    assert!(boards["boards"].as_array().unwrap().iter().any(|b| b["slug"] == slug.as_str() && b["factory"] == true), "{boards}");

    let (status, undone) = call(&state, &boxed, "undo", json!({ "board": slug, "change_set": created })).await;
    assert_eq!(status, StatusCode::OK, "{undone}");
    assert_eq!(undone["archived"], true);
    let board = state.work_store.work_board_resolve(Some(&slug), now_ms()).unwrap();
    assert!(board.archived, "the board the call made is archived by its undo");
    assert!(state.work_store.factory_record_get(&board.id).unwrap().is_none());
}

#[tokio::test]
async fn another_agent_does_not_see_a_board_it_is_not_named_on_and_a_call_without_a_token_is_refused() {
    let state = test_state();
    let owner = agent(&state, "Owner-agent", "claude");
    let outsider = agent(&state, "Outsider-agent", "claude");
    let (_, made) = call(&state, &owner, "create", json!({ "template": "research", "name": "Mine", "agents": [owner.1], "staff": "none" })).await;
    let slug = made["board"]["slug"].as_str().unwrap().to_string();

    let (status, body) = call(&state, &outsider, "ledger", json!({ "board": slug })).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, body) = call(&state, &outsider, "retire", json!({ "board": slug })).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    let resp = handle_factory(State(state.clone()), None, Path("templates".to_string()), Json(json!({ "agent_id": owner.1 }))).await;
    assert_eq!(resp.status(), StatusCode::FORBIDDEN, "no token, no agent to act for");
}

#[tokio::test]
async fn a_bad_call_is_refused_with_a_status_and_the_reasons_to_fix() {
    let state = test_state();
    let tess = agent(&state, "Tess-agent", "claude");

    let (status, body) = call(&state, &tess, "create", json!({ "template": "no-such-template" })).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, body) = call(&state, &tess, "create", json!({})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, body) = call(&state, &tess, "create", json!({ "template": "software", "staff": "everyone" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, body) = call(&state, &tess, "create", json!({ "agents": "not a list", "template": "software" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let mut plan = call(&state, &tess, "template", json!({ "id": "software" })).await.1["template"].clone();
    plan["stages"] = json!([]);
    let (status, body) = call(&state, &tess, "create", json!({ "plan": plan })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().is_some_and(|e| !e.is_empty()), "{body}");

    let (status, body) = call(&state, &tess, "nothing", json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}
