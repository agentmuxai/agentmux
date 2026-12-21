// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A call srv makes itself, against a stand-in for the route: what goes up on each wire, what comes back, what is counted.

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::post;
use axum::Json;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

use super::model_gateway_tests::{Seen, UPSTREAM_IN_USE};
use crate::backend::model_gateway::{catalog, spend};
use crate::backend::vault::{self, NewEntry};
use crate::server::app_api::dream_route_test::test_route_runner;
use crate::server::app_api::dream_run::{ask_route, RouteCall};
use crate::server::model_oneshot::{ask_once, OneShot};
use crate::server::tests::test_state;
use crate::server::AppState;

const KEY: &str = "bedrock-test-key-0000";

fn record(seen: &Mutex<Seen>, headers: &HeaderMap, path: &str, body: &str) {
    let text = |n: &str| headers.get(n).and_then(|v| v.to_str().ok()).map(str::to_string);
    *seen.lock().unwrap() =
        Seen { authorization: text("authorization"), x_api_key: text("x-api-key"), path: path.into(), body: serde_json::from_str(body).unwrap_or_default() };
}

/// A stand-in that answers both of Bedrock's paths with `status` and a whole body.
async fn upstream(seen: Arc<Mutex<Seen>>, status: StatusCode) -> String {
    upstream_saying(seen, status, "Keep it.").await
}

/// The same stand-in, with `said` as the text of the Messages answer.
async fn upstream_saying(seen: Arc<Mutex<Seen>>, status: StatusCode, said: &'static str) -> String {
    type S = State<(Arc<Mutex<Seen>>, StatusCode, &'static str)>;
    async fn messages(State((seen, status, said)): S, headers: HeaderMap, body: String) -> impl IntoResponse {
        record(&seen, &headers, "/v1/messages", &body);
        let answer = json!({ "type": "message", "role": "assistant", "content": [{ "type": "text", "text": said }], "stop_reason": "end_turn", "usage": { "input_tokens": 400, "output_tokens": 100 } });
        (status, Json(answer))
    }
    async fn chat(State((seen, status, _)): S, headers: HeaderMap, body: String) -> impl IntoResponse {
        record(&seen, &headers, "/v1/chat/completions", &body);
        let answer: Value = json!({ "choices": [{ "message": { "role": "assistant", "content": "<reasoning>weigh it</reasoning>No." }, "finish_reason": "stop" }], "usage": { "prompt_tokens": 1000, "completion_tokens": 2000 } });
        (status, Json(answer))
    }
    let app = axum::Router::new().route("/v1/messages", post(messages)).route("/v1/chat/completions", post(chat)).with_state((seen, status, said));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

fn state_with_key() -> AppState {
    crate::backend::vault::seal::use_test_key();
    let state = test_state();
    let entry: NewEntry = serde_json::from_value(json!({ "kind": "api-key", "label": "Bedrock API key", "parts": { "value": KEY } })).unwrap();
    vault::create(&state.identity_store, entry).unwrap();
    state
}

fn ask<'a>(model: &'a str, agent: &'a str) -> OneShot<'a> {
    OneShot { route: "bedrock", model, system: "You check one change.", prompt: "Keep this line?", max_tokens: 500, agent, key_label: None }
}

#[tokio::test]
async fn a_chat_model_is_asked_on_chat_completions_and_its_reasoning_is_not_the_answer() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = state_with_key();
    let seen = Arc::new(Mutex::new(Seen::default()));
    *catalog::TEST_BASE_URL.lock().unwrap() = Some(upstream(seen.clone(), StatusCode::OK).await);

    let answer = ask_once(&state, ask("openai.gpt-oss-120b-1:0", "oneshot-chat")).await.unwrap();

    assert_eq!((answer.text.as_str(), answer.truncated, answer.family), ("No.", false, "openai"));
    assert_eq!((answer.tokens.input, answer.tokens.output), (1000, 2000));
    assert!((answer.cost_usd - 0.00135).abs() < 1e-9, "{}", answer.cost_usd);
    let used = spend::today("oneshot-chat", agentmux_common::time::now_ms());
    assert_eq!(used.requests, 1);
    assert_eq!(spend::session_usd("oneshot-chat"), None, "a call of srv's own is no part of the agent's session");
    let seen = seen.lock().unwrap();
    assert_eq!(seen.path, "/v1/chat/completions");
    assert_eq!(seen.authorization.as_deref(), Some(&format!("Bearer {KEY}")[..]));
    assert_eq!(seen.body["model"], "openai.gpt-oss-120b-1:0", "no cross-region profile");
    assert_eq!(seen.body["messages"][0]["role"], "system");
}

#[tokio::test]
async fn a_claude_model_is_asked_on_messages_under_the_profile() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = state_with_key();
    let seen = Arc::new(Mutex::new(Seen::default()));
    *catalog::TEST_BASE_URL.lock().unwrap() = Some(upstream(seen.clone(), StatusCode::OK).await);

    let answer = ask_once(&state, ask("anthropic.claude-haiku-5-5", "oneshot-claude")).await.unwrap();

    assert_eq!((answer.text.as_str(), answer.family, answer.model), ("Keep it.", "anthropic", "anthropic.claude-haiku-5-5"));
    let seen = seen.lock().unwrap();
    assert_eq!((seen.path.as_str(), seen.x_api_key.as_deref()), ("/v1/messages", Some(KEY)));
    assert_eq!(seen.body["model"], "global.anthropic.claude-haiku-5-5");
    assert_eq!(seen.body["max_tokens"], 500);
}

