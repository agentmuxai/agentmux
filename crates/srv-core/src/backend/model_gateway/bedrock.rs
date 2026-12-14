// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Bedrock route's own rules (`docs/specs/SPEC_BEDROCK_MODEL_ROUTE_2026_12_01.md`): the region and the cross-region
//! profile the person chose, the model name Bedrock is asked for, the token count the gateway answers itself, and the one
//! sentence each way Bedrock refuses a request. Pure, so each is tested without a network.
//!
//! Claude models answer on Bedrock's own Messages path, so the harness's request goes on as it is: only the model name
//! (a profile id: `global.` or `us.` before the base name) and the key's header change.

use super::catalog::{Model, Route};
use super::chat_adapter::ChatRules;
use serde_json::Value;
use std::collections::HashMap;

/// The id of the route in the catalog.
pub const ROUTE_ID: &str = "bedrock";
/// The setting that names the region the requests go to.
pub const REGION_SETTING: &str = "model:bedrock_region";
/// The setting that names the cross-region inference profile: `global` or `us`.
pub const PROFILE_SETTING: &str = "model:bedrock_profile";
/// The region when the setting is not set.
pub const DEFAULT_REGION: &str = "us-east-1";
/// Claude Code's switch for the beta features Bedrock may not know. Set for the agent on this route, so a request does not
/// carry a beta flag the upstream refuses.
pub const BETAS_OFF_VAR: &str = "CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS";

/// What the `us.` profiles cost over the `global.` ones.
const US_PREMIUM: f64 = 1.1;

/// Which models Bedrock may route a request to: any commercial region, or the US ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Global,
    Us,
}

impl Profile {
    /// What goes before a model's base name to make the id Bedrock is asked for.
    pub fn prefix(self) -> &'static str {
        match self {
            Profile::Global => "global",
            Profile::Us => "us",
        }
    }

    /// What a model costs under this profile, as a multiple of its listed price.
    pub fn price_factor(self) -> f64 {
        match self {
            Profile::Global => 1.0,
            Profile::Us => US_PREMIUM,
        }
    }
}

/// Whether a model is asked for under the person's profile. DeepSeek's and OpenAI's open models are served in their own region
/// only: AWS lists no global or geographic profile for them, so the base name goes up as it is and the profile changes no price.
pub fn takes_profile(base: &str) -> bool {
    !base.starts_with("deepseek.") && !base.starts_with("openai.")
}

/// What `model` costs under `profile`, as a multiple of its listed price.
pub fn price_factor(profile: Profile, model: &Model) -> f64 {
    if takes_profile(model.id) {
        profile.price_factor()
    } else {
        1.0
    }
}

/// What a model asks of its Chat Completions request. DeepSeek V3 answers at most 8,192 tokens and has no reasoning to set;
/// gpt-oss answers at most 16K and is left at its own reasoning effort; a model not named here is asked for as Amazon Ergo is.
pub fn chat_rules(base: &str) -> ChatRules {
    if base.starts_with("deepseek.") {
        ChatRules { min_output: 1, max_output: 8_192, reasoning_effort: false }
    } else if base.starts_with("openai.") {
        ChatRules { min_output: 1, max_output: 16_384, reasoning_effort: false }
    } else {
        ChatRules::default()
    }
}

/// How the gateway speaks to Bedrock for a model: the Claude models on Bedrock's Messages path, as the harness does; every
/// other model through Chat Completions, with the adapter in between ([`super::chat_adapter`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wire {
    Messages,
    Chat,
}

/// The wire a model needs: a Claude model's base name starts `anthropic.`.
pub fn wire_of(model: &Model) -> Wire {
    if model.id.starts_with("anthropic.") {
        Wire::Messages
    } else {
        Wire::Chat
    }
}

/// Where a Chat Completions request goes: Bedrock's OpenAI-style path on the same host as the Messages one.
pub fn chat_url(route: &Route, region: &str) -> String {
    format!("{}/v1/chat/completions", route.base_in(region).replace("/anthropic", "/openai"))
}

