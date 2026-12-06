// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A request with the full key and no token, on a route that acts for an agent or for the person: refused from inside an agent's
//! tree, served from anywhere else. What the process lookup finds is set by the test (`hook`).

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode};
use tower::ServiceExt;

use super::{is_guarded, GUARDED, REFUSED_TEXT};
use crate::server::confirm_peer::Conn;
use crate::server::tests::{test_state, token_for};
use crate::server::token_origin::{hook, Located};
use crate::server::{build_router, AppState};

/// `method` `path` on connection `id` with the full key and `token` (if any): the status and the error the answer carries.
async fn call(state: &AppState, method: &str, path: &str, token: Option<&str>, id: u64) -> (StatusCode, String) {
    let mut builder = Request::builder().uri(path).method(method).header("X-AuthKey", "test-secret-key").header("content-type", "application/json");
    if let Some(token) = token {
        builder = builder.header("X-Agent-Token", token);
    }
    let mut req = builder.body(Body::from("{}")).unwrap();
    let (peer, local) = ("127.0.0.1:50999".parse().unwrap(), "127.0.0.1:9999".parse().unwrap());
    req.extensions_mut().insert(ConnectInfo(Conn { id, peer, local: Some(local) }));
    let resp = build_router(state.clone()).oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

fn refused_by_the_guard((status, body): &(StatusCode, String)) -> bool {
    *status == StatusCode::FORBIDDEN && body.contains(REFUSED_TEXT)
}

#[tokio::test]
async fn every_guarded_route_refuses_a_request_with_no_token_from_inside_an_agents_tree_and_serves_it_from_outside() {
    let _turn = hook::TURN.lock().await;
    let state = test_state();
    for (i, (method, path)) in GUARDED.iter().enumerate() {
        let id = 7_300_000 + (i as u64) * 10;
        hook::set(Located::Agent("uid-aria".into()));
        let inside = call(&state, method, path, None, id).await;
        assert!(refused_by_the_guard(&inside), "{method} {path} from inside an agent's tree: {inside:?}");

        // On this host by an address the lookup does not cover: an agent could use one to hide where it stands.
        hook::set(Located::ThisHostUnplaced);
        let unplaced = call(&state, method, path, None, id + 1).await;
        assert!(refused_by_the_guard(&unplaced), "{method} {path} from an unplaced sender: {unplaced:?}");

        // The person's window or terminal: outside every agent's tree.
        hook::set(Located::NoAgent);
        let outside = call(&state, method, path, None, id + 2).await;
        assert!(!refused_by_the_guard(&outside), "{method} {path} from outside every tree: {outside:?}");
    }
}

#[tokio::test]
async fn an_undetermined_sender_is_admitted_and_counted_and_a_token_from_its_own_tree_is_not_refused_here() {
    let _turn = hook::TURN.lock().await;
    let state = test_state();
    let aria = token_for(&state, "aria");

    let before = crate::backend::agent_resolve::uid_fallback_counts().into_iter().find(|(s, _)| *s == "m4.token_origin_undetermined").map_or(0, |(_, n)| n);
    hook::set(Located::Undetermined);
    let undetermined = call(&state, "POST", "/agentmux/agent/stop", None, 7_400_001).await;
    assert!(!refused_by_the_guard(&undetermined), "{undetermined:?}");
    let after = crate::backend::agent_resolve::uid_fallback_counts().into_iter().find(|(s, _)| *s == "m4.token_origin_undetermined").map_or(0, |(_, n)| n);
    assert!(after > before, "an undetermined sender is counted");

    // The agent's own call carries its token: the guard has nothing to say (the route's own rules apply).
    hook::set(Located::Agent("uid-aria".into()));
    let with_token = call(&state, "POST", "/agentmux/reactive/inject", Some(&aria), 7_400_002).await;
    assert!(!refused_by_the_guard(&with_token), "{with_token:?}");
}

#[tokio::test]
async fn a_route_that_does_not_act_for_an_agent_is_not_guarded() {
    let _turn = hook::TURN.lock().await;
    let state = test_state();
    hook::set(Located::Agent("uid-aria".into()));
    let read = call(&state, "GET", "/agentmux/identity/fallbacks", None, 7_500_001).await;
    assert_eq!(read.0, StatusCode::OK, "{read:?}");
    assert!(!is_guarded(&Method::GET, "/agentmux/identity/fallbacks"));
    assert!(!is_guarded(&Method::GET, "/agentmux/agent/stop"), "the method counts");
}
