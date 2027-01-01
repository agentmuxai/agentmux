// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The model gateway end to end: a real request through the real router to a stand-in upstream on
//! loopback, with the key in a Vault entry. Nothing here reaches a network outside the machine.

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, Method, Request, StatusCode};
use axum::response::IntoResponse;
use axum::routing::post;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

use crate::backend::model_gateway::{catalog, launch, spend, token};
use crate::backend::storage::agents::test_agent_def;
use crate::backend::vault::{self, NewEntry};
use crate::server::routes::build_router;
use crate::server::tests::test_state;
use crate::server::AppState;

/// The stand-in upstream's address is one for the whole test binary: a test that reaches it holds this.
pub(super) static UPSTREAM_IN_USE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
const KEY: &str = "sk-or-test-key-0000";
pub(super) const SSE: &str = concat!(
    "event: message_start\n",
    "data: {\"type\":\"message_start\",\"message\":{\"model\":\"deepseek/deepseek-v4.1-flash-1017\",\"usage\":{\"input_tokens\":1000,\"output_tokens\":1}}}\n\n",
    "event: message_delta\n",
    "data: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":2000}}\n\n",
);

const CHAT_SSE: &str = concat!(
    "data: {\"model\":\"deepseek/deepseek-v4.1-flash-1017\",\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\n",
    "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":500,\"completion_tokens\":20,\"cost\":0.004}}\n\n",
    "data: [DONE]\n\n",
);

const RESPONSES_SSE: &str = concat!(
    "event: response.completed\n",
    "data: {\"type\":\"response.completed\",\"response\":{\"model\":\"deepseek/deepseek-v4.1-flash-1017\",\"usage\":{\"input_tokens\":300,\"input_tokens_details\":{\"cached_tokens\":100},\"output_tokens\":10,\"cost\":0.001}}}\n\n",
);

#[derive(Default)]
pub(super) struct Seen {
    pub(super) authorization: Option<String>,
    pub(super) x_api_key: Option<String>,
    pub(super) path: String,
    pub(super) body: Value,
}

