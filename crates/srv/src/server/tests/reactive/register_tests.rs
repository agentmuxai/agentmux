// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `POST /agentmux/reactive/register` through its handler, on a data folder of its own so the
//! registry files it writes never reach the real one.

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use serde_json::{json, Value};

use super::{handle_reactive_register, RegisterRequest};
use crate::backend::obj::Block;
use crate::backend::storage::agents::test_agent_def;
use crate::data_env_tests::DataEnv;
use crate::server::tests::test_state;
use crate::server::AppState;

/// A unique name, so the process-wide registry never sees one test's name in another.
fn unique(prefix: &str) -> String {
    format!("{prefix}-{}", uuid::Uuid::new_v4().simple())
}

fn pane(state: &AppState, agent_uid: Option<&str>) -> String {
    let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    if let Some(uid) = agent_uid {
        block.meta.insert("agentId".to_string(), json!(uid));
    }
    state.mstore.insert(&mut block).unwrap();
    block.oid
}

/// An agent row; returns (uid, slug).
fn agent(state: &AppState) -> (String, String) {
    let id = unique("reg-agent");
    let mut def = test_agent_def(&id, &id, "claude", "agent", 1, "");
    def.slug = id.clone();
    state.mstore.agent_def_insert(&mut def).unwrap();
    (def.id.clone(), def.slug.clone())
}

async fn register(state: &AppState, name: &str, block: &str) -> (StatusCode, Value) {
    let req: RegisterRequest = serde_json::from_value(json!({ "agent_id": name, "block_id": block })).unwrap();
    let resp = handle_reactive_register(State(state.clone()), None, Json(req)).await;
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test]
async fn a_pane_with_no_agent_registers_under_the_name_sent_as_its_route_name() {
    let _env = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _data = DataEnv::new();
    let state = test_state();
    let block = pane(&state, None);
    let name = unique("Reg Plain");

    let (status, body) = register(&state, &name, &block).await;

    assert_eq!((status, body), (StatusCode::OK, json!({ "success": true })));
    let route = crate::backend::reactive::sanitize::route_name(&name).unwrap();
    assert_eq!(state.reactive_handler.names_for_block(&block), vec![route]);
}

#[tokio::test]
async fn a_name_with_no_route_form_is_a_bad_request_and_registers_nothing() {
    let _env = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _data = DataEnv::new();
    let state = test_state();
    let block = pane(&state, None);

    let (status, body) = register(&state, "", &block).await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].is_string(), "{body}");
    assert!(state.reactive_handler.names_for_block(&block).is_empty());
}

#[tokio::test]
async fn registering_the_same_pane_again_under_a_new_name_renames_it() {
    let _env = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _data = DataEnv::new();
    let state = test_state();
    let block = pane(&state, None);
    let (first, second) = (unique("reg-first"), unique("reg-second"));

    assert_eq!(register(&state, &first, &block).await.0, StatusCode::OK);
    assert_eq!(register(&state, &second, &block).await.0, StatusCode::OK);

    assert_eq!(state.reactive_handler.names_for_block(&block), vec![second]);
}

#[tokio::test]
async fn a_pane_that_belongs_to_one_agent_is_refused_under_another_agents_name() {
    let _env = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _data = DataEnv::new();
    let state = test_state();
    let ((mine_uid, _mine), (_theirs_uid, theirs)) = (agent(&state), agent(&state));
    let block = pane(&state, Some(&mine_uid));

    let (status, body) = register(&state, &theirs, &block).await;

    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(body.to_string().contains("belongs to another agent"), "{body}");
    assert!(state.reactive_handler.names_for_block(&block).is_empty(), "nothing was registered");
}

#[tokio::test]
async fn an_agents_own_pane_registers_under_its_own_slug() {
    let _env = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _data = DataEnv::new();
    let state = test_state();
    let (uid, slug) = agent(&state);
    let block = pane(&state, Some(&uid));

    let (status, body) = register(&state, &slug, &block).await;

    assert_eq!((status, body), (StatusCode::OK, json!({ "success": true })));
    assert!(state.reactive_handler.names_for_block(&block).iter().any(|n| n.eq_ignore_ascii_case(&slug)));
}
