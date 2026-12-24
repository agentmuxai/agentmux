// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Assistants: list the assistants the person has connected and pause, resume or end one, narrow what one may do, and ask for
//! it to be given more (docs/specs/SPEC_CONNECT_AN_ASSISTANT_REMOTE_MCP_2026_12_15.md, D7). srv decides what an agent may do:
//! it refuses a wider set of scopes, since giving an assistant more is the person's consent. This only carries the call, as the
//! agent its token names.

use super::*;

const ACTIONS: &[&str] = &["list", "pause", "resume", "revoke", "scopes", "ask_scopes", "leader", "answer_here"];

pub(super) async fn call(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    match name {
        "Assistants" => {
            require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
            let action = arguments.get("action").and_then(Value::as_str).map(str::trim).unwrap_or("");
            if !ACTIONS.contains(&action) {
                anyhow::bail!("Assistants: unknown action {action:?}; use {}", ACTIONS.join(", "));
            }
            let self_id = std::env::var("AGENTMUX_AGENT_ID").ok().filter(|s| !s.is_empty()).ok_or_else(|| anyhow::anyhow!("AGENTMUX_AGENT_ID is not set"))?;
            let url = format!("{}/api/v1/assistants/{action}", cx.local_url.trim_end_matches('/'));
            let reply = crate::srv_http::srv_post_json(cx.client, &url, cx.auth_key, &body_of(&self_id, arguments), &format!("Assistants {action}")).await?;
            Ok(serde_json::to_string_pretty(&reply).unwrap_or_default())
        }
        _ => Err(not_in_family()),
    }
}

/// What srv is sent: the caller, and the arguments the actions take. Nothing in it says who the assistant's owner is.
fn body_of(self_id: &str, arguments: &Value) -> Value {
    let mut body = json!({ "agent_id": self_id });
    for key in ["id", "scopes", "leader"] {
        if let Some(v) = arguments.get(key).filter(|v| !v.is_null()) {
            body[key] = v.clone();
        }
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_is_in_the_schema() {
        let schema: Value = serde_json::from_str(crate::tool_schemas::ASSISTANTS_TOOL).unwrap();
        let mut listed: Vec<&str> = schema["inputSchema"]["properties"]["action"]["enum"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
        let mut want = ACTIONS.to_vec();
        listed.sort();
        want.sort();
        assert_eq!(listed, want);
    }

    #[test]
    fn the_caller_is_the_agent_and_only_the_known_arguments_go_to_srv() {
        let args = json!({ "action": "scopes", "id": "conn_x", "scopes": ["tasks"], "agent_id": "someone-else", "extra": 1 });
        let body = body_of("loap", &args);
        assert_eq!(body["agent_id"], "loap", "an argument can't name another caller");
        assert_eq!((body["id"].as_str(), body["scopes"][0].as_str()), (Some("conn_x"), Some("tasks")));
        assert!(body.get("extra").is_none() && body.get("action").is_none());
    }
}
