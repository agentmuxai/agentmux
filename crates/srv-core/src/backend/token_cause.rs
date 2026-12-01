// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What made an agent's next call, for the per-task token ledger
//! (`docs/specs/SPEC_TOKEN_ANALYSIS_PER_KANBAN_TASK_2026_11_22.md` section 4.6): the kind of the event before the call
//! in the same transcript, from a fixed set. Counts only: the set holds no text, path or value.
//!
//! - `user`, `broadcast`, `agent`, `service`, `schedule`, `task`, `supervisor`, `system`: the message the call
//!   answers, by the origin srv stamped on it (`amx.origin.kind`, `message_origin.rs`). Never read from the text.
//! - `tool:<name>`: the call follows a tool's result; the name is the tool's (`Read`, `Bash`, `Tasks`), found from
//!   the `tool_use` the result answers. `tool` when that call is not known (it was before srv started counting).
//! - `rebuilt`: after a compaction boundary, until a message with a fresh origin: the calls that rebuild the context.
//! - `subagent` is the ledger's own: a subagent's calls follow the parent's stream and never change this state.
//! - empty: nothing seen yet (srv started, or the zone is new).
//!
//! The same state counts two waste signals, as counts (`take_waste`): a read-only tool called again with the same
//! target, and a compaction. A target is kept as a hash only, in memory, and dropped when the file is edited or the
//! context is compacted (a read after either is not a repeat).
//!
//! The state is in memory: after a restart the first call of a zone is empty until the next event.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};

use serde_json::Value;

/// How many tool calls whose result has not come are remembered.
const USES: usize = 64;
/// A line this long is a tool's big result, or nothing a message would be.
const LINE_MAX: usize = 2 * 1024 * 1024;
/// How many reads are remembered, to tell a repeat from a first read.
const SEEN: usize = 512;
/// The tools whose repeat on the same target is a waste signal: they only read.
const READS: [&str; 5] = ["Read", "Grep", "Glob", "WebFetch", "NotebookRead"];
/// The tools that change what a read of the same target returns.
const WRITES: [&str; 4] = ["Edit", "Write", "MultiEdit", "NotebookEdit"];
/// The origins a message is stamped with (`TriggerKind`, snake case).
const ORIGINS: [&str; 8] = ["user", "broadcast", "agent", "service", "schedule", "task", "supervisor", "system"];

/// Whether `line` can change the state: a substring test, so most lines cost nothing.
pub fn wants(line: &str) -> bool {
    line.contains("\"type\":\"user\"") || line.contains("compact_boundary") || line.contains("\"tool_use\"")
}

#[derive(Default)]
pub struct CauseState {
    cause: String,
    rebuilt: bool,
    /// The `tool_use` ids of the main agent's calls, with the tools' names, oldest first.
    uses: Vec<(String, String)>,
    /// `(hash of the tool's target, hash of the call)` of the reads made, so an identical call is told from a new one.
    seen: HashSet<(u64, u64)>,
    repeats: u64,
    compactions: u64,
    /// A compaction's boundary line came and its summary line, which is the same compaction, has not.
    summary_due: bool,
}

impl CauseState {
    /// The cause of a call made now.
    pub fn cause(&self) -> &str {
        &self.cause
    }

    /// The waste counted since the last call to this: `(repeated reads, compactions)`.
    pub fn take_waste(&mut self) -> (u64, u64) {
        (std::mem::take(&mut self.repeats), std::mem::take(&mut self.compactions))
    }

    /// Take in one line of the zone, in order.
    pub fn see(&mut self, line: &str) {
        if line.len() > LINE_MAX {
            // Only a tool's answer is this big.
            if line.contains("\"type\":\"user\"") {
                self.after_tool("tool".to_string());
            }
            return;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else { return };
        // A subagent's own events are not what the parent's next call answers.
        if v.get("parent_tool_use_id").is_some_and(|p| !p.is_null()) || v.get("isSidechain").and_then(Value::as_bool) == Some(true) {
            return;
        }
        let compaction_line = v.get("subtype").and_then(Value::as_str) == Some("compact_boundary") || v.get("isCompactSummary").and_then(Value::as_bool) == Some(true);
        if !compaction_line {
            self.summary_due = false;
        }
        match v.get("type").and_then(Value::as_str) {
            Some("assistant") => self.note_uses(&v),
            Some("user") => self.user(&v),
            Some("system") if v.get("subtype").and_then(Value::as_str) == Some("compact_boundary") => self.compacted(true),
            _ => {}
        }
    }

    fn note_uses(&mut self, v: &Value) {
        let Some(blocks) = v.pointer("/message/content").and_then(Value::as_array) else { return };
        for block in blocks.iter().filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_use")) {
            let (Some(id), Some(name)) = (block.get("id").and_then(Value::as_str), block.get("name").and_then(Value::as_str)) else { continue };
            let short = short_name(name).unwrap_or_default();
            // A record seen again (a replay) is the same tool call: it does not repeat a read.
            if !self.uses.iter().any(|(i, _)| i == id) {
                self.note_target(&short, block.get("input"));
            }
            self.uses.retain(|(i, _)| i != id);
            self.uses.push((id.to_string(), short));
            if self.uses.len() > USES {
                self.uses.remove(0);
            }
        }
    }

