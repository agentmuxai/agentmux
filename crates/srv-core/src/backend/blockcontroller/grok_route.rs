// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `config.toml` of a Grok Build agent on a model route
//! (SPEC_MODEL_ROUTES_ON_EVERY_HARNESS_2026_12_09.md).
//!
//! Grok takes a custom endpoint from `config.toml` (`[model.<id>]`), and `GROK_HOME` is the account's, shared by every
//! agent of the account. So an agent on a route gets a home of its own, `<the account's Grok home>/agents/<its uid>`, and
//! AgentMux writes the whole file at every start. That home holds no sign-in, so nothing of the account's goes to the route.
//! The route's model is the only one allowed: Grok lists it alone, refuses a switch to another, and uses it for its side
//! requests (titles, summaries) too. Checked on 1.0.92 over ACP against a local stand-in for the gateway.

use crate::backend::model_gateway::launch::{ROUTE_CONTEXT_VAR, ROUTE_MODEL_VAR, ROUTE_NAME_VAR, ROUTE_TOKEN_VAR, ROUTE_URL_VAR};
use std::collections::HashMap;

/// The id Grok knows the route's model by.
const MODEL_KEY: &str = "agentmux-route";
/// The most output one request asks for. For a model it does not know Grok asks for 128,000, more than many models give.
const MAX_OUTPUT: u32 = 32_000;

/// Run on the spawn env before `grok agent stdio` starts. An agent with no route is left as it is. For one on a route,
/// an error stops the launch: started without this file Grok would use the account's own sign-in, and its own models,
/// while the pane named the route.
pub(super) fn prepare_home(env: &mut HashMap<String, String>) -> Result<(), String> {
    let named = |key: &str| env.get(key).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let Some(url) = named(ROUTE_URL_VAR) else { return Ok(()) };
    let failed = |why: &str| format!("This agent runs on a model route, and Grok's setup for it could not be written: {why}.");
    let model = named(ROUTE_MODEL_VAR).ok_or_else(|| failed("no model is named"))?;
    let shared = named("GROK_HOME").ok_or_else(|| failed("GROK_HOME is not set"))?;
    let home = super::route_home::of_agent(&shared, &named("AGENTMUX_AGENT_UID").unwrap_or_default())
        .ok_or_else(|| failed("the agent has no id to keep it under"))?;
    let name = named(ROUTE_NAME_VAR).unwrap_or_else(|| model.clone());
    let context = named(ROUTE_CONTEXT_VAR).and_then(|v| v.parse::<u32>().ok());
    std::fs::create_dir_all(&home)
        .and_then(|()| agentmux_common::settings_file::write_atomic(&home.join("config.toml"), config(&url, &model, &name, context).as_bytes()))
        .map_err(|e| failed(&e.to_string()))?;
    env.insert("GROK_HOME".to_string(), home.to_string_lossy().into_owned());
    Ok(())
}

/// The route's `config.toml` made from an environment (a container's, with the gateway's address as the container reaches it), or
/// nothing for an agent that is not on a route.
pub(super) fn route_config(env: &[(String, String)]) -> Option<String> {
    let named = |key: &str| env.iter().find(|(k, _)| k == key).map(|(_, v)| v.trim().to_string()).filter(|v| !v.is_empty());
    let url = named(ROUTE_URL_VAR)?;
    let model = named(ROUTE_MODEL_VAR)?;
    let name = named(ROUTE_NAME_VAR).unwrap_or_else(|| model.clone());
    let context = named(ROUTE_CONTEXT_VAR).and_then(|v| v.parse::<u32>().ok());
    Some(config(&url, &model, &name, context))
}