/// A stand-in for the route's upstream: records what it was sent and answers with a stream.
pub(super) async fn upstream(seen: Arc<Mutex<Seen>>) -> String {
    async fn messages(State(seen): State<Arc<Mutex<Seen>>>, headers: HeaderMap, body: String) -> impl IntoResponse {
        let text = |n: &str| headers.get(n).and_then(|v| v.to_str().ok()).map(str::to_string);
        *seen.lock().unwrap() = Seen { authorization: text("authorization"), x_api_key: text("x-api-key"), path: "/v1/messages".into(), body: serde_json::from_str(&body).unwrap_or_default() };
        ([(header::CONTENT_TYPE, "text/event-stream")], SSE)
    }
    async fn chat(State(seen): State<Arc<Mutex<Seen>>>, headers: HeaderMap, body: String) -> impl IntoResponse {
        let text = |n: &str| headers.get(n).and_then(|v| v.to_str().ok()).map(str::to_string);
        *seen.lock().unwrap() = Seen { authorization: text("authorization"), x_api_key: text("x-api-key"), path: "/v1/chat/completions".into(), body: serde_json::from_str(&body).unwrap_or_default() };
        ([(header::CONTENT_TYPE, "text/event-stream")], CHAT_SSE)
    }
    async fn responses(State(seen): State<Arc<Mutex<Seen>>>, headers: HeaderMap, body: String) -> impl IntoResponse {
        let text = |n: &str| headers.get(n).and_then(|v| v.to_str().ok()).map(str::to_string);
        *seen.lock().unwrap() = Seen { authorization: text("authorization"), x_api_key: text("x-api-key"), path: "/v1/responses".into(), body: serde_json::from_str(&body).unwrap_or_default() };
        ([(header::CONTENT_TYPE, "text/event-stream")], RESPONSES_SSE)
    }
    let app = axum::Router::new().route("/v1/messages", post(messages)).route("/v1/chat/completions", post(chat)).route("/v1/responses", post(responses)).with_state(seen);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

/// An agent on the `openrouter` route with a key in the Vault; returns its gateway token.
pub(super) fn agent_on_route(state: &AppState, name: &str, with_key: bool) -> (String, String) {
    crate::backend::vault::seal::use_test_key();
    let uid = format!("uid-{name}");
    let mut def = test_agent_def(&uid, name, "claude", "agent", 1, "");
    def.slug = name.to_string();
    state.mstore.agent_def_insert(&mut def).unwrap();
    launch::set_choice(&state.mstore, &uid, "claude", "openrouter", "").unwrap();
    if with_key {
        let entry: NewEntry = serde_json::from_value(json!({ "kind": "api-key", "label": "OpenRouter API key", "parts": { "value": KEY } })).unwrap();
        vault::create(&state.identity_store, entry).unwrap();
    }
    (token::token_for(name, &uid, "openrouter"), uid)
}

pub(super) async fn call(state: &AppState, token: Option<&str>, uri: &str, body: Value) -> (StatusCode, String) {
    let mut req = Request::builder().method(Method::POST).uri(uri).header("content-type", "application/json");
    if let Some(t) = token {
        req = req.header("authorization", format!("Bearer {t}"));
    }
    let resp = build_router(state.clone()).oneshot(req.body(Body::from(body.to_string())).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

#[tokio::test]
async fn a_request_reaches_the_upstream_with_the_key_and_the_agents_model_and_is_counted() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = test_state();
    let seen = Arc::new(Mutex::new(Seen::default()));
    *catalog::TEST_BASE_URL.lock().unwrap() = Some(upstream(seen.clone()).await);
    let (token, _) = agent_on_route(&state, "gw-e2e", true);

    let body = json!({ "model": "claude-haiku-4-5-20251001", "max_tokens": 16, "stream": true, "messages": [{ "role": "user", "content": "hi" }] });
    let (status, answer) = call(&state, Some(&token), "/api/v1/model/openrouter/v1/messages", body).await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(answer, SSE, "the stream passes through unchanged");
    assert!(!answer.contains(KEY) && !answer.contains(&token));
    let seen = seen.lock().unwrap();
    assert_eq!(seen.authorization.as_deref(), Some(&format!("Bearer {KEY}")[..]), "the upstream gets the route's key");
    assert_eq!(seen.x_api_key, None, "and not the harness's token");
    assert_eq!(seen.body["model"], "deepseek/deepseek-v4.1-flash-1017", "a Claude name is mapped to the agent's model");
    assert_eq!(seen.body["max_tokens"], 16);

    let used = spend::today("gw-e2e", agentmux_common::time::now_ms());
    assert_eq!((used.requests, used.tokens.input, used.tokens.output), (1, 1000, 2000));
    let price = catalog::route("openrouter").unwrap().model("deepseek/deepseek-v4.1-flash-1017").unwrap();
    assert!((used.cost_usd - spend::cost(price, &used.tokens)).abs() < 1e-12);

    let log = vault::activity(&state.identity_store, 10).unwrap();
    assert!(log.iter().any(|a| a.actor == "agent:gw-e2e" && a.action == vault::route_key::USED), "the use is in the Vault's log under the agent");
    assert!(!serde_json::to_string(&log).unwrap().contains(KEY));
}

#[tokio::test]
async fn a_request_the_gateway_should_not_forward_is_refused_before_anything_leaves() {
    let state = test_state();
    let (token, _) = agent_on_route(&state, "gw-refused", true);
    let body = json!({ "model": "x" });

    let (status, why) = call(&state, None, "/api/v1/model/openrouter/v1/messages", body.clone()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{why}");
    let (status, _) = call(&state, Some("amxg_not-minted"), "/api/v1/model/openrouter/v1/messages", body.clone()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = call(&state, Some(&token), "/api/v1/model/nowhere/v1/messages", body.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a token is for its own route");
    let (status, _) = call(&state, Some(&token), "/api/v1/model/openrouter/v1/credits", body.clone()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "only the harness's own paths");

    token::revoke("uid-gw-refused", "openrouter");
    let (status, _) = call(&state, Some(&token), "/api/v1/model/openrouter/v1/messages", body).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "a revoked token stops at once");
}

#[tokio::test]
async fn a_chat_completions_harness_reaches_the_upstream_with_the_key_and_is_counted() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = test_state();
    let seen = Arc::new(Mutex::new(Seen::default()));
    *catalog::TEST_BASE_URL.lock().unwrap() = Some(upstream(seen.clone()).await);
    crate::backend::vault::seal::use_test_key();
    let mut def = test_agent_def("uid-gw-chat", "gw-chat", "hermes", "agent", 1, "");
    def.slug = "gw-chat".to_string();
    state.mstore.agent_def_insert(&mut def).unwrap();
    launch::set_choice(&state.mstore, "uid-gw-chat", "hermes", "openrouter", "").unwrap();
    let entry: NewEntry = serde_json::from_value(json!({ "kind": "api-key", "label": "OpenRouter API key", "parts": { "value": KEY } })).unwrap();
    vault::create(&state.identity_store, entry).unwrap();
    let token = token::token_for("gw-chat", "uid-gw-chat", "openrouter");

    let body = json!({ "model": "some/other-model", "models": ["a/b"], "stream": true, "messages": [{ "role": "user", "content": "hi" }] });
    let (status, answer) = call(&state, Some(&token), "/api/v1/model/openrouter/v1/chat/completions", body).await;

    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer, CHAT_SSE, "the stream passes through unchanged");
    let seen = seen.lock().unwrap();
    assert_eq!((seen.path.as_str(), seen.authorization.as_deref()), ("/v1/chat/completions", Some(&format!("Bearer {KEY}")[..])));
    assert_eq!(seen.body["model"], "deepseek/deepseek-v4.1-flash-1017");
    assert_eq!(seen.body["stream_options"]["include_usage"], true);
    assert!(seen.body.get("models").is_none());
    let used = spend::today("gw-chat", agentmux_common::time::now_ms());
    assert_eq!((used.requests, used.tokens.input, used.tokens.output), (1, 500, 20));
    assert!((used.cost_usd - 0.004).abs() < 1e-12, "the provider's own charge");
}

#[tokio::test]
async fn a_responses_harness_reaches_the_upstream_with_the_key_and_is_counted() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = test_state();
    let seen = Arc::new(Mutex::new(Seen::default()));
    *catalog::TEST_BASE_URL.lock().unwrap() = Some(upstream(seen.clone()).await);
    crate::backend::vault::seal::use_test_key();
    let mut def = test_agent_def("uid-gw-resp", "gw-resp", "codex", "agent", 1, "");
    def.slug = "gw-resp".to_string();
    state.mstore.agent_def_insert(&mut def).unwrap();
    launch::set_choice(&state.mstore, "uid-gw-resp", "codex", "openrouter", "").unwrap();
    let entry: NewEntry = serde_json::from_value(json!({ "kind": "api-key", "label": "OpenRouter API key", "parts": { "value": KEY } })).unwrap();
    vault::create(&state.identity_store, entry).unwrap();
    let token = token::token_for("gw-resp", "uid-gw-resp", "openrouter");

    let body = json!({ "model": "gpt-5", "stream": true, "input": [] });
    let (status, answer) = call(&state, Some(&token), "/api/v1/model/openrouter/v1/responses", body).await;

    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer, RESPONSES_SSE, "the stream passes through unchanged");
    let seen = seen.lock().unwrap();
    assert_eq!((seen.path.as_str(), seen.authorization.as_deref()), ("/v1/responses", Some(&format!("Bearer {KEY}")[..])));
    assert_eq!(seen.body["model"], "deepseek/deepseek-v4.1-flash-1017");
    let used = spend::today("gw-resp", agentmux_common::time::now_ms());
    assert_eq!((used.requests, used.tokens.input, used.tokens.cache_read, used.tokens.output), (1, 200, 100, 10));
}