#[tokio::test]
async fn what_cannot_be_asked_or_is_refused_is_said_in_words() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = state_with_key();
    let seen = Arc::new(Mutex::new(Seen::default()));
    *catalog::TEST_BASE_URL.lock().unwrap() = Some(upstream(seen.clone(), StatusCode::TOO_MANY_REQUESTS).await);

    let unknown = ask_once(&state, ask("openai.nothing", "oneshot-refused")).await.unwrap_err();
    assert!(unknown.contains("does not serve"), "{unknown}");
    assert!(seen.lock().unwrap().path.is_empty(), "nothing is sent for a model the route does not serve");
    let throttled = ask_once(&state, ask("anthropic.claude-haiku-5-5", "oneshot-refused")).await.unwrap_err();
    assert!(throttled.contains("throttled") && !throttled.contains(KEY), "{throttled}");
    assert_eq!(spend::today("oneshot-refused", agentmux_common::time::now_ms()).requests, 0);
}

const OTHER_KEY: &str = "named-test-key-1111";

fn add(state: &AppState, kind: &str, label: &str, part: &str, value: &str) {
    add_tagged(state, kind, label, &[], part, value);
}

fn add_tagged(state: &AppState, kind: &str, label: &str, tags: &[&str], part: &str, value: &str) {
    let entry: NewEntry = serde_json::from_value(json!({ "kind": kind, "label": label, "tags": tags, "parts": { part: value } })).unwrap();
    vault::create(&state.identity_store, entry).unwrap();
}

#[tokio::test]
async fn a_named_vault_key_is_the_one_the_call_goes_up_with() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = state_with_key();
    add_tagged(&state, "api-key", "Dreams spare key", &["route:bedrock"], "value", OTHER_KEY);
    let seen = Arc::new(Mutex::new(Seen::default()));
    *catalog::TEST_BASE_URL.lock().unwrap() = Some(upstream(seen.clone(), StatusCode::OK).await);

    let asked = OneShot { key_label: Some("dreams spare KEY"), ..ask("anthropic.claude-haiku-5-5", "oneshot-named") };
    let answer = ask_once(&state, asked).await.unwrap();

    assert_eq!(answer.text, "Keep it.");
    assert_eq!(seen.lock().unwrap().x_api_key.as_deref(), Some(OTHER_KEY), "the named entry, not the route's own key");
    assert_eq!(spend::today("oneshot-named", agentmux_common::time::now_ms()).requests, 1, "the route's caps and spend still count it");
}

#[tokio::test]
async fn an_entry_that_is_not_an_api_key_is_refused_and_nothing_is_sent() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = state_with_key();
    add(&state, "note", "Dreams note", "text", "not-a-key-0000");
    let seen = Arc::new(Mutex::new(Seen::default()));
    *catalog::TEST_BASE_URL.lock().unwrap() = Some(upstream(seen.clone(), StatusCode::OK).await);

    let wrong = ask_once(&state, OneShot { key_label: Some("Dreams note"), ..ask("anthropic.claude-haiku-5-5", "oneshot-wrong") }).await.unwrap_err();
    let missing = ask_once(&state, OneShot { key_label: Some("No such entry"), ..ask("anthropic.claude-haiku-5-5", "oneshot-wrong") }).await.unwrap_err();

    assert!(wrong.contains("is a note, not an api-key") && !wrong.contains("not-a-key-0000") && !wrong.contains(KEY), "{wrong}");
    assert!(missing.contains("no entry labelled"), "{missing}");
    assert!(seen.lock().unwrap().path.is_empty(), "no request was made on either refusal");
}

#[tokio::test]
async fn a_route_other_than_bedrock_is_asked_with_its_own_key_as_a_bearer() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = test_state();
    crate::backend::vault::seal::use_test_key();
    add(&state, "api-key", "OpenRouter API key", "value", OTHER_KEY);
    let seen = Arc::new(Mutex::new(Seen::default()));
    *catalog::TEST_BASE_URL.lock().unwrap() = Some(upstream(seen.clone(), StatusCode::OK).await);
    let model = catalog::route("openrouter").unwrap().default_model;

    let asked = OneShot { route: "openrouter", model, ..ask(model, "oneshot-openrouter") };
    let answer = ask_once(&state, asked).await.unwrap();

    assert_eq!(answer.text, "Keep it.");
    let seen = seen.lock().unwrap();
    assert_eq!((seen.path.as_str(), seen.authorization.as_deref()), ("/v1/messages", Some(&format!("Bearer {OTHER_KEY}")[..])));
}

