// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The models running on this computer behind Ollama and LM Studio, for the picker's "On this computer" choices.
//!
//! A read-only probe of two fixed loopback addresses (`127.0.0.1:11434` for Ollama, `127.0.0.1:1234` for LM Studio):
//! one short `GET` each, no key sent, no proxy used, no redirect followed, the answer capped. The context read is
//! separate, and only for the picker: one `GET /api/ps` plus one `POST /api/show` per Ollama model. Nothing else is
//! probed, nothing here starts a model or a server, and nothing changes a model's `num_ctx`. A program that does not
//! answer in a moment, answers with something that is not a model list, or is not there, adds nothing.

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// How long each probe is given. A server on this computer answers at once; one that does not is not worth waiting for.
const PROBE_TIMEOUT: Duration = Duration::from_millis(800);
/// The most of a model list that is read.
const MAX_BODY_BYTES: usize = 256 * 1024;
/// The most of an `/api/show` answer that is read. The license text sits before `model_info`, so the list's cap can cut
/// the context off.
const SHOW_BODY_BYTES: usize = 1024 * 1024;
/// A context outside this range is not one a meter can show.
const MIN_CONTEXT: u64 = 1;
const MAX_CONTEXT: u64 = 100_000_000;
/// The most models one program contributes, and the longest model name kept.
const MAX_MODELS: usize = 50;
const MAX_NAME_CHARS: usize = 100;

pub const OLLAMA: &str = "ollama";
pub const LM_STUDIO: &str = "lmstudio";

/// Where a program listens and how it lists its models.
struct Source {
    kind: &'static str,
    origin: &'static str,
    path: &'static str,
    parse: fn(&str) -> Vec<String>,
}

const SOURCES: &[Source] = &[
    Source { kind: OLLAMA, origin: "http://127.0.0.1:11434", path: "/api/tags", parse: parse_ollama_tags },
    Source { kind: LM_STUDIO, origin: "http://127.0.0.1:1234", path: "/v1/models", parse: parse_openai_models },
];

/// One model a program on this computer serves.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct LocalModel {
    /// The program: `ollama` or `lmstudio`.
    pub source: String,
    /// The model's name as the program lists it (`llama3.2:1b`).
    pub id: String,
    /// The address an agent is pointed at (the program's own, on this computer).
    pub base_url: String,
    /// The context Ollama reports, in tokens (the size a loaded model is running at, otherwise `num_ctx`). Absent when it did not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub context_tokens: Option<u64>,
}

/// A model name the picker may show and an agent may be started with: short, and only the characters model names use.
fn clean_name(name: &str) -> Option<String> {
    let name = name.trim();
    let valid = !name.is_empty()
        && name.chars().count() <= MAX_NAME_CHARS
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-' | '/' | '@' | '+'));
    valid.then(|| name.to_string())
}

fn capped_names(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut seen = Vec::new();
    for name in names.filter_map(|n| clean_name(&n)) {
        if !seen.contains(&name) {
            seen.push(name);
        }
        if seen.len() == MAX_MODELS {
            break;
        }
    }
    seen
}

/// Ollama's `GET /api/tags`: `{"models":[{"name":"llama3.2:1b", ...}]}`.
pub fn parse_ollama_tags(body: &str) -> Vec<String> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(body) else { return Vec::new() };
    let Some(models) = value.get("models").and_then(serde_json::Value::as_array) else { return Vec::new() };
    capped_names(models.iter().filter_map(|m| m.get("name").and_then(serde_json::Value::as_str).map(str::to_string)))
}

/// The OpenAI-style `GET /v1/models` LM Studio answers: `{"data":[{"id":"qwen2.5-7b-instruct", ...}]}`. A model that only
/// embeds text (its name says so) is not one an agent can run.
pub fn parse_openai_models(body: &str) -> Vec<String> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(body) else { return Vec::new() };
    let Some(models) = value.get("data").and_then(serde_json::Value::as_array) else { return Vec::new() };
    capped_names(
        models
            .iter()
            .filter_map(|m| m.get("id").and_then(serde_json::Value::as_str).map(str::to_string))
            .filter(|id| !id.to_ascii_lowercase().contains("embed")),
    )
}