/// The answer to `v1/models`: the route's own models, in the shape a Messages harness reads. Bedrock has no such list on the
/// Messages path, and a harness that asks must not be answered with an error.
pub fn models_answer(route: &Route) -> Value {
    let data: Vec<Value> = route
        .models
        .iter()
        .map(|m| serde_json::json!({ "type": "model", "id": m.id, "display_name": m.label, "created_at": "2026-01-01T00:00:00Z" }))
        .collect();
    serde_json::json!({
        "first_id": data.first().and_then(|m| m.get("id")).cloned(),
        "last_id": data.last().and_then(|m| m.get("id")).cloned(),
        "has_more": false,
        "data": data,
    })
}

/// The profile the settings choose; `global` for anything else.
pub fn profile(settings: &HashMap<String, Value>) -> Profile {
    match settings.get(PROFILE_SETTING).and_then(Value::as_str).map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("us") => Profile::Us,
        _ => Profile::Global,
    }
}

/// A region as AWS names them: lower-case words and a number, such as `us-east-1` or `ap-southeast-2`. The name becomes part of
/// a host name, so nothing else is let through.
fn is_region(name: &str) -> bool {
    let parts: Vec<&str> = name.split('-').collect();
    parts.len() >= 3
        && parts[..parts.len() - 1].iter().all(|p| p.len() >= 2 && p.chars().all(|c| c.is_ascii_lowercase()))
        && parts.last().is_some_and(|n| !n.is_empty() && n.len() <= 2 && n.chars().all(|c| c.is_ascii_digit()))
}

/// The region the settings choose, or [`DEFAULT_REGION`] when it is not set or is not a region's name.
pub fn region(settings: &HashMap<String, Value>) -> String {
    match settings.get(REGION_SETTING).and_then(Value::as_str).map(str::trim) {
        Some(set) if is_region(set) => set.to_string(),
        Some("") | None => DEFAULT_REGION.to_string(),
        Some(other) => {
            tracing::warn!(setting = REGION_SETTING, value = other, "model gateway: not a region name; using the default");
            DEFAULT_REGION.to_string()
        }
    }
}

/// The id Bedrock is asked for: the catalog's base name under the profile.
pub fn profile_model(profile: Profile, base: &str) -> String {
    if takes_profile(base) {
        format!("{}.{base}", profile.prefix())
    } else {
        base.to_string()
    }
}

/// The request body with its `model` made the profile id of the base name it holds. A body that is not JSON, or names no model,
/// goes on as it is.
pub fn with_profile_model(body: &[u8], profile: Profile) -> Vec<u8> {
    let Ok(mut json) = serde_json::from_slice::<Value>(body) else { return body.to_vec() };
    let Some(base) = json.get("model").and_then(Value::as_str).map(str::to_string) else { return body.to_vec() };
    json["model"] = Value::String(profile_model(profile, &base));
    serde_json::to_vec(&json).unwrap_or_else(|_| body.to_vec())
}

/// Adds up the text of a request: every string in it except the bytes of an image, and every number as the characters it is
/// written with and its separator (a tool's input may be a long array of them). The image bytes are the `data` of a `base64`
/// source; a property that is only named `data` (a tool's input, say) is prompt text like any other.
fn text_tokens(value: &Value) -> u64 {
    match value {
        Value::String(s) => agentmux_common::tokens::estimate_tokens(s),
        Value::Number(n) => agentmux_common::tokens::tokens_for_chars(n.to_string().len() as u64 + 1),
        Value::Array(items) => items.iter().map(text_tokens).sum(),
        Value::Object(map) => {
            let is_image_bytes = map.get("type").and_then(Value::as_str) == Some("base64");
            map.iter().filter(|(key, _)| !(is_image_bytes && key.as_str() == "data")).map(|(_, v)| text_tokens(v)).sum()
        }
        _ => 0,
    }
}

/// The answer to `count_tokens`, made here: Bedrock's Messages path has no count call, and a harness that sizes its prompt with
/// one must not be answered with an error. An estimate from the text; an image counts for a fixed amount.
pub fn count_tokens_answer(body: &[u8]) -> Value {
    const PER_IMAGE: u64 = 1_600;
    let json = serde_json::from_slice::<Value>(body).unwrap_or(Value::Null);
    let images = json.to_string().matches("\"type\":\"image\"").count() as u64;
    serde_json::json!({ "input_tokens": (text_tokens(&json) + images * PER_IMAGE).max(1) })
}

/// What Bedrock refused, as the one sentence the harness shows, with the status and the error type it is shown under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub status: u16,
    pub kind: &'static str,
    pub message: String,
}