#[tokio::test]
async fn a_route_without_a_key_says_so_and_sends_nothing() {
    let state = test_state();
    let (token, _) = agent_on_route(&state, "gw-nokey", false);
    let (status, why) = call(&state, Some(&token), "/api/v1/model/openrouter/v1/messages", json!({ "model": "x" })).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(why.contains("OpenRouter API key"), "{why}");
}

#[tokio::test]
async fn an_agent_not_set_to_the_route_is_refused_even_with_a_token() {
    let state = test_state();
    let uid = "uid-gw-other";
    let mut def = test_agent_def(uid, "gw-other", "claude", "agent", 1, "");
    def.slug = "gw-other".to_string();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let token = token::token_for("gw-other", uid, "openrouter");
    let (status, _) = call(&state, Some(&token), "/api/v1/model/openrouter/v1/messages", json!({ "model": "x" })).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn an_agent_that_has_used_its_days_cap_is_refused_with_a_402_before_anything_is_sent() {
    let state = test_state();
    // No key in the Vault: a request that is let through stops at "no usable key" (503), sending nothing upstream, so this
    // test never reaches the stand-in upstream the other tests share.
    let (token, uid) = agent_on_route(&state, "gw-capped", false);
    let model = catalog::route("openrouter").unwrap().model("deepseek/deepseek-v4.1-flash-1017").unwrap();
    let body = json!({ "model": "claude-haiku-4-5-20251001", "max_tokens": 16, "stream": true, "messages": [{ "role": "user", "content": "hi" }] });
    let uri = "/api/v1/model/openrouter/v1/messages";

    let used = crate::agents::types::TokenCounts { input: 10, ..Default::default() };
    let cap = crate::backend::model_gateway::cap::DEFAULT_AGENT_CAP_USD;
    spend::record("gw-capped", "gw-capped", "openrouter", model, &used, Some(cap - 1.0), agentmux_common::time::now_ms());
    let (status, _) = call(&state, Some(&token), uri, body.clone()).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "$1 under the default cap: let through, as far as the missing key");

    spend::record("gw-capped", "gw-capped", "openrouter", model, &used, Some(1.0), agentmux_common::time::now_ms());
    let (status, answer) = call(&state, Some(&token), uri, body.clone()).await;
    assert_eq!(status, StatusCode::PAYMENT_REQUIRED, "{answer}");
    assert!(answer.contains(&format!("spend cap: this agent has used ${cap:.0}.")), "the harness is told why: {answer}");
    assert!(answer.contains("billing_error"), "{answer}");

    // A raised cap lets the next request through; no restart needed.
    crate::backend::model_gateway::cap::set_agent_cap(&state.mstore, &uid, Some(cap * 2.0)).unwrap();
    let (status, _) = call(&state, Some(&token), uri, body).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}