/// What `source` lists, from a body the probe read.
fn listed(source: &Source, body: &str) -> Vec<LocalModel> {
    (source.parse)(body)
        .into_iter()
        .map(|id| LocalModel { source: source.kind.to_string(), id, base_url: source.origin.to_string(), context_tokens: None })
        .collect()
}

async fn probe(client: &reqwest::Client, source: &Source) -> Vec<LocalModel> {
    let Ok(response) = client.get(format!("{}{}", source.origin, source.path)).send().await else { return Vec::new() };
    if !response.status().is_success() {
        return Vec::new();
    }
    let Some(body) = read_capped(response, MAX_BODY_BYTES).await else { return Vec::new() };
    listed(source, &body)
}

async fn read_capped(mut response: reqwest::Response, cap: usize) -> Option<String> {
    let mut body = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if body.len().saturating_add(chunk.len()) > cap {
                    return None;
                }
                body.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(_) => return None,
        }
    }
    Some(String::from_utf8_lossy(&body).into_owned())
}

/// What `POST /api/show` asks for: the model's name, and nothing that would change how the server runs it.
fn show_request(model: &str) -> serde_json::Value {
    serde_json::json!({ "model": model })
}

/// The context `/api/show` reports. `num_ctx` in `parameters` is the size the model is set to run at, capped by the
/// model's own maximum. `context_length` alone is that maximum, not the size Ollama runs, so it is not a window.
pub fn parse_ollama_context(body: &str) -> Option<u64> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    let configured = value.get("parameters").and_then(serde_json::Value::as_str).and_then(num_ctx_of);
    let native = value.get("model_info").and_then(serde_json::Value::as_object).and_then(native_context);
    match (configured, native) {
        (Some(set), Some(max)) => Some(set.min(max)),
        (Some(set), None) => Some(set),
        _ => None,
    }
    .filter(|n| (MIN_CONTEXT..=MAX_CONTEXT).contains(n))
}

/// The context `/api/ps` reports for `model`: the size that loaded model is running at. A model that is not loaded has none.
pub fn running_context(body: &str, model: &str) -> Option<u64> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    value.get("models")?.as_array()?.iter().find_map(|entry| {
        let name = entry.get("name").and_then(serde_json::Value::as_str);
        let id = entry.get("model").and_then(serde_json::Value::as_str);
        (name == Some(model) || id == Some(model))
            .then(|| entry.get("context_length").and_then(json_u64))
            .flatten()
            .filter(|n| (MIN_CONTEXT..=MAX_CONTEXT).contains(n))
    })
}

/// The window to show. A loaded model's size is the one it is running at. Otherwise `num_ctx`. A maximum alone is not one.
fn served_context(configured: Option<u64>, running: Option<u64>) -> Option<u64> {
    running.or(configured)
}

fn num_ctx_of(parameters: &str) -> Option<u64> {
    parameters.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        (parts.next() == Some("num_ctx")).then(|| parts.next()).flatten().and_then(|n| n.parse().ok())
    })
}

fn native_context(info: &serde_json::Map<String, serde_json::Value>) -> Option<u64> {
    info.iter()
        .filter(|(key, _)| key.ends_with(".context_length"))
        .filter_map(|(_, value)| json_u64(value))
        .filter(|n| (MIN_CONTEXT..=MAX_CONTEXT).contains(n))
        .max()
}

fn json_u64(value: &serde_json::Value) -> Option<u64> {
    value.as_u64().or_else(|| {
        let n = value.as_f64()?;
        (n.is_finite() && n.fract() == 0.0 && n >= 1.0).then_some(n as u64)
    })
}

async fn show_context(client: &reqwest::Client, model: &str) -> Option<u64> {
    let url = format!("{}/api/show", SOURCES[0].origin);
    let Ok(response) = client.post(url).json(&show_request(model)).send().await else { return None };
    if !response.status().is_success() {
        return None;
    }
    parse_ollama_context(&read_capped(response, SHOW_BODY_BYTES).await?)
}

async fn running_body(client: &reqwest::Client) -> Option<String> {
    let Ok(response) = client.get(format!("{}/api/ps", SOURCES[0].origin)).send().await else { return None };
    if !response.status().is_success() {
        return None;
    }
    read_capped(response, MAX_BODY_BYTES).await
}

