// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Tool calls through the writer and the migration, per harness: what a tool was given and what it answered must come
//! back whole, whatever it holds. Synthetic sessions shaped like each harness's own (no content from any person): a
//! large output, control characters, binary-looking text, unicode of every width, a failed call, a line that is not
//! JSON at all (an escaped lone surrogate), and for Claude a compaction boundary with its summary.

use std::sync::Arc;

use base64::Engine as _;
use serde_json::{json, Value};

use super::harness_roundtrip_tests::{is_fragment, l, never, quick, stored, user, write, ZONE};
use super::migrate::{migrate_zone, Outcome};
use crate::backend::storage::filestore::FileStore;

const UNICODE: &str = "héllo wörld — 日本語 العربية עברית 🧑‍💻 🇯🇵 e\u{301} 𝔘𝔫𝔦 \u{200f}end\u{2028}x";

/// About 3 MiB of output lines, as a build or a listing prints them.
fn big_output() -> String {
    (0..24_000).map(|i| format!("line {i:05}: {UNICODE} | {}\n", "x".repeat(24))).collect()
}

/// Text that looks like a binary: control characters, an escape sequence, a replacement character, and base64 of bytes.
fn binary_looking() -> String {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let bytes: Vec<u8> = (0..48 * 1024)
        .map(|_| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as u8
        })
        .collect();
    format!("\u{0}\u{1}\u{7}\u{1b}[31mred\u{1b}[0m\u{7f}\u{fffd}\r\n\t{}", base64::engine::general_purpose::STANDARD.encode(bytes))
}

/// A line that is valid text but not valid JSON (an escaped lone surrogate): stored as it is, never repaired.
const NOT_JSON: &str = "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"lone \\ud83d surrogate\"}}";

fn claude_tools(n: usize) -> Vec<String> {
    let (a, b) = (format!("toolu_a{n}"), format!("toolu_b{n}"));
    let ev = |event: Value| l(json!({ "type": "stream_event", "session_id": "s", "event": event }));
    let partial_tail = format!("\"description\":{}}}", Value::String(UNICODE.to_string()));
    vec![
        l(json!({ "type": "system", "subtype": "init", "session_id": "s" })),
        user(n),
        // The tool's input streams as partial JSON; the complete line below holds it whole.
        ev(json!({ "type": "message_start", "message": { "id": format!("m{n}"), "role": "assistant", "content": [] } })),
        ev(json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "tool_use", "id": a, "name": "Bash", "input": {} } })),
        ev(json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "input_json_delta", "partial_json": "{\"command\":\"ls -la\"," } })),
        ev(json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "input_json_delta", "partial_json": partial_tail } })),
        ev(json!({ "type": "content_block_stop", "index": 0 })),
        ev(json!({ "type": "message_stop" })),
        l(json!({ "type": "assistant", "session_id": "s", "message": { "id": format!("m{n}"), "role": "assistant", "content": [
            { "type": "text", "text": UNICODE },
            { "type": "tool_use", "id": a, "name": "Bash", "input": { "command": "ls -la", "description": UNICODE } },
            { "type": "tool_use", "id": b, "name": "Read", "input": { "file_path": "/tmp/a.bin" } },
        ] } })),
        l(json!({ "type": "user", "session_id": "s", "message": { "role": "user", "content": [
            { "type": "tool_result", "tool_use_id": a, "content": big_output(), "is_error": false },
            { "type": "tool_result", "tool_use_id": b, "content": binary_looking(), "is_error": true },
        ] } })),
        NOT_JSON.to_string(),
        // A compaction: the boundary the harness writes and the summary that stands for what came before it.
        l(json!({ "type": "system", "subtype": "compact_boundary", "content": "Conversation compacted", "compactMetadata": { "trigger": "auto", "preTokens": 150000 } })),
        l(json!({ "type": "user", "isCompactSummary": true, "message": { "role": "user", "content": format!("Summary: {UNICODE}") } })),
        l(json!({ "type": "result", "session_id": "s", "subtype": "success" })),
    ]
}

fn codex_tools(n: usize) -> Vec<String> {
    vec![
        user(n),
        l(json!({ "type": "item.started", "item": { "id": format!("c{n}"), "type": "command_execution", "command": "ls -la", "aggregated_output": "", "status": "in_progress" } })),
        l(json!({ "type": "item.completed", "item": { "id": format!("c{n}"), "type": "command_execution", "command": "ls -la", "aggregated_output": big_output(), "exit_code": 0, "status": "completed" } })),
        l(json!({ "type": "item.completed", "item": { "id": format!("d{n}"), "type": "command_execution", "command": "cat /tmp/a.bin", "aggregated_output": binary_looking(), "exit_code": 1, "status": "failed" } })),
        l(json!({ "type": "item.completed", "item": { "id": format!("m{n}"), "type": "agent_message", "text": UNICODE } })),
        NOT_JSON.to_string(),
        l(json!({ "type": "turn.completed", "usage": { "input_tokens": 10, "output_tokens": 5 } })),
    ]
}

fn gemini_tools(n: usize) -> Vec<String> {
    vec![
        l(json!({ "type": "init", "session_id": "g" })),
        user(n),
        l(json!({ "type": "tool_use", "tool_name": "run_shell_command", "tool_id": format!("t{n}"), "parameters": { "command": "ls -la", "description": UNICODE } })),
        l(json!({ "type": "tool_result", "tool_id": format!("t{n}"), "status": "success", "output": big_output() })),
        l(json!({ "type": "tool_use", "tool_name": "read_file", "tool_id": format!("u{n}"), "parameters": { "absolute_path": "/tmp/a.bin" } })),
        l(json!({ "type": "tool_result", "tool_id": format!("u{n}"), "status": "error", "output": binary_looking(), "error": { "type": "tool_execution_error", "message": UNICODE } })),
        l(json!({ "type": "message", "role": "assistant", "content": UNICODE, "delta": true })),
        NOT_JSON.to_string(),
        l(json!({ "type": "result", "status": "success", "stats": { "total_tokens": 7 } })),
    ]
}

