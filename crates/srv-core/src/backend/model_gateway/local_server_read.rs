// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Reading what a local server lists (`local_server`): `GET /v1/models`, which Ollama, LM Studio and llama-server answer, and,
//! for each model, what Ollama's own `POST /api/show` and `GET /api/ps` add (the window the model runs at and what it can do).
//! A server that is not Ollama answers neither, and its models get [`DEFAULT_CONTEXT`] and no extras. Every call is made only
//! after the server's address was judged, with the client of [`super::local_server::client`]; nothing is sent but the model's name.

use std::time::Duration;

use serde_json::Value;

use super::catalog::Protocol;
use super::local_server::{self as local, Listed, Read, Server, DEFAULT_CONTEXT, MAX_MODELS};
use super::request::{CHAT_PATH, RESPONSES_PATH};
use super::own_endpoint;
use crate::backend::local_models;

/// How long each call is given.
const CALL_TIMEOUT: Duration = Duration::from_secs(5);
/// The most of a model list, and of an `/api/show` answer, that is read.
const LIST_BYTES: usize = 256 * 1024;
const SHOW_BYTES: usize = 1024 * 1024;
/// A server's models are read again when they are older than this.
pub const REFRESH_AFTER: Duration = Duration::from_secs(30);

/// What `/api/show` said of one model: the window it is set to and what it can do, each only when the server said.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Shown {
    pub context: Option<u64>,
    pub capabilities: Option<Vec<String>>,
}

/// The `capabilities` list of an `/api/show` answer (`completion`, `tools`, `vision`, `thinking`, `embedding`), lower-cased.
pub fn parse_capabilities(body: &str) -> Option<Vec<String>> {
    let value: Value = serde_json::from_str(body).ok()?;
    let list = value.get("capabilities")?.as_array()?;
    Some(list.iter().filter_map(Value::as_str).map(str::to_ascii_lowercase).collect())
}

/// The model as listed, from what the server said, or `None` for a model an agent cannot use: one that says it has no tool use.
pub fn listed_from(id: &str, shown: &Shown, running: Option<u64>) -> Option<Listed> {
    let has = |cap: &str| shown.capabilities.as_ref().map(|caps| caps.iter().any(|c| c == cap));
    if has("tools") == Some(false) {
        return None;
    }
    let context = running.or(shown.context).and_then(|n| u32::try_from(n).ok()).unwrap_or(DEFAULT_CONTEXT);
    Some(Listed { id: id.to_string(), context, images: has("vision").unwrap_or(false), thinking: has("thinking").unwrap_or(false) })
}

async fn get_body(base: &str, path: &str, cap: usize) -> Result<String, String> {
    let response = local::client().get(format!("{base}{path}")).timeout(CALL_TIMEOUT).send().await.map_err(|_| "the server did not answer".to_string())?;
    if !response.status().is_success() {
        return Err(format!("the server answered {}", response.status()));
    }
    local_models::read_capped(response, cap).await.ok_or_else(|| "the server's answer was too large".to_string())
}

/// Whether a server that answered a POST with `status` serves that path. 404, 405 and 501 say it does not; any other answer,
/// a complaint about the body included, says it does.
pub fn served_status(status: u16) -> bool {
    !matches!(status, 404 | 405 | 501)
}

/// The protocols the server answers: an empty body is posted to each path, which no server runs a model on, and the status
/// says whether the path exists. The paths of every protocol an agent's harness speaks are asked at once.
async fn answered(base: &str) -> Vec<Protocol> {
    let paths = [(Protocol::Messages, "v1/messages"), (Protocol::ChatCompletions, CHAT_PATH), (Protocol::Responses, RESPONSES_PATH)];
    let asked = futures_util::future::join_all(paths.iter().map(|(_, path)| async move {
        let sent = local::client().post(format!("{base}/{path}")).timeout(CALL_TIMEOUT).json(&serde_json::json!({})).send().await;
        sent.is_ok_and(|r| served_status(r.status().as_u16()))
    }))
    .await;
    paths.iter().zip(asked).filter(|(_, served)| *served).map(|((protocol, _), _)| *protocol).collect()
}

