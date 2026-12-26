// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Supervisor: an agent reads and sets the Supervisor for itself and for the agents it leads
//! (`SPEC_SWARM_SUPERVISOR_EVERY_HARNESS_AND_MUXAPI_2026_12_13.md` section 6). srv decides who is asking from this call's
//! token and who may do what; this only carries the call.

use super::*;

const ACTIONS: &[&str] = &["status", "set_mode", "decisions", "mute", "limits", "health", "initiatives", "initiative_add", "initiative_set"];

/// The fields a call may carry; nothing else is sent, and none of them says who is asking.
const FIELDS: &[&str] = &["agent", "mode", "minutes", "reason", "limit", "since_ms", "continuations", "daily", "clear", "id", "name", "aim", "signs", "until_ms", "state"];

pub(super) async fn call(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    match name {
        "Supervisor" => {
            require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
            let action = arguments.get("action").and_then(Value::as_str).map(str::trim).unwrap_or("");
            if !ACTIONS.contains(&action) {
                anyhow::bail!("Supervisor: unknown action {action:?}; use {}", ACTIONS.join(", "));
            }
            let url = format!("{}/api/v1/agent/supervisor", cx.local_url.trim_end_matches('/'));
            let reply = crate::srv_http::srv_post_json(cx.client, &url, cx.auth_key, &body_of(action, arguments), &format!("Supervisor {action}")).await?;
            Ok(serde_json::to_string_pretty(&reply).unwrap_or_default())
        }
        _ => Err(not_in_family()),
    }
}

/// What srv is sent: the action and the fields the call names.
fn body_of(action: &str, arguments: &Value) -> Value {
    let mut body = json!({ "action": action });
    for key in FIELDS {
        if let Some(v) = arguments.get(*key).filter(|v| !v.is_null()) {
            body[*key] = v.clone();
        }
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_schema_lists_exactly_the_actions() {
        let schema: Value = serde_json::from_str(crate::tool_schemas::SUPERVISOR_TOOL).unwrap();
        let listed: Vec<&str> = schema["inputSchema"]["properties"]["action"]["enum"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
        assert_eq!(listed, ACTIONS);
    }

    #[test]
    fn every_field_sent_is_one_the_schema_has() {
        let schema: Value = serde_json::from_str(crate::tool_schemas::SUPERVISOR_TOOL).unwrap();
        let props = schema["inputSchema"]["properties"].as_object().unwrap();
        for field in FIELDS {
            assert!(props.contains_key(*field), "{field}");
        }
        assert_eq!(props.len(), FIELDS.len() + 1, "the schema's fields are the action and these");
    }

    #[test]
    fn the_body_carries_the_fields_and_never_a_sender() {
        let body = body_of("mute", &json!({ "action": "mute", "agent": "worker", "minutes": 30, "reason": "building", "from": "operator", "agent_id": "boss", "rank": "person", "extra": null }));
        assert_eq!(body, json!({ "action": "mute", "agent": "worker", "minutes": 30, "reason": "building" }));
    }

    #[test]
    fn a_null_field_is_left_out() {
        assert_eq!(body_of("status", &json!({ "agent": null, "limit": null })), json!({ "action": "status" }));
    }
}
