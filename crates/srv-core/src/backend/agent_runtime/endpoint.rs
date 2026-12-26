// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent pointed at a model server of its own (`ANTHROPIC_BASE_URL` that is not Anthropic's), and the model its
//! environment names for that server.

use serde_json::Value;

use crate::backend::obj::MetaMapType;

/// The model a Claude Code agent pointed at a custom server (`ANTHROPIC_BASE_URL` in its `cmd:env` that is
/// not Anthropic's) asks it for: `ANTHROPIC_MODEL`, else the alias (`sonnet`, `opus`, `haiku`) the CLI maps to
/// that tier's `ANTHROPIC_DEFAULT_*_MODEL`. None where the agent is not on a custom server, or names no model.
pub fn endpoint_model(meta: &MetaMapType) -> Option<String> {
    if !on_own_server(meta) {
        return None;
    }
    env_values(meta, "ANTHROPIC_MODEL").first().map(|m| m.to_string()).or_else(|| {
        TIER_VARS.iter().find(|(_, var)| !env_values(meta, var).is_empty()).map(|(alias, _)| alias.to_string())
    })
}

/// Each Claude alias and the variable that names the model a custom server runs for it.
const TIER_VARS: [(&str, &str); 3] =
    [("sonnet", "ANTHROPIC_DEFAULT_SONNET_MODEL"), ("opus", "ANTHROPIC_DEFAULT_OPUS_MODEL"), ("haiku", "ANTHROPIC_DEFAULT_HAIKU_MODEL")];

/// The values the pane's `cmd:env` has for a variable, empty ones left out. Names are read without regard to case, as
/// the launch does (`spawn_env::endpoint`), the spellings in order.
fn env_values<'a>(meta: &'a MetaMapType, name: &str) -> Vec<&'a str> {
    let Some(env) = meta.get("cmd:env").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut spellings: Vec<_> = env.iter().filter(|(k, _)| k.eq_ignore_ascii_case(name)).collect();
    spellings.sort_by(|a, b| a.0.cmp(b.0));
    spellings.into_iter().filter_map(|(_, v)| v.as_str()).map(str::trim).filter(|v| !v.is_empty()).collect()
}

/// `ANTHROPIC_BASE_URL` names a server that is not Anthropic's.
fn on_own_server(meta: &MetaMapType) -> bool {
    env_values(meta, "ANTHROPIC_BASE_URL").into_iter().any(|u| !crate::backend::agent_env::is_anthropic_url(u))
}

/// A Claude Code agent pointed at a custom server, and the model its environment names for that server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnServer {
    /// The server's own name for the model: what [`endpoint_model`] passes at launch, a tier alias read through that
    /// tier's variable. None where the environment names none.
    pub model: Option<String>,
}

/// None where the agent is not on a custom server.
pub fn own_server(meta: &MetaMapType) -> Option<OwnServer> {
    if !on_own_server(meta) {
        return None;
    }
    let model = endpoint_model(meta).map(|m| {
        let tier = TIER_VARS.iter().find(|(alias, _)| *alias == m).and_then(|(_, var)| env_values(meta, var).first().copied());
        tier.map_or_else(|| m.clone(), str::to_string)
    });
    Some(OwnServer { model })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_custom_servers_model_is_the_name_the_server_knows() {
        let server = "http://localhost:11434";
        let named = |env: Value| {
            let mut meta = MetaMapType::new();
            meta.insert("cmd:env".to_string(), env);
            own_server(&meta).map(|s| s.model)
        };
        assert_eq!(named(json!({"ANTHROPIC_BASE_URL": server, "ANTHROPIC_MODEL": "m:20b"})), Some(Some("m:20b".to_string())));
        assert_eq!(named(json!({"ANTHROPIC_BASE_URL": server, "ANTHROPIC_DEFAULT_OPUS_MODEL": "big:40b"})), Some(Some("big:40b".to_string())));
        let alias = json!({"ANTHROPIC_BASE_URL": server, "ANTHROPIC_MODEL": "sonnet", "ANTHROPIC_DEFAULT_SONNET_MODEL": "m:20b"});
        assert_eq!(named(alias), Some(Some("m:20b".to_string())));
        assert_eq!(named(json!({"ANTHROPIC_BASE_URL": server})), Some(None));
        assert_eq!(named(json!({"ANTHROPIC_BASE_URL": "https://api.anthropic.com", "ANTHROPIC_MODEL": "claude-opus-5-5"})), None);
    }
}
