// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the gateway forwards: which paths, which of the harness's headers, and which model the request
//! names. Pure, so each is tested without a network.

use super::catalog::{Protocol, Route};
use axum::http::{HeaderMap, HeaderName, HeaderValue};
use serde_json::Value;

/// The path a Chat Completions harness posts to.
pub const CHAT_PATH: &str = "v1/chat/completions";
/// The Responses path.
pub const RESPONSES_PATH: &str = "v1/responses";

/// The model paths of a route's protocols. Anything else is refused, so the gateway is not a way to
/// reach the rest of the upstream's API with the person's key.
pub fn path_allowed(protocols: &[Protocol], tail: &str) -> bool {
    let of = |protocol: &Protocol| match protocol {
        Protocol::Messages => matches!(tail, "v1/messages" | "v1/messages/count_tokens"),
        Protocol::ChatCompletions => tail == CHAT_PATH,
        Protocol::Responses => tail == RESPONSES_PATH,
    };
    protocols.iter().any(of) || (tail == "v1/models" && !protocols.is_empty())
}

/// The body as an object naming one model the route serves (`chosen` when it names none that does) and no `models`, a
/// list of fallbacks, which could name models the route does not serve. `None` when the body is not a JSON object.
fn with_own_model(body: &[u8], chosen: &str, serves: impl Fn(&str) -> bool) -> Option<serde_json::Map<String, Value>> {
    let Ok(Value::Object(mut json)) = serde_json::from_slice::<Value>(body) else { return None };
    let model = json.get("model").and_then(Value::as_str).filter(|m| serves(m)).unwrap_or(chosen).to_string();
    json.insert("model".to_string(), Value::String(model));
    json.remove("models");
    Some(json)
}

/// A Responses body as the route may be sent it ([`with_own_model`]), written again from what was read. A streamed
/// answer carries its usage without being asked.
pub fn responses_body(body: &[u8], chosen: &str, serves: impl Fn(&str) -> bool) -> Vec<u8> {
    with_own_model(body, chosen, serves).and_then(|json| serde_json::to_vec(&json).ok()).unwrap_or_else(|| body.to_vec())
}

/// A Chat Completions body as the route may be sent it ([`with_own_model`]). A streamed answer is asked for its usage,
/// without which nothing is counted against the daily caps. The body is written again from what was read, so what goes
/// upstream is what was checked; one that is not a JSON object goes on as it is.
pub fn chat_body(body: &[u8], chosen: &str, serves: impl Fn(&str) -> bool) -> Vec<u8> {
    let Some(mut json) = with_own_model(body, chosen, serves) else { return body.to_vec() };
    if json.get("stream").and_then(Value::as_bool) == Some(true) {
        let options = json.entry("stream_options").or_insert_with(|| Value::Object(Default::default()));
        if !options.is_object() {
            *options = Value::Object(Default::default());
        }
        options["include_usage"] = Value::Bool(true);
    }
    serde_json::to_vec(&json).unwrap_or_else(|_| body.to_vec())
}

pub fn upstream_url(route: &Route, region: &str, tail: &str, query: Option<&str>) -> String {
    match query {
        Some(q) if !q.is_empty() => format!("{}/{tail}?{q}", route.base_in(region)),
        _ => format!("{}/{tail}", route.base_in(region)),
    }
}

/// The headers worth forwarding. The harness's own credential is the gateway token and is never sent
/// on; the upstream gets the route's key instead.
const FORWARDED: &[&str] = &["content-type", "accept", "anthropic-version", "anthropic-beta", "user-agent"];

pub fn forwarded_headers(from: &HeaderMap) -> HeaderMap {
    let mut out = HeaderMap::new();
    for name in FORWARDED {
        let name = HeaderName::from_static(name);
        for value in from.get_all(&name) {
            out.append(name.clone(), value.clone());
        }
    }
    // Plain bytes back, so what the usage tap reads is what the harness gets.
    out.insert(HeaderName::from_static("accept-encoding"), HeaderValue::from_static("identity"));
    out
}

/// The Messages API asks for a version header. Claude Code sends one and Grok Build does not, so a Messages request
/// that names none gets the API's own.
pub fn with_api_version(mut headers: HeaderMap, tail: &str) -> HeaderMap {
    if tail.starts_with("v1/messages") {
        headers.entry(HeaderName::from_static("anthropic-version")).or_insert(HeaderValue::from_static("2023-06-01"));
    }
    headers
}

