// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Personal Memory.

use super::*;

pub(super) async fn call(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    match name {
        "MemoryList" => run_memory_list(arguments, cx).await,
        "MemoryRead" => run_memory_read(arguments, cx).await,
        "MemoryWrite" => run_memory_write(arguments, cx).await,
        "MemoryHistory" => run_memory_history(arguments, cx).await,
        "MemoryHistorySearch" => run_memory_history_search(arguments, cx).await,
        "MemoryDreamAll" => run_memory_dream_all(cx).await,
        "MemoryScore" => run_memory_score(cx).await,
        "MemoryDiff" => run_memory_diff(arguments, cx).await,
        "MemoryRevert" => run_memory_revert(arguments, cx).await,
        _ => Err(not_in_family()),
    }
}

async fn run_memory_list(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let agent_id = agent_slug()?;
    let query = arguments.get("query").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
    let changed_since = arguments
        .get("changed_since")
        .or_else(|| arguments.get("since"))
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().filter(|f| f.is_finite()).map(|f| f as i64)))
        .map(|n| n.to_string());
    let mut params: Vec<(&str, &str)> = vec![("agent_id", agent_id.as_str())];
    if let Some(q) = query {
        params.push(("query", q));
    }
    if let Some(s) = &changed_since {
        params.push(("changed_since", s.as_str()));
    }
    let result = cx.get_json("/api/v1/agent/memory/list", &params, "memory/list").await?;
    Ok(serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string()))
}

async fn run_memory_read(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, .. } = *cx;
    let filename = arguments
        .get("filename")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: filename"))?;
    require_agent_env(local_url, auth_key, block_id)?;
    let agent_id = agent_slug()?;
    let result = cx.get_json("/api/v1/agent/memory/read", &[("agent_id", agent_id.as_str()), ("filename", filename)], "memory/read").await?;
    // Surface the file content directly when present; fall back to the raw body.
    Ok(result
        .get("content")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| {
            serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string())
        }))
}

async fn run_memory_write(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, .. } = *cx;
    let filename = arguments
        .get("filename")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: filename"))?;
    let content = arguments
        .get("content")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: content"))?;
    require_agent_env(local_url, auth_key, block_id)?;
    let agent_id = agent_slug()?;
    let mut body = json!({
        "agent_id": agent_id,
        "filename": filename,
        "content": content,
    });
    // Pass provenance through verbatim when the caller supplied it —
    // advisory metadata for the version history, see
    // SPEC_MEMORY_VERSION_CONTROL_AND_ARMORY_AUDIT_2026_08_19.md §4.1.
    if let Some(provenance) = arguments.get("provenance") {
        body["provenance"] = provenance.clone();
    }
    cx.post("/api/v1/agent/memory/write", &body, "memory/write").await?;
    Ok(format!("Wrote memory file \"{filename}\""))
}

async fn run_memory_history(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, .. } = *cx;
    let filename = arguments
        .get("filename")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: filename"))?;
    require_agent_env(local_url, auth_key, block_id)?;
    let agent_id = agent_slug()?;
    let result = cx.get_json("/api/v1/agent/memory/history", &[("agent_id", agent_id.as_str()), ("filename", filename)], "memory/history").await?;
    Ok(serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string()))
}

async fn run_memory_history_search(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, .. } = *cx;
    let query = arguments
        .get("query")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: query"))?;
    let kind = arguments.get("kind").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
    let topic = arguments.get("topic").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
    let limit = arguments.get("limit").and_then(|v| v.as_i64()).filter(|n| *n > 0).map(|n| n.to_string());
    require_agent_env(local_url, auth_key, block_id)?;
    let agent_id = agent_slug()?;
    let mut params: Vec<(&str, &str)> = vec![("agent_id", agent_id.as_str()), ("query", query)];
    if let Some(k) = kind {
        params.push(("kind", k));
    }
    if let Some(t) = topic {
        params.push(("topic", t));
    }
    if let Some(l) = &limit {
        params.push(("limit", l.as_str()));
    }
    let result = cx.get_json("/api/v1/agent/memory/history/search", &params, "memory/history/search").await?;
    Ok(serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string()))
}

/// The caller's own memory score and what takes from it.
async fn run_memory_score(cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let agent_id = agent_slug()?;
    let result = cx.get_json("/api/v1/agent/memory/score", &[("agent_id", agent_id.as_str())], "memory/score").await?;
    Ok(serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string()))
}

/// Start a Dreams pass for every agent with something new.
async fn run_memory_dream_all(cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let body = json!({ "agent_id": agent_slug()? });
    let result = cx.post_json("/api/v1/agent/memory/dream-all", &body, "memory/dream-all").await?;
    Ok(serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string()))
}

async fn run_memory_diff(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, .. } = *cx;
    let from_version_id = arguments
        .get("from_version_id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: from_version_id"))?;
    let to_version_id = arguments
        .get("to_version_id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: to_version_id"))?;
    require_agent_env(local_url, auth_key, block_id)?;
    let agent_id = agent_slug()?;
    let result = cx.get_json("/api/v1/agent/memory/diff", &[("agent_id", agent_id.as_str()), ("from_version_id", from_version_id), ("to_version_id", to_version_id)], "memory/diff").await?;
    Ok(result
        .get("diff")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| {
            serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string())
        }))
}

async fn run_memory_revert(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, .. } = *cx;
    let filename = arguments
        .get("filename")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: filename"))?;
    let target_version_id = arguments
        .get("target_version_id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: target_version_id"))?;
    require_agent_env(local_url, auth_key, block_id)?;
    let agent_id = agent_slug()?;
    let body = json!({
        "agent_id": agent_id,
        "filename": filename,
        "target_version_id": target_version_id,
    });
    cx.post("/api/v1/agent/memory/revert", &body, "memory/revert").await?;
    Ok(format!("Reverted \"{filename}\" to version {target_version_id}"))
}

#[cfg(test)]
mod call_tests;
