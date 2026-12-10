// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `-c` options that point a Codex agent on a model route at the gateway
//! (SPEC_MODEL_ROUTES_ON_EVERY_HARNESS_2026_12_09.md).
//!
//! They go on the command line, so `CODEX_HOME`, with its sessions, stays the account's and a conversation carries over
//! to the route and back. Codex's web search and its multi-agent tools are turned off: neither is a plain function tool,
//! which is what a route's model is offered. The token is not an option: the provider names its variable. Checked on
//! 0.154.0 against a local stand-in for the gateway, on first and resumed turns and on compaction.

use crate::backend::model_gateway::launch::{ROUTE_CONTEXT_VAR, ROUTE_MODEL_VAR, ROUTE_NAME_VAR, ROUTE_TOKEN_VAR, ROUTE_URL_VAR};
use std::collections::HashMap;

/// The options for the turn whose environment is `env`; none for an agent with no route.
pub(super) fn overrides(env: &HashMap<String, String>) -> Vec<String> {
    let named = |key: &str| env.get(key).map(|v| v.trim()).filter(|v| !v.is_empty());
    let (Some(url), Some(model)) = (named(ROUTE_URL_VAR), named(ROUTE_MODEL_VAR)) else { return Vec::new() };
    // A JSON string is a TOML basic string, which is how Codex reads a `-c` value.
    let quoted = |v: &str| serde_json::Value::String(v.to_string()).to_string();
    let mut options = vec![
        ("model_provider", quoted("agentmux")),
        ("model", quoted(model)),
        ("model_providers.agentmux.name", quoted(named(ROUTE_NAME_VAR).unwrap_or(model))),
        ("model_providers.agentmux.base_url", quoted(url)),
        ("model_providers.agentmux.env_key", quoted(ROUTE_TOKEN_VAR)),
        ("model_providers.agentmux.wire_api", quoted("responses")),
        ("web_search", quoted("disabled")),
        ("features.multi_agent", "false".to_string()),
    ];
    if let Some(context) = named(ROUTE_CONTEXT_VAR).and_then(|v| v.parse::<u32>().ok()) {
        options.push(("model_context_window", context.to_string()));
    }
    options.into_iter().flat_map(|(key, value)| ["-c".to_string(), format!("{key}={value}")]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_on_a_route_is_pointed_at_the_gateway_and_no_key_is_on_the_command_line() {
        let env: HashMap<String, String> = [
            (ROUTE_URL_VAR, "http://127.0.0.1:4000/api/v1/model/openrouter/v1"),
            (ROUTE_TOKEN_VAR, "amxg_tok"),
            (ROUTE_MODEL_VAR, "a/model"),
            (ROUTE_CONTEXT_VAR, "300000"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let args = overrides(&env);
        assert!(args.chunks(2).all(|pair| pair[0] == "-c"), "{args:?}");
        for option in [
            "model_provider=\"agentmux\"",
            "model=\"a/model\"",
            "model_providers.agentmux.base_url=\"http://127.0.0.1:4000/api/v1/model/openrouter/v1\"",
            "model_providers.agentmux.env_key=\"AGENTMUX_ROUTE_TOKEN\"",
            "model_providers.agentmux.wire_api=\"responses\"",
            "model_context_window=300000",
        ] {
            assert!(args.iter().any(|a| a == option), "{option} in {args:?}");
        }
        assert!(!args.iter().any(|a| a.contains("amxg_tok")));
    }

    #[test]
    fn an_agent_with_no_route_gets_no_options() {
        assert!(overrides(&HashMap::new()).is_empty());
    }
}
