// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Presets. Not advertised: `Identity` (identity_tool.rs) calls these by
//! their old names.

use super::*;

pub(super) async fn call(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, .. } = *cx;
    match name {
        "PresetList" => {
            require_agent_env(local_url, auth_key, block_id)?;
            let result = cx.get_json("/api/v1/agent/preset/list", &[], "preset/list").await?;
            Ok(serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string()))
        }
        "PresetGet" => {
            require_agent_env(local_url, auth_key, block_id)?;
            let agent_id = agent_slug()?;
            // id/name are both optional; with neither set the server returns the
            // agent's own bound preset ("self"), resolved from agent_id.
            let mut query: Vec<(&str, &str)> = vec![("agent_id", agent_id.as_str())];
            if let Some(pid) = arguments.get("id").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                query.push(("id", pid));
            }
            if let Some(pname) = arguments.get("name").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                query.push(("name", pname));
            }
            let result = cx.get_json("/api/v1/agent/preset/get", &query, "preset/get").await?;
            Ok(serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string()))
        }
        _ => Err(not_in_family()),
    }
}
