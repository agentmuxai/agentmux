// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::agents::test_agent_def;

fn add(state: &AppState, id: &str, provider: &str) {
    let mut def = test_agent_def(id, id, provider, "host", 0, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
}

fn ids(v: &Value) -> Vec<String> {
    v.as_array().unwrap().iter().map(|a| a["id"].as_str().unwrap().to_string()).collect()
}

fn two_groups() -> Value {
    let model = |route: &str| crate::backend::model_gateway::catalog::route(route).unwrap().default_model;
    json!([
        { "id": "muse", "selector": { "include": [{ "provider": "muse" }] },
          "proposers": [{ "id": "bedrock-haiku", "kind": "route", "route": "bedrock", "model": model("bedrock"), "credential": { "kind": "vault" } }] },
        { "id": "all", "selector": { "include": [{ "all": true }] },
          "proposers": [{ "id": "or-free", "kind": "route", "route": "openrouter", "model": model("openrouter"), "credential": { "kind": "vault" } }] }
    ])
}

#[tokio::test]
async fn a_draft_is_previewed_with_who_dreams_where_and_each_runners_level() {
    let state = crate::server::tests::test_state();
    add(&state, "gv-muse", "muse");
    add(&state, "gv-claude", "claude");
    let answer = view(&state, Some(&two_groups()), 0);
    assert_eq!(answer["error"], Value::Null);
    assert_eq!(answer["draft"], true);
    let groups = answer["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 2);
    // Both groups pick the muse agent; the more specific one wins and the other is named, so an overlap is not silent.
    assert_eq!(ids(&groups[0]["preview"]["agents"]), ["gv-muse"]);
    assert_eq!(groups[0]["preview"]["dreams_here"][0]["id"], "gv-muse");
    assert_eq!(groups[0]["preview"]["dreams_here"][0]["also"][0], "all");
    assert_eq!(groups[1]["preview"]["count"], 2);
    let here = groups[1]["preview"]["dreams_here"].as_array().unwrap();
    assert_eq!(ids(&Value::Array(here.clone())), ["gv-claude"]);
    // The level of a route runner is its route's: Bedrock is the person's own cloud, OpenRouter passes the request on.
    assert_eq!(groups[0]["proposers"][0]["level"], "private");
    assert_eq!(groups[1]["proposers"][0]["level"], "limited");
}

#[tokio::test]
async fn a_list_that_cannot_be_read_is_answered_with_the_reason_and_no_groups() {
    let state = crate::server::tests::test_state();
    let bad = json!([{ "id": "g", "selector": { "include": [] } }]);
    let answer = view(&state, Some(&bad), 0);
    assert!(answer["error"].as_str().unwrap().contains("includes no agents"));
    assert_eq!(answer["groups"], json!([]));
}

#[tokio::test]
async fn with_no_draft_and_nothing_saved_there_are_no_groups_and_no_error() {
    let state = crate::server::tests::test_state();
    let answer = view(&state, None, 0);
    assert_eq!(answer["groups"], json!([]));
    assert_eq!(answer["error"], Value::Null);
    assert_eq!(answer["draft"], false);
}