/// A turn's `result` frame reports what the gateway counted: the session total is kept under the definition's id, which is what
/// a pane names its agent by, not under the agent's short name. Under the short name the frame read $0 and a job's per-run cap
/// never fired.
#[tokio::test]
async fn a_route_agents_result_frame_carries_what_the_gateway_counted() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = test_state();
    let seen = Arc::new(Mutex::new(Seen::default()));
    *catalog::TEST_BASE_URL.lock().unwrap() = Some(upstream(seen.clone()).await);
    let (token, uid) = agent_on_route(&state, "gw-result", true);

    let body = json!({ "model": "x", "stream": true, "messages": [{ "role": "user", "content": "hi" }] });
    let (status, answer) = call(&state, Some(&token), "/api/v1/model/openrouter/v1/chat/completions", body).await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    // What the pane's reader does with the harness's own figure, asking by the pane's `agentId`.
    let line = r#"{"type":"result","total_cost_usd":9.0,"cost_usd":9.0}"#;
    let frame: Value = serde_json::from_str(&spend::rewrite_result_total(line, &uid, true).expect("a route agent's frame is rewritten")).unwrap();
    assert!((frame["total_cost_usd"].as_f64().unwrap() - 0.004).abs() < 1e-12, "{frame}");
    assert!((spend::session_usd(&uid).unwrap_or(0.0) - 0.004).abs() < 1e-12);
}