async fn fill_ollama_context(client: &reqwest::Client, models: Vec<LocalModel>) -> Vec<LocalModel> {
    let (running, found) = tokio::join!(
        running_body(client),
        futures_util::future::join_all(models.iter().map(|model| show_context(client, &model.id))),
    );
    models
        .into_iter()
        .zip(found)
        .map(|(mut model, configured)| {
            let loaded = running.as_deref().and_then(|body| running_context(body, &model.id));
            model.context_tokens = served_context(configured, loaded);
            model
        })
        .collect()
}

fn http_client() -> reqwest::Client {
    crate::http_client::client_with(|b| b.no_proxy().timeout(PROBE_TIMEOUT).redirect(reqwest::redirect::Policy::none()))
}

async fn list_both(client: &reqwest::Client) -> (Vec<LocalModel>, Vec<LocalModel>) {
    tokio::join!(probe(client, &SOURCES[0]), probe(client, &SOURCES[1]))
}

/// The models Ollama and LM Studio serve on this computer now, in that order. List probes only, so a caller that needs
/// a name and an address does not wait on a context read.
pub async fn discover() -> Vec<LocalModel> {
    let client = http_client();
    let (ollama, lm_studio) = list_both(&client).await;
    ollama.into_iter().chain(lm_studio).collect()
}

/// [`discover`] plus the context Ollama reports for each of its models. The picker and the pane use this.
pub async fn discover_with_context() -> Vec<LocalModel> {
    let client = http_client();
    let (ollama, lm_studio) = list_both(&client).await;
    let ollama = fill_ollama_context(&client, ollama).await;
    ollama.into_iter().chain(lm_studio).collect()
}

