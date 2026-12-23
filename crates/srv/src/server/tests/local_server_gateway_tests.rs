// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A model server the person added, as a gateway route (`backend::model_gateway::local_server`): a request through the real
//! router to a stand-in server on loopback. Nothing is sent but the model's request: no key, not the harness's own token, and
//! an address the gateway will not call is refused before anything leaves.

use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use serde_json::json;
use std::sync::{Arc, Mutex};

use super::model_gateway_tests::{agent_on_route, call, SSE};
use crate::backend::model_gateway::local_server::{self, Known, Listed, Server};
use crate::backend::model_gateway::catalog::{self, Protocol};
use crate::backend::model_gateway::{launch, local_server_read, token};
use crate::backend::storage::agents::test_agent_def;
use crate::server::tests::test_state;
use crate::server::AppState;

/// The registry of servers is one per process: a test that sets servers holds this for its length.
static SERVERS_IN_USE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Default)]
struct Seen {
    authorization: Option<String>,
    x_api_key: Option<String>,
    path: String,
    body: String,
    calls: u32,
}

async fn stand_in(seen: Arc<Mutex<Seen>>, answer: fn() -> axum::response::Response) -> String {
    async fn messages(State((seen, answer)): State<(Arc<Mutex<Seen>>, fn() -> axum::response::Response)>, headers: HeaderMap, uri: axum::http::Uri, body: String) -> axum::response::Response {
        let text = |n: &str| headers.get(n).and_then(|v| v.to_str().ok()).map(str::to_string);
        let mut guard = seen.lock().unwrap();
        let seen = &mut *guard;
        seen.authorization = text("authorization");
        seen.x_api_key = text("x-api-key");
        seen.path = uri.path().to_string();
        seen.body = body;
        seen.calls += 1;
        answer()
    }
    let app = axum::Router::new().route("/v1/messages", post(messages)).with_state((seen, answer));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

fn stream() -> axum::response::Response {
    ([(header::CONTENT_TYPE, "text/event-stream")], SSE).into_response()
}

/// A server named `name` at `url`, which has listed the model `qwen3:14b`, and an agent set to it. Returns the agent's token.
fn agent_on_local_server(state: &AppState, name: &str, url: &str) -> String {
    local_server::set_servers(vec![Server { name: name.to_string(), url: url.to_string() }]);
    local_server::record_read(name, Ok(vec![Listed { id: "qwen3:14b".to_string(), context: 32_768, images: false, thinking: false }]));
    let uid = format!("uid-{name}");
    let mut def = test_agent_def(&uid, name, "claude", "agent", 1, "");
    def.slug = name.to_string();
    state.mstore.agent_def_insert(&mut def).unwrap();
    launch::set_choice(&state.mstore, &uid, "claude", &format!("local-{name}"), "qwen3:14b").unwrap();
    token::token_for(name, &uid, &format!("local-{name}"))
}

fn body() -> serde_json::Value {
    json!({ "model": "claude-sonnet-5-6", "max_tokens": 16, "stream": true, "messages": [{ "role": "user", "content": "hi" }] })
}

#[tokio::test]
async fn a_request_reaches_the_server_with_the_model_it_lists_and_no_key_and_is_counted_at_no_price() {
    let _held = SERVERS_IN_USE.lock().await;
    let state = test_state();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let server = stand_in(seen.clone(), stream).await;
    let token = agent_on_local_server(&state, "lg-e2e", &server);

    let (status, answer) = call(&state, Some(&token), "/api/v1/model/local-lg-e2e/v1/messages", body()).await;

    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer, SSE, "the stream passes through unchanged");
    let seen = seen.lock().unwrap();
    assert_eq!((seen.authorization.as_deref(), seen.x_api_key.as_deref()), (None, None), "no key, and not the harness's own token, goes to the server");
    assert_eq!(seen.path, "/v1/messages");
    assert!(seen.body.contains("qwen3:14b") && !seen.body.contains("claude-sonnet-5-6"), "the model the agent is set to: {}", seen.body);
    assert!(!seen.body.contains(&token));
    let used = crate::backend::model_gateway::spend::today("lg-e2e", agentmux_common::time::now_ms());
    assert_eq!((used.requests, used.tokens.input, used.tokens.output), (1, 1000, 2000));
    assert_eq!(used.cost_usd, 0.0);
    local_server::set_servers(Vec::new());
}

