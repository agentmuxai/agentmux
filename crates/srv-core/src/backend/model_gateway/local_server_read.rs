// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Reading what a local server lists (`local_server`): `GET /v1/models`, which Ollama, LM Studio and llama-server answer, and,
//! for each model, what Ollama's own `POST /api/show` and `GET /api/ps` add (the window the model runs at and what it can do).
//! A server that is not Ollama answers neither, and its models get [`DEFAULT_CONTEXT`] and no extras. Every call is made only
//! after the server's address was judged, with the client of [`super::local_server::client`]; nothing is sent but the model's name.

use std::time::Duration;

use futures_util::stream::{self, StreamExt};
use serde_json::Value;

use super::catalog::Protocol;
use super::local_server::{self as local, Known, Listed, Read, Server, Shown, DEFAULT_CONTEXT, MAX_MODELS};
use super::request::{CHAT_PATH, RESPONSES_PATH};
use super::own_endpoint;
use crate::backend::local_models;

/// How long each call is given.
const CALL_TIMEOUT: Duration = Duration::from_secs(5);
/// The most of a model list, and of an `/api/show` answer, that is read.
const LIST_BYTES: usize = 256 * 1024;
const SHOW_BYTES: usize = 1024 * 1024;
/// How many `/api/show` calls are in flight at once.
const SHOW_AT_ONCE: usize = 4;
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

/// The model ids a `/v1/models` answer lists that may become a route's models ([`local::id_ok`]): no duplicate, no embedding
/// model, and at most [`MAX_MODELS`], so a long list starts no more calls than that.
pub fn parse_ids(body: &str) -> Vec<String> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(body) else { return Vec::new() };
    let Some(list) = value.get("data").and_then(serde_json::Value::as_array) else { return Vec::new() };
    let mut ids: Vec<String> = Vec::new();
    for id in list.iter().filter_map(|m| m.get("id").and_then(serde_json::Value::as_str)) {
        if local::id_ok(id) && !id.to_ascii_lowercase().contains("embed") && !ids.iter().any(|seen| seen == id) {
            ids.push(id.to_string());
            if ids.len() == MAX_MODELS {
                break;
            }
        }
    }
    ids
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

/// What the server at `server` lists now, asking only what `known` does not already say. `own` are srv's own addresses.
/// Refused before any call when the address may not be called; the error says why, or that the server did not answer or
/// listed nothing.
pub async fn read(server: &Server, own: &[String], mut known: Known) -> Result<Read, String> {
    if let Some(why) = local::address_problem(&server.url, own) {
        return Err(format!("AgentMux will not call this server: {why}"));
    }
    if let Some(why) = local::name_problem(&server.url, own).await {
        return Err(format!("AgentMux will not call this server: {why}"));
    }
    let base = server.url.trim().trim_end_matches('/');
    let ids = parse_ids(&get_body(base, "/v1/models", LIST_BYTES).await?);
    if ids.is_empty() {
        return Err("the server lists no models".to_string());
    }
    // What the server says of each model is asked once, a few at a time, and kept while the server keeps answering.
    let missing: Vec<String> = ids.iter().filter(|id| !known.shown.contains_key(*id)).cloned().collect();
    let asked: Vec<(String, Shown)> = stream::iter(missing).map(|id| async move { let shown = show(base, &id).await; (id, shown) }).buffered(SHOW_AT_ONCE).collect().await;
    known.shown.extend(asked);
    known.shown.retain(|id, _| ids.contains(id));
    // The windows loaded models run at: one call, and none at all for a server that has no such list.
    let running = if known.ps == Some(false) { None } else { get_body(base, "/api/ps", LIST_BYTES).await.ok() };
    known.ps.get_or_insert(running.is_some());
    let protocols = if known.probed {
        None
    } else {
        let found = answered(base).await;
        if found.is_empty() {
            return Err("the server answers none of the model paths an agent's harness speaks".to_string());
        }
        known.probed = true;
        Some(found)
    };
    let listed: Vec<Listed> = ids
        .iter()
        .filter_map(|id| listed_from(id, known.shown.get(id)?, running.as_deref().and_then(|body| local_models::running_context(body, id))))
        .collect();
    if listed.is_empty() {
        return Err("none of the server's models can use tools".to_string());
    }
    Ok(Read { models: listed, protocols, known })
}

/// Reads `server` and keeps the answer.
pub async fn refresh(server: &Server) {
    let result = read(server, &own_endpoint::srv_addresses(), local::known_of(&server.name)).await;
    if let Err(why) = &result {
        tracing::info!(server = %server.name, "model gateway: a local server was not read: {why}");
    }
    local::record(&server.name, result);
}

/// Reads every server that is due ([`local::due`]): `in_use` says whether an agent is on a route.
pub async fn refresh_due(in_use: impl Fn(&str) -> bool) {
    for server in local::due(in_use) {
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
    fn only_an_id_that_is_safe_as_a_route_a_menu_line_and_an_argument_is_taken() {
        let long_ok = "a".repeat(200);
        let too_long = "a".repeat(201);
        let body = serde_json::json!({ "data": [
            { "id": "qwen3:14b" }, { "id": "org/model@v1+q4" }, { "id": long_ok }, { "id": too_long }, { "id": "has space" },
            { "id": "tab\there" }, { "id": "nl\nhere" }, { "id": "-rf" }, { "id": "--flag" }, { "id": "bell\u{7}" }, { "id": "" },
            { "id": "qwen3:14b" }, { "id": "text-embedding-3" }, { "id": 7 }, { "name": "no-id" },
        ] });
        let taken = parse_ids(&body.to_string());
        assert_eq!(taken, vec!["qwen3:14b".to_string(), "org/model@v1+q4".to_string(), "a".repeat(200)]);
    }

    #[test]
    fn a_long_list_is_cut_to_the_most_models_before_any_call_is_made_for_them() {
        let many: Vec<_> = (0..500).map(|i| serde_json::json!({ "id": format!("m{i}") })).collect();
        let ids = parse_ids(&serde_json::json!({ "data": many }).to_string());
        assert_eq!(ids.len(), MAX_MODELS);
        assert_eq!(ids[0], "m0");
        assert!(parse_ids("not json").is_empty() && parse_ids(r#"{"data":"x"}"#).is_empty());
    }

    #[test]
    fn capabilities_are_read_as_lower_case_words() {
        assert_eq!(parse_capabilities(r#"{"capabilities":["Completion","TOOLS"]}"#), Some(vec!["completion".to_string(), "tools".to_string()]));
        assert_eq!(parse_capabilities(r#"{"details":{}}"#), None);
        assert_eq!(parse_capabilities("not json"), None);
    }
}
