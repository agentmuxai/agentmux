// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A token through the router: honoured from inside its own agent's tree, refused from anywhere else that was found, taken and
//! counted where the sender could not be determined. What the process lookup finds is set by the test (`hook`), so the cases do
//! not depend on the machine's process table.

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use tower::ServiceExt;

use super::{hook, Located};
use crate::server::confirm_peer::Conn;
use crate::server::tests::{test_state, token_for};
use crate::server::{build_router, AppState};

/// `GET /agentmux/identity/fallbacks` on connection `id` with `token`: the status, and the uid the request was attributed to.
async fn ask(state: &AppState, token: &str, id: u64) -> (StatusCode, Option<String>) {
    let mut req = Request::builder()
        .uri("/agentmux/identity/fallbacks")
        .method("GET")
        .header("X-AuthKey", "test-secret-key")
        .header("X-Agent-Token", token)
        .body(Body::empty())
        .unwrap();
    let (peer, local) = ("127.0.0.1:50999".parse().unwrap(), "127.0.0.1:9999".parse().unwrap());
    req.extensions_mut().insert(ConnectInfo(Conn { id, peer, local: Some(local) }));
    let resp = build_router(state.clone()).oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    (status, body["caller"].as_str().map(str::to_string))
}

/// The lookup's answer is one process-wide slot, so the cases that set it take turns.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn counted(site: &str) -> u64 {
    crate::backend::agent_resolve::uid_fallback_counts().into_iter().find(|(s, _)| *s == site).map_or(0, |(_, n)| n)
}

#[tokio::test]
async fn a_token_is_served_from_its_own_agents_tree_and_refused_from_anywhere_else_that_was_found() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let state = test_state();
    let aria = token_for(&state, "aria");

    // The sender is inside Aria's own tree: attributed to her.
    hook::set(Located::Agent("uid-aria".into()));
    assert_eq!(ask(&state, &aria, 7_100_001).await, (StatusCode::OK, Some("uid-aria".into())));

    // Inside another agent's tree (an environment that reached it through a process the other agent started).
    hook::set(Located::Agent("uid-bea".into()));
    assert_eq!(ask(&state, &aria, 7_100_002).await.0, StatusCode::FORBIDDEN);

    // Outside every agent's tree (a process that inherited the environment and left the tree).
    let before = counted("m4.token_origin_refused");
    hook::set(Located::NoAgent);
    assert_eq!(ask(&state, &aria, 7_100_003).await.0, StatusCode::FORBIDDEN);
    assert!(counted("m4.token_origin_refused") > before, "a refusal is counted");

    // The sender could not be determined: taken, and counted.
    let before = counted("m4.token_origin_undetermined");
    hook::set(Located::Undetermined);
    assert_eq!(ask(&state, &aria, 7_100_004).await, (StatusCode::OK, Some("uid-aria".into())));
    assert!(counted("m4.token_origin_undetermined") > before, "an undetermined sender is counted");
}

#[tokio::test]
async fn a_connection_is_looked_up_once_and_a_new_connection_is_looked_up_again() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let state = test_state();
    let aria = token_for(&state, "aria");

    hook::set(Located::Agent("uid-aria".into()));
    assert_eq!(ask(&state, &aria, 7_200_001).await.0, StatusCode::OK);
    // The same connection again: the answer kept for it is used, a lookup would find no agent and refuse.
    hook::set(Located::NoAgent);
    assert_eq!(ask(&state, &aria, 7_200_001).await.0, StatusCode::OK, "the kept answer holds for the connection");
    // Another connection looks up for itself and meets the refusal that was waiting.
    assert_eq!(ask(&state, &aria, 7_200_002).await.0, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_request_without_a_token_is_not_asked_where_it_came_from() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let state = test_state();
    hook::set(Located::NoAgent);
    let mut req = Request::builder().uri("/agentmux/identity/fallbacks").method("GET").header("X-AuthKey", "test-secret-key").body(Body::empty()).unwrap();
    let (peer, local) = ("127.0.0.1:50998".parse().unwrap(), "127.0.0.1:9999".parse().unwrap());
    req.extensions_mut().insert(ConnectInfo(Conn { id: 7_300_001, peer, local: Some(local) }));
    let resp = build_router(state).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(hook::take(), Some(Located::NoAgent), "no lookup was made, so the answer set for it is still waiting");
}
