// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `skill.learned.list` and `skill.learned.set_archived`.

use super::*;
use crate::backend::learned_skills::record::Record;
use serde_json::{json, Value};

async fn call(state: &AppState, command: &str, data: Value) -> Value {
    let (engine, mut rx) = WshRpcEngine::new();
    register(&engine, state);
    engine.handle_message(RpcMessage { command: command.to_string(), reqid: "req-1".to_string(), data: Some(data), ..Default::default() });
    let resp = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv()).await.unwrap().unwrap();
    assert!(resp.error.is_empty(), "{command}: {}", resp.error);
    resp.data.unwrap_or(Value::Null)
}

async fn row(state: &AppState, id: &str) -> Value {
    let listed = call(state, COMMAND_SKILL_LEARNED_LIST, json!({})).await;
    listed.as_array().unwrap().iter().find(|s| s["id"] == id).unwrap().clone()
}

#[tokio::test]
async fn a_learned_skill_is_listed_archived_and_restored() {
    let state = crate::server::tests::test_state();
    let made = call(&state, COMMAND_SKILL_CATALOG_UPSERT, json!({"name": "learned-rpc-t", "skill_type": "agent-skill", "content": "c"})).await;
    let id = made["id"].as_str().unwrap();
    let record = Record { agent: "a1".to_string(), taught_by: vec![7], ..Record::default() };
    state.identity_store.learned_skill_put(id, &record).unwrap();

    let first = row(&state, id).await;
    assert_eq!((&first["name"], &first["agent"], &first["taught_by"]), (&json!("learned-rpc-t"), &json!("a1"), &json!([7])));

    let set = |archived: bool| json!({"skill_id": id, "archived": archived});
    assert_eq!(call(&state, COMMAND_SKILL_LEARNED_SET_ARCHIVED, set(true)).await["changed"], json!(true));
    assert_eq!(row(&state, id).await["state"], json!("archived"));
    assert_eq!(call(&state, COMMAND_SKILL_LEARNED_SET_ARCHIVED, set(true)).await["changed"], json!(false));
    assert_eq!(call(&state, COMMAND_SKILL_LEARNED_SET_ARCHIVED, set(false)).await["changed"], json!(true));
    assert_ne!(row(&state, id).await["state"], json!("archived"));
}
