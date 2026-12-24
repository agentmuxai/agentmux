// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Memory action "history_search"` through the router: only the caller's own history layer,
//! whatever `agent_id` names, and never another agent's topics or entries.

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use serde_json::Value;
use tower::ServiceExt;

use crate::backend::storage::history_layer::{kind, Entry, Topic};
use crate::server::routes::build_router;
use crate::server::tests::{test_state, token_for, M4_ACTOR_COUNTERS};
use crate::server::AppState;

fn put(state: &AppState, agent_id: &str, id: &str, topic: &str, text: &str, at: i64) {
    let entry = Entry {
        agent_id: agent_id.into(),
        id: id.into(),
        topic_id: topic.into(),
        kind: kind::DECISION.into(),
        text: text.into(),
        session_id: "s1".into(),
        first_pos: 0,
        last_pos: 3,
        quote: "q".into(),
        pass_id: "p".into(),
        created_at_ms: at,
        ..Default::default()
    };
    state.id_store.history_entry_put(&entry).unwrap();
}

async fn get(state: &AppState, token: Option<&str>, query: &str) -> (StatusCode, Value) {
    let mut req = Request::builder()
        .method(Method::GET)
        .uri(format!("/api/v1/agent/memory/history/search?{query}"))
        .header("X-AuthKey", "test-secret-key");
    if let Some(t) = token {
        req = req.header("X-Agent-Token", t);
    }
    let resp = build_router(state.clone()).oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test]
async fn a_search_needs_the_callers_token() {
    let state = test_state();
    let (status, body) = get(&state, None, "agent_id=a&query=secret").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(body["error"].as_str().unwrap_or_default().contains("must carry that agent's token"), "{body}");
}

#[tokio::test]
async fn a_search_returns_only_the_token_agents_own_layer() {
    let _counters = M4_ACTOR_COUNTERS.lock().await;
    let state = test_state();
    let a = token_for(&state, "a");
    let b = token_for(&state, "b");
    state
        .id_store
        .history_topic_put(&Topic { agent_id: "uid-a".into(), id: "t1".into(), name: "Deploys".into(), description: "release shipping".into(), last_seen_ms: 10 })
        .unwrap();
    state
        .id_store
        .history_topic_put(&Topic { agent_id: "uid-b".into(), id: "t1".into(), name: "Deploys".into(), description: "another agent".into(), last_seen_ms: 20 })
        .unwrap();
    put(&state, "uid-a", "e1", "t1", "the release we agreed", 10);
    put(&state, "uid-b", "e1", "t1", "another agent's secret release", 20);

    let (status, found) = get(&state, Some(&a), "agent_id=a&query=release").await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found["total"], 1);
    assert_eq!(found["entries"][0]["text"], "the release we agreed");
    assert_eq!(found["topics"][0]["description"], "release shipping");
    assert_eq!(found["query"], "release");

    // The name in the query string does not select another agent's layer.
    let (status, found) = get(&state, Some(&a), "agent_id=b&query=secret").await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found["total"], 0, "a token names the layer, not the agent_id parameter");

    let (status, found) = get(&state, Some(&b), "agent_id=a&query=secret").await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found["total"], 1);
    assert_eq!(found["entries"][0]["agent_id"], "uid-b");
}

#[tokio::test]
async fn a_token_whose_agent_is_gone_is_refused() {
    let _counters = M4_ACTOR_COUNTERS.lock().await;
    let state = test_state();
    state.mstore.attach_token_index().unwrap();
    let gone = state.mstore.agent_token_ensure("uid-gone").unwrap();
    let (status, body) = get(&state, Some(&gone), "agent_id=uid-gone&query=x").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(body["error"].as_str().unwrap_or_default().contains("calling agent uid-gone not found"), "{body}");
}

#[tokio::test]
async fn the_search_passes_filters_and_limit() {
    let _counters = M4_ACTOR_COUNTERS.lock().await;
    let state = test_state();
    let token = token_for(&state, "a");
    let mut fact = Entry {
        agent_id: "uid-a".into(),
        id: "e1".into(),
        topic_id: "t1".into(),
        kind: kind::FACT.into(),
        text: "alpha and beta".into(),
        session_id: "s1".into(),
        first_pos: 0,
        last_pos: 1,
        quote: "q".into(),
        pass_id: "p".into(),
        created_at_ms: 10,
        ..Default::default()
    };
    state.id_store.history_entry_put(&mut fact).unwrap();
    put(&state, "uid-a", "e2", "t2", "alpha only", 20);

    let (status, found) = get(&state, Some(&token), "agent_id=a&query=alpha&kind=fact&topic=t1&limit=1").await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found["total"], 1);
    assert_eq!(found["entries"].as_array().unwrap().len(), 1);
    assert_eq!(found["entries"][0]["id"], "e1");
    assert!(found["topics"].as_array().unwrap().is_empty(), "topics narrow to the requested topic");

    let (_, found) = get(&state, Some(&token), "agent_id=a&query=alpha&limit=1").await;
    assert_eq!(found["total"], 2);
    assert_eq!(found["entries"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn the_query_is_part_of_the_answer() {
    let _counters = M4_ACTOR_COUNTERS.lock().await;
    let state = test_state();
    let token = token_for(&state, "a");
    let (status, found) = get(&state, Some(&token), "agent_id=a&query=%20%20").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(found["query"], "  ");
    assert_eq!(found["total"], 0);
    assert!(found["topics"].as_array().unwrap().is_empty());
    assert!(found["entries"].as_array().unwrap().is_empty());
}
