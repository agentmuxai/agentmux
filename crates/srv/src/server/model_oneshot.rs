// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One model call srv makes itself: a system prompt and a prompt in, the answer's text, its token counts and its cost
//! out. No harness, no tools, one turn. It goes where a route agent's requests go, with the route's key, region, daily
//! caps and day's spend, counted to the agent the caller names. It is no part of that agent's own session. Every call
//! costs money on the route's key unless the model is free.

use super::model_gateway_handlers::{gateway_client, sensitive, used};
use super::AppState;
use crate::agents::types::TokenCounts;
use crate::backend::model_gateway::{bedrock, cap, catalog, chat_adapter, request as gw, spend, token, usage::UsageTap};
use axum::http::{header, HeaderMap};
use serde_json::{json, Value};
use std::time::Duration;

/// The activity line of a use of a named Vault entry.
const DREAMS_USED: &str = "sent to a model route by a runner";

/// The longest one call may take, from sending it to the last byte of the answer.
const TIMEOUT: Duration = Duration::from_secs(120);

pub(crate) struct OneShot<'a> {
    /// A route of the catalog: "bedrock" or "openrouter".
    pub route: &'a str,
    /// A model that route serves, by its catalog id.
    pub model: &'a str,
    pub system: &'a str,
    pub prompt: &'a str,
    /// The most the answer may be, its reasoning included.
    pub max_tokens: u32,
    /// The agent (its id) whose daily cap applies and whose spend this is.
    pub agent: &'a str,
    /// The label of the Vault `api-key` entry whose key the call is made with. `None`: the route's own key. An entry of
    /// any other kind, or one not bound to the route (tagged `route:<id>`, or labelled like the route's own key), is refused,
    /// and the use is recorded in the entry's history under `agent`.
    pub key_label: Option<&'a str>,
}

#[derive(Debug)]
pub(crate) struct Answer {
    pub text: String,
    /// The answer stopped at `max_tokens`, so `text` is cut short.
    pub truncated: bool,
    pub tokens: TokenCounts,
    pub cost_usd: f64,
    /// Who makes the model: the first part of its id ("anthropic", "openai").
    pub family: &'static str,
    pub model: &'static str,
}

/// Who makes a model of a route, by the model's catalog id, before any call is made: `None` for a route or model the catalog
/// does not have.
pub(crate) fn family_of(route: &str, model: &str) -> Option<&'static str> {
    let model = catalog::route(route)?.call_model(model)?;
    model.id.split(['.', '/']).next()
}

/// Makes the call. The error is a sentence a person can read: no such model, no key, the cap, a refusal or a timeout.
pub(crate) async fn ask_once(state: &AppState, req: OneShot<'_>) -> Result<Answer, String> {
    let route = catalog::route(req.route).ok_or_else(|| format!("there is no model route \"{}\"", req.route))?;
    let model = route.call_model(req.model).ok_or_else(|| format!("{} does not serve \"{}\"", route.label, req.model))?;
    let grant = grant_for(state, route, req.agent);
    let settings = state.config_watcher.get_settings().extra;
    if let Some(hit) = cap::reached(&state.mstore, &settings, &grant, agentmux_common::time::now_ms()) {
        return Err(cap::refusal_text(&hit));
    }
    let key = key_of(state, route, req.agent, req.key_label).await?;
    let call = Call { route, model, region: bedrock::region(&settings), profile: bedrock::profile(&settings) };
    let message = call.send(&key, &req).await?;
    answer_from(&grant, &call, &message)
}

/// Whose spend and cap a call is: the same record a route agent's token carries, with no token.
fn grant_for(state: &AppState, route: &catalog::Route, agent: &str) -> token::Grant {
    let def_id = crate::backend::agent_resolve::resolve_agent_id(&state.mstore, agent).unwrap_or_default();
    token::Grant { agent: agent.to_string(), def_id, route: route.id.to_string(), account: String::new(), peer: None }
}

async fn key_of(state: &AppState, route: &'static catalog::Route, agent: &str, label: Option<&str>) -> Result<zeroize::Zeroizing<String>, String> {
    use crate::backend::vault::route_key;
    let (store, agent, label) = (state.identity_store.clone(), agent.to_string(), label.map(str::to_string));
    let found = tokio::task::spawn_blocking(move || match label {
        Some(label) => route_key::for_named(&store, &label, route.id, route.key_label, &agent, DREAMS_USED),
        None => route_key::for_route(&store, route.key_label, &agent, route.id),
    });
    match found.await {
        Ok(Ok(key)) => Ok(key.value),
        Ok(Err(why)) => Err(format!("{} has no usable key: {why}", route.label)),
        Err(_) => Err("the key lookup failed".to_string()),
    }
}

struct Call {
    route: &'static catalog::Route,
    model: &'static catalog::Model,
    region: String,
    profile: bedrock::Profile,
}

impl Call {
    fn on_bedrock(&self) -> bool {
        self.route.id == bedrock::ROUTE_ID
    }