async fn show(base: &str, model: &str) -> Shown {
    let sent = local::client().post(format!("{base}/api/show")).timeout(CALL_TIMEOUT).json(&serde_json::json!({ "model": model })).send().await;
    let Ok(response) = sent else { return Shown::default() };
    if !response.status().is_success() {
        return Shown::default();
    }
    let Some(body) = local_models::read_capped(response, SHOW_BYTES).await else { return Shown::default() };
    Shown { context: local_models::parse_ollama_context(&body), capabilities: parse_capabilities(&body) }
}

/// What the server at `server` lists now. `own` are srv's own addresses. Refused before any call when the address may not be
/// called; the error says why, or that the server did not answer or listed nothing.
pub async fn read(server: &Server, own: &[String]) -> Result<Read, String> {
    if let Some(why) = local::address_problem(&server.url, own) {
        return Err(format!("AgentMux will not call this server: {why}"));
    }
    if let Some(why) = local::name_problem(&server.url, own).await {
        return Err(format!("AgentMux will not call this server: {why}"));
    }
    let base = server.url.trim().trim_end_matches('/');
    let ids = local_models::parse_openai_models(&get_body(base, "/v1/models", LIST_BYTES).await?);
    if ids.is_empty() {
        return Err("the server lists no models".to_string());
    }
    let (running, shown, protocols) = tokio::join!(get_body(base, "/api/ps", LIST_BYTES), futures_util::future::join_all(ids.iter().map(|id| show(base, id))), answered(base));
    if protocols.is_empty() {
        return Err("the server answers none of the model paths an agent's harness speaks".to_string());
    }
    let running = running.ok();
    let listed: Vec<Listed> = ids
        .iter()
        .zip(&shown)
        .filter_map(|(id, shown)| listed_from(id, shown, running.as_deref().and_then(|body| local_models::running_context(body, id))))
        .take(MAX_MODELS)
        .collect();
    if listed.is_empty() {
        return Err("none of the server's models can use tools".to_string());
    }
    Ok(Read { models: listed, protocols })
}

/// Reads `server` and keeps the answer.
pub async fn refresh(server: &Server) {
    let result = read(server, &own_endpoint::srv_addresses()).await;
    if let Err(why) = &result {
        tracing::info!(server = %server.name, "model gateway: a local server was not read: {why}");
    }
    local::record(&server.name, result);
}

/// Reads every server not read within [`REFRESH_AFTER`].
pub async fn refresh_stale() {
    for server in local::stale(REFRESH_AFTER) {
        refresh(&server).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_without_tool_use_is_left_out_and_one_that_does_not_say_is_kept() {
        let caps = |c: &[&str]| Shown { context: Some(8192), capabilities: Some(c.iter().map(|s| s.to_string()).collect()) };
        assert_eq!(listed_from("embed", &caps(&["embedding"]), None), None);
        let kept = listed_from("coder", &caps(&["completion", "tools", "vision", "thinking"]), None).unwrap();
        assert_eq!((kept.context, kept.images, kept.thinking), (8192, true, true));
        let unknown = listed_from("plain", &Shown::default(), None).unwrap();
        assert_eq!((unknown.context, unknown.images, unknown.thinking), (DEFAULT_CONTEXT, false, false), "a server that does not say gets the low guess");
    }

    #[test]
    fn the_window_a_loaded_model_runs_at_wins_over_the_one_it_is_set_to() {
        let shown = Shown { context: Some(4096), capabilities: None };
        assert_eq!(listed_from("m", &shown, Some(32_768)).unwrap().context, 32_768);
        assert_eq!(listed_from("m", &shown, None).unwrap().context, 4096);
        assert_eq!(listed_from("m", &Shown { context: Some(u64::MAX), capabilities: None }, None).unwrap().context, DEFAULT_CONTEXT, "a window that does not fit is not believed");
    }

    #[test]
    fn a_path_the_server_does_not_have_is_told_from_one_that_complained_about_the_body() {
        for gone in [404, 405, 501] {
            assert!(!served_status(gone), "{gone}");
        }
        for there in [200, 400, 401, 415, 422, 500] {
            assert!(served_status(there), "{there}");
        }
    }

    #[test]
    fn capabilities_are_read_as_lower_case_words() {
        assert_eq!(parse_capabilities(r#"{"capabilities":["Completion","TOOLS"]}"#), Some(vec!["completion".to_string(), "tools".to_string()]));
        assert_eq!(parse_capabilities(r#"{"details":{}}"#), None);
        assert_eq!(parse_capabilities("not json"), None);
    }
}
