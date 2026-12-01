// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The calls a Codex thread made, read from its session file for the per-task token ledger
//! (`docs/specs/SPEC_TOKEN_ANALYSIS_PER_KANBAN_TASK_2026_11_22.md` section 4.2). `codex exec --json` reports only the
//! thread's running totals, so the ledger reads the calls from Codex's own file (the one `codex_context.rs` finds),
//! once each turn has exited.
//!
//! The file is append-only, so a byte offset names a line for good: a call's id is its thread and the offset its line
//! starts at, and the offset read up to is kept per thread, so a turn reads only what it added. The ledger keeps each
//! counted id, so reading a line twice (after a restart, which loses the offset) adds nothing; only lines made at or
//! after the turn's start count when there is no offset, so a restart does not count a thread's history again.
//!
//! One `token_count` event with a non-null `info` is one call, from its `last_token_usage`. Codex repeats an event
//! when nothing ran between two of them: an event whose `total_token_usage` equals the last one's is not a call. The
//! model is the last `turn_context` before the event. Nothing but counts, a model name, a time and an offset is kept.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use serde_json::Value;

use crate::backend::token_ledger::FoundCall;
use crate::backend::usage_of::usage_of_value;

/// A turn's own events may be stamped a little before the time its process started (clocks, the file's own write time).
const SLACK_MS: i64 = 5_000;

/// How far a thread's file was read, and what the lines before that said.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Mark {
    path: PathBuf,
    offset: u64,
    model: Option<String>,
    /// The `total_token_usage` of the last event counted, as text.
    last_total: Option<String>,
}

static MARKS: LazyLock<Mutex<HashMap<String, Mark>>> = LazyLock::new(Mutex::default);

/// The calls a thread's file has gained since the last read, with the model each ran on. `started_ms` is when the
/// turn that has just ended started.
pub(super) fn read_new(codex_home: &Path, thread_id: &str, started_ms: i64) -> Vec<FoundCall> {
    let Some(path) = super::codex_context::session_file(codex_home, thread_id) else { return Vec::new() };
    let known = MARKS.lock().unwrap_or_else(|e| e.into_inner()).get(thread_id).cloned().filter(|m| m.path == path);
    let (found, mark) = scan(&path, thread_id, known, started_ms - SLACK_MS);
    if let Some(mark) = mark {
        MARKS.lock().unwrap_or_else(|e| e.into_inner()).insert(thread_id.to_string(), mark);
    }
    found
}

/// Read `path` from the mark (or from its start when there is none, counting only events made at or after
/// `not_before_ms`). The new mark is None when the file could not be read.
fn scan(path: &Path, thread_id: &str, known: Option<Mark>, not_before_ms: i64) -> (Vec<FoundCall>, Option<Mark>) {
    let Ok(mut file) = std::fs::File::open(path) else { return (Vec::new(), None) };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    // A file shorter than the mark was replaced: read it from the start.
    let from_start = known.as_ref().is_none_or(|m| m.offset > len);
    let mut mark = if from_start { Mark { path: path.to_path_buf(), ..Mark::default() } } else { known.unwrap_or_default() };
    if file.seek(SeekFrom::Start(mark.offset)).is_err() {
        return (Vec::new(), None);
    }
    let mut found = Vec::new();
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    loop {
        line.clear();
        let Ok(n) = reader.read_until(b'\n', &mut line) else { break };
        if n == 0 {
            break;
        }
        // The last line may be half written: leave it for the next read.
        if line.last() != Some(&b'\n') {
            break;
        }
        let start = mark.offset;
        mark.offset += n as u64;
        let Ok(text) = std::str::from_utf8(&line) else { continue };
        if let Some(call) = call_in(text, &mut mark) {
            let at_ms = timestamp_ms(text).unwrap_or_else(agentmux_common::time::now_ms);
            if !from_start || at_ms >= not_before_ms {
                found.push(FoundCall { id: format!("codex|{thread_id}|{start}"), at_ms, call });
            }
        }
    }
    (found, Some(mark))
}

/// What `text` adds to the mark (a model, a last total) and the call it reports, if it reports one.
fn call_in(text: &str, mark: &mut Mark) -> Option<crate::backend::usage_of::CallUsage> {
    // Cheap tests first: most lines are messages and tool output.
    let context = text.contains("\"turn_context\"");
    if !context && !text.contains("\"token_count\"") {
        return None;
    }
    let v: Value = serde_json::from_str(text).ok()?;
    if context && v.get("type").and_then(Value::as_str) == Some("turn_context") {
        mark.model = v.pointer("/payload/model").and_then(Value::as_str).filter(|m| !m.is_empty()).map(str::to_string);
        return None;
    }
    // A null `info` (before the first call) reads as no call.
    let mut call = usage_of_value(&v)?;
    let total = v.pointer("/payload/info/total_token_usage").map(Value::to_string);
    if total.is_some() && total == mark.last_total {
        return None;
    }
    mark.last_total = total;
    call.model = mark.model.clone();
    Some(call)
}

fn timestamp_ms(text: &str) -> Option<i64> {
    let v: Value = serde_json::from_str(text).ok()?;
    chrono::DateTime::parse_from_rfc3339(v.get("timestamp")?.as_str()?).ok().map(|t| t.timestamp_millis())
}

#[cfg(test)]
#[path = "codex_usage_tests.rs"]
mod tests;
