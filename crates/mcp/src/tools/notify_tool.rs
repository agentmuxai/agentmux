// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Notify: a note from the agent to the person's phone, through AgentMux Cloud. srv decides who is sending (the agent
//! this call's token names), seals the words to each phone and answers; this only carries the call.

use super::*;

const ACTIONS: &[&str] = &["send"];

/// How long the call waits for srv. srv answers within its own budget for the two cloud calls (the phone list, then
/// the send: `TOTAL_BUDGET`, 18 s, in `crates/srv-core/src/muxbus/push_notify.rs`), so this is longer: the agent gets
/// srv's plain answer, never the client's default 10 s timeout while the note may still go out.
const NOTIFY_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

pub(super) async fn call(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    match name {
        "Notify" => {
            require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
            let action = arguments.get("action").and_then(Value::as_str).map(str::trim).unwrap_or("");
            if !ACTIONS.contains(&action) {
                anyhow::bail!("Notify: unknown action {action:?}; use {}", ACTIONS.join(", "));
            }
            let body = body_of(action, arguments);
            let url = format!("{}/agentmux/notify", cx.local_url.trim_end_matches('/'));
            let reply = crate::srv_http::srv_post_json_within(cx.client, &url, cx.auth_key, &body, "Notify send", Some(NOTIFY_WAIT)).await?;
            Ok(serde_json::to_string_pretty(&reply).unwrap_or_default())
        }
        _ => Err(not_in_family()),
    }
}

/// What srv is sent: the action and the note. Nothing in it says who sends: srv reads that from the agent's token.
fn body_of(action: &str, arguments: &Value) -> Value {
    let mut body = json!({ "action": action });
    for key in ["title", "body", "priority", "thread"] {
        if let Some(v) = arguments.get(key).filter(|v| v.is_string()) {
            body[key] = v.clone();
        }
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_schema_lists_exactly_the_actions() {
        let schema: Value = serde_json::from_str(crate::tool_schemas::NOTIFY_TOOL).unwrap();
        let listed: Vec<&str> = schema["inputSchema"]["properties"]["action"]["enum"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
        assert_eq!(listed, ACTIONS);
    }

    #[test]
    fn the_call_waits_longer_than_srvs_budget_for_both_cloud_calls() {
        // srv's budget is 18 s (push_notify::TOTAL_BUDGET); the client's default of 10 s would cut a cold-cache send short.
        assert!(NOTIFY_WAIT > std::time::Duration::from_secs(18));
    }

    #[test]
    fn the_body_carries_the_note_and_never_a_sender() {
        let body = body_of("send", &json!({ "action": "send", "title": "t", "body": "b", "priority": "urgent", "thread": "x", "agent_id": "someone", "from": "operator" }));
        assert_eq!(body, json!({ "action": "send", "title": "t", "body": "b", "priority": "urgent", "thread": "x" }));
    }

    #[test]
    fn a_title_that_is_not_text_is_left_out_for_srv_to_refuse() {
        assert_eq!(body_of("send", &json!({ "title": 5 })), json!({ "action": "send" }));
    }
}