/// The gateway token the harness sent: `Authorization: Bearer ...` (Claude Code with
/// `ANTHROPIC_AUTH_TOKEN`) or `x-api-key`.
pub fn bearer_token(headers: &HeaderMap) -> Option<String> {
    let text = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).map(str::trim);
    text("authorization")
        .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")))
        .or_else(|| text("x-api-key"))
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

/// The request body with its `model` made one the route serves. A harness that insists on a Claude
/// name (the small model it uses for titles, an alias, a `[1m]` context suffix) is mapped to `chosen`,
/// the model the agent was given. A body that is not JSON, or names no model, goes on as it is.
pub fn with_served_model(body: &[u8], chosen: &str, serves: impl Fn(&str) -> bool) -> Vec<u8> {
    let Ok(mut json) = serde_json::from_slice::<Value>(body) else { return body.to_vec() };
    let Some(named) = json.get("model").and_then(Value::as_str) else { return body.to_vec() };
    let bare = named.trim_end_matches("[1m]");
    let model = if serves(bare) { bare } else { chosen };
    if model == named {
        return body.to_vec();
    }
    json["model"] = Value::String(model.to_string());
    serde_json::to_vec(&json).unwrap_or_else(|_| body.to_vec())
}

/// The `model` the request body names, when it is JSON and names one.
pub fn named_model(body: &[u8]) -> Option<String> {
    serde_json::from_slice::<Value>(body).ok()?.get("model").and_then(Value::as_str).map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::model_gateway::catalog;

    #[test]
    fn only_the_harnesss_own_paths_are_forwarded() {
        let messages = &[Protocol::Messages];
        assert!(path_allowed(messages, "v1/messages"));
        assert!(path_allowed(messages, "v1/messages/count_tokens"));
        assert!(path_allowed(messages, "v1/models"));
        assert!(!path_allowed(messages, CHAT_PATH));
        assert!(!path_allowed(messages, "v1/credits"));
        assert!(!path_allowed(messages, "../keys"));
        assert!(!path_allowed(&[], "v1/models"));
    }

    #[test]
    fn openrouter_and_bedrock_serve_chat_completions_and_the_key_route_does_not() {
        assert!(path_allowed(catalog::route("openrouter").unwrap().protocols, CHAT_PATH));
        assert!(path_allowed(catalog::route("bedrock").unwrap().protocols, CHAT_PATH));
        assert!(!path_allowed(catalog::route("bedrock").unwrap().protocols, RESPONSES_PATH));
        assert!(!path_allowed(catalog::gateway_route("anthropic").unwrap().protocols, CHAT_PATH));
        assert!(!path_allowed(catalog::route("openrouter").unwrap().protocols, "v1/chat/completions/x"));
    }

    #[test]
    fn a_chat_body_names_a_served_model_no_fallbacks_and_asks_a_stream_for_usage() {
        let serves = |m: &str| m == "a/served" || m == "a/chosen";
        let read = |body: &str| serde_json::from_slice::<Value>(&chat_body(body.as_bytes(), "a/chosen", serves)).unwrap();
        let other = read(r#"{"model":"x/dear","models":["x/dearer"],"stream":true,"messages":[]}"#);
        assert_eq!(other["model"], "a/chosen");
        assert!(other.get("models").is_none());
        assert_eq!(other["stream_options"]["include_usage"], true);
        let named = read(r#"{"model":"a/served","stream_options":{"include_usage":false},"stream":true}"#);
        assert_eq!((named["model"].as_str(), named["stream_options"]["include_usage"].as_bool()), (Some("a/served"), Some(true)));
        let plain = read(r#"{"messages":[]}"#);
        assert_eq!(plain["model"], "a/chosen", "a body naming none would run the account's default");
        assert!(plain.get("stream_options").is_none());
        assert_eq!(chat_body(b"not json", "a/chosen", serves), b"not json");
    }

    #[test]
    fn the_upstream_address_comes_from_the_route_alone() {
        let route = catalog::route("openrouter").unwrap();
        assert_eq!(upstream_url(route, "us-east-1", "v1/messages", None), "https://openrouter.ai/api/v1/messages");
        assert_eq!(upstream_url(route, "us-east-1", "v1/messages", Some("beta=true")), "https://openrouter.ai/api/v1/messages?beta=true");
    }

    #[test]
    fn bedrocks_address_has_the_persons_region_and_nothing_else_of_theirs() {
        let route = catalog::route("bedrock").unwrap();
        assert_eq!(upstream_url(route, "eu-west-1", "v1/messages", None), "https://bedrock-runtime.eu-west-1.amazonaws.com/anthropic/v1/messages");
        assert!(route.key_in_x_api_key());
        assert!(!catalog::route("openrouter").unwrap().key_in_x_api_key());
    }

    #[test]
    fn the_harnesss_credential_is_not_forwarded() {
        let mut from = HeaderMap::new();
        from.insert("authorization", HeaderValue::from_static("Bearer amxg_secret"));
        from.insert("x-api-key", HeaderValue::from_static("amxg_secret"));
        from.insert("anthropic-version", HeaderValue::from_static("2023-06-01"));
        from.insert("content-type", HeaderValue::from_static("application/json"));
        let out = forwarded_headers(&from);
        assert!(out.get("authorization").is_none() && out.get("x-api-key").is_none());
        assert_eq!(out.get("anthropic-version").unwrap(), "2023-06-01");
        assert_eq!(out.get("accept-encoding").unwrap(), "identity");
    }

    #[test]
    fn a_responses_body_names_a_served_model_and_no_fallbacks() {
        let serves = |m: &str| m == "a/chosen";
        let sent: Value = serde_json::from_slice(&responses_body(br#"{"model":"x/dear","models":["x/dearer"],"stream":true,"input":[]}"#, "a/chosen", serves)).unwrap();
        assert_eq!((sent["model"].as_str(), sent.get("models"), sent["stream"].as_bool()), (Some("a/chosen"), None, Some(true)));
        assert!(sent.get("stream_options").is_none());
        assert_eq!(responses_body(b"not json", "a/chosen", serves), b"not json");
        assert!(path_allowed(&[Protocol::Responses], RESPONSES_PATH));
        assert!(!path_allowed(&[Protocol::Messages], RESPONSES_PATH));
        assert!(!path_allowed(&[Protocol::Responses], "v1/responses/resp_1"), "nothing stored upstream is reached");
    }

    #[test]
    fn a_messages_request_has_a_version_and_the_harnesss_own_is_kept() {
        let version = |from: HeaderMap, tail: &str| with_api_version(from, tail).get("anthropic-version").map(|v| v.to_str().unwrap().to_string());
        assert_eq!(version(HeaderMap::new(), "v1/messages").as_deref(), Some("2023-06-01"));
        assert_eq!(version(HeaderMap::new(), "v1/messages/count_tokens").as_deref(), Some("2023-06-01"));
        assert_eq!(version(HeaderMap::new(), CHAT_PATH), None);
        let mut own = HeaderMap::new();
        own.insert("anthropic-version", HeaderValue::from_static("2099-01-01"));
        assert_eq!(version(own, "v1/messages").as_deref(), Some("2099-01-01"));
    }

    #[test]
    fn the_token_is_read_from_either_header() {
        let mut h = HeaderMap::new();
        h.insert("authorization", HeaderValue::from_static("Bearer amxg_a"));
        assert_eq!(bearer_token(&h).as_deref(), Some("amxg_a"));
        let mut h = HeaderMap::new();
        h.insert("x-api-key", HeaderValue::from_static("amxg_b"));
        assert_eq!(bearer_token(&h).as_deref(), Some("amxg_b"));
        assert_eq!(bearer_token(&HeaderMap::new()), None);
    }

    #[test]
    fn a_claude_name_is_mapped_to_the_chosen_model() {
        let route = catalog::route("openrouter").unwrap();
        let serves = |m: &str| route.model(m).is_some();
        let chosen = "deepseek/deepseek-v4.1-flash-1017";
        let rewritten = |model: &str| {
            let body = format!(r#"{{"model":"{model}","max_tokens":5}}"#);
            let out = with_served_model(body.as_bytes(), chosen, serves);
            serde_json::from_slice::<Value>(&out).unwrap()["model"].as_str().unwrap().to_string()
        };
        assert_eq!(rewritten("claude-haiku-4-5-20251001"), chosen);
        assert_eq!(rewritten("sonnet"), chosen);
        assert_eq!(rewritten("deepseek/deepseek-v4-pro-0813"), "deepseek/deepseek-v4-pro-0813");
        assert_eq!(rewritten("deepseek/deepseek-v4-pro-0813[1m]"), "deepseek/deepseek-v4-pro-0813");
        assert_eq!(with_served_model(b"not json", chosen, serves), b"not json");
    }
}
