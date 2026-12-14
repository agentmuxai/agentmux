// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The models running on this computer behind Ollama and LM Studio, for the picker's "On this computer" choices.
//!
//! A read-only probe of two fixed loopback addresses (`127.0.0.1:11434` for Ollama, `127.0.0.1:1234` for LM Studio):
//! one short `GET` each, no key sent, no proxy used, no redirect followed, the answer capped. Nothing else is probed, and
//! nothing here starts a model or a server. A program that does not answer in a moment, answers with something that is
//! not a model list, or is not there, adds nothing.

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// How long each probe is given. A server on this computer answers at once; one that does not is not worth waiting for.
const PROBE_TIMEOUT: Duration = Duration::from_millis(800);
/// The most of an answer that is read.
const MAX_BODY_BYTES: usize = 256 * 1024;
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
        .map(|id| LocalModel { source: source.kind.to_string(), id, base_url: source.origin.to_string() })
        .collect()
}

async fn probe(client: &reqwest::Client, source: &Source) -> Vec<LocalModel> {
    let Ok(mut response) = client.get(format!("{}{}", source.origin, source.path)).send().await else { return Vec::new() };
    if !response.status().is_success() {
        return Vec::new();
    }
    let mut body = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                body.extend_from_slice(&chunk);
                if body.len() > MAX_BODY_BYTES {
                    return Vec::new();
                }
            }
            Ok(None) => break,
            Err(_) => return Vec::new(),
        }
    }
    listed(source, &String::from_utf8_lossy(&body))
}

/// The models Ollama and LM Studio serve on this computer now, in that order. Both probes run at once.
pub async fn discover() -> Vec<LocalModel> {
    let client = crate::http_client::client_with(|b| b.no_proxy().timeout(PROBE_TIMEOUT).redirect(reqwest::redirect::Policy::none()));
    let (ollama, lm_studio) = tokio::join!(probe(&client, &SOURCES[0]), probe(&client, &SOURCES[1]));
    ollama.into_iter().chain(lm_studio).collect()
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
        assert_eq!(found, [LocalModel { source: "ollama".into(), id: "llama3.2:1b".into(), base_url: "http://127.0.0.1:11434".into() }]);
        let found = listed(&SOURCES[1], r#"{"data":[{"id":"m"}]}"#);
        assert_eq!((found[0].source.as_str(), found[0].base_url.as_str()), ("lmstudio", "http://127.0.0.1:1234"));
    }

    #[test]
    fn only_loopback_is_ever_probed() {
        for source in SOURCES {
            assert!(source.origin.starts_with("http://127.0.0.1:"), "{}", source.origin);
        }
    }
}