    /// A compaction: the calls after it rebuild the context, and what was read before is read again for good reason.
    fn compacted(&mut self, boundary: bool) {
        // The boundary and the summary that follows it are one compaction; a summary alone (a harness that writes no
        // boundary) is one too.
        if boundary || !self.summary_due {
            self.compactions += 1;
        }
        self.summary_due = boundary;
        self.rebuilt = true;
        self.cause = "rebuilt".to_string();
        self.seen.clear();
    }

    /// A read-only tool called again with the target and range it was called with is a repeat; an edit of a target
    /// makes the next read of it a new one.
    fn note_target(&mut self, tool: &str, input: Option<&Value>) {
        let reads = READS.contains(&tool);
        if !reads && !WRITES.contains(&tool) {
            return;
        }
        let Some(input) = input.and_then(Value::as_object) else { return };
        let Some((target_key, target)) = ["file_path", "path", "notebook_path", "url", "pattern"].iter().find_map(|k| Some((*k, input.get(*k)?.as_str()?))) else { return };
        let hash = |parts: &[&str]| {
            let mut h = DefaultHasher::new();
            parts.iter().for_each(|p| p.hash(&mut h));
            h.finish()
        };
        let whole = hash(&[target]);
        if !reads {
            self.seen.retain(|(t, _)| *t != whole);
            return;
        }
        // Everything but the target (the range, a search's pattern) is part of the call: reading another part of a file is not a repeat.
        let rest = input.iter().filter(|(k, _)| k.as_str() != target_key).map(|(k, v)| format!("{k}={v}")).collect::<std::collections::BTreeSet<_>>();
        let call = hash(&[tool, target, &rest.into_iter().collect::<Vec<_>>().join("&")]);
        if !self.seen.insert((whole, call)) {
            self.repeats += 1;
        }
        if self.seen.len() > SEEN {
            self.seen.clear();
        }
    }

    fn user(&mut self, v: &Value) {
        let content = v.pointer("/message/content").and_then(Value::as_array);
        let result = content.and_then(|c| c.iter().find(|b| b.get("type").and_then(Value::as_str) == Some("tool_result")));
        if let Some(result) = result {
            let name = result.get("tool_use_id").and_then(Value::as_str).and_then(|id| self.uses.iter().find(|(i, _)| i == id)).map(|(_, n)| n.clone());
            self.after_tool(name.filter(|n| !n.is_empty()).map_or_else(|| "tool".to_string(), |n| format!("tool:{n}")));
            return;
        }
        // The summary a compaction leaves is the context being rebuilt, not a fresh message.
        if v.get("isCompactSummary").and_then(Value::as_bool) == Some(true) {
            self.compacted(false);
            return;
        }
        let origin = v.pointer("/amx/origin/kind").and_then(Value::as_str).filter(|k| ORIGINS.contains(k));
        self.rebuilt = false;
        self.cause = origin.unwrap_or_default().to_string();
    }

    /// A tool's answer: the calls after a compaction stay `rebuilt` until a fresh message.
    fn after_tool(&mut self, cause: String) {
        self.cause = if self.rebuilt { "rebuilt".to_string() } else { cause };
    }
}

/// A tool's name as the ledger keeps it: an MCP tool is `mcp__<server>__<tool>`, kept as `<tool>`. None for a name with
/// anything odd in it, so a cause never holds text.
fn short_name(name: &str) -> Option<String> {
    let short = name.rsplit("__").next().unwrap_or(name);
    (!short.is_empty() && short.len() <= 40 && short.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))).then(|| short.to_string())
}

#[cfg(test)]
#[path = "token_cause_tests.rs"]
mod tests;
