// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Reading one stream-json transcript line for the rows it holds: a tool call, a thinking block or a turn's end.

use serde_json::Value;

use super::scrub;
use crate::backend::rpc_types::AuditCost;

/// A line longer than this is not read: it is a big tool result, and holds no row.
const LINE_MAX: usize = 2 * 1024 * 1024;

/// What one line of the transcript says happened.
#[derive(Debug, Clone, PartialEq)]
pub struct Parsed {
    pub kind: &'static str,
    pub summary: String,
    pub tool: Option<String>,
    pub outcome: Option<String>,
    pub ms: Option<u64>,
    /// What the turn used. Its dollars are left out: the line has only the session's (`session_usd`).
    pub cost: Option<AuditCost>,
    /// The session's total so far, which a turn's end carries.
    pub session_usd: Option<f64>,
    /// The session that total is of.
    pub session: Option<String>,
}

fn row(kind: &'static str, summary: String) -> Parsed {
    Parsed { kind, summary, tool: None, outcome: None, ms: None, cost: None, session_usd: None, session: None }
}

/// The rows in `line`, none for most lines. A cheap test first: nearly every line is a message or a tool result.
pub fn parse(line: &str) -> Vec<Parsed> {
    let maybe_call = line.contains("\"tool_use\"") || line.contains("\"thinking\"");
    let maybe_end = line.contains("\"type\":\"result\"") || line.contains("\"type\": \"result\"");
    if line.len() > LINE_MAX || !(maybe_call || maybe_end) {
        return Vec::new();
    }
    let Ok(value) = serde_json::from_str::<Value>(line) else { return Vec::new() };
    match value.get("type").and_then(Value::as_str) {
        Some("assistant") => calls_in(&value),
        Some("result") => vec![turn_end(&value)],
        _ => Vec::new(),
    }
}

fn calls_in(line: &Value) -> Vec<Parsed> {
    let Some(blocks) = line.pointer("/message/content").and_then(Value::as_array) else { return Vec::new() };
    blocks
        .iter()
        .filter_map(|block| match block.get("type").and_then(Value::as_str) {
            Some("tool_use") => {
                let name = block.get("name").and_then(Value::as_str).filter(|n| !n.is_empty())?;
                let input = block.get("input").unwrap_or(&Value::Null);
                Some(Parsed { tool: Some(name.to_string()), ..row("tool", scrub::summarize(name, input)) })
            }
            // A marker only: the thought's text is never kept.
            Some("thinking") | Some("redacted_thinking") => Some(row("thought", "thinking".to_string())),
            _ => None,
        })
        .collect()
}

fn turn_end(line: &Value) -> Parsed {
    let subtype = line.get("subtype").and_then(Value::as_str).unwrap_or("success");
    let failed = line.get("is_error").and_then(Value::as_bool).unwrap_or(false) || subtype.starts_with("error");
    let outcome = if failed { if subtype == "success" { "error" } else { subtype } } else { "success" };
    let ms = line.get("duration_ms").and_then(Value::as_u64);
    let secs = ms.map(|m| format!(" in {:.1} s", m as f64 / 1000.0)).unwrap_or_default();
    // The turn's sum, read as the ledger reads a call; a shape it does not know is no cost, not a zero one.
    let cost = crate::backend::usage_of::turn_total(line).map(|b| AuditCost {
        input: b.uncached_input + b.cache_write(),
        cache_read: b.cache_read,
        output: b.output + b.reasoning,
        cache_write: Some(b.cache_write()),
        usd: None,
        usd_missing: None,
        basis: "measured".to_string(),
    });
    let session_usd = line.get("total_cost_usd").and_then(Value::as_f64);
    let session = line.get("session_id").and_then(Value::as_str).map(str::to_string);
    Parsed { outcome: Some(outcome.to_string()), ms, cost, session_usd, session, ..row("turn", format!("turn ended ({outcome}){secs}")) }
}
