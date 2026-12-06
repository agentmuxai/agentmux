// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A host agent's grant through the router: admitted where the instance key is, attributed to its own agent whatever header
//! the request carries, refused on the app's own socket and on a route that acts for the person, and ended with its block.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use tower::ServiceExt;

use crate::backend::host_grant;
use crate::server::tests::{test_state, token_for};
use crate::server::{build_router, AppState};

async fn send(state: &AppState, method: &str, uri: &str, key: &str, agent_token: Option<&str>, body: Option<serde_json::Value>) -> (StatusCode, serde_json::Value) {
    let mut req = Request::builder().uri(uri).method(method).header("X-AuthKey", key);
    if let Some(token) = agent_token {
        req = req.header("X-Agent-Token", token);
    }
    let body = match body {
        Some(v) => {
            req = req.header("content-type", "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    let resp = build_router(state.clone()).oneshot(req.body(body).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null))
}

async fn caller_of(state: &AppState, key: &str, agent_token: Option<&str>) -> (StatusCode, Option<String>) {
    let (status, v) = send(state, "GET", "/agentmux/identity/fallbacks", key, agent_token, None).await;
    (status, v["caller"].as_str().map(str::to_string))
}

#[tokio::test]
async fn a_grant_is_admitted_and_attributed_to_its_agent_whatever_header_the_request_carries() {
    let state = test_state();
    let (aria, bea) = (token_for(&state, "aria"), token_for(&state, "bea"));
    let grant = host_grant::key_for_block("hg-route-aria", &aria);

    assert_eq!(caller_of(&state, &grant, None).await, (StatusCode::OK, Some("uid-aria".into())));
    assert_eq!(caller_of(&state, &grant, Some(&bea)).await, (StatusCode::OK, Some("uid-aria".into())), "a header cannot re-point a grant");
    // The instance key is still the person's: attributed to nobody.
    assert_eq!(caller_of(&state, &state.auth_key, None).await, (StatusCode::OK, None));
}

#[tokio::test]
async fn a_grant_is_refused_on_the_app_socket_and_on_a_route_that_acts_for_the_person() {
    let state = test_state();
    let aria = token_for(&state, "aria");
    let grant = host_grant::key_for_block("hg-route-refused", &aria);

    let (status, v) = send(&state, "GET", "/ws", &grant, None, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{v}");
    assert!(v["error"].as_str().unwrap_or("").contains("app's own"), "{v}");

    let body = serde_json::json!({ "block_id": "hg-no-such-block", "body": "x", "msg_id": "m", "recipients": 1 });
    let (status, v) = send(&state, "POST", "/agentmux/agent/broadcast", &grant, None, Some(body)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{v}");
}

#[tokio::test]
async fn a_grant_that_names_no_agent_or_is_not_held_is_not_served() {
    let state = test_state();
    // Its token is no agent's: it must not be served as the person's own request.
    let stale = host_grant::key_for_block("hg-route-stale", "no-such-agent-token");
    assert_eq!(caller_of(&state, &stale, None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(caller_of(&state, "amxh_not-a-grant-srv-holds", None).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_grant_ends_with_its_block() {
    let state = test_state();
    let aria = token_for(&state, "aria");
    let grant = host_grant::key_for_block("hg-route-ends", &aria);
    assert_eq!(caller_of(&state, &grant, None).await.0, StatusCode::OK);
    host_grant::revoke_block("hg-route-ends");
    assert_eq!(caller_of(&state, &grant, None).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_grant_is_refused_the_apps_plumbing_and_the_generic_gateway_but_not_what_the_tools_call() {
    let state = test_state();
    let aria = token_for(&state, "aria");
    let grant = host_grant::key_for_block("hg-route-audience", &aria);

    for (method, path) in [("POST", "/agentmux/service"), ("GET", "/api/v1/host/vault"), ("POST", "/api/post-chat-message"), ("POST", "/agentmux/reactive/ensure-signing-key")] {
        let (status, v) = send(&state, method, path, &grant, None, Some(serde_json::json!({}))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {v}");
        assert!(v["error"].as_str().unwrap_or("").contains("host agent's credential"), "{path}: {v}");
        // The person's own key is not held back.
        let (status, _) = send(&state, method, path, &state.auth_key, None, Some(serde_json::json!({}))).await;
        assert_ne!(status, StatusCode::FORBIDDEN, "{path} with the key");
    }
    for (method, path) in [("GET", "/agentmux/identity/fallbacks"), ("POST", "/api/v1/agent/self/mcp-beat"), ("POST", "/agentmux/reactive/register")] {
        let (status, v) = send(&state, method, path, &grant, None, Some(serde_json::json!({}))).await;
        assert!(!v["error"].as_str().unwrap_or("").contains("host agent's credential"), "{path}: {status} {v}");
    }
}

/// The gateway is named by its exact path: another spelling of it reaches no handler, whatever the grant.
#[tokio::test]
async fn another_spelling_of_the_gateway_path_reaches_no_handler() {
    let state = test_state();
    let aria = token_for(&state, "aria");
    let grant = host_grant::key_for_block("hg-route-spellings", &aria);
    for path in ["/agentmux/service/", "//agentmux/service", "/agentmux//service", "/agentmux/%73ervice", "/agentmux/service%2F", "/AgentMux/service", "/agentmux/./service", "/agentmux/x/../service"] {
        let (status, v) = send(&state, "POST", path, &grant, None, Some(serde_json::json!({}))).await;
        assert!(status == StatusCode::FORBIDDEN || status == StatusCode::NOT_FOUND || status == StatusCode::UNAUTHORIZED, "{path}: {status} {v}");
    }
}

#[test]
fn a_client_cannot_write_or_supply_the_agent_a_pane_was_opened_by() {
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert(host_grant::META_KEY_OPENED_BY_AGENT.to_string(), serde_json::json!("uid-aria"));
    let refused = crate::server::browser_owner::guard_client_meta_write("block:x", &meta).unwrap_err();
    assert!(refused.contains("written only by AgentMux itself"), "{refused}");
    assert_eq!(crate::server::browser_owner::strip_srv_only_keys(&mut meta), vec![host_grant::META_KEY_OPENED_BY_AGENT]);
}
