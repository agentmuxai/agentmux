// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! MoveIn: the Move in MuxAPI actions (docs/specs/SPEC_MOVE_IN_MIGRATION_2026_12_11.md §15). One route on
//! the host that holds the histories (`POST /api/v1/agent/move-in`) carries out each action with the same
//! code the panel calls, so a native or container agent asks the host and the person approves where the
//! panel would. There is no host argument: a container agent can only ask the host it is attached to.

use super::*;

pub(super) const ACTIONS: &[&str] = &["inventory", "plan", "run", "status", "undo"];

/// Two approval cards (import/create, then the dreaming cost) and the import of a large history can take a while.
pub(super) const WAIT: std::time::Duration = std::time::Duration::from_secs(900);

const FIELDS: &[(&str, &str)] = &[
    ("plan_id", "planId"),
    ("tools", "tools"),
    ("extra_folders", "extraFolders"),
    ("exclusions", "exclusions"),
    ("model", "model"),
    ("domain_edits", "domainEdits"),
    ("team_edits", "teamEdits"),
    ("dream", "dream"),
    ("keep_agents", "keepAgents"),
    ("user_instruction", "userInstruction"),
    ("reason", "reason"),
];

/// The action route's JSON body: the action, the fields the tool documents, and this agent's block id so
/// the host can show the person the approval card in the agent's own pane.
pub(super) fn body_of(arguments: &Value, block_id: &str) -> Result<Value> {
    let action = arguments.get("action").and_then(Value::as_str).unwrap_or("").trim();
    if action.is_empty() {
        anyhow::bail!("MoveIn: missing required parameter: action (one of {})", ACTIONS.join(", "));
    }
    if !ACTIONS.contains(&action) {
        anyhow::bail!("MoveIn: unknown action {action:?}: use one of {}", ACTIONS.join(", "));
    }
    let mut map = serde_json::Map::new();
    map.insert("action".to_string(), json!(action));
    map.insert("blockId".to_string(), json!(block_id));
    for (ours, theirs) in FIELDS {
        if let Some(v) = arguments.get(*ours) {
            if !v.is_null() {
                map.insert((*theirs).to_string(), v.clone());
            }
        }
    }
    Ok(Value::Object(map))
}

pub(super) async fn call(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    match name {
        "MoveIn" => {
            let body = body_of(arguments, cx.block_id)?;
            let url = format!("{}/api/v1/agent/move-in", cx.local_url.trim_end_matches('/'));
            let answer = crate::srv_http::srv_post_json_within(
                cx.client,
                &url,
                cx.auth_key,
                &body,
                "MoveIn",
                Some(WAIT),
            )
            .await?;
            Ok(serde_json::to_string_pretty(&answer)?)
        }
        _ => Err(not_in_family()),
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_stub::{stub_srv, Fixture};
    use super::*;

    #[test]
    fn every_action_is_in_the_schema() {
        let schema: Value = serde_json::from_str(crate::tool_schemas::MOVE_IN_TOOL).unwrap();
        let listed: Vec<&str> = schema["inputSchema"]["properties"]["action"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(listed, ACTIONS);
    }

    #[test]
    fn the_body_carries_the_action_the_agent_choices_and_its_pane() {
        let body = body_of(
            &json!({
                "action": "run",
                "plan_id": "p1",
                "dream": true,
                "user_instruction": "move my history in",
                "reason": "folding old sessions",
                "agent_id": "someone",
                "host": "other"
            }),
            "blk",
        )
        .unwrap();
        assert_eq!(
            body,
            json!({
                "action": "run",
                "blockId": "blk",
                "planId": "p1",
                "dream": true,
                "userInstruction": "move my history in",
                "reason": "folding old sessions"
            })
        );
    }

    #[test]
    fn an_unknown_or_missing_action_is_refused_before_calling_srv() {
        assert!(body_of(&json!({}), "blk").unwrap_err().to_string().contains("missing required parameter"));
        assert!(body_of(&json!({ "action": "delete" }), "blk").unwrap_err().to_string().contains("unknown action"));
    }

    #[tokio::test]
    async fn an_action_calls_the_host_route_from_a_container_context() {
        let srv = stub_srv("200 OK", json!({ "ok": true, "action": "status", "approvals": [] }));
        let fixture = Fixture::new(&srv);
        let answer = call("MoveIn", &json!({ "action": "status", "plan_id": "p1" }), &fixture.cx()).await.unwrap();
        assert!(answer.contains("\"ok\": true"), "{answer}");
        let seen = srv.seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, "/api/v1/agent/move-in");
        assert_eq!(seen[0].1["action"], "status");
        assert_eq!(seen[0].1["planId"], "p1");
        assert_eq!(seen[0].1["blockId"], "blk");
    }
}
