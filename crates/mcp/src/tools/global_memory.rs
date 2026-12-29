// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Global Memory.

use super::*;

pub(super) async fn call(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    match name {
        "GlobalMemoryList" => run_global_memory_list(arguments, cx).await,
        "GlobalMemoryRead" => run_global_memory_read(arguments, cx).await,
        "GlobalMemoryWrite" => run_global_memory_write(arguments, cx).await,
        "GlobalMemoryReach" => run_global_memory_reach(arguments, cx).await,
        "GlobalMemoryRemove" => run_global_memory_remove(arguments, cx).await,
        "GlobalMemoryHistory" => run_global_memory_history(arguments, cx).await,
        "GlobalMemoryDiff" => run_global_memory_diff(arguments, cx).await,
        "GlobalMemoryRevert" => run_global_memory_revert(arguments, cx).await,
        _ => Err(not_in_family()),
    }
}

/// Entries in a list answer past which the agent is told how to narrow it: listing everything costs it the whole index.
const LONG_LIST: usize = 20;

async fn run_global_memory_list(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let query = arguments.get("query").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
    let changed_since = arguments
        .get("changed_since")
        .or_else(|| arguments.get("since"))
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().filter(|f| f.is_finite()).map(|f| f as i64)))
        .map(|n| n.to_string());
    let limit = arguments.get("limit").and_then(|v| {
        v.as_u64()
            .or_else(|| v.as_f64().filter(|f| f.is_finite() && *f >= 0.0).map(|f| f as u64))
            .map(|n| n.to_string())
    });
    let include_arg: String = arguments
        .get("include")
        .and_then(|v| v.as_array())
        .map(|items| items.iter().filter_map(|v| v.as_str()).filter(|s| matches!(*s, "removed" | "sync")).collect::<Vec<_>>().join(","))
        .unwrap_or_default();
    let mut params: Vec<(&str, &str)> = Vec::new();
    if let Some(q) = query {
        params.push(("query", q));
    }
    if let Some(s) = &changed_since {
        params.push(("changed_since", s.as_str()));
    }
    if let Some(l) = &limit {
        params.push(("limit", l.as_str()));
    }
    if !include_arg.is_empty() {
        params.push(("include", include_arg.as_str()));
    }
    let result = cx.get_json("/api/v1/agent/globalmemory/list", &params, "globalmemory/list").await?;
    let text = serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string());
    Ok(match result.get("entries").and_then(|v| v.as_array()) {
        Some(entries) if entries.len() > LONG_LIST => format!("{text}\n{} entries; narrow with query or changed_since to see fewer.", entries.len()),
        _ => text,
    })
}

async fn run_global_memory_read(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, .. } = *cx;
    let id = arguments
        .get("id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: id"))?;
    require_agent_env(local_url, auth_key, block_id)?;
    let result = cx.get_json("/api/v1/agent/globalmemory/read", &[("id", id)], "globalmemory/read").await?;
    Ok(result
        .get("content")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| {
            serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string())
        }))
}

async fn run_global_memory_write(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, .. } = *cx;
    let name = arguments
        .get("name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: name"))?;
    let content = arguments
        .get("content")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: content"))?;
    require_agent_env(local_url, auth_key, block_id)?;
    let agent_id = agent_slug()?;
    let mut body = json!({
        "agent_id": agent_id,
        "name": name,
        "content": content,
    });
    if let Some(id) = arguments.get("id").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        body["id"] = json!(id);
    }
    if let Some(reach) = arguments.get("reach").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        body["reach"] = json!(stored_reach(reach));
    }
    // Pass provenance through verbatim when the caller supplied it —
    // same advisory-metadata pattern as MemoryWrite above.
    if let Some(provenance) = arguments.get("provenance") {
        body["provenance"] = provenance.clone();
    }
    let result = cx.post_json("/api/v1/agent/globalmemory/write", &body, "globalmemory/write").await?;
    let id = result.get("id").and_then(|v| v.as_str()).unwrap_or("?");
    // An entry kept to this machine goes to no other, so there is nothing to say of them.
    let note = if body["reach"] == "machine" { String::new() } else { not_in_step_note(&result) };
    Ok(format!("Wrote Global Memory entry \"{name}\" (id: {id}){note}"))
}

