// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Bedrock route end to end (`docs/specs/SPEC_BEDROCK_MODEL_ROUTE_2026_12_01.md`): a real request through the real router to
//! a stand-in upstream on loopback, with the key in a Vault entry. Nothing reaches a network outside the machine.

use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::post;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

use super::model_gateway_tests::{call, SSE, UPSTREAM_IN_USE};
use crate::backend::model_gateway::{catalog, launch, spend, token};
use crate::backend::storage::agents::test_agent_def;
use crate::backend::vault::{self, NewEntry};
use crate::server::tests::test_state;
use crate::server::AppState;

const KEY: &str = "bedrock-test-key-0000";
const URI: &str = "/api/v1/model/bedrock/v1/messages";

/// What the stand-in Bedrock was sent, and what it is to answer.
#[derive(Default)]
struct Upstream {
    x_api_key: Option<String>,
    authorization: Option<String>,
    anthropic_version: Option<String>,
    calls: u32,
    path: String,
    body: Value,
    /// The status and the body it answers with; empty is a stream.
    answer: Option<(u16, Vec<(&'static str, &'static str)>, &'static str)>,
}

async fn stand_in(seen: Arc<Mutex<Upstream>>) -> String {
    async fn messages(State(seen): State<Arc<Mutex<Upstream>>>, headers: HeaderMap, uri: axum::http::Uri, body: String) -> impl IntoResponse {
        let text = |n: &str| headers.get(n).and_then(|v| v.to_str().ok()).map(str::to_string);
        let mut seen = seen.lock().unwrap();
        seen.x_api_key = text("x-api-key");
        seen.authorization = text("authorization");
        seen.anthropic_version = text("anthropic-version");
        seen.calls += 1;
        seen.path = uri.path().to_string();
        seen.body = serde_json::from_str(&body).unwrap_or_default();
        match seen.answer.clone() {
            Some((status, extra, text)) => {
                let mut out = (StatusCode::from_u16(status).unwrap(), text.to_string()).into_response();
                for (name, value) in extra {
                    out.headers_mut().insert(header::HeaderName::from_static(name), header::HeaderValue::from_static(value));
                }
                out
            }
            None => ([(header::CONTENT_TYPE, "text/event-stream")], SSE).into_response(),
        }
    }
    let app = axum::Router::new().route("/v1/messages", post(messages)).route("/v1/chat/completions", post(messages)).with_state(seen);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

/// An agent on the `bedrock` route (its default model unless `model` names another), with the key in the Vault when `with_key`.
/// Returns its gateway token.
fn agent_on_bedrock(state: &AppState, name: &str, model: &str, with_key: bool) -> String {
    agent_of_harness_on_bedrock(state, name, "claude", model, with_key)
}

/// [`agent_on_bedrock`] for an agent of another harness.
fn agent_of_harness_on_bedrock(state: &AppState, name: &str, harness: &str, model: &str, with_key: bool) -> String {
    crate::backend::vault::seal::use_test_key();
    let uid = format!("uid-{name}");
    let mut def = test_agent_def(&uid, name, harness, "agent", 1, "");
    def.slug = name.to_string();
    state.mstore.agent_def_insert(&mut def).unwrap();
    launch::set_choice(&state.mstore, &uid, harness, "bedrock", model).unwrap();
    if with_key {
        let entry: NewEntry = serde_json::from_value(json!({ "kind": "api-key", "label": "Bedrock API key", "parts": { "value": KEY } })).unwrap();
        vault::create(&state.identity_store, entry).unwrap();
    }
    token::token_for(name, &uid, "bedrock")
}

fn set_settings(state: &AppState, pairs: &[(&str, &str)]) {
    let mut settings = state.config_watcher.get_settings();
    for (key, value) in pairs {
        settings.extra.insert(key.to_string(), Value::String(value.to_string()));
    }
    state.config_watcher.update_settings(settings);
}

fn hello() -> Value {
    json!({ "model": "claude-haiku-4-5-20251001", "max_tokens": 16, "stream": true, "messages": [{ "role": "user", "content": "hi" }] })
}

/// A stand-in Bedrock that answers `answer`, and the state to read what it saw.
async fn bedrock_answering(answer: Option<(u16, Vec<(&'static str, &'static str)>, &'static str)>) -> Arc<Mutex<Upstream>> {
    let seen = Arc::new(Mutex::new(Upstream { answer, ..Default::default() }));
    *catalog::TEST_BASE_URL.lock().unwrap() = Some(stand_in(seen.clone()).await);
    seen
}

#[tokio::test]
async fn a_request_reaches_bedrock_with_the_key_in_x_api_key_and_the_models_profile_and_is_counted_with_the_cache_rule() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = test_state();
    let seen = bedrock_answering(None).await;
    let token = agent_on_bedrock(&state, "bd-e2e", "anthropic.claude-sonnet-5-5", true);

    let mut req = hello();
    req["model"] = json!("anthropic.claude-sonnet-5-5[1m]");
    let (status, answer) = call(&state, Some(&token), URI, req).await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(answer, SSE, "the stream passes through unchanged");
    assert!(!answer.contains(KEY) && !answer.contains(&token));
    let seen = seen.lock().unwrap();
    assert_eq!(seen.x_api_key.as_deref(), Some(KEY), "the key goes up as x-api-key");
    assert_eq!(seen.authorization, None, "and no bearer: the harness's token is not sent on");
    assert_eq!(seen.body["model"], "global.anthropic.claude-sonnet-5-5", "the model is asked for under the global profile, whatever the harness named");
    assert_eq!(seen.body["max_tokens"], 16);

    let used = spend::today("bd-e2e", agentmux_common::time::now_ms());
    assert_eq!((used.requests, used.tokens.input, used.tokens.output), (1, 1000, 2000));
    let sonnet = catalog::route("bedrock").unwrap().model("anthropic.claude-sonnet-5-5").unwrap();
    let expected = catalog::key_route_cost(sonnet, &used.tokens, None);
    assert!((used.cost_usd - expected).abs() < 1e-12, "counted by the key route's rule: {} against {expected}", used.cost_usd);
}

#[tokio::test]
async fn a_claude_name_the_harness_insists_on_is_mapped_to_the_agents_model_and_the_us_profile_costs_ten_percent_more() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = test_state();
    set_settings(&state, &[("model:bedrock_profile", "us")]);
    let seen = bedrock_answering(None).await;
    let token = agent_on_bedrock(&state, "bd-us", "anthropic.claude-haiku-5-5", true);

    let (status, _) = call(&state, Some(&token), URI, hello()).await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(seen.lock().unwrap().body["model"], "us.anthropic.claude-haiku-5-5", "a Haiku alias becomes the agent's model under the us profile");
    let used = spend::today("bd-us", agentmux_common::time::now_ms());
    let haiku = catalog::route("bedrock").unwrap().model("anthropic.claude-haiku-5-5").unwrap();
    let global = catalog::key_route_cost(haiku, &used.tokens, None);
    assert!((used.cost_usd - global * 1.1).abs() < 1e-9, "{} against {}", used.cost_usd, global * 1.1);
}

/// The agent's cap sees the price of the model that was really asked for: an agent set to Haiku that names Fable is counted at
/// Fable's prices, because Bedrock reports no charge of its own.
#[tokio::test]
async fn the_model_that_goes_upstream_is_the_model_that_is_counted() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = test_state();
    let seen = bedrock_answering(None).await;
    let token = agent_on_bedrock(&state, "bd-names-another", "anthropic.claude-haiku-5-5", true);