/// A stand-in upstream that sends five parts of a Chat Completions stream and then nothing more: the answer never ends.
async fn unending_upstream() -> String {
    async fn chat() -> impl IntoResponse {
        let parts = (0..5).map(|_| {
            Ok::<_, std::convert::Infallible>(axum::body::Bytes::from_static(
                b"data: {\"model\":\"deepseek/deepseek-v4.1-flash-1017\",\"choices\":[{\"delta\":{\"content\":\"some words of the answer \"}}]}\n\n",
            ))
        });
        let body = Body::from_stream(futures_util::StreamExt::chain(futures_util::stream::iter(parts), futures_util::stream::pending()));
        ([(header::CONTENT_TYPE, "text/event-stream")], body)
    }
    let app = axum::Router::new().route("/v1/chat/completions", post(chat));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

/// An answer the person stops (or a dropped connection) was still generated and charged: with no count from the provider it is
/// estimated from what was sent and what was read, and counted as a request.
#[tokio::test]
async fn an_interrupted_chat_answer_still_counts_toward_the_day() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = test_state();
    *catalog::TEST_BASE_URL.lock().unwrap() = Some(unending_upstream().await);
    let (token, _) = agent_on_route(&state, "gw-stopped", true);
    stopped_answer(&state, &token, "a question ".repeat(100)).await;

    let used = spend::today("gw-stopped", agentmux_common::time::now_ms());
    assert_eq!(used.requests, 1, "{used:?}");
    assert!(used.cost_usd > 0.0, "{used:?}");
    assert!(used.tokens.input >= 200 && used.tokens.output >= 20, "estimated from the request and the text read: {used:?}");
}

/// The estimate of a stopped answer's input stays within what the model can take: a request can be far more bytes (images)
/// than tokens.
#[tokio::test]
async fn an_estimated_input_count_stays_within_the_models_context() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = test_state();
    *catalog::TEST_BASE_URL.lock().unwrap() = Some(unending_upstream().await);
    let (token, _) = agent_on_route(&state, "gw-large", true);
    let context = catalog::validate("claude", "openrouter", "").unwrap().1.context;
    stopped_answer(&state, &token, "a".repeat((context as usize + 1000) * 4)).await;

    let used = spend::today("gw-large", agentmux_common::time::now_ms());
    assert_eq!(used.tokens.input, u64::from(context), "{used:?}");
}

/// Sends a streaming question of `content`, reads the five parts `unending_upstream` sends, and stops listening.
async fn stopped_answer(state: &AppState, token: &str, content: String) {
    let body = json!({ "model": "x", "stream": true, "messages": [{ "role": "user", "content": content }] });
    let req = Request::builder().method(Method::POST).uri("/api/v1/model/openrouter/v1/chat/completions").header("authorization", format!("Bearer {token}"));
    let resp = build_router(state.clone()).oneshot(req.body(Body::from(body.to_string())).unwrap()).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let mut stream = resp.into_body().into_data_stream();
    let mut read = 0;
    while read < 5 {
        let chunk = futures_util::StreamExt::next(&mut stream).await.unwrap().unwrap();
        read += String::from_utf8_lossy(&chunk).matches("data:").count();
    }
    drop(stream);
}