/// Whether a model value names a model served locally (Ollama, LM Studio, llama.cpp, a local endpoint), from its provider
/// prefix or an endpoint in it. A harness leaves a local provider out of its model list when its own configuration is
/// incomplete (#49470), and someone who picked one did not choose to send their code to a hosted provider (#49491).
pub fn model_is_local(value: &str) -> bool {
    let value = value.trim().to_ascii_lowercase();
    const LOCAL_PREFIXES: [&str; 5] = ["ollama/", "lmstudio/", "lm-studio/", "llamacpp/", "local/"];
    LOCAL_PREFIXES.iter().any(|prefix| value.starts_with(prefix))
        || value.contains("localhost")
        || value.contains("127.0.0.1")
        || value.contains("[::1]")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ollama_lists_each_model_by_name() {
        let body = r#"{"models":[{"name":"llama3.2:1b","size":1300000000},{"name":"qwen2.5-coder:7b"},{"name":"llama3.2:1b"}]}"#;
        assert_eq!(parse_ollama_tags(body), ["llama3.2:1b", "qwen2.5-coder:7b"], "a repeated name is listed once");
        assert_eq!(parse_ollama_tags(r#"{"models":[]}"#), Vec::<String>::new());
    }

    #[test]
    fn lm_studio_lists_models_that_can_chat_and_leaves_out_embedders() {
        let body = r#"{"object":"list","data":[{"id":"qwen2.5-7b-instruct","object":"model"},{"id":"text-embedding-nomic-embed-text-v1.5"},{"id":"lmstudio-community/gemma-3-4b"}]}"#;
        assert_eq!(parse_openai_models(body), ["qwen2.5-7b-instruct", "lmstudio-community/gemma-3-4b"]);
    }

    #[test]
    fn anything_that_is_not_a_model_list_adds_nothing() {
        for body in ["", "not json", "[]", "null", r#"{"models":"x"}"#, r#"{"models":[1,2,{"name":3}]}"#, r#"{"data":{"id":"a"}}"#] {
            assert!(parse_ollama_tags(body).is_empty(), "{body}");
            assert!(parse_openai_models(body).is_empty(), "{body}");
        }
    }

    #[test]
    fn a_hostile_name_is_dropped_and_a_long_list_is_cut() {
        let hostile = r#"{"models":[{"name":"ok:1b"},{"name":"has space"},{"name":"a;rm -rf"},{"name":"$(x)"},{"name":""},{"name":"\u001b[31mred"}]}"#;
        assert_eq!(parse_ollama_tags(hostile), ["ok:1b"], "only the characters model names use");
        let long = "x".repeat(MAX_NAME_CHARS + 1);
        assert!(parse_ollama_tags(&format!(r#"{{"models":[{{"name":"{long}"}}]}}"#)).is_empty());
        let many: Vec<String> = (0..200).map(|i| format!(r#"{{"name":"m{i}"}}"#)).collect();
        assert_eq!(parse_ollama_tags(&format!(r#"{{"models":[{}]}}"#, many.join(","))).len(), MAX_MODELS);
    }

    #[test]
    fn each_model_carries_the_address_of_the_program_that_serves_it() {
        let found = listed(&SOURCES[0], r#"{"models":[{"name":"llama3.2:1b"}]}"#);
        assert_eq!(
            found,
            [LocalModel {
                source: "ollama".into(),
                id: "llama3.2:1b".into(),
                base_url: "http://127.0.0.1:11434".into(),
                context_tokens: None
            }]
        );
        let found = listed(&SOURCES[1], r#"{"data":[{"id":"m"}]}"#);
        assert_eq!((found[0].source.as_str(), found[0].base_url.as_str()), ("lmstudio", "http://127.0.0.1:1234"));
    }

    #[test]
    fn only_loopback_is_ever_probed() {
        for source in SOURCES {
            assert!(source.origin.starts_with("http://127.0.0.1:"), "{}", source.origin);
        }
    }

    #[test]
    fn a_show_asks_only_for_the_model_name() {
        let body = show_request("llama3.2:1b");
        assert_eq!(body, serde_json::json!({ "model": "llama3.2:1b" }));
        assert!(body.get("num_ctx").is_none(), "a show never sets the server's context");
    }

    #[test]
    fn the_served_context_is_the_smaller_of_num_ctx_and_the_model_maximum() {
        let both = r#"{"parameters":"temperature 0.7\nnum_ctx 4096","model_info":{"llama.context_length":131072}}"#;
        assert_eq!(parse_ollama_context(both), Some(4096));
        let only_set = r#"{"parameters":"num_ctx 8192"}"#;
        assert_eq!(parse_ollama_context(only_set), Some(8192));
        let only_max = r#"{"model_info":{"gemma4.context_length":131072,"gemma4.audio.embedding_length":1024}}"#;
        assert_eq!(parse_ollama_context(only_max), None, "the model maximum is not the size it runs at");
        let over = r#"{"parameters":"num_ctx 200000","model_info":{"llama.context_length":131072.0}}"#;
        assert_eq!(parse_ollama_context(over), Some(131072), "a setting above the model is the model's own maximum");
    }

    #[test]
    fn a_show_answer_without_a_context_adds_none() {
        for body in ["", "not json", "{}", r#"{"parameters":"temperature 0.7"}"#, r#"{"parameters":"num_ctx 0"}"#, r#"{"model_info":{"llama.context_length":"big"}}"#, r#"{"model_info":{"llama.context_length":100000001}}"#, r#"{"parameters":"num_ctx 100000001"}"#]
        {
            assert_eq!(parse_ollama_context(body), None, "{body}");
        }
    }

    #[test]
    fn a_loaded_model_reports_the_context_it_is_running_at() {
        let body = r#"{"models":[{"name":"llama3.2:1b","model":"llama3.2:1b","context_length":4096},{"name":"other:7b","context_length":8192}]}"#;
        assert_eq!(running_context(body, "llama3.2:1b"), Some(4096));
        assert_eq!(running_context(body, "other:7b"), Some(8192));
        assert_eq!(running_context(body, "missing"), None);
        assert_eq!(running_context("{}", "llama3.2:1b"), None);
        assert_eq!(running_context(r#"{"models":[{"name":"llama3.2:1b","context_length":0}]}"#, "llama3.2:1b"), None);
        assert_eq!(served_context(Some(8192), Some(4096)), Some(4096), "the loaded size is the one running now");
        assert_eq!(served_context(Some(8192), None), Some(8192));
        assert_eq!(served_context(None, None), None);
    }
}
