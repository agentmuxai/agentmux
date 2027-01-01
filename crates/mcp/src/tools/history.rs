// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Conversation history search and transcripts. Not advertised: `Agents`
//! (agents_tool.rs) calls these by their old names.

use super::*;

pub(super) async fn call(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    match name {
        "SearchHistory" => run_search_history(arguments, cx).await,
        "GetAgentTranscript" => run_get_agent_transcript(arguments, cx).await,
        "ListConversations" => run_list_conversations(arguments, cx).await,
        _ => Err(not_in_family()),
    }
}

async fn run_search_history(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, client, .. } = *cx;
    // Whose history to read. An `agent` argument names another agent (the
    // server allows it for that agent's seat lead or the super seat). With
    // none, the server reads the caller's own row. The caller's slug is not
    // sent as `agent`: a slug is not unique, so resolving it can miss the
    // caller or name someone else. It goes out as `actor`, which the server
    // counts and does not search by. A process without one omits both.
    let requested = arguments.get("agent").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty());
    let actor = std::env::var("AGENTMUX_AGENT_ID").unwrap_or_default();
    let query = arguments
        .get("query")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let tool = arguments.get("tool").and_then(|v| v.as_str());
    if query.trim().is_empty() && tool.is_none() {
        anyhow::bail!(
            "query must be non-empty unless `tool` is given (an empty query with no \
             tool filter would match everything and return a truncated firehose)"
        );
    }

    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!(
            "AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. \
             Is this agent pane opened via AgentMux?"
        );
    }

    let url = format!(
        "{}/agentmux/reactive/history/search",
        local_url.trim_end_matches('/')
    );
    let mut query_params: Vec<(&str, String)> = vec![("query", query)];
    if let Some(name) = requested {
        query_params.push(("agent", name.to_string()));
    }
    if !actor.trim().is_empty() {
        query_params.push(("actor", actor.trim().to_string()));
    }
    if let Some(t) = tool {
        query_params.push(("tool", t.to_string()));
    }
    if let Some(r) = arguments.get("role").and_then(|v| v.as_str()) {
        query_params.push(("role", r.to_string()));
    }
    for (key, arg) in [
        ("since", "since"),
        ("until", "until"),
        ("max_sessions", "max_sessions"),
        ("limit", "limit"),
    ] {
        if let Some(n) = arguments.get(arg).and_then(|v| v.as_i64()) {
            query_params.push((key, n.to_string()));
        }
    }
    if arguments.get("include_inferred").and_then(|v| v.as_bool()) == Some(true) {
        query_params.push(("include_inferred", "true".to_string()));
    }

    let body = srv_get_json(client, &url, auth_key, &query_params, "history search").await?;
    Ok(serde_json::to_string_pretty(&body).unwrap_or_else(|_| body.to_string()))
}

async fn run_get_agent_transcript(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, .. } = *cx;
    let agent = arguments
        .get("agent")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: agent"))?;
    let max_lines = arguments.get("max_lines").and_then(|v| v.as_u64());

    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!(
            "AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. \
             Is this agent pane opened via AgentMux?"
        );
    }

    let max_lines = max_lines.map(|n| n.to_string());
    let mut query = vec![("agent", agent)];
    if let Some(n) = max_lines.as_deref() {
        query.push(("max_lines", n));
    }
    let result = cx.get_json("/agentmux/reactive/transcript", &query, "transcript fetch").await?;

    Ok(serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string()))
}

async fn run_list_conversations(_arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, .. } = *cx;
    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!(
            "AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. \
             Is this agent pane opened via AgentMux?"
        );
    }

    let result = cx.get_json("/api/v1/muxspect/conversations", &[], "conversations fetch").await?;

    Ok(serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string()))
}

#[cfg(test)]
mod call_tests;