/// What srv said of the machines the last sync did not bring up to date (`peers_not_in_step`), as
/// lines for the writer, so it does not report the entry as shared with every machine. Empty when
/// srv named none.
fn not_in_step_note(result: &Value) -> String {
    let Some(peers) = result.get("peers_not_in_step").and_then(|v| v.as_object()).filter(|p| !p.is_empty()) else {
        return String::new();
    };
    let mut note = "\nThese machines were not in step at the last sync, so they may not get this entry:".to_string();
    for (host, peer) in peers {
        let why = match peer.get("error").and_then(|v| v.as_str()) {
            Some(error) => error.to_string(),
            None => {
                let kept = peer.get("not_applied").and_then(|v| v.as_object());
                let mut reasons: Vec<&str> = kept.into_iter().flatten().filter_map(|(_, why)| why.as_str()).collect();
                reasons.sort_unstable();
                reasons.dedup();
                let n = kept.map_or(0, |k| k.len());
                format!("kept {n} {} back ({})", if n == 1 { "entry" } else { "entries" }, reasons.join(", "))
            }
        };
        note.push_str(&format!("\n- {host}: {why}"));
    }
    note
}

/// `network` is the name agents are told; `fleet` is the stored scope that every release sends and expects.
fn stored_reach(reach: &str) -> &str {
    if reach == "network" {
        "fleet"
    } else {
        reach
    }
}

async fn run_global_memory_reach(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, .. } = *cx;
    let id = arguments
        .get("id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: id"))?;
    let reach = arguments
        .get("reach")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(stored_reach)
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: reach (\"network\" or \"machine\")"))?;
    require_agent_env(local_url, auth_key, block_id)?;
    let agent_id = agent_slug()?;
    let body = json!({ "id": id, "reach": reach, "agent_id": agent_id });
    cx.post("/api/v1/agent/globalmemory/reach", &body, "globalmemory/reach").await?;
    Ok(match reach {
        "fleet" => format!("Global Memory entry {id} now goes to every proven host on the network; the newest write wins."),
        _ => format!("Global Memory entry {id} now stays on this machine; a copy another machine sends is skipped."),
    })
}

async fn run_global_memory_remove(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, .. } = *cx;
    let id = arguments
        .get("id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: id"))?;
    require_agent_env(local_url, auth_key, block_id)?;
    let agent_id = agent_slug()?;
    let body = json!({ "id": id, "agent_id": agent_id });
    cx.post("/api/v1/agent/globalmemory/remove", &body, "globalmemory/remove").await?;
    Ok(format!("Removed Global Memory entry {id}. It is kept in history: list shows it under removed, and revert restores it."))
}

async fn run_global_memory_history(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, .. } = *cx;
    let id = arguments
        .get("id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: id"))?;
    require_agent_env(local_url, auth_key, block_id)?;
    let result = cx.get_json("/api/v1/agent/globalmemory/history", &[("id", id)], "globalmemory/history").await?;
    Ok(serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string()))
}

async fn run_global_memory_diff(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, .. } = *cx;
    let id = arguments
        .get("id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: id"))?;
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
    let result = cx.get_json("/api/v1/agent/globalmemory/diff", &[("id", id), ("from_version_id", from_version_id), ("to_version_id", to_version_id)], "globalmemory/diff").await?;
    Ok(result
        .get("diff")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| {
            serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string())
        }))
}

async fn run_global_memory_revert(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, .. } = *cx;
    let id = arguments
        .get("id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: id"))?;
    let version_id = arguments
        .get("version_id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: version_id"))?;
    require_agent_env(local_url, auth_key, block_id)?;
    let agent_id = agent_slug()?;
    let body = json!({
        "agent_id": agent_id,
        "id": id,
        "version_id": version_id,
    });
    cx.post("/api/v1/agent/globalmemory/revert", &body, "globalmemory/revert").await?;
    Ok(format!("Reverted Global Memory entry {id} to version {version_id}"))
}

#[cfg(test)]
mod call_tests;