/// The file's text. The token is not in it: Grok reads it from the variable `env_key` names.
fn config(url: &str, model: &str, name: &str, context: Option<u32>) -> String {
    // A JSON string is a TOML basic string: the same quotes and escapes.
    let quoted = |v: &str| serde_json::Value::String(v.to_string()).to_string();
    let key = quoted(MODEL_KEY);
    let mut lines = vec![
        "# Written by AgentMux at every start of this agent, for its model route. Changes here are not kept.".to_string(),
        "[models]".to_string(),
        format!("default = {key}"),
        format!("session_summary = {key}"),
        format!("web_search = {key}"),
        format!("image_description = {key}"),
        format!("allowed_models = [{key}]"),
        String::new(),
        format!("[model.{MODEL_KEY}]"),
        format!("model = {}", quoted(model)),
        format!("name = {}", quoted(name)),
        format!("base_url = {}", quoted(url)),
        format!("env_key = {}", quoted(ROUTE_TOKEN_VAR)),
        "api_backend = \"messages\"".to_string(),
        "supports_backend_search = false".to_string(),
        format!("max_completion_tokens = {MAX_OUTPUT}"),
    ];
    if let Some(context) = context {
        lines.push(format!("context_window = {context}"));
    }
    lines.push(String::new());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn route_env(shared: &Path) -> HashMap<String, String> {
        [
            (ROUTE_URL_VAR, "http://127.0.0.1:4000/api/v1/model/openrouter/v1"),
            (ROUTE_TOKEN_VAR, "amxg_tok"),
            (ROUTE_MODEL_VAR, "deepseek/deepseek-v4.1-flash-1017"),
            (ROUTE_NAME_VAR, "A \"quoted\" name"),
            (ROUTE_CONTEXT_VAR, "300000"),
            ("AGENTMUX_AGENT_UID", "uid-1"),
            ("GROK_HOME", shared.to_str().unwrap()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
    }

    #[test]
    fn an_agent_on_a_route_gets_a_home_of_its_own_with_only_that_model() {
        let shared = tempfile::tempdir().unwrap();
        let mut env = route_env(shared.path());
        prepare_home(&mut env).unwrap();
        let home = shared.path().join("agents").join("uid-1");
        assert_eq!(env["GROK_HOME"], home.to_string_lossy());
        let text = std::fs::read_to_string(home.join("config.toml")).unwrap();
        for line in [
            "default = \"agentmux-route\"",
            "allowed_models = [\"agentmux-route\"]",
            "[model.agentmux-route]",
            "model = \"deepseek/deepseek-v4.1-flash-1017\"",
            "name = \"A \\\"quoted\\\" name\"",
            "base_url = \"http://127.0.0.1:4000/api/v1/model/openrouter/v1\"",
            "env_key = \"AGENTMUX_ROUTE_TOKEN\"",
            "api_backend = \"messages\"",
            "context_window = 300000",
        ] {
            assert!(text.lines().any(|l| l == line), "{line} in {text}");
        }
        assert!(!text.contains("amxg_tok"), "the token stays in the environment");
        assert!(!shared.path().join("config.toml").exists(), "the account's own home is not written");
        // A second start writes the same file over.
        let mut again = route_env(shared.path());
        prepare_home(&mut again).unwrap();
        assert_eq!(std::fs::read_to_string(home.join("config.toml")).unwrap(), text);
    }

    #[test]
    fn a_container_environment_gives_the_same_file_and_none_off_a_route() {
        let shared = tempfile::tempdir().unwrap();
        let mut env = route_env(shared.path());
        let pairs: Vec<(String, String)> = env.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        prepare_home(&mut env).unwrap();
        let written = std::fs::read_to_string(shared.path().join("agents").join("uid-1").join("config.toml")).unwrap();
        assert_eq!(route_config(&pairs).as_deref(), Some(written.as_str()));
        let off: Vec<(String, String)> = pairs.into_iter().filter(|(k, _)| k != ROUTE_URL_VAR).collect();
        assert_eq!(route_config(&off), None);
    }

    #[test]
    fn an_agent_with_no_route_keeps_the_accounts_home() {
        let shared = tempfile::tempdir().unwrap();
        let mut env = route_env(shared.path());
        env.remove(ROUTE_URL_VAR);
        let before = env.clone();
        prepare_home(&mut env).unwrap();
        assert_eq!(env, before);
        assert!(!shared.path().join("agents").exists());
    }

    #[test]
    fn a_route_that_cannot_be_set_up_stops_the_launch() {
        let shared = tempfile::tempdir().unwrap();
        for missing in [ROUTE_MODEL_VAR, "GROK_HOME", "AGENTMUX_AGENT_UID"] {
            let mut env = route_env(shared.path());
            env.remove(missing);
            let said = prepare_home(&mut env).unwrap_err();
            assert!(said.starts_with("This agent runs on a model route"), "{missing}: {said}");
        }
    }
}
