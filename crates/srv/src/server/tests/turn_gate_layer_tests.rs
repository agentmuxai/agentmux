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