    /// Bedrock's models that do not speak Messages are asked through Chat Completions.
    fn chat_wire(&self) -> bool {
        self.on_bedrock() && bedrock::wire_of(self.model) == bedrock::Wire::Chat
    }

    fn upstream_model(&self) -> String {
        if self.on_bedrock() {
            bedrock::profile_model(self.profile, self.model.id)
        } else {
            self.model.id.to_string()
        }
    }

    fn price_factor(&self) -> f64 {
        if self.on_bedrock() {
            bedrock::price_factor(self.profile, self.model)
        } else {
            1.0
        }
    }

    /// The request, with the route's key on it.
    fn request(&self, key: &str, req: &OneShot<'_>) -> Result<reqwest::RequestBuilder, String> {
        let upstream_model = self.upstream_model();
        let asked = json!({
            "model": upstream_model,
            "max_tokens": req.max_tokens,
            "system": req.system,
            "messages": [{ "role": "user", "content": req.prompt }],
        })
        .to_string()
        .into_bytes();
        if self.chat_wire() {
            let chat = chat_adapter::request_to_chat_with(&asked, &upstream_model, self.model.label, bedrock::chat_rules(self.model.id)).map_err(|e| e.to_string())?;
            return Ok(gateway_client().post(bedrock::chat_url(self.route, &self.region)).bearer_auth(key).body(chat.body));
        }
        let path = "v1/messages";
        let request = gateway_client()
            .post(gw::upstream_url(self.route, &self.region, path, None))
            .headers(gw::with_api_version(HeaderMap::new(), path))
            .body(asked);
        Ok(if self.route.key_in_x_api_key() { request.header("x-api-key", sensitive(key)) } else { request.bearer_auth(key) })
    }

    /// Sends the call and returns the answer as a Messages body, whichever way the model is asked.
    async fn send(&self, key: &str, req: &OneShot<'_>) -> Result<Vec<u8>, String> {
        let sent = self
            .request(key, req)?
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT_ENCODING, "identity")
            .timeout(TIMEOUT)
            .send()
            .await;
        let response = sent.map_err(|e| self.unreached(&e))?;
        if !response.status().is_success() {
            return Err(self.refusal(response).await);
        }
        let bytes = response.bytes().await.map_err(|e| self.unreached(&e))?;
        Ok(if self.chat_wire() { chat_adapter::chat_json_to_message(&bytes, self.model.id) } else { bytes.to_vec() })
    }

    fn unreached(&self, error: &reqwest::Error) -> String {
        if error.is_timeout() {
            format!("{} did not answer within {} seconds", self.route.label, TIMEOUT.as_secs())
        } else {
            format!("{} could not be reached", self.route.label)
        }
    }

    async fn refusal(&self, response: reqwest::Response) -> String {
        let status = response.status().as_u16();
        if self.on_bedrock() {
            return super::model_gateway_bedrock::sentence(response, self.model, self.profile, &self.region).await;
        }
        let said = super::model_gateway_bedrock::message_of(&response.text().await.unwrap_or_default());
        format!("{} refused the request (HTTP {status}): {said}", self.route.label)
    }
}

/// Counts what the answer used and reads its text.
fn answer_from(grant: &token::Grant, call: &Call, message: &[u8]) -> Result<Answer, String> {
    let mut tap = UsageTap::new(false);
    tap.push(message);
    let (tokens, _, actual) = used(&grant.route, call.model, call.price_factor(), tap);
    let mut cost_usd = 0.0;
    if tokens.input + tokens.output + tokens.cache_read + tokens.cache_creation > 0 {
        cost_usd = spend::record_call(&grant.agent, &grant.route, call.model, &tokens, actual, agentmux_common::time::now_ms());
        crate::server::spend_watch::settled(grant);
        tracing::info!(agent = %grant.agent, model = call.model.id, input = tokens.input, output = tokens.output, cost_usd, "model one-shot: answered");
    }
    let unreadable = || format!("{}'s answer could not be read", call.route.label);
    let body: Value = serde_json::from_slice(message).map_err(|_| unreadable())?;
    if body["type"] == "error" {
        return Err(body["error"]["message"].as_str().map(str::to_string).unwrap_or_else(unreadable));
    }
    let blocks = body["content"].as_array().ok_or_else(unreadable)?;
    let said: String = blocks.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect();
    let text = without_reasoning(&said).trim().to_string();
    let truncated = body["stop_reason"] == "max_tokens";
    if text.is_empty() {
        let why = if truncated { ": its reasoning used the whole of max_tokens" } else { "" };
        return Err(format!("{} answered with no text{why}", call.model.label));
    }
    let family = call.model.id.split(['.', '/']).next().unwrap_or_default();
    Ok(Answer { text, truncated, tokens, cost_usd, family, model: call.model.id })
}

/// Bedrock puts a gpt-oss model's reasoning at the head of its text, between `<reasoning>` tags: that is not the answer.
fn without_reasoning(text: &str) -> &str {
    match text.trim_start().strip_prefix("<reasoning>") {
        Some(rest) => rest.split_once("</reasoning>").map_or("", |(_, answer)| answer),
        None => text,
    }
}