/// The sentence for a request Bedrock did not serve, from its status and what it said (`body` is its text, `error_type` the
/// `x-amzn-ErrorType` it sent). `None` for what is not named here: the answer goes to the harness as Bedrock gave it. Nothing
/// the person sent or the key is repeated.
pub fn refusal(status: u16, error_type: Option<&str>, body: &str, model: &str, profile_id: &str, region: &str) -> Option<Refusal> {
    let said = format!("{} {}", error_type.unwrap_or(""), body).to_ascii_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| said.contains(w));
    let refuse = |status: u16, kind: &'static str, message: String| Some(Refusal { status, kind, message });
    match status {
        401 | 403 if any(&["expired", "invalid", "unrecognized", "signature", "token", "authenticat"]) && !any(&["not authorized to perform", "access denied", "accessdenied"]) => refuse(
            401,
            "authentication_error",
            "Bedrock refused the key; it may have expired. Replace the \"Bedrock API key\" entry in the Vault.".to_string(),
        ),
        401 | 403 => refuse(
            403,
            "permission_error",
            format!("Bedrock refused {model} for this key: turn on access to it in the Bedrock console, and let the key's IAM user invoke {profile_id}."),
        ),
        429 => refuse(429, "rate_limit_error", "Bedrock throttled this request (quota).".to_string()),
        400 | 404 if any(&["invalid model identifier", "model identifier is invalid", "no longer", "end-of-life", "end of life"]) => {
            refuse(404, "not_found_error", format!("{model} is no longer served here; pick another."))
        }
        400 | 404 if any(&["in this region", "in-region", "on-demand throughput isn't supported"]) => refuse(
            400,
            "invalid_request_error",
            format!("{model} is not served through the {profile_id} profile in {region}; set {REGION_SETTING} to a region that has it."),
        ),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::model_gateway::catalog;

    fn settings(pairs: &[(&str, &str)]) -> HashMap<String, Value> {
        pairs.iter().map(|(k, v)| (k.to_string(), Value::String(v.to_string()))).collect()
    }

    #[test]
    fn the_profile_is_global_unless_the_setting_says_us() {
        assert_eq!(profile(&settings(&[])), Profile::Global);
        assert_eq!(profile(&settings(&[(PROFILE_SETTING, "us")])), Profile::Us);
        assert_eq!(profile(&settings(&[(PROFILE_SETTING, " US ")])), Profile::Us);
        assert_eq!(profile(&settings(&[(PROFILE_SETTING, "eu")])), Profile::Global, "a profile this build does not offer is not one");
        assert_eq!(profile(&settings(&[(PROFILE_SETTING, "global")])), Profile::Global);
    }

    #[test]
    fn the_us_profile_costs_ten_percent_more() {
        assert_eq!(Profile::Global.price_factor(), 1.0);
        assert!((Profile::Us.price_factor() - 1.1).abs() < 1e-9);
    }

    #[test]
    fn only_a_regions_name_becomes_part_of_the_host() {
        assert_eq!(region(&settings(&[])), "us-east-1");
        assert_eq!(region(&settings(&[(REGION_SETTING, "eu-west-1")])), "eu-west-1");
        assert_eq!(region(&settings(&[(REGION_SETTING, " ap-southeast-2 ")])), "ap-southeast-2");
        assert_eq!(region(&settings(&[(REGION_SETTING, "")])), "us-east-1");
        for hostile in ["evil.example.com/", "us-east-1.evil.example", "us-east-1@evil", "US-EAST-1", "us-east", "x-y-1", "us-east-12345", "../x-y-1", "us-east-1/evil"] {
            assert_eq!(region(&settings(&[(REGION_SETTING, hostile)])), "us-east-1", "{hostile:?}");
        }
    }

    #[test]
    fn the_model_is_asked_for_under_its_profile() {
        assert_eq!(profile_model(Profile::Global, "anthropic.claude-sonnet-5-5"), "global.anthropic.claude-sonnet-5-5");
        assert_eq!(profile_model(Profile::Us, "anthropic.claude-sonnet-5-5"), "us.anthropic.claude-sonnet-5-5");
        let body = br#"{"model":"anthropic.claude-haiku-5-5","max_tokens":5}"#;
        let out: Value = serde_json::from_slice(&with_profile_model(body, Profile::Us)).unwrap();
        assert_eq!(out["model"], "us.anthropic.claude-haiku-5-5");
        assert_eq!(out["max_tokens"], 5);
        assert_eq!(with_profile_model(b"not json", Profile::Us), b"not json");
        assert_eq!(with_profile_model(br#"{"max_tokens":5}"#, Profile::Us), br#"{"max_tokens":5}"#);
    }

    #[test]
    fn a_count_is_made_from_the_text_and_never_from_an_images_bytes() {
        let plain = br#"{"model":"m","system":"You are a careful agent.","messages":[{"role":"user","content":"Hello there, count my tokens please."}]}"#;
        let n = count_tokens_answer(plain)["input_tokens"].as_u64().unwrap();
        assert!(n > 5 && n < 100, "{n}");
        let big = "A".repeat(2_000_000);
        let with_image = format!(r#"{{"messages":[{{"role":"user","content":[{{"type":"image","source":{{"type":"base64","media_type":"image/png","data":"{big}"}}}}]}}]}}"#);
        let n = count_tokens_answer(with_image.as_bytes())["input_tokens"].as_u64().unwrap();
        assert!((1_000..5_000).contains(&n), "an image counts for a fixed amount, not for its bytes: {n}");
        assert_eq!(count_tokens_answer(b"not json")["input_tokens"], 1, "an answer is always at least one token");
        // A property named `data` that is not an image's bytes is text the model reads.
        let tool_input = format!(r#"{{"messages":[{{"role":"assistant","content":[{{"type":"tool_use","id":"t","name":"write","input":{{"data":"{big}"}}}}]}}]}}"#);
        let n = count_tokens_answer(tool_input.as_bytes())["input_tokens"].as_u64().unwrap();
        assert!(n > 100_000, "a tool input's `data` is counted: {n}");
        // Numbers a tool was given are in the prompt too: a long array of them is not the same as an empty one.
        let numbers = vec!["123456"; 100_000].join(",");
        let long = format!(r#"{{"messages":[{{"role":"assistant","content":[{{"type":"tool_use","id":"t","name":"plot","input":{{"xs":[{numbers}]}}}}]}}]}}"#);
        let n = count_tokens_answer(long.as_bytes())["input_tokens"].as_u64().unwrap();
        assert!(n > 100_000, "a tool input's numbers are counted: {n}");
    }

    #[test]
    fn deepseek_is_asked_without_a_profile_and_with_its_own_limits() {
        for profile in [Profile::Global, Profile::Us] {
            assert_eq!(profile_model(profile, "deepseek.v3.2"), "deepseek.v3.2");
            let model = catalog::route(ROUTE_ID).unwrap().model("deepseek.v3.2").unwrap();
            assert_eq!(price_factor(profile, model), 1.0);
        }
        let claude = catalog::route(ROUTE_ID).unwrap().model("anthropic.claude-sonnet-5-5").unwrap();
        assert!((price_factor(Profile::Us, claude) - 1.1).abs() < 1e-9, "a model with a profile still pays for it");
        let out: Value = serde_json::from_slice(&with_profile_model(br#"{"model":"deepseek.v3.2"}"#, Profile::Us)).unwrap();
        assert_eq!(out["model"], "deepseek.v3.2");
        assert_eq!(chat_rules("deepseek.v3.2"), ChatRules { min_output: 1, max_output: 8_192, reasoning_effort: false });
        assert_eq!(chat_rules("amazon.ergo-1.0"), ChatRules::default());
    }

    #[test]
    fn a_claude_model_speaks_messages_and_any_other_speaks_chat() {
        let route = catalog::route("bedrock").unwrap();
        let wires: Vec<(&str, Wire)> = route.models.iter().map(|m| (m.id, wire_of(m))).collect();
        assert_eq!(wires[0], ("amazon.ergo-1.0", Wire::Chat));
        let (claude, others): (Vec<_>, Vec<_>) = wires[1..].iter().partition(|(id, _)| id.starts_with("anthropic."));
        assert!(claude.iter().all(|(_, wire)| *wire == Wire::Messages), "{wires:?}");
        assert!(others.iter().all(|(_, wire)| *wire == Wire::Chat), "a model that is not Claude is reached through Chat Completions: {wires:?}");
        assert_eq!(chat_url(route, "eu-west-1"), "https://bedrock-runtime.eu-west-1.amazonaws.com/openai/v1/chat/completions");
    }

    #[test]
    fn the_models_list_is_the_routes_in_the_shape_a_harness_reads() {
        let list = models_answer(catalog::route("bedrock").unwrap());
        assert_eq!(list["has_more"], false);
        assert_eq!(list["first_id"], "amazon.ergo-1.0");
        assert_eq!(list["data"][0], serde_json::json!({ "type": "model", "id": "amazon.ergo-1.0", "display_name": "Amazon Ergo", "created_at": "2026-01-01T00:00:00Z" }));
        assert_eq!(list["data"].as_array().unwrap().len(), 6);
    }

    const MODEL: &str = "Claude Sonnet 5.5";
    const PROFILE: &str = "global.anthropic.claude-sonnet-5-5";

    fn said(status: u16, error_type: Option<&str>, body: &str) -> Option<Refusal> {
        refusal(status, error_type, body, MODEL, PROFILE, "us-east-1")
    }

    #[test]
    fn a_key_that_is_expired_or_not_recognized_is_told_to_be_replaced() {
        for body in [r#"{"message":"The security token included in the request is expired"}"#, r#"{"message":"Invalid API Key format: must start with ABSK"}"#, r#"{"message":"Unrecognized token"}"#] {
            let r = said(403, Some("ExpiredTokenException"), body).unwrap();
            assert_eq!((r.status, r.kind), (401, "authentication_error"), "{body}");
            assert_eq!(r.message, "Bedrock refused the key; it may have expired. Replace the \"Bedrock API key\" entry in the Vault.");
        }
    }

    #[test]
    fn a_model_the_key_may_not_invoke_is_told_how_to_turn_it_on() {
        let r = said(403, Some("AccessDeniedException"), r#"{"message":"User is not authorized to perform: bedrock:InvokeModel on resource arn:aws:bedrock:..."}"#).unwrap();
        assert_eq!((r.status, r.kind), (403, "permission_error"));
        assert_eq!(r.message, "Bedrock refused Claude Sonnet 5.5 for this key: turn on access to it in the Bedrock console, and let the key's IAM user invoke global.anthropic.claude-sonnet-5-5.");
        assert!(!r.message.contains("arn:"), "nothing the upstream said about the account is repeated");
    }

    #[test]
    fn throttling_is_a_429_with_one_sentence() {
        let r = said(429, Some("ThrottlingException"), r#"{"message":"Too many requests"}"#).unwrap();
        assert_eq!((r.status, r.kind, r.message.as_str()), (429, "rate_limit_error", "Bedrock throttled this request (quota)."));
    }

    #[test]
    fn a_model_that_is_gone_and_a_region_without_it_are_told_apart() {
        let gone = said(400, None, r#"{"message":"The provided model identifier is invalid."}"#).unwrap();
        assert_eq!((gone.status, gone.kind), (404, "not_found_error"));
        assert_eq!(gone.message, "Claude Sonnet 5.5 is no longer served here; pick another.");
        let region = said(400, None, r#"{"message":"Invocation of model ID with on-demand throughput isn't supported in this region"}"#).unwrap();
        assert_eq!((region.status, region.kind), (400, "invalid_request_error"));
        assert_eq!(region.message, "Claude Sonnet 5.5 is not served through the global.anthropic.claude-sonnet-5-5 profile in us-east-1; set model:bedrock_region to a region that has it.");
    }

    #[test]
    fn what_is_not_named_goes_to_the_harness_as_it_came() {
        assert_eq!(said(400, None, r#"{"message":"messages.0.content: text is required"}"#), None);
        assert_eq!(said(500, Some("InternalServerException"), "oops"), None);
        // Words that only sound like a region problem are Bedrock's own, and the person needs them: a parameter, a beta
        // flag or a thinking option the model does not take.
        for body in [
            r#"{"message":"thinking.type: adaptive isn't supported by this model"}"#,
            r#"{"message":"The anthropic-beta header value fast-mode-2026 is not supported"}"#,
            r#"{"message":"This feature is not available in your plan"}"#,
        ] {
            assert_eq!(said(400, None, body), None, "{body}");
        }
        assert_eq!(said(529, None, "overloaded"), None);
    }
}
