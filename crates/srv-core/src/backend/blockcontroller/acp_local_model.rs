// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A model on a server of the user's own (Ollama, LM Studio) for the two ACP harnesses that take one from their config:
//! Pi and OpenCode. An agent that names such a server has `AGENTMUX_LOCAL_MODEL_URL` in its env and its model as
//! `--model` among its arguments; neither CLI takes the server that way, so before the spawn the model is taken out of
//! the arguments and both are written where the harness reads them:
//! - Pi: `models.json` and `settings.json` in a `PI_CODING_AGENT_DIR` of the agent's own, `<the shared one>/agents/<uid>`.
//!   The shared folder holds the logins every Pi agent uses, so one agent's server is not written there.
//! - OpenCode: `OPENCODE_CONFIG_CONTENT`, which lives only in the spawn's env.
//!
//! A step that fails stops the launch: going on would run the agent on whatever the harness falls back to, which can be
//! a paid model on the internet.

use std::collections::HashMap;
use std::path::Path;

use serde_json::{json, Map, Value};

use crate::backend::harness_options;
use crate::backend::providers::LOCAL_MODEL_URL_ENV;

/// The name the server has among Pi's and OpenCode's providers: the harness shows its model as `<this>/<model>`.
const PROVIDER_NAME: &str = "agentmux-local";
/// Sent as the key. These servers ignore it, and neither harness lists a provider without one.
const PLACEHOLDER_KEY: &str = "local";

/// Run on an ACP agent's arguments and env before it spawns: the arguments to start it with.
pub(super) fn prepare(provider: &str, args: Vec<String>, env: &mut HashMap<String, String>) -> Result<Vec<String>, String> {
    if !matches!(provider, "pi" | "opencode") {
        return Ok(args);
    }
    let Some(url) = named(env, LOCAL_MODEL_URL_ENV) else { return Ok(args) };
    let url = api_url(&url)?;
    let (args, model) = take_model(args);
    let model = model.ok_or_else(|| format!("this agent uses the model server at {url}, but names no model on it"))?;
    match provider {
        "pi" => prepare_pi(env, &url, &model)?,
        _ => prepare_opencode(env, &url, &model)?,
    }
    Ok(args)
}

/// A pane asks for the server's model by the server's own name; the harness lists it as `agentmux-local/<name>`. Rename
/// the asked model to that, so it is not taken for a model the harness left out.
pub(super) fn name_as_listed(choice: &mut Value, options: &harness_options::Options) {
    let Some(select) = options.model.as_ref() else { return };
    let Some(asked) = choice.get("model").and_then(Value::as_str) else { return };
    let ours = format!("{PROVIDER_NAME}/{asked}");
    if !select.offers(asked) && (select.offers(&ours) || select.current == ours) {
        choice["model"] = Value::String(ours);
    }
}