/// ACP and MSP: a tool call with its input, and updates that carry the output (or its failure) as content blocks.
fn json_rpc_tools(n: usize) -> Vec<String> {
    let update = |u: Value| l(json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "x", "update": u } }));
    let text = |t: String| json!([{ "type": "content", "content": { "type": "text", "text": t } }]);
    vec![
        user(n),
        update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": UNICODE } })),
        update(json!({ "sessionUpdate": "tool_call", "toolCallId": format!("c{n}"), "title": "ls", "kind": "execute", "status": "in_progress", "rawInput": { "command": "ls -la", "note": UNICODE } })),
        update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": format!("c{n}"), "status": "completed", "content": text(big_output()), "rawOutput": { "exit_code": 0 } })),
        update(json!({ "sessionUpdate": "tool_call", "toolCallId": format!("d{n}"), "title": "cat", "kind": "read", "status": "in_progress", "rawInput": { "path": "/tmp/a.bin" } })),
        update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": format!("d{n}"), "status": "failed", "content": text(binary_looking()), "rawOutput": { "error": UNICODE } })),
        NOT_JSON.to_string(),
        l(json!({ "jsonrpc": "2.0", "id": n, "result": { "stopReason": "end_turn" } })),
    ]
}

const RICH: &[(&str, fn(usize) -> Vec<String>)] = &[
    ("claude", claude_tools),
    ("codex", codex_tools),
    ("gemini", gemini_tools),
    ("copilot", json_rpc_tools),
    ("dsh", json_rpc_tools),
    ("grok", json_rpc_tools),
    ("pi", json_rpc_tools),
    ("opencode", json_rpc_tools),
    ("muse", json_rpc_tools),
    ("hermes", json_rpc_tools),
    ("agy", json_rpc_tools),
];

/// The text as it stands inside a JSON string (escaped as the writer escaped it).
fn inner(text: &str) -> String {
    let quoted = serde_json::to_string(text).unwrap();
    quoted[1..quoted.len() - 1].to_string()
}

#[test]
fn the_rich_sessions_cover_every_registered_harness() {
    let mut registered: Vec<&str> = crate::backend::providers::all_providers().map(|p| p.id).collect();
    let mut covered: Vec<&str> = RICH.iter().map(|(id, _)| *id).collect();
    registered.sort_unstable();
    covered.sort_unstable();
    assert_eq!(covered, registered, "a harness without a rich session has no round trip for its tool calls");
}

#[test]
fn a_tools_input_and_output_come_back_whole_for_every_harness() {
    for (id, session) in RICH {
        let block = format!("blk-rich-{id}");
        super::live::forget(&block);
        let fs = Arc::new(FileStore::open_in_memory().unwrap());
        let turns: Vec<String> = (0..2).flat_map(session).collect();
        // A fixture that holds nothing proves nothing: the large output and the odd characters are in it.
        let all = turns.join("\n");
        assert!(all.len() > 6 * 1024 * 1024, "{id}: the session is large ({} bytes)", all.len());
        assert!(all.contains("\\u0000") && all.contains("\\u001b") && all.contains("🧑‍💻") && all.contains("\\ud83d"), "{id}");
        write(&block, &fs, &turns);
        let want: String = turns.iter().filter(|x| !is_fragment(x)).map(|x| format!("{x}\n")).collect();
        let got = stored(&fs, "output");
        assert!(got == want, "{id}: the stored lines differ ({} bytes stored, {} expected)", got.len(), want.len());
        assert!(stored(&fs, "output.live").is_empty(), "{id}: nothing is left in the live file");

        for pass in 0..2 {
            let report = migrate_zone(&fs, ZONE, &quick(), &never());
            assert!(matches!(report.outcome, Outcome::Swapped { .. } | Outcome::AlreadyCompact), "{id} pass {pass}: {:?}", report.outcome);
            assert!(stored(&fs, "output") == want, "{id} pass {pass}: the migration changed a line");
        }

        let got = stored(&fs, "output");
        assert!(got.contains(&inner(UNICODE)), "{id}: the unicode text is stored");
        assert!(got.contains(&inner(&big_output())), "{id}: the large output is stored whole");
        assert!(got.contains(&inner(&binary_looking())), "{id}: the binary-looking output is stored whole");
        assert!(got.contains(NOT_JSON), "{id}: the line that is not JSON is stored as it was written");
    }
}

#[test]
fn the_tool_check_can_fail_a_changed_output_is_not_the_same_session() {
    let turns = claude_tools(0);
    let whole: String = turns.iter().filter(|x| !is_fragment(x)).map(|x| format!("{x}\n")).collect();
    let changed = whole.replacen("line 00100", "line 0010", 1);
    assert!(whole != changed, "the output holds the line the change cuts");
    let fs = Arc::new(FileStore::open_in_memory().unwrap());
    let block = "blk-rich-negative";
    super::live::forget(block);
    write(block, &fs, &turns);
    assert!(stored(&fs, "output") == whole);
    assert!(stored(&fs, "output") != changed, "a stored session that lost a character is told apart by the comparison");
}