    let mut req = hello();
    req["model"] = json!("anthropic.claude-fable-5-2");
    let (status, _) = call(&state, Some(&token), URI, req).await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(seen.lock().unwrap().body["model"], "global.anthropic.claude-fable-5-2");
    let used = spend::today("bd-names-another", agentmux_common::time::now_ms());
    let fable = catalog::route("bedrock").unwrap().model("anthropic.claude-fable-5-2").unwrap();
    let expected = catalog::key_route_cost(fable, &used.tokens, None);
    assert!((used.cost_usd - expected).abs() < 1e-9, "counted at Fable's price: {} against {expected}", used.cost_usd);
}

/// The wire follows the model that is asked for, whichever the agent is set to: a Claude agent that names Ergo is translated for,
/// and an Ergo agent that names a Claude model is not.
#[tokio::test]
async fn the_wire_follows_the_model_the_request_names() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = test_state();
    let seen = bedrock_answering(None).await;

    let claude_agent = agent_on_bedrock(&state, "bd-wire-claude", "anthropic.claude-sonnet-5-5", true);
    let mut asks_ergo = hello();
    asks_ergo["model"] = json!("amazon.ergo-1.0");
    let (status, _) = call(&state, Some(&claude_agent), URI, asks_ergo).await;
    assert_eq!(status, StatusCode::OK);
    {
        let seen = seen.lock().unwrap();
        assert_eq!(seen.path, "/v1/chat/completions", "a request for Ergo is translated, whoever asks");
        assert_eq!(seen.body["model"], "global.amazon.ergo-1.0");
        assert!(seen.body["max_completion_tokens"].is_number(), "it is a Chat Completions body");
    }

    let ergo_agent = agent_on_bedrock(&state, "bd-wire-ergo", "amazon.ergo-1.0", true);
    let mut asks_haiku = hello();
    asks_haiku["model"] = json!("anthropic.claude-haiku-5-5");
    let (status, _) = call(&state, Some(&ergo_agent), URI, asks_haiku).await;
    assert_eq!(status, StatusCode::OK);
    let seen = seen.lock().unwrap();
    assert_eq!(seen.path, "/v1/messages", "a request for a Claude model goes on as Messages");
    assert_eq!(seen.body["model"], "global.anthropic.claude-haiku-5-5");
    let used = spend::today("bd-wire-ergo", agentmux_common::time::now_ms());
    let haiku = catalog::route("bedrock").unwrap().model("anthropic.claude-haiku-5-5").unwrap();
    assert!((used.cost_usd - catalog::key_route_cost(haiku, &used.tokens, None)).abs() < 1e-9, "counted at Haiku's price");
}