#[tokio::test]
async fn a_dream_runner_call_on_a_named_key_is_counted_to_the_agent_and_carries_no_value() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = state_with_key();
    add_tagged(&state, "api-key", "Dreams spare key", &["route:bedrock"], "value", OTHER_KEY);
    let seen = Arc::new(Mutex::new(Seen::default()));
    *catalog::TEST_BASE_URL.lock().unwrap() = Some(upstream(seen.clone(), StatusCode::OK).await);
    let call = RouteCall { route: "bedrock", model: "anthropic.claude-haiku-5-5", key_label: Some("Dreams spare key"), agent: "oneshot-dream" };

    let answer = ask_route(&state, &call, "Notes to read".to_string()).await.unwrap();

    assert_eq!((answer.account_id.as_str(), answer.input_tokens, answer.output_tokens), ("bedrock", 400, 100));
    assert!(answer.cost_usd.is_some_and(|c| c > 0.0), "a route's price is known");
    assert_eq!(seen.lock().unwrap().x_api_key.as_deref(), Some(OTHER_KEY));
    assert_eq!(spend::today("oneshot-dream", agentmux_common::time::now_ms()).requests, 1);

    let wrong = RouteCall { key_label: Some("No such entry"), agent: "oneshot-dream-2", ..call };
    let failed = ask_route(&state, &wrong, "Notes to read".to_string()).await.unwrap_err();
    assert!(failed.reason.contains("no entry labelled") && !failed.reason.contains(OTHER_KEY), "{}", failed.reason);
    assert!(!failed.skip && failed.spent.is_none());
}

#[tokio::test]
async fn a_route_runner_test_passes_on_the_passs_shape_and_counted_tokens_and_fails_on_anything_else() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = state_with_key();
    add_tagged(&state, "api-key", "Dreams spare key", &["route:bedrock"], "value", OTHER_KEY);
    let call = RouteCall { route: "bedrock", model: "anthropic.claude-haiku-5-5", key_label: Some("Dreams spare key"), agent: "oneshot-test" };

    let seen = Arc::new(Mutex::new(Seen::default()));
    *catalog::TEST_BASE_URL.lock().unwrap() = Some(upstream_saying(seen.clone(), StatusCode::OK, "{\"ops\":[]}").await);
    let passed = test_route_runner(&state, &call).await;
    assert!(passed.passed(), "{:?}", passed.failures);
    let sent = seen.lock().unwrap().body.to_string();
    assert!(sent.contains("dreams-test-missing.txt") && !sent.contains("/etc/"), "the fixed prompt, with no memory and nothing of the machine: {sent}");

    *catalog::TEST_BASE_URL.lock().unwrap() = Some(upstream_saying(seen.clone(), StatusCode::OK, "Sure, no problem.").await);
    let wrong = test_route_runner(&state, &call).await;
    assert!(wrong.failures.iter().any(|f| f.contains("not the pass's JSON")), "{:?}", wrong.failures);

    *catalog::TEST_BASE_URL.lock().unwrap() = Some(upstream_saying(seen, StatusCode::TOO_MANY_REQUESTS, "").await);
    let refused = test_route_runner(&state, &RouteCall { agent: "oneshot-test-2", ..call }).await;
    assert!(refused.failures.iter().any(|f| f.starts_with("the call failed")) && refused.failures.iter().all(|f| !f.contains(OTHER_KEY)), "{:?}", refused.failures);
}

#[tokio::test]
async fn a_key_saved_for_another_service_is_not_sent_to_the_route_and_nothing_is_sent() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = state_with_key();
    add(&state, "api-key", "Payments key", "value", OTHER_KEY);
    add_tagged(&state, "api-key", "OpenRouter spare", &["route:openrouter"], "value", OTHER_KEY);
    let seen = Arc::new(Mutex::new(Seen::default()));
    *catalog::TEST_BASE_URL.lock().unwrap() = Some(upstream(seen.clone(), StatusCode::OK).await);

    for label in ["Payments key", "OpenRouter spare"] {
        let asked = OneShot { key_label: Some(label), ..ask("anthropic.claude-haiku-5-5", "oneshot-unbound") };
        let why = ask_once(&state, asked).await.unwrap_err();
        assert!(why.contains("is not bound to the bedrock route") && !why.contains(OTHER_KEY), "{why}");
    }
    assert!(seen.lock().unwrap().path.is_empty(), "no request was made: the key never leaves");
}