fn named(env: &HashMap<String, String>, key: &str) -> Option<String> {
    env.get(key).map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

/// The server's OpenAI-compatible address: `<server>/v1`.
fn api_url(server: &str) -> Result<String, String> {
    let url = server.trim_end_matches('/');
    if !(url.starts_with("http://") || url.starts_with("https://")) || url.contains(char::is_whitespace) {
        return Err(format!("{server:?} is not a model server's address"));
    }
    Ok(if url.ends_with("/v1") { url.to_string() } else { format!("{url}/v1") })
}

/// The arguments without any `--model`, and the last one named (the agent's own flags come last).
fn take_model(args: Vec<String>) -> (Vec<String>, Option<String>) {
    let mut kept = Vec::with_capacity(args.len());
    let mut model = None;
    let mut rest = args.into_iter();
    while let Some(arg) = rest.next() {
        if arg == "--model" {
            model = rest.next().or(model);
        } else if let Some(value) = arg.strip_prefix("--model=") {
            model = Some(value.to_string());
        } else {
            kept.push(arg);
        }
    }
    (kept, model.filter(|m| !m.trim().is_empty()))
}

fn prepare_pi(env: &mut HashMap<String, String>, url: &str, model: &str) -> Result<(), String> {
    let (Some(shared), Some(uid)) = (named(env, "PI_CODING_AGENT_DIR"), named(env, "AGENTMUX_AGENT_UID")) else {
        return Err("this agent has no Pi folder of its own to put the model server in".to_string());
    };
    let key: String = uid.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).take(64).collect();
    if key.is_empty() {
        return Err("this agent has no Pi folder of its own to put the model server in".to_string());
    }
    let home = Path::new(&shared).join("agents").join(key);
    std::fs::create_dir_all(&home).map_err(|e| format!("could not make {}: {e}", home.display()))?;
    edit_json(&home.join("models.json"), |file| {
        let entry = json!({
            "name": "Local",
            "baseUrl": url,
            "api": "openai-completions",
            "apiKey": PLACEHOLDER_KEY,
            "models": [{ "id": model }],
        });
        object_at(file, "providers").insert(PROVIDER_NAME.to_string(), entry);
    })?;
    // Pi keeps its own settings in the same file, so only these two keys are set.
    edit_json(&home.join("settings.json"), |file| {
        file.insert("defaultProvider".to_string(), json!(PROVIDER_NAME));
        file.insert("defaultModel".to_string(), json!(model));
    })?;
    env.insert("PI_CODING_AGENT_DIR".to_string(), home.to_string_lossy().into_owned());
    Ok(())
}

/// The agent's own `OPENCODE_CONFIG_CONTENT` is kept, with the server and the model set in it. `small_model` is what
/// OpenCode titles a session with; unset, that request can go to a provider on the internet.
fn prepare_opencode(env: &mut HashMap<String, String>, url: &str, model: &str) -> Result<(), String> {
    let mut config = match named(env, "OPENCODE_CONFIG_CONTENT") {
        Some(text) => serde_json::from_str::<Map<String, Value>>(&text)
            .map_err(|e| format!("this agent's OPENCODE_CONFIG_CONTENT is not a JSON object: {e}"))?,
        None => Map::new(),
    };
    let entry = json!({
        "npm": "@ai-sdk/openai-compatible",
        "name": "Local",
        "options": { "baseURL": url, "apiKey": PLACEHOLDER_KEY },
        "models": { model: { "name": model } },
    });
    object_at(&mut config, "provider").insert(PROVIDER_NAME.to_string(), entry);
    let chosen = json!(format!("{PROVIDER_NAME}/{model}"));
    config.insert("model".to_string(), chosen.clone());
    config.insert("small_model".to_string(), chosen);
    env.insert("OPENCODE_CONFIG_CONTENT".to_string(), Value::Object(config).to_string());
    Ok(())
}

/// The object at `key`, made (or put in the place of a value that is not one).
fn object_at<'a>(parent: &'a mut Map<String, Value>, key: &str) -> &'a mut Map<String, Value> {
    let slot = parent.entry(key.to_string()).or_insert_with(|| Value::Object(Map::new()));
    if !slot.is_object() {
        *slot = Value::Object(Map::new());
    }
    slot.as_object_mut().expect("just made an object")
}

/// Change a JSON object file, keeping what is in it. A file that is there but is not a JSON object is left alone.
fn edit_json(path: &Path, change: impl FnOnce(&mut Map<String, Value>)) -> Result<(), String> {
    let failed = |e: &dyn std::fmt::Display| format!("could not write the model server to {}: {e}", path.display());
    let mut file = match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<Map<String, Value>>(&text).map_err(|e| failed(&e))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Map::new(),
        Err(e) => return Err(failed(&e)),
    };
    change(&mut file);
    let temp = path.with_extension(format!("json.agentmux-new-{}", std::process::id()));
    std::fs::write(&temp, Value::Object(file).to_string()).map_err(|e| failed(&e))?;
    std::fs::rename(&temp, path).map_err(|e| failed(&e))
}

#[cfg(test)]
#[path = "acp_local_model_tests.rs"]
mod tests;