#[tokio::test]
async fn the_harness_is_answered_a_count_without_a_key_or_an_upstream() {
    let state = test_state();
    // No key in the Vault, and nothing listening: a count is not a request to Bedrock.
    let token = agent_on_bedrock(&state, "bd-count", "", false);
    let body = json!({ "model": "x", "messages": [{ "role": "user", "content": "How many tokens is this sentence?" }] });

    let (status, answer) = call(&state, Some(&token), "/api/v1/model/bedrock/v1/messages/count_tokens", body).await;

    assert_eq!(status, StatusCode::OK, "{answer}");
    let n = serde_json::from_str::<Value>(&answer).unwrap()["input_tokens"].as_u64().unwrap();
    assert!((3..60).contains(&n), "{n}");
}

#[tokio::test]
async fn without_a_key_it_says_so_in_the_routes_words_and_sends_nothing() {
    let state = test_state();
    let token = agent_on_bedrock(&state, "bd-nokey", "", false);
    let (status, why) = call(&state, Some(&token), URI, hello()).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(why.contains("Bedrock has no usable key") && why.contains("Bedrock API key"), "{why}");
}

/// What Bedrock answers, and the one sentence the harness is shown for it (spec section 7, edges 2 to 6). The key is in no answer.
#[tokio::test]
async fn each_way_bedrock_refuses_is_one_sentence_in_the_shape_the_harness_shows() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = test_state();
    let token = agent_on_bedrock(&state, "bd-errors", "anthropic.claude-opus-5-5", true);
    let cases: [(u16, Vec<(&str, &str)>, &str, StatusCode, &str, &str); 6] = [
        (403, vec![("x-amzn-errortype", "ExpiredTokenException")], r#"{"message":"The security token included in the request is expired"}"#, StatusCode::UNAUTHORIZED, "authentication_error", "Bedrock refused the key; it may have expired. Replace the \"Bedrock API key\" entry in the Vault."),
        (403, vec![("x-amzn-errortype", "AccessDeniedException")], r#"{"message":"User is not authorized to perform: bedrock:InvokeModel on resource arn:aws:bedrock:us-east-1:123:inference-profile/x"}"#, StatusCode::FORBIDDEN, "permission_error", "Bedrock refused Claude Opus 5.5 for this key: turn on access to it in the Bedrock console, and let the key's IAM user invoke global.anthropic.claude-opus-5-5."),
        (429, vec![("x-amzn-errortype", "ThrottlingException"), ("retry-after", "7")], r#"{"message":"Too many requests"}"#, StatusCode::TOO_MANY_REQUESTS, "rate_limit_error", "Bedrock throttled this request (quota)."),
        (400, vec![], r#"{"message":"The provided model identifier is invalid."}"#, StatusCode::NOT_FOUND, "not_found_error", "Claude Opus 5.5 is no longer served here; pick another."),
        (400, vec![], r#"{"message":"Invocation of model ID with on-demand throughput isn't supported in this region"}"#, StatusCode::BAD_REQUEST, "invalid_request_error", "Claude Opus 5.5 is not served through the global.anthropic.claude-opus-5-5 profile in us-east-1; set model:bedrock_region to a region that has it."),
        (400, vec![], r#"{"type":"error","error":{"type":"invalid_request_error","message":"messages: text content blocks must be non-empty"}}"#, StatusCode::BAD_REQUEST, "invalid_request_error", "messages: text content blocks must be non-empty"),
    ];
    for (upstream_status, headers, said, status, kind, sentence) in cases {
        let seen = bedrock_answering(Some((upstream_status, headers.clone(), said))).await;
        let (got, answer) = call(&state, Some(&token), URI, hello()).await;
        assert_eq!(got, status, "{said}: {answer}");
        let shown: Value = serde_json::from_str(&answer).unwrap();
        assert_eq!(shown["type"], "error", "{answer}");
        assert_eq!(shown["error"]["message"], sentence, "{said}");
        assert_eq!(shown["error"]["type"], kind, "{said}");
        assert!(!answer.contains(KEY) && !answer.contains("arn:aws"), "{answer}");
        assert_eq!(seen.lock().unwrap().calls, 1, "one request went up, none were retried");
    }
}

#[tokio::test]
async fn a_throttled_request_keeps_the_retry_hint_so_the_harness_backs_off() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = test_state();
    let _seen = bedrock_answering(Some((429, vec![("retry-after", "7")], r#"{"message":"Too many requests"}"#))).await;
    let token = agent_on_bedrock(&state, "bd-throttled", "", true);
    let req = axum::http::Request::builder()
        .method("POST")
        .uri(URI)
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(axum::body::Body::from(hello().to_string()))
        .unwrap();
    let resp = tower::ServiceExt::oneshot(crate::server::routes::build_router(state), req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(resp.headers().get(header::RETRY_AFTER).and_then(|v| v.to_str().ok()), Some("7"));
}

#[tokio::test]
async fn an_agent_is_refused_another_routes_token_and_a_cap_reached_stops_it_before_anything_leaves() {
    let state = test_state();
    let token = agent_on_bedrock(&state, "bd-capped", "", false);
    let (status, _) = call(&state, Some(&token), "/api/v1/model/openrouter/v1/messages", hello()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a token is for its own route");

    let model = catalog::route("bedrock").unwrap().model("anthropic.claude-sonnet-5-5").unwrap();
    let used = crate::agents::types::TokenCounts { input: 10, ..Default::default() };
    spend::record("bd-capped", "bd-capped", "bedrock", model, &used, Some(crate::backend::model_gateway::cap::DEFAULT_AGENT_CAP_USD), agentmux_common::time::now_ms());
    let (status, answer) = call(&state, Some(&token), URI, hello()).await;
    assert_eq!(status, StatusCode::PAYMENT_REQUIRED, "{answer}");
    assert!(answer.contains("billing_error"), "{answer}");
}

#[tokio::test]
async fn the_route_cap_of_bedrock_is_its_own_setting() {
    let state = test_state();
    set_settings(&state, &[("model:spend_cap_usd:bedrock", "5")]);
    let token = agent_on_bedrock(&state, "bd-routecap", "", false);
    let model = catalog::route("bedrock").unwrap().model("anthropic.claude-sonnet-5-5").unwrap();
    let used = crate::agents::types::TokenCounts { input: 10, ..Default::default() };
    // Another agent has used the route's whole $5 today; this one has used nothing.
    spend::record("bd-someone-else", "bd-someone-else", "bedrock", model, &used, Some(5.0), agentmux_common::time::now_ms());
    let (status, answer) = call(&state, Some(&token), URI, hello()).await;
    assert_eq!(status, StatusCode::PAYMENT_REQUIRED, "{answer}");
}

#[test]
fn the_route_is_listed_under_openrouter_with_what_a_row_needs() {
    let ids: Vec<&str> = catalog::ROUTES.iter().map(|r| r.id).collect();
    assert_eq!(ids, ["openrouter", "bedrock"], "the panel lists routes in catalog order: Bedrock is the second row");
    let route = catalog::route("bedrock").unwrap();
    assert_eq!((route.harnesses(), route.key_label), (vec!["claude", "grok", "opencode", "pi", "hermes"], "Bedrock API key"));
    assert_eq!(route.models.len(), 8);
    assert_eq!(route.models[0].id, "amazon.ergo-1.0", "Ergo is first in the list");
    assert!(route.models.iter().all(|m| m.tools));
    let claude: Vec<_> = route.models.iter().filter(|m| m.id.starts_with("anthropic.")).collect();
    assert_eq!(claude.len(), 6);
    assert!(claude.iter().all(|m| m.context == 1_000_000 && m.images));
    let last = route.models.last().unwrap();
    assert_eq!((last.id, last.context, last.images, last.thinking), ("deepseek.v3.2", 164_000, false, false), "DeepSeek V3.2 is the last row");
    assert!(!route.models[0].images, "Ergo reads text only");
    assert!(catalog::validate("claude", "bedrock", "").is_ok(), "the default model is one it serves");
    assert!(catalog::validate("codex", "bedrock", "").unwrap_err().contains("route bedrock does not serve codex (it serves claude, grok, opencode, pi, hermes)"));
    let e = catalog::validate("claude", "bedrock", "gpt-5").unwrap_err();
    assert!(e.contains("route bedrock does not serve \"gpt-5\"") && e.contains("anthropic.claude-sonnet-5-5"), "{e}");
}

#[test]
fn a_bedrock_agent_is_pointed_at_the_gateway_with_the_betas_off_and_no_key() {
    let route = catalog::route("bedrock").unwrap();
    let model = route.model("anthropic.claude-sonnet-5-5").unwrap();
    let env = launch::env_for(route, model, "amxg_token", "http://127.0.0.1:1234");
    let get = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    assert_eq!(get("ANTHROPIC_BASE_URL"), Some("http://127.0.0.1:1234/api/v1/model/bedrock"));
    assert_eq!(get("CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS"), Some("1"));
    assert_eq!(get("ANTHROPIC_API_KEY"), Some(""));
    assert!(env.iter().all(|(_, v)| !v.contains(KEY)), "no key is in the agent's environment");
    let openrouter = catalog::route("openrouter").unwrap();
    let env = launch::env_for(openrouter, openrouter.model("z-ai/glm-5.3").unwrap(), "amxg_token", "http://127.0.0.1:1234");
    assert!(env.iter().all(|(n, _)| n != "CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS"), "OpenRouter's agents are as they were");
}

#[test]
fn spawn_create_update_and_the_routes_listing_serve_bedrock_as_they_serve_openrouter() {
    use crate::backend::model_gateway::ask;
    let listing = ask::listing(Some("claude"), |r| r.id == "bedrock");
    let routes = listing["routes"].as_array().unwrap();
    assert_eq!(routes.iter().map(|r| r["route"].as_str().unwrap()).collect::<Vec<_>>(), ["openrouter", "bedrock"]);
    assert_eq!((routes[1]["key_label"].as_str(), routes[1]["key_present"].as_bool(), routes[0]["key_present"].as_bool()), (Some("Bedrock API key"), Some(true), Some(false)));
    assert_eq!(routes[1]["models"][0]["id"], "amazon.ergo-1.0");
    assert_eq!(routes[1]["models"].as_array().unwrap().iter().filter(|m| m["default"] == true).count(), 1);

    let picked = ask::resolve("claude", Some("bedrock"), Some("anthropic.claude-haiku-5-5"), None, |_| true).unwrap().unwrap();
    assert_eq!((picked.route.id, picked.model.id), ("bedrock", "anthropic.claude-haiku-5-5"));
    assert!(ask::consent_line(&picked).contains("billed to the \"Bedrock API key\" key in the Vault"), "the person is asked first, as for any route");
    let missing = ask::resolve("claude", Some("bedrock"), None, None, |_| false).unwrap_err();
    assert!(missing.starts_with("KEY_MISSING: route bedrock needs a Vault api-key entry labelled \"Bedrock API key\""), "{missing}");
}

const CHAT_STREAM: &str = concat!(
    "data: {\"id\":\"c1\",\"model\":\"global.amazon.ergo-1.0\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"reasoning_content\":\"Let me think. \"},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"c1\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hel\"},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"c1\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"lo\"},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"c1\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
    "data: {\"id\":\"c1\",\"choices\":[],\"usage\":{\"prompt_tokens\":1000,\"completion_tokens\":2000,\"prompt_tokens_details\":{\"cached_tokens\":400}}}\n\n",
    "data: [DONE]\n\n",
);

/// The Messages events a body holds, as (event name, data).
fn events_of(body: &str) -> Vec<(String, Value)> {
    body.split("\n\n")
        .filter(|block| !block.trim().is_empty())
        .map(|block| {
            let name = block.lines().find_map(|l| l.strip_prefix("event: ")).unwrap_or("").to_string();
            let data = block.lines().find_map(|l| l.strip_prefix("data: ")).map(|d| serde_json::from_str(d).unwrap()).unwrap_or(Value::Null);
            (name, data)
        })
        .collect()
}

#[tokio::test]
async fn ergo_is_asked_in_chat_completions_with_the_bearer_key_and_answers_in_messages_events_that_are_counted() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = test_state();
    let seen = bedrock_answering(Some((200, vec![("content-type", "text/event-stream")], CHAT_STREAM))).await;
    let token = agent_on_bedrock(&state, "bd-ergo", "amazon.ergo-1.0", true);

    let body = json!({
        "model": "claude-haiku-4-5-20251001", "max_tokens": 64, "stream": true, "system": "Be brief.",
        "messages": [{ "role": "user", "content": "hi" }],
        "tools": [{ "name": "read", "description": "Read a file", "input_schema": { "type": "object", "properties": { "path": { "type": "string" } } } }],
        "thinking": { "type": "enabled", "budget_tokens": 8000 }
    });
    let (status, answer) = call(&state, Some(&token), URI, body).await;

    assert_eq!(status, StatusCode::OK, "{answer}");
    assert!(!answer.contains(KEY) && !answer.contains(&token));
    let seen = seen.lock().unwrap();
    assert_eq!(seen.path, "/v1/chat/completions", "Ergo is not asked on the Messages path");
    assert_eq!(seen.authorization.as_deref(), Some(&format!("Bearer {KEY}")[..]), "the chat path takes the bearer key");
    assert_eq!(seen.x_api_key, None);
    assert_eq!(seen.anthropic_version, None, "no header of the harness's own protocol goes up");
    assert_eq!(seen.body["model"], "global.amazon.ergo-1.0");
    assert_eq!(seen.body["max_completion_tokens"], 8192, "a small limit is raised: Ergo reasons first");
    assert_eq!(seen.body["reasoning_effort"], "medium");
    assert_eq!(seen.body["stream"], true);
    assert_eq!(seen.body["stream_options"], json!({ "include_usage": true }));
    assert_eq!(seen.body["messages"][0], json!({ "role": "system", "content": "Be brief." }));
    assert_eq!(seen.body["tools"][0]["function"]["name"], "read");

    let events = events_of(&answer);
    let names: Vec<&str> = events.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names.first(), Some(&"message_start"));
    assert_eq!(names.last(), Some(&"message_stop"));
    assert!(names.contains(&"content_block_delta"));
    let delta = events.iter().find(|(n, _)| n == "message_delta").unwrap();
    assert_eq!(delta.1["delta"]["stop_reason"], "end_turn");

    let used = spend::today("bd-ergo", agentmux_common::time::now_ms());
    assert_eq!((used.requests, used.tokens.input, used.tokens.output, used.tokens.cache_read), (1, 600, 2000, 400), "the cached part of the prompt is counted apart");
    let ergo = catalog::route("bedrock").unwrap().model("amazon.ergo-1.0").unwrap();
    let expected = 600.0 * ergo.price_in / 1e6 + 2000.0 * ergo.price_out / 1e6 + 400.0 * ergo.price_cache_read / 1e6;
    assert!((used.cost_usd - expected).abs() < 1e-9, "{} against {expected}", used.cost_usd);
}

#[tokio::test]
async fn deepseek_is_asked_by_its_own_name_with_its_own_limits_and_the_us_profile_does_not_cost_more() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = test_state();
    set_settings(&state, &[("model:bedrock_profile", "us")]);
    let seen = bedrock_answering(Some((200, vec![("content-type", "text/event-stream")], CHAT_STREAM))).await;
    let token = agent_on_bedrock(&state, "bd-deepseek", "deepseek.v3.2", true);

    let body = json!({
        "model": "claude-haiku-4-5-20251001", "max_tokens": 32000, "stream": true,
        "messages": [{ "role": "user", "content": "hi" }], "thinking": { "type": "enabled", "budget_tokens": 8000 }
    });
    let (status, answer) = call(&state, Some(&token), URI, body).await;

    assert_eq!(status, StatusCode::OK, "{answer}");
    let seen = seen.lock().unwrap();
    assert_eq!(seen.path, "/v1/chat/completions");
    assert_eq!(seen.body["model"], "deepseek.v3.2", "AWS lists no profile for it: the base name goes up whatever the setting says");
    assert_eq!(seen.body["max_completion_tokens"], 8192, "its answer is at most 8K tokens");
    assert!(seen.body.get("reasoning_effort").is_none(), "it has no reasoning to set");

    let used = spend::today("bd-deepseek", agentmux_common::time::now_ms());
    let model = catalog::route("bedrock").unwrap().model("deepseek.v3.2").unwrap();
    let expected = 600.0 * model.price_in / 1e6 + 2000.0 * model.price_out / 1e6 + 400.0 * model.price_cache_read / 1e6;
    assert!((used.cost_usd - expected).abs() < 1e-9, "no 1.1 times for a model with no profile: {} against {expected}", used.cost_usd);
}

#[tokio::test]
async fn a_caller_that_does_not_stream_gets_one_messages_body() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = test_state();
    let chat = r#"{"id":"c9","choices":[{"index":0,"message":{"role":"assistant","reasoning_content":"hm","content":"Done.","tool_calls":[{"id":"t1","type":"function","function":{"name":"read","arguments":"{\"path\":\"a\"}"}}]},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":50,"completion_tokens":7}}"#;
    let seen = bedrock_answering(Some((200, vec![("content-type", "application/json")], chat))).await;
    let token = agent_on_bedrock(&state, "bd-ergo-whole", "amazon.ergo-1.0", true);

    let (status, answer) = call(&state, Some(&token), URI, json!({ "model": "x", "max_tokens": 20000, "messages": [{ "role": "user", "content": "hi" }] })).await;

    assert_eq!(status, StatusCode::OK, "{answer}");
    let message: Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(message["type"], "message");
    assert_eq!(message["stop_reason"], "tool_use");
    assert_eq!(message["content"][0]["type"], "thinking");
    assert_eq!(message["content"][1], json!({ "type": "text", "text": "Done." }));
    assert_eq!(message["content"][2], json!({ "type": "tool_use", "id": "t1", "name": "read", "input": { "path": "a" } }));
    let seen = seen.lock().unwrap();
    assert_eq!(seen.body["stream"], false);
    assert_eq!(seen.body["max_completion_tokens"], 20000);
    assert_eq!(seen.body["reasoning_effort"], "low", "never none");
    let used = spend::today("bd-ergo-whole", agentmux_common::time::now_ms());
    assert_eq!((used.tokens.input, used.tokens.output), (50, 7));
}

#[tokio::test]
async fn an_image_for_ergo_is_refused_in_words_before_anything_is_sent() {
    let state = test_state();
    let token = agent_on_bedrock(&state, "bd-ergo-image", "amazon.ergo-1.0", true);
    let body = json!({ "model": "x", "messages": [{ "role": "user", "content": [{ "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": "AAAA" } }] }] });

    let (status, answer) = call(&state, Some(&token), URI, body).await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    let shown: Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(shown["error"]["message"], "Amazon Ergo reads text only; this conversation has 1 image. Pick a model that reads images, or compact the conversation first");
}

#[tokio::test]
async fn bedrocks_refusals_reach_the_harness_in_the_anthropic_shape_for_ergo_too() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = test_state();
    let token = agent_on_bedrock(&state, "bd-ergo-errors", "amazon.ergo-1.0", true);
    let cases: [(u16, &'static str, StatusCode, &str); 3] = [
        (403, r#"{"message":"The security token included in the request is expired"}"#, StatusCode::UNAUTHORIZED, "Bedrock refused the key; it may have expired. Replace the \"Bedrock API key\" entry in the Vault."),
        (429, r#"{"message":"Too many requests"}"#, StatusCode::TOO_MANY_REQUESTS, "Bedrock throttled this request (quota)."),
        (400, r#"{"error":{"message":"reasoning_effort none is not supported","type":"invalid_request_error"}}"#, StatusCode::BAD_REQUEST, "reasoning_effort none is not supported"),
    ];
    for (upstream_status, said, status, sentence) in cases {
        let _seen = bedrock_answering(Some((upstream_status, vec![], said))).await;
        let (got, answer) = call(&state, Some(&token), URI, hello()).await;
        assert_eq!(got, status, "{said}: {answer}");
        let shown: Value = serde_json::from_str(&answer).unwrap();
        assert_eq!((shown["type"].as_str(), shown["error"]["message"].as_str()), (Some("error"), Some(sentence)), "{said}");
    }
}

#[tokio::test]
async fn a_stream_cut_in_the_middle_of_a_tool_call_ends_in_an_error_event_and_not_a_half_call() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = test_state();
    let cut = concat!(
        "data: {\"id\":\"c2\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"t1\",\"function\":{\"name\":\"read\",\"arguments\":\"{\\\"pa\"}}]}}]}\n\n",
    );
    let _seen = bedrock_answering(Some((200, vec![("content-type", "text/event-stream")], cut))).await;
    let token = agent_on_bedrock(&state, "bd-ergo-cut", "amazon.ergo-1.0", true);

    let (status, answer) = call(&state, Some(&token), URI, hello()).await;

    assert_eq!(status, StatusCode::OK);
    let events = events_of(&answer);
    assert_eq!(events.last().map(|(n, _)| n.as_str()), Some("error"), "{answer}");
    assert!(!events.iter().any(|(n, _)| n == "message_stop"), "no message is said to be complete");
}

/// An answer the gateway ends in an error was still generated and charged: the agent's day counts it.
#[tokio::test]
async fn an_answer_ended_in_an_error_is_still_counted() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = test_state();
    let cut = concat!(
        "data: {\"id\":\"c3\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"t1\",\"function\":{\"name\":\"write\",\"arguments\":\"{\\\"pa\"}}]}}]}\n\n",
        "data: {\"id\":\"c3\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"length\"}]}\n\n",
        "data: {\"id\":\"c3\",\"choices\":[],\"usage\":{\"prompt_tokens\":1000,\"completion_tokens\":8192}}\n\n",
        "data: [DONE]\n\n",
    );
    let _seen = bedrock_answering(Some((200, vec![("content-type", "text/event-stream")], cut))).await;
    let token = agent_on_bedrock(&state, "bd-ergo-limit", "amazon.ergo-1.0", true);

    let (status, answer) = call(&state, Some(&token), URI, hello()).await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(events_of(&answer).last().map(|(n, _)| n.as_str()), Some("error"), "{answer}");
    let used = spend::today("bd-ergo-limit", agentmux_common::time::now_ms());
    assert_eq!((used.requests, used.tokens.input, used.tokens.output), (1, 1000, 8192), "the generation is counted though its answer was refused");
}

#[tokio::test]
async fn the_models_list_and_the_count_are_answered_by_the_gateway_for_every_model_of_the_route() {
    let state = test_state();
    for (name, model) in [("bd-list-ergo", "amazon.ergo-1.0"), ("bd-list-claude", "anthropic.claude-sonnet-5-5")] {
        // No key and no upstream: neither call needs either.
        let token = agent_on_bedrock(&state, name, model, false);
        let (status, answer) = call(&state, Some(&token), "/api/v1/model/bedrock/v1/models", json!({})).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let list: Value = serde_json::from_str(&answer).unwrap();
        assert_eq!(list["data"].as_array().unwrap().len(), 8, "{answer}");
        let (status, answer) = call(&state, Some(&token), "/api/v1/model/bedrock/v1/messages/count_tokens", json!({ "messages": [{ "role": "user", "content": "How long is this?" }] })).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert!(serde_json::from_str::<Value>(&answer).unwrap()["input_tokens"].as_u64().unwrap() >= 1);
    }
}

const CHAT_URI: &str = "/api/v1/model/bedrock/v1/chat/completions";

/// A Hermes agent speaks Chat Completions: its request goes to Bedrock's Chat Completions path as it is, made safe for the model, with
/// the key as a bearer and the model under the person's profile, and its answer is counted.
#[tokio::test]
async fn a_hermes_agent_on_bedrock_is_sent_on_as_chat_completions_and_counted() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = test_state();
    let answer = r#"{"model":"global.amazon.ergo-1.0","choices":[{"message":{"role":"assistant","content":"hello"},"finish_reason":"stop"}],"usage":{"prompt_tokens":100,"completion_tokens":20}}"#;
    let seen = bedrock_answering(Some((200, vec![], answer))).await;
    let token = agent_of_harness_on_bedrock(&state, "bd-hermes", "hermes", "amazon.ergo-1.0", true);

    let tools = json!([{ "type": "function", "function": { "name": "read", "parameters": { "type": "object" } } }]);
    let request = json!({ "model": "amazon.ergo-1.0", "max_tokens": 50, "parallel_tool_calls": true, "tools": tools, "messages": [{ "role": "user", "content": "hi" }] });
    let (status, said) = call(&state, Some(&token), CHAT_URI, request).await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(said, answer, "the answer is passed on as it is");
    let seen = seen.lock().unwrap();
    assert_eq!(seen.path, "/v1/chat/completions");
    assert_eq!(seen.authorization.as_deref(), Some(format!("Bearer {KEY}").as_str()), "the key goes up as the bearer");
    assert_eq!(seen.x_api_key, None);
    assert_eq!(seen.body["model"], "global.amazon.ergo-1.0");
    assert_eq!(seen.body["tools"], tools);
    assert!(seen.body.get("parallel_tool_calls").is_none() && seen.body.get("max_tokens").is_none(), "only the fields the model takes go up");
    assert!(seen.body["max_completion_tokens"].as_u64().unwrap() >= 8_192, "an output the reasoning model can answer in");
    let used = spend::today("bd-hermes", agentmux_common::time::now_ms());
    assert_eq!((used.requests, used.tokens.input, used.tokens.output), (1, 100, 20));
}

/// Nothing translates Chat Completions to Messages: a Hermes request that names a Claude model is refused before it is sent, and a
/// Hermes agent cannot be set to one.
#[tokio::test]
async fn a_hermes_agent_is_not_sent_to_a_claude_model_on_bedrock() {
    let _upstream = UPSTREAM_IN_USE.lock().await;
    let state = test_state();
    let seen = bedrock_answering(None).await;
    let token = agent_of_harness_on_bedrock(&state, "bd-hermes-claude", "hermes", "amazon.ergo-1.0", true);

    let request = json!({ "model": "anthropic.claude-haiku-5-5", "messages": [{ "role": "user", "content": "hi" }] });
    let (status, said) = call(&state, Some(&token), CHAT_URI, request).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(said.contains("answers only on Bedrock's Messages path"), "{said}");
    assert_eq!(seen.lock().unwrap().calls, 0, "nothing was sent");

    let route = catalog::route("bedrock").unwrap();
    assert_eq!(catalog::validate("hermes", "bedrock", "").unwrap().1.id, "amazon.ergo-1.0", "Hermes's default is the first model it can reach");
    assert_eq!(route.models_for("hermes").map(|m| m.id).collect::<Vec<_>>(), ["amazon.ergo-1.0", "deepseek.v3.2"]);
    assert_eq!(route.models_for("claude").count(), route.models.len(), "a Messages harness reaches every model");
    let refused = catalog::validate("hermes", "bedrock", "anthropic.claude-sonnet-5-5").unwrap_err();
    let (_, serves) = refused.split_once("it serves ").expect("the refusal lists what it serves");
    assert_eq!(serves, "amazon.ergo-1.0, deepseek.v3.2", "{refused}");
    assert!(launch::set_choice(&state.mstore, "uid-bd-hermes-claude", "hermes", "bedrock", "anthropic.claude-opus-5-5").is_err());
}
