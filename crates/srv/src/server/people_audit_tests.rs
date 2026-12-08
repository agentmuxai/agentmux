// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::rpc_types::{RpcContext, RpcMessage};
use crate::backend::storage::people::PersonRow;
use crate::server::tests::test_state;
use serde_json::json;
use std::time::Duration;

const SAM: &str = "acct:4f2a9c";
const STRANGER: &str = "loc:77aa10";

async fn call(ctx: RpcContext, state: &AppState, data: serde_json::Value) -> Result<serde_json::Value, String> {
    let (engine, mut rx) = WshRpcEngine::new();
    register(&engine, state);
    engine.set_rpc_context(ctx);
    engine.handle_message(RpcMessage { command: COMMAND_PEOPLE_AUDIT_PREVIEW.to_string(), reqid: "req-1".to_string(), data: Some(data), ..Default::default() });
    let resp = tokio::time::timeout(Duration::from_secs(10), rx.recv()).await.unwrap().unwrap();
    if resp.error.is_empty() {
        Ok(resp.data.unwrap_or_default())
    } else {
        Err(resp.error)
    }
}

fn state_with_sam() -> AppState {
    let state = test_state();
    state.work_store.people_person_upsert(&PersonRow { person_id: SAM.into(), name: "Sam".into(), sources: vec!["lan".into()], ..Default::default() }, 100).unwrap();
    state
}

#[tokio::test]
async fn an_agent_connection_and_an_unproven_one_cannot_preview() {
    let state = state_with_sam();
    state.work_store.people_grant(SAM, "audit_agents", "uid-korp", "read", "operator", "", 1_000).unwrap();
    for ctx in [RpcContext { agent_id: "posa".to_string(), ..Default::default() }, RpcContext::default()] {
        let err = call(ctx, &state, json!({ "person_id": SAM })).await.unwrap_err();
        assert!(err.contains("FORBIDDEN"), "{err}");
    }
}

#[tokio::test]
async fn a_preview_refuses_everyone_with_nothing_shared_the_same_way() {
    let state = state_with_sam();
    // One of your people with nothing shared, and someone who is not one of your people.
    for who in [SAM, STRANGER, "not-an-id"] {
        let err = call(RpcContext::operator_for_tests(), &state, json!({ "person_id": who })).await.unwrap_err();
        assert!(err.contains("NOT_SHARED"), "{who}: {err}");
    }
    // A share whose agent is not in the registry gives nothing either.
    state.work_store.people_grant(SAM, "audit_agents", "uid-no-such-agent", "read", "operator", "", 1_000).unwrap();
    let err = call(RpcContext::operator_for_tests(), &state, json!({ "person_id": SAM })).await.unwrap_err();
    assert!(err.contains("NOT_SHARED"), "{err}");
    // A kind that is never shown is refused by name, not searched.
    let err = call(RpcContext::operator_for_tests(), &state, json!({ "person_id": SAM, "kinds": ["jekt"] })).await.unwrap_err();
    assert!(err.contains("NOT_SHARED"), "{err}");
}
