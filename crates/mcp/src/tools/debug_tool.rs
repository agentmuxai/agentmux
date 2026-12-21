// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Debug: attach, read-only, to the running instance and read its real timings (docs/specs/SPEC_ATTACH_TO_LIVE_INSTANCE_2026_12_19.md).
//! srv holds the attach (who, until when, the audit line) and the window the numbers come from; this only carries the call, as
//! the agent its token names.

use super::*;

const ACTIONS: &[&str] = &["attach", "status", "observe", "profile", "detach"];

/// How long the call waits for srv. An observe reads up to eight windows (srv waits 25 s for them) and a profile runs up to 30 s,
/// both past the client's usual 10 s; the rest answer from memory.
fn wait_for(action: &str) -> Option<std::time::Duration> {
    match action {
        "observe" => Some(std::time::Duration::from_secs(30)),
        "profile" => Some(std::time::Duration::from_secs(55)),
        _ => None,
    }
}

pub(super) async fn call(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    match name {
        "Debug" => {
            require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
            let action = arguments.get("action").and_then(Value::as_str).map(str::trim).unwrap_or("");
            if !ACTIONS.contains(&action) {
                anyhow::bail!("Debug: unknown action {action:?}; use {}", ACTIONS.join(", "));
            }
            let self_id = std::env::var("AGENTMUX_AGENT_ID").ok().filter(|s| !s.is_empty()).ok_or_else(|| anyhow::anyhow!("AGENTMUX_AGENT_ID is not set"))?;
            let body = body_of(&self_id, arguments);
            let url = format!("{}/api/v1/debug/{action}", cx.local_url.trim_end_matches('/'));
            let reply = crate::srv_http::srv_post_json_within(cx.client, &url, cx.auth_key, &body, &format!("Debug {action}"), wait_for(action)).await?;
            Ok(serde_json::to_string_pretty(&reply).unwrap_or_default())
        }
        _ => Err(not_in_family()),
    }
}

/// What srv is sent: the caller, and the arguments the actions take. Nothing in it says which window or pane to read: srv takes the caller's own.
fn body_of(self_id: &str, arguments: &Value) -> Value {
    let mut body = json!({ "agent_id": self_id });
    for key in ["attach_id", "reason", "levels", "groups", "minutes", "windows", "seconds"] {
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
        let schema: Value = serde_json::from_str(crate::tool_schemas::DEBUG_TOOL).unwrap();
        let mut listed: Vec<&str> = schema["inputSchema"]["properties"]["action"]["enum"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
        let mut want = ACTIONS.to_vec();
        listed.sort();
        want.sort();
        assert_eq!(listed, want);
    }

    #[test]
    fn the_caller_is_the_agent_and_only_the_known_arguments_go_to_srv() {
        let args = json!({ "action": "observe", "attach_id": "a1", "groups": ["frames"], "agent_id": "someone-else", "block": "b9", "window": "w1", "windows": "own", "minutes": 20, "seconds": 8, "reason": "task 5" });
        let body = body_of("agent-one", &args);
        assert_eq!(body, json!({ "agent_id": "agent-one", "attach_id": "a1", "groups": ["frames"], "windows": "own", "minutes": 20, "seconds": 8, "reason": "task 5" }));
    }

    #[test]
    fn observe_and_profile_wait_longer_than_the_clients_usual_ten_seconds() {
        assert!(wait_for("observe").unwrap() > std::time::Duration::from_secs(25));
        assert!(wait_for("profile").unwrap() > std::time::Duration::from_secs(40));
        assert_eq!(wait_for("status"), None);
    }

    #[tokio::test]
    async fn an_unknown_action_is_refused_before_anything_is_sent() {
        let client = reqwest::Client::new();
        let loops = LoopRegistry::default();
        let counter = std::sync::atomic::AtomicU64::new(0);
        let cx = ToolCtx { local_url: "http://127.0.0.1:1", auth_key: "k", block_id: "b", client: &client, loops: &loops, loop_counter: &counter };
        let e = call("Debug", &json!({ "action": "probe_open" }), &cx).await.unwrap_err().to_string();
        assert!(e.starts_with("Debug: unknown action"), "{e}");
    }
}
