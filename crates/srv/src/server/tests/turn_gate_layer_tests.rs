// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::server::tests::test_state;
use axum::extract::State;
use axum::http::Method;
use axum::routing::{get, post};
use axum::{Extension, Router};
use tower::ServiceExt;

async fn ran() -> &'static str {
    "ran"
}

async fn enforce(State(state): State<AppState>, req: Request<Body>, next: Next) -> Response {
    run(GateMode::Enforce, &state, req, next).await
}

async fn shadow(State(state): State<AppState>, req: Request<Body>, next: Next) -> Response {
    run(GateMode::Shadow, &state, req, next).await
}

/// A router with a gated route and a free one, behind the gate in `mode`, whose caller is the agent `uid` (none: no agent).
fn router(state: &AppState, uid: Option<&str>, enforcing: bool) -> Router {
    let app = Router::new()
        .route("/api/v1/agent/delete", post(ran))
        .route("/agentmux/work/act", post(ran))
        .route("/api/v1/agent/memory/read", get(ran))
        .route("/agentmux/reactive/inject", post(ran));
    let app = if enforcing {
        app.route_layer(axum::middleware::from_fn_with_state(state.clone(), enforce))
    } else {
        app.route_layer(axum::middleware::from_fn_with_state(state.clone(), shadow))
    };
    let app = match uid {
        Some(uid) => app.layer(Extension(Caller::Agent { uid: uid.to_string() })),
        None => app,
    };
    app.with_state(state.clone())
}

async fn status(app: Router, method: Method, path: &str) -> StatusCode {
    let req = Request::builder().method(method).uri(path).body(Body::empty()).unwrap();
    app.oneshot(req).await.unwrap().status()
}

fn state_with_agent(uid: &str, block: &str) -> AppState {
    let state = test_state();
    state.reactive_handler.register_agent_full(&format!("Gate {uid}"), block, None, 0, None, Some(uid), "test").unwrap();
    state
}

#[tokio::test]
async fn a_marked_agent_is_refused_a_gated_route_and_not_a_free_one() {
    let state = state_with_agent("gate-layer-uid-1", "gate-layer-block-1");
    turn_gate::mark("gate-layer-block-1", "a-sender", "network-claimed", "m1", 1);
    let app = || router(&state, Some("gate-layer-uid-1"), true);
    assert_eq!(status(app(), Method::POST, "/api/v1/agent/delete").await, StatusCode::FORBIDDEN);
    assert_eq!(status(app(), Method::POST, "/agentmux/reactive/inject").await, StatusCode::OK, "replying is free");
    assert_eq!(status(app(), Method::GET, "/api/v1/agent/memory/read").await, StatusCode::OK, "a read is free");
}

#[tokio::test]
async fn the_refusal_says_it_needs_the_person() {
    let state = state_with_agent("gate-layer-uid-2", "gate-layer-block-2");
    turn_gate::mark("gate-layer-block-2", "a-sender", "self-declared", "m2", 1);
    let req = Request::builder().method(Method::POST).uri("/api/v1/agent/delete").body(Body::empty()).unwrap();
    let resp = router(&state, Some("gate-layer-uid-2"), true).oneshot(req).await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(body["needs_person"], true);
    assert!(body["error"].as_str().unwrap_or("").starts_with("needs_person"), "{body}");
}

#[tokio::test]
async fn in_shadow_the_call_runs() {
    let state = state_with_agent("gate-layer-uid-3", "gate-layer-block-3");
    turn_gate::mark("gate-layer-block-3", "a-sender", "network-claimed", "m3", 1);
    assert_eq!(status(router(&state, Some("gate-layer-uid-3"), false), Method::POST, "/api/v1/agent/delete").await, StatusCode::OK);
}

#[tokio::test]
async fn an_agent_that_is_not_marked_and_a_request_that_names_no_agent_run() {
    let state = state_with_agent("gate-layer-uid-4", "gate-layer-block-4");
    assert_eq!(status(router(&state, Some("gate-layer-uid-4"), true), Method::POST, "/api/v1/agent/delete").await, StatusCode::OK);
    turn_gate::mark("gate-layer-block-4", "a-sender", "network-claimed", "m4", 1);
    assert_eq!(status(router(&state, None, true), Method::POST, "/api/v1/agent/delete").await, StatusCode::OK, "no agent is named");
}

#[tokio::test]
async fn the_person_speaking_in_the_pane_lifts_it() {
    let state = state_with_agent("gate-layer-uid-5", "gate-layer-block-5");
    turn_gate::mark("gate-layer-block-5", "a-sender", "network-claimed", "m5", 1);
    let app = || router(&state, Some("gate-layer-uid-5"), true);
    assert_eq!(status(app(), Method::POST, "/api/v1/agent/delete").await, StatusCode::FORBIDDEN);
    turn_gate::person_spoke("gate-layer-block-5", &crate::backend::message_origin::MessageOrigin::user());
    assert_eq!(status(app(), Method::POST, "/api/v1/agent/delete").await, StatusCode::OK);
}

