// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A container agent on a model server of its own (`docs/specs/SPEC_CONTAINER_AGENT_MODEL_ENDPOINT_2026_12_13.md`): a request
//! through the real router, from the container the token is bound to, to a stand-in server on loopback. The key is in a Vault
//! entry; the container is given neither the key nor the server's address.

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, Method, Request, StatusCode};
use axum::response::IntoResponse;
use axum::routing::post;
use serde_json::json;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

use super::model_gateway_tests::SSE;
use crate::backend::container::listener::AgentsNetworkPeer;
use crate::backend::model_gateway::{own_endpoint, token};
use crate::backend::spawn_env::endpoint::Endpoint;
use crate::backend::storage::agents::test_agent_def;
use crate::backend::vault::{self, NewEntry};
use crate::server::routes::build_router;
use crate::server::tests::test_state;
use crate::server::AppState;

const KEY: &str = "sk-own-server-test-0000";
const URI: &str = "/api/v1/model/own/v1/messages";

#[derive(Default)]
struct Seen {
    authorization: Option<String>,
    x_api_key: Option<String>,
    path: String,
    body: String,
    calls: u32,
}

async fn stand_in(seen: Arc<Mutex<Seen>>) -> String {
    async fn messages(State(seen): State<Arc<Mutex<Seen>>>, headers: HeaderMap, uri: axum::http::Uri, body: String) -> impl IntoResponse {
        let text = |n: &str| headers.get(n).and_then(|v| v.to_str().ok()).map(str::to_string);
        let mut guard = seen.lock().unwrap();
        let seen = &mut *guard;
        seen.authorization = text("authorization");
        seen.x_api_key = text("x-api-key");
        seen.path = uri.path().to_string();
        seen.body = body;
        seen.calls += 1;
        ([(header::CONTENT_TYPE, "text/event-stream")], SSE).into_response()
    }
    let app = axum::Router::new().route("/v1/messages", post(messages)).with_state(seen);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

fn here() -> IpAddr {
    IpAddr::from([172, 30, 0, 9])
}

/// A container agent on a server of its own at `server`, its key in a Vault entry open to it when `open`, and its token bound to
/// the container's address. Returns the token and the agent's id.
fn agent_on_own_server(state: &AppState, name: &str, server: &str, open: bool) -> (String, String) {
    vault::seal::use_test_key();
    let uid = format!("uid-{name}");
    let mut def = test_agent_def(&uid, name, "claude", "container", 1, "");
    def.slug = name.to_string();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let entry: NewEntry = serde_json::from_value(json!({ "kind": "api-key", "label": "Studio box key", "parts": { "value": KEY } })).unwrap();
    let id = vault::create(&state.identity_store, entry).unwrap();
    let opened = if open { json!([uid]) } else { json!([]) };
    assert!(state.identity_store.vault_set("personal", "Personal", "named", &opened.to_string()).unwrap());
    own_endpoint::set(&uid, Endpoint { base_url: server.to_string(), auth_token: Some(format!("vault:{id}")), api_key: None });
    (token::renew_for_account(name, &uid, own_endpoint::ROUTE_ID, "", Some(here())), uid)
}

async fn send(state: &AppState, token: &str, uri: &str, from: IpAddr) -> (StatusCode, String) {
    let req = Request::builder().method(Method::POST).uri(uri).header("authorization", format!("Bearer {token}")).header("content-type", "application/json");
    let body = json!({ "model": "flint:40b-a2b", "max_tokens": 16, "stream": true, "messages": [{ "role": "user", "content": "hi" }] });
    let mut req = req.body(Body::from(body.to_string())).unwrap();
    req.extensions_mut().insert(AgentsNetworkPeer(from));
    let resp = build_router(state.clone()).oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

#[tokio::test]
async fn a_container_agents_request_reaches_its_own_server_with_the_key_the_container_never_held() {
    let state = test_state();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let server = stand_in(seen.clone()).await;
    let (token, _) = agent_on_own_server(&state, "own-e2e", &server, true);

    let (status, answer) = send(&state, &token, URI, here()).await;

    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer, SSE, "the stream passes through unchanged");
    assert!(!answer.contains(KEY) && !answer.contains(&token));
    let seen = seen.lock().unwrap();
    assert_eq!(seen.authorization.as_deref(), Some(format!("Bearer {KEY}").as_str()), "the key goes up as the token the CLI would send");
    assert_eq!(seen.x_api_key, None);
    assert_eq!(seen.path, "/v1/messages");
    assert!(seen.body.contains("flint:40b-a2b"), "the server names its models: the body is sent as it is");
    assert!(!seen.body.contains(&token));
    // Counted by tokens, at no price: AgentMux sees no bill for the person's own server.
    let used = crate::backend::model_gateway::spend::today("own-e2e", agentmux_common::time::now_ms());
    assert_eq!((used.requests, used.tokens.input, used.tokens.output), (1, 1000, 2000));
    assert_eq!(used.cost_usd, 0.0);
}

#[tokio::test]
async fn only_the_messages_paths_are_forwarded_and_nothing_is_sent_for_another() {
    let state = test_state();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let server = stand_in(seen.clone()).await;
    let (token, _) = agent_on_own_server(&state, "own-paths", &server, true);
    let (status, _) = send(&state, &token, "/api/v1/model/own/v1/credits", here()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(seen.lock().unwrap().calls, 0);
}

#[tokio::test]
async fn a_key_the_vault_no_longer_opens_to_the_agent_ends_its_requests_and_nothing_is_sent() {
    let state = test_state();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let server = stand_in(seen.clone()).await;
    let (token, _) = agent_on_own_server(&state, "own-closed", &server, false);
    let (status, answer) = send(&state, &token, URI, here()).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{answer}");
    assert!(!answer.contains(KEY));
    assert_eq!(seen.lock().unwrap().calls, 0, "no fallback to another key, or to none");
}

#[tokio::test]
async fn an_address_srv_will_not_call_is_refused_before_any_request() {
    let state = test_state();
    for (name, server) in [("own-meta", "http://169.254.169.254/latest"), ("own-ll6", "http://[fe80::1]:8080")] {
        let (token, _) = agent_on_own_server(&state, name, server, true);
        let (status, answer) = send(&state, &token, URI, here()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{server}: {answer}");
        assert!(answer.contains("will not call"), "{answer}");
    }
}

#[tokio::test]
async fn once_the_agent_no_longer_asks_for_a_server_its_token_is_gone_and_a_stranger_cannot_use_it() {
    let state = test_state();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let server = stand_in(seen.clone()).await;
    let (token, _) = agent_on_own_server(&state, "own-undo", &server, true);
    // Another container shows the token: refused, and the token ends (as for every bound token).
    let (status, _) = send(&state, &token, URI, IpAddr::from([172, 30, 0, 77])).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(token::grant_for(&token), None);
    let (token, uid) = agent_on_own_server(&state, "own-undo-2", &server, true);
    own_endpoint::forget(&uid);
    let (status, _) = send(&state, &token, URI, here()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "undone: the agent has no token for its server");
    assert_eq!(seen.lock().unwrap().calls, 0);
}
