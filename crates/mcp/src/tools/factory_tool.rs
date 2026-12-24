// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Factory: set up, change, retire and undo a factory, mark and clear the gates of its flow, watch them, and move a task once
//! those gates have passed. srv holds the marks and decides what an agent may do; this only carries the call, as the agent its token names.

use super::*;

const ACTIONS: &[&str] = &[
    "templates",
    "template",
    "create",
    "change",
    "retire",
    "undo",
    "ledger",
    "export",
    "line",
    "bottlenecks",
    "boards",
    "staff",
    "gate_mark",
    "gate_clear",
    "evidence",
    "check",
    "watch",
    "unwatch",
    "advance",
    "wip",
    "hold_stage",
    "release_stage",
    "assign_next",
];

pub(super) async fn call(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    match name {
        "Factory" => {
            require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
            let action = arguments.get("action").and_then(Value::as_str).map(str::trim).unwrap_or("");
            if !ACTIONS.contains(&action) {
                anyhow::bail!("Factory: unknown action {action:?}; use {}", ACTIONS.join(", "));
            }
            let self_id = std::env::var("AGENTMUX_AGENT_ID").ok().filter(|s| !s.is_empty()).ok_or_else(|| anyhow::anyhow!("AGENTMUX_AGENT_ID is not set"))?;
            let url = format!("{}/api/v1/factory/{action}", cx.local_url.trim_end_matches('/'));
            let reply = crate::srv_http::srv_post_json(cx.client, &url, cx.auth_key, &body_of(&self_id, arguments), &format!("Factory {action}")).await?;
            Ok(serde_json::to_string_pretty(&reply).unwrap_or_default())
        }
        _ => Err(not_in_family()),
    }
}

/// What srv is sent: the caller, and the arguments the actions take.
fn body_of(self_id: &str, arguments: &Value) -> Value {
    let mut body = json!({ "agent_id": self_id });
    for key in [
        "board", "id", "template", "plan", "name", "slug", "agents", "staff", "patch", "stages_rev", "change_set", "task", "gate", "state", "note", "evidence",
        "hash", "quote_of", "on", "minutes", "wake", "stage", "limit", "enforce", "age_limit_s", "reason", "seat",
    ] {
        // `wip` clears a limit with an explicit null, so those two nulls are sent.
        let clears = matches!(key, "limit" | "age_limit_s") && arguments.get("action").and_then(Value::as_str) == Some("wip");
        if let Some(v) = arguments.get(key).filter(|v| clears || !v.is_null()) {
            body[key] = v.clone();
        }
    }
    // The agent to seat goes by another name: srv's agent-token guard takes a body field `agent` for the agent that is acting.
    if let Some(v) = arguments.get("agent").filter(|v| !v.is_null()) {
        body["staff_agent"] = v.clone();
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wip_sends_a_null_limit_and_other_actions_drop_nulls() {
        let wip = body_of("me", &json!({ "action": "wip", "stage": "review", "seat": "x", "limit": null, "age_limit_s": null, "reason": null }));
        assert_eq!(wip.get("limit"), Some(&Value::Null));
        assert_eq!(wip.get("age_limit_s"), Some(&Value::Null));
        assert!(wip.get("reason").is_none());
        let other = body_of("me", &json!({ "action": "bottlenecks", "limit": null }));
        assert!(other.get("limit").is_none());
    }

    #[test]
    fn every_action_is_in_the_schema() {
        let schema: Value = serde_json::from_str(crate::tool_schemas::FACTORY_TOOL).unwrap();
        let mut listed: Vec<&str> = schema["inputSchema"]["properties"]["action"]["enum"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
        let mut want = ACTIONS.to_vec();
        listed.sort();
        want.sort();
        assert_eq!(listed, want);
    }

    #[test]
    fn the_caller_is_the_agent_and_only_the_known_arguments_go_to_srv() {
        let args = json!({ "action": "gate_mark", "task": "#7", "gate": "operator-word", "state": "passed", "quote_of": "1797000000", "agent_id": "someone-else", "words": "the person said yes" });
        let body = body_of("agent-one", &args);
        assert_eq!(body, json!({ "agent_id": "agent-one", "task": "#7", "gate": "operator-word", "state": "passed", "quote_of": "1797000000" }));
    }

    #[test]
    fn the_agent_to_seat_is_not_sent_as_the_acting_agent() {
        // srv's agent-token guard reads a body field `agent` as the agent that is acting and refuses another's name.
        let args = json!({ "action": "staff", "board": "upgrades", "seat": "cef-owner", "agent": "hollis" });
        let body = body_of("agent-one", &args);
        assert_eq!(body, json!({ "agent_id": "agent-one", "board": "upgrades", "seat": "cef-owner", "staff_agent": "hollis" }));
        assert!(body.get("agent").is_none());
    }

    #[tokio::test]
    async fn an_unknown_action_is_refused_before_anything_is_sent() {
        let client = reqwest::Client::new();
        let loops = LoopRegistry::default();
        let counter = std::sync::atomic::AtomicU64::new(0);
        let cx = ToolCtx { local_url: "http://127.0.0.1:1", auth_key: "k", block_id: "b", client: &client, loops: &loops, loop_counter: &counter };
        let e = call("Factory", &json!({ "action": "set_limit" }), &cx).await.unwrap_err().to_string();
        assert!(e.starts_with("Factory: unknown action"), "{e}");
    }
}