#[tokio::test]
async fn only_the_model_paths_are_forwarded_and_nothing_is_sent_for_another() {
    let _held = SERVERS_IN_USE.lock().await;
    let state = test_state();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let server = stand_in(seen.clone(), stream).await;
    let token = agent_on_local_server(&state, "lg-paths", &server);
    for path in ["v1/credits", "api/pull", "api/delete", "v1/../api/tags"] {
        let (status, _) = call(&state, Some(&token), &format!("/api/v1/model/local-lg-paths/{path}"), body()).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
    assert_eq!(seen.lock().unwrap().calls, 0);
    local_server::set_servers(Vec::new());
}

#[tokio::test]
async fn an_address_the_gateway_will_not_call_is_refused_before_anything_is_sent() {
    let _held = SERVERS_IN_USE.lock().await;
    let state = test_state();
    for (name, url) in [("lg-meta", "http://169.254.169.254/latest"), ("lg-ll6", "http://[fe80::1]:8080"), ("lg-pub", "http://8.8.8.8:11434"), ("lg-zero", "http://0.0.0.0:11434")] {
        let token = agent_on_local_server(&state, name, url);
        let (status, answer) = call(&state, Some(&token), &format!("/api/v1/model/local-{name}/v1/messages"), body()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{url}: {answer}");
        assert!(answer.contains("will not call"), "{answer}");
    }
    local_server::set_servers(Vec::new());
}

#[tokio::test]
async fn a_redirect_is_not_followed() {
    let _held = SERVERS_IN_USE.lock().await;
    let state = test_state();
    let behind = Arc::new(Mutex::new(Seen::default()));
    let other = stand_in(behind.clone(), stream).await;
    static TARGET: Mutex<String> = Mutex::new(String::new());
    *TARGET.lock().unwrap() = format!("{other}/v1/messages");
    fn redirect() -> axum::response::Response {
        (StatusCode::TEMPORARY_REDIRECT, [(header::LOCATION, TARGET.lock().unwrap().clone())]).into_response()
    }
    let first = stand_in(Arc::new(Mutex::new(Seen::default())), redirect).await;
    let token = agent_on_local_server(&state, "lg-redir", &first);
    let (status, _) = call(&state, Some(&token), "/api/v1/model/local-lg-redir/v1/messages", body()).await;
    assert_eq!(status, StatusCode::TEMPORARY_REDIRECT, "the answer is the server's own");
    assert_eq!(behind.lock().unwrap().calls, 0, "nothing was sent where the redirect pointed");
    local_server::set_servers(Vec::new());
}

#[tokio::test]
async fn an_agent_not_set_to_the_route_and_a_token_of_another_route_are_refused() {
    let _held = SERVERS_IN_USE.lock().await;
    let state = test_state();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let server = stand_in(seen.clone(), stream).await;
    let _ = agent_on_local_server(&state, "lg-guard", &server);
    // An agent on OpenRouter shows its token at the local route.
    let (other, _) = agent_on_route(&state, "lg-guard-or", true);
    let (status, _) = call(&state, Some(&other), "/api/v1/model/local-lg-guard/v1/messages", body()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // An agent with a token for the local route that has since been set to no route.
    let uid = "uid-lg-guard-none";
    let mut def = test_agent_def(uid, "lg-guard-none", "claude", "agent", 1, "");
    def.slug = "lg-guard-none".to_string();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let unset = token::token_for("lg-guard-none", uid, "local-lg-guard");
    let (status, _) = call(&state, Some(&unset), "/api/v1/model/local-lg-guard/v1/messages", body()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // No token at all.
    let (status, _) = call(&state, None, "/api/v1/model/local-lg-guard/v1/messages", body()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(seen.lock().unwrap().calls, 0);
    local_server::set_servers(Vec::new());
}

#[tokio::test]
async fn a_server_that_is_gone_ends_the_agents_requests_with_nothing_sent() {
    let _held = SERVERS_IN_USE.lock().await;
    let state = test_state();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let server = stand_in(seen.clone(), stream).await;
    let token = agent_on_local_server(&state, "lg-gone", &server);
    local_server::set_servers(Vec::new());
    let (status, _) = call(&state, Some(&token), "/api/v1/model/local-lg-gone/v1/messages", body()).await;
    assert!(status == StatusCode::NOT_FOUND || status == StatusCode::FORBIDDEN, "{status}");
    assert_eq!(seen.lock().unwrap().calls, 0);
}

async fn serve(app: axum::Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

#[tokio::test]
async fn a_server_is_offered_only_to_the_harnesses_whose_paths_it_answers() {
    let _held = SERVERS_IN_USE.lock().await;
    let complaint = || async { (StatusCode::BAD_REQUEST, "model is required") };
    let app = axum::Router::new()
        .route("/v1/models", get(|| async { axum::Json(json!({ "data": [{ "id": "qwen3:14b" }] })) }))
        .route("/v1/messages", post(complaint))
        .route("/v1/chat/completions", post(complaint));
    let url = serve(app).await;
    let server = Server { name: "lg-proto".to_string(), url };
    let read = local_server_read::read(&server, &[], Known::default()).await.unwrap();
    assert_eq!(read.protocols, Some(vec![Protocol::Messages, Protocol::ChatCompletions]), "the path it lacks is not offered");
    assert_eq!(read.models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["qwen3:14b"]);
    local_server::set_servers(vec![server]);
    local_server::record("lg-proto", Ok(read));
    assert!(catalog::validate("claude", "local-lg-proto", "").is_ok());
    assert!(catalog::validate("hermes", "local-lg-proto", "").is_ok());
    assert!(catalog::validate("codex", "local-lg-proto", "").unwrap_err().contains("does not serve codex"));
    local_server::set_servers(Vec::new());
}

#[tokio::test]
async fn a_server_that_answers_no_model_path_or_lists_nothing_is_not_a_route() {
    let _held = SERVERS_IN_USE.lock().await;
    let only_models = axum::Router::new().route("/v1/models", get(|| async { axum::Json(json!({ "data": [{ "id": "m" }] })) }));
    let url = serve(only_models).await;
    let err = local_server_read::read(&Server { name: "lg-none".to_string(), url }, &[], Known::default()).await.unwrap_err();
    assert!(err.contains("none of the model paths"), "{err}");
    let empty = axum::Router::new().route("/v1/models", get(|| async { axum::Json(json!({ "data": [] })) }));
    let url = serve(empty).await;
    let err = local_server_read::read(&Server { name: "lg-empty".to_string(), url }, &[], Known::default()).await.unwrap_err();
    assert!(err.contains("lists no models"), "{err}");
    let err = local_server_read::read(&Server { name: "lg-bad".to_string(), url: "http://169.254.169.254".to_string() }, &[], Known::default()).await.unwrap_err();
    assert!(err.contains("will not call"), "{err}");
}