async fn call(app: Router, body: &str) -> StatusCode {
    let req = Request::builder().method(Method::POST).uri("/api/v1/agent/delete").header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
    app.oneshot(req).await.unwrap().status()
}

#[tokio::test]
async fn a_refused_call_waits_on_the_agents_panel_in_words() {
    let state = state_with_agent("gate-layer-uid-6", "gate-layer-block-6");
    turn_gate::mark("gate-layer-block-6", "a-sender", "network-claimed", "m6", 1);
    let app = || router(&state, Some("gate-layer-uid-6"), true);
    assert_eq!(call(app(), r#"{"agent_id":"korp"}"#).await, StatusCode::FORBIDDEN);
    assert_eq!(call(app(), r#"{"agent_id":"korp"}"#).await, StatusCode::FORBIDDEN);
    let view = turn_gate_panel::view("gate-layer-block-6");
    assert_eq!((view.status, view.from.as_str(), view.trust.as_str()), ("marked", "a-sender", "network-claimed"));
    assert_eq!(view.calls.len(), 1, "the same call twice is one line");
    assert_eq!((view.calls[0].row.as_str(), view.calls[0].count), ("Agents.delete", 2));
    assert!(view.calls[0].summary.contains("agent_id=korp"), "{:?}", view.calls[0]);
}

#[tokio::test]
async fn an_allow_lets_that_one_call_through_once_and_not_another() {
    let state = state_with_agent("gate-layer-uid-7", "gate-layer-block-7");
    turn_gate::mark("gate-layer-block-7", "a-sender", "network-claimed", "m7", 1);
    let app = || router(&state, Some("gate-layer-uid-7"), true);
    assert_eq!(call(app(), r#"{"agent_id":"korp"}"#).await, StatusCode::FORBIDDEN);
    let id = turn_gate_panel::view("gate-layer-block-7").calls[0].id.clone();
    assert_eq!(turn_gate_panel::answer("gate-layer-block-7", turn_gate_panel::Answer::Allow, &id, agentmux_common::time::now_ms_u64()), "answered");
    assert_eq!(call(app(), r#"{"agent_id":"clamk"}"#).await, StatusCode::FORBIDDEN, "a changed argument is another call");
    assert_eq!(call(app(), r#"{"agent_id":"korp"}"#).await, StatusCode::OK, "the call the person allowed");
    assert_eq!(call(app(), r#"{"agent_id":"korp"}"#).await, StatusCode::FORBIDDEN, "once");
    assert!(turn_gate::mark_of("gate-layer-block-7").is_some(), "allow does not lift the mark");
}

#[tokio::test]
async fn a_gated_call_too_large_to_show_is_refused_and_says_so_and_is_listed_nowhere() {
    let state = state_with_agent("gate-layer-uid-8", "gate-layer-block-8");
    turn_gate::mark("gate-layer-block-8", "a-sender", "network-claimed", "m8", 1);
    let big = format!(r#"{{"agent_id":"{}"}}"#, "a".repeat(MAX_BODY + 1));
    let req = Request::builder().method(Method::POST).uri("/api/v1/agent/delete").body(Body::from(big)).unwrap();
    let resp = router(&state, Some("gate-layer-uid-8"), true).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    let body: serde_json::Value = serde_json::from_slice(&axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert!(body["error"].as_str().unwrap_or("").contains("too large"), "{body}");
    assert!(turn_gate_panel::view("gate-layer-block-8").calls.is_empty());
}

async fn act(app: Router, body: String) -> StatusCode {
    let req = Request::builder().method(Method::POST).uri("/agentmux/work/act").body(Body::from(body)).unwrap();
    app.oneshot(req).await.unwrap().status()
}

#[tokio::test]
async fn a_large_call_that_is_free_runs_in_shadow_and_in_enforce() {
    let state = state_with_agent("gate-layer-uid-10", "gate-layer-block-10");
    turn_gate::mark("gate-layer-block-10", "a-sender", "network-claimed", "m10", 1);
    let big = format!(r#"{{"action":"update","note":"{}"}}"#, "a".repeat(MAX_BODY + 1));
    for enforcing in [false, true] {
        assert_eq!(act(router(&state, Some("gate-layer-uid-10"), enforcing), big.clone()).await, StatusCode::OK, "enforcing: {enforcing}");
    }
    let gated = r#"{"action":"cancel","id":"7"}"#.to_string();
    assert_eq!(act(router(&state, Some("gate-layer-uid-10"), true), gated.clone()).await, StatusCode::FORBIDDEN);
    assert_eq!(act(router(&state, Some("gate-layer-uid-10"), false), gated).await, StatusCode::OK);
}

/// The operations a marked agent may ask of another computer are the ones the registry says only read.
#[test]
fn the_remote_reads_are_the_operations_the_registry_says_only_read() {
    let source = include_str!("../remote_ops/mod.rs");
    let mut reads: Vec<&str> = source
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with('"') && (l.contains("=> Op::read(") || l.contains("=> Op::read_personal(")))
        .filter_map(|l| l.split('"').nth(1))
        .filter(|op| *op != "test.big")
        .collect();
    reads.sort_unstable();
    let mut listed: Vec<&str> = turn_gate::REMOTE_READS.to_vec();
    listed.sort_unstable();
    assert_eq!(listed, reads, "a read the registry has and the gate does not list is a read a marked agent is refused, and the other way round");
}

#[tokio::test]
async fn in_shadow_nothing_is_put_on_a_panel() {
    let state = state_with_agent("gate-layer-uid-9", "gate-layer-block-9");
    turn_gate::mark("gate-layer-block-9", "a-sender", "network-claimed", "m9", 1);
    assert_eq!(call(router(&state, Some("gate-layer-uid-9"), false), r#"{"agent_id":"korp"}"#).await, StatusCode::OK);
    assert!(turn_gate_panel::view("gate-layer-block-9").calls.is_empty());
}

async fn ask(state: &AppState, uid: Option<&str>, body: &str) -> serde_json::Value {
    let app = Router::new().route("/api/v1/agent/turn-gate/check", post(handle_check));
    let app = match uid {
        Some(uid) => app.layer(Extension(Caller::Agent { uid: uid.to_string() })),
        None => app,
    };
    let req = Request::builder().method(Method::POST).uri("/api/v1/agent/turn-gate/check").header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
    let resp = app.with_state(state.clone()).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    serde_json::from_slice(&axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap()).unwrap()
}

#[tokio::test]
async fn the_hooks_question_is_allowed_in_shadow_and_says_the_gate_is_not_on_enforce() {
    let state = state_with_agent("gate-layer-uid-11", "gate-layer-block-11");
    turn_gate::mark("gate-layer-block-11", "a-sender", "network-claimed", "m11", 1);
    let answer = ask(&state, Some("gate-layer-uid-11"), r#"{"tool":"Bash","digest":"d","summary":"Bash command=ls"}"#).await;
    assert_eq!(answer, serde_json::json!({ "verdict": "allow", "enforcing": false }));
    assert!(turn_gate_panel::view("gate-layer-block-11").calls.is_empty(), "shadow asks nothing of the person");
}

#[tokio::test]
async fn the_hooks_question_of_a_caller_that_names_no_agent_is_allowed() {
    let state = test_state();
    let answer = ask(&state, None, r#"{"tool":"Write"}"#).await;
    assert_eq!(answer["verdict"], "allow");
}

fn enforcing(state: &AppState) {
    let mut settings = state.config_watcher.get_settings();
    settings.extra.insert(turn_gate::SETTING.to_string(), serde_json::Value::String("enforce".to_string()));
    state.config_watcher.update_settings(settings);
}

#[tokio::test]
async fn under_enforce_the_hooks_question_of_a_caller_no_agent_here_owns_is_refused_and_a_free_tool_is_not() {
    let _guard = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::TempDir::new().unwrap();
    std::env::set_var("AGENTMUX_HOME_OVERRIDE", home.path());
    let state = test_state();
    enforcing(&state);
    let answer = ask(&state, None, r#"{"tool":"Write"}"#).await;
    assert_eq!(answer, serde_json::json!({ "verdict": "refuse", "enforcing": true, "reason": turn_gate::UNPLACED }));
    let token_of_no_agent = ask(&state, Some("gate-layer-uid-nobody"), r#"{"tool":"Bash"}"#).await;
    assert_eq!(token_of_no_agent["verdict"], "refuse", "a token that is no agent here");
    assert_eq!(ask(&state, None, r#"{"tool":"Read"}"#).await["verdict"], "allow", "a tool the gate does not hold");
    std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
}

#[tokio::test]
async fn an_agent_that_is_placed_and_not_marked_is_allowed_under_enforce_and_one_that_is_marked_is_refused_in_words() {
    let _guard = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::TempDir::new().unwrap();
    std::env::set_var("AGENTMUX_HOME_OVERRIDE", home.path());
    let state = state_with_agent("gate-layer-uid-12", "gate-layer-block-12");
    enforcing(&state);
    assert_eq!(ask(&state, Some("gate-layer-uid-12"), r#"{"tool":"Bash","digest":"d"}"#).await["verdict"], "allow");
    turn_gate::mark("gate-layer-block-12", "a-sender", "network-claimed", "m12", agentmux_common::time::now_ms_u64());
    let refused = ask(&state, Some("gate-layer-uid-12"), r#"{"tool":"Bash","digest":"d"}"#).await;
    assert_eq!((refused["verdict"].as_str(), refused["reason"].as_str()), (Some("refuse"), Some(turn_gate::NEEDS_PERSON)));
    std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
}
