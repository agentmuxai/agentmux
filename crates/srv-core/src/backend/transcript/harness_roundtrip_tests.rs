// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A round trip per harness: the lines it writes go through the real transcript writer into the store, the
//! history migration runs over them, and every line is still there, byte for byte, except the stream fragments of
//! a reply whose complete line is stored (only Claude's stream has them). A harness that writes none appends
//! whole lines only, and the migration must never rebuild its zone for the amount of them.
//!
//! One row per harness AgentMux runs (`providers::all_providers`): where its lines come from is in the row.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use super::append::append_transcript;
use super::migrate::{migrate_zone, Options, Outcome};
use crate::backend::storage::filestore::FileStore;

pub(super) const ZONE: &str = "agent:roundtrip-def:current";

/// What a harness writes for one turn, in order, one line each (the pane's own message first).
struct Harness {
    id: &'static str,
    /// Whether the harness streams `stream_event` fragments that are held out of `output`.
    fragments: bool,
    turn: fn(n: usize) -> Vec<String>,
}

pub(super) fn l(v: Value) -> String {
    v.to_string()
}

pub(super) fn user(n: usize) -> String {
    l(json!({ "type": "user", "message": { "role": "user", "content": format!("question {n}") } }))
}

/// Claude's stream-json: a session `init`, the message streamed as fragments, its complete line, the `result`.
fn claude(n: usize) -> Vec<String> {
    let id = format!("m{n}");
    let ev = |event: Value| l(json!({ "type": "stream_event", "session_id": "s", "event": event }));
    vec![
        l(json!({ "type": "system", "subtype": "init", "session_id": "s" })),
        user(n),
        ev(json!({ "type": "message_start", "message": { "id": id, "role": "assistant", "content": [] } })),
        ev(json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } })),
        ev(json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "an ans" } })),
        ev(json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "wer" } })),
        ev(json!({ "type": "content_block_stop", "index": 0 })),
        ev(json!({ "type": "message_stop" })),
        l(json!({ "type": "assistant", "session_id": "s", "message": { "id": id, "role": "assistant", "content": [{ "type": "text", "text": "an answer" }] } })),
        l(json!({ "type": "result", "session_id": "s", "subtype": "success" })),
    ]
}

/// Codex's app server: JSON-RPC notifications with a delta per piece of the reply and no boundary line.
fn codex(n: usize) -> Vec<String> {
    vec![
        user(n),
        l(json!({ "method": "turn/started", "params": { "threadId": "t", "turn": { "id": format!("u{n}") } } })),
        l(json!({ "method": "item/agentMessage/delta", "params": { "itemId": format!("i{n}"), "delta": "an ans" } })),
        l(json!({ "method": "item/agentMessage/delta", "params": { "itemId": format!("i{n}"), "delta": "wer" } })),
        l(json!({ "method": "item/completed", "params": { "item": { "id": format!("i{n}"), "type": "agentMessage", "text": "an answer" } } })),
        l(json!({ "method": "turn/completed", "params": { "threadId": "t", "turn": { "id": format!("u{n}"), "status": "completed" } } })),
    ]
}

/// Gemini's stream-json: messages marked `delta`, then a `result`.
fn gemini(n: usize) -> Vec<String> {
    vec![
        l(json!({ "type": "init", "session_id": "g" })),
        user(n),
        l(json!({ "type": "message", "role": "assistant", "content": "an ans", "delta": true })),
        l(json!({ "type": "message", "role": "assistant", "content": "wer", "delta": true })),
        l(json!({ "type": "result", "status": "success", "stats": { "total_tokens": 7 } })),
    ]
}

/// ACP (copilot, dsh, grok, pi, opencode) and MSP (muse): JSON-RPC, a `session/update` per chunk, the answer to the prompt.
fn json_rpc(n: usize) -> Vec<String> {
    let update = |u: Value| l(json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "x", "update": u } }));
    vec![
        user(n),
        update(json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "thinking" } })),
        update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "an ans" } })),
        update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "wer" } })),
        update(json!({ "sessionUpdate": "tool_call", "toolCallId": format!("c{n}"), "title": "read", "status": "pending" })),
        update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": format!("c{n}"), "status": "completed" })),
        l(json!({ "jsonrpc": "2.0", "id": n, "result": { "stopReason": "end_turn" } })),
    ]
}

const HARNESSES: &[Harness] = &[
    Harness { id: "claude", fragments: true, turn: claude },
    Harness { id: "codex", fragments: false, turn: codex },
    Harness { id: "gemini", fragments: false, turn: gemini },
    Harness { id: "copilot", fragments: false, turn: json_rpc },
    Harness { id: "dsh", fragments: false, turn: json_rpc },
    Harness { id: "grok", fragments: false, turn: json_rpc },
    Harness { id: "pi", fragments: false, turn: json_rpc },
    Harness { id: "opencode", fragments: false, turn: json_rpc },
    Harness { id: "muse", fragments: false, turn: json_rpc },
    Harness { id: "hermes", fragments: false, turn: json_rpc },
    Harness { id: "agy", fragments: false, turn: json_rpc },
];

pub(super) fn is_fragment(line: &str) -> bool {
    serde_json::from_str::<Value>(line).is_ok_and(|v| v.get("type").and_then(Value::as_str) == Some("stream_event"))
}

pub(super) fn quick() -> Options {
    Options { pause: Duration::ZERO, ..Options::default() }
}

pub(super) fn never() -> AtomicBool {
    AtomicBool::new(false)
}

/// Write `lines` as the harness's reader does: one at a time, to the agent's zone, with no block copy.
pub(super) fn write(block: &str, fs: &Arc<FileStore>, lines: &[String]) {
    for line in lines {
        append_transcript(None, block, format!("{line}\n").as_bytes(), None, Some((fs, ZONE)), Some(ZONE), None);
    }
}

pub(super) fn stored(fs: &FileStore, name: &str) -> String {
    let size = fs.line_state(ZONE, name).unwrap().map_or(0, |s| s.size);
    String::from_utf8(fs.read_bytes_db(ZONE, name, 0, size).unwrap()).unwrap()
}

fn expected(h: &Harness, turns: std::ops::Range<usize>) -> String {
    turns.flat_map(h.turn).filter(|line| !is_fragment(line)).map(|line| format!("{line}\n")).collect()
}

/// What the store holds after the migration: the same lines, with each run of streamed text chunks joined into one
/// line (the chunks of an ACP harness; no other harness has any) and nothing else changed.
fn compacted(h: &Harness, turns: std::ops::Range<usize>) -> String {
    let lines: Vec<String> = turns.flat_map(h.turn).filter(|line| !is_fragment(line)).collect();
    super::compact::compact_lines(&lines, super::compact::WindowEnd::Final).0.iter().map(|line| format!("{line}\n")).collect()
}

#[test]
fn every_harness_keeps_every_line_it_wrote_through_the_writer_and_the_migration() {
    for h in HARNESSES {
        let block = format!("blk-roundtrip-{}", h.id);
        super::live::forget(&block);
        let fs = Arc::new(FileStore::open_in_memory().unwrap());
        for n in 0..3 {
            write(&block, &fs, &(h.turn)(n));
        }
        assert_eq!(stored(&fs, "output"), expected(h, 0..3), "{}: the lines as the writer stored them", h.id);
        // The fragments of a finished reply are not left in the live file either; a harness without any has none.
        assert!(stored(&fs, "output.live").is_empty(), "{}: nothing is held in the live file once the reply is whole", h.id);
        if h.fragments {
            assert!(!stored(&fs, "output").contains("stream_event"), "{}: fragments stay out of `output`", h.id);
        }

        let first = migrate_zone(&fs, ZONE, &quick(), &never());
        assert!(matches!(first.outcome, Outcome::Swapped { .. } | Outcome::AlreadyCompact), "{}: {:?}", h.id, first.outcome);
        assert_eq!(stored(&fs, "output"), compacted(h, 0..3), "{}: the migration changed a line it should not", h.id);
        let again = migrate_zone(&fs, ZONE, &quick(), &never());
        assert_eq!(again.outcome, Outcome::AlreadyCompact, "{}: a second pass has nothing to do", h.id);
    }
}

#[test]
fn a_harness_that_streams_no_fragments_is_not_rebuilt_for_how_much_it_appended() {
    // Only harnesses whose lines are whole already: a chunked stream (ACP) has runs to join, which is a rewrite by design.
    for h in HARNESSES.iter().filter(|h| !h.fragments && !(h.turn)(0).iter().any(|x| x.contains("_chunk\""))) {
        let block = format!("blk-budget-{}", h.id);
        super::live::forget(&block);
        let fs = Arc::new(FileStore::open_in_memory().unwrap());
        write(&block, &fs, &(h.turn)(0));
        assert!(matches!(migrate_zone(&fs, ZONE, &quick(), &never()).outcome, Outcome::Swapped { .. } | Outcome::AlreadyCompact), "{}", h.id);
        // More than one in-place rewrite carries (the cap here is 1 KB) is appended since the boundary.
        let cap = Options { max_compacted_bytes: 1024, ..quick() };
        for n in 1..40 {
            write(&block, &fs, &(h.turn)(n));
        }
        let size = fs.line_state(ZONE, "output").unwrap().unwrap().size;
        assert!(size > 4 * 1024, "{}: the appends are over the cap ({size} bytes)", h.id);
        let report = migrate_zone(&fs, ZONE, &cap, &never());
        assert_eq!(report.outcome, Outcome::AlreadyCompact, "{}: the zone was rebuilt for lines that were already whole", h.id);
        assert_eq!(stored(&fs, "output"), expected(h, 0..40), "{}", h.id);
    }
}

#[test]
fn the_budget_check_can_fail_a_fragment_in_the_appends_forces_the_rebuild() {
    let h = &HARNESSES[0];
    let fs = Arc::new(FileStore::open_in_memory().unwrap());
    let block = "blk-budget-fails";
    super::live::forget(block);
    write(block, &fs, &(h.turn)(0));
    assert!(matches!(migrate_zone(&fs, ZONE, &quick(), &never()).outcome, Outcome::Swapped { .. } | Outcome::AlreadyCompact));
    // An old build's reply, fragments in `output` (nothing routes it through the live file).
    let old: Vec<String> = (1..4).flat_map(claude).collect();
    fs.append_lines(ZONE, "output", old.iter().map(|x| format!("{x}\n")).collect::<String>().as_bytes()).unwrap();
    let report = migrate_zone(&fs, ZONE, &quick(), &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    assert!(!stored(&fs, "output").contains("stream_event"));
    // And a gap longer than the scan limit is rebuilt, not trusted unread.
    let long = Options { already_scan_bytes: 64, max_compacted_bytes: 64, ..quick() };
    for n in 5..9 {
        write(block, &fs, &(h.turn)(n));
    }
    let past = migrate_zone(&fs, ZONE, &long, &never());
    assert_ne!(past.outcome, Outcome::AlreadyCompact, "a gap past the scan limit is not taken as compact unread");
    assert!(matches!(past.outcome, Outcome::Swapped { .. }), "{:?}", past.outcome);
}

/// A turn of a chunked stream as a long reply makes it: the question, the reply in many pieces of every width of text
/// (one of them empty), the reasoning in a few, a tool call, its update, the answer.
fn long_stream(n: usize) -> Vec<String> {
    let update = |u: Value| l(json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "x", "update": u } }));
    let chunk = |kind: &str, t: String| update(json!({ "sessionUpdate": kind, "content": { "type": "text", "text": t } }));
    let mut v = vec![user(n)];
    v.extend((0..5).map(|i| chunk("agent_thought_chunk", format!("thought {n}.{i} "))));
    v.extend((0..150).map(|i| chunk("agent_message_chunk", if i == 7 { String::new() } else { format!("piece {n}.{i} wörld 日本 🧑‍💻 \"q\" \\ \u{0} \n ") })));
    v.push(update(json!({ "sessionUpdate": "tool_call", "toolCallId": format!("c{n}"), "title": "ls", "status": "pending", "rawInput": { "command": "ls" } })));
    v.push(update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": format!("c{n}"), "status": "completed" })));
    v.push(l(json!({ "jsonrpc": "2.0", "id": n, "result": { "stopReason": "end_turn" } })));
    v
}

fn text_of(lines: &[String], kind: &str) -> String {
    lines
        .iter()
        .filter_map(|x| serde_json::from_str::<Value>(x).ok())
        .filter_map(|v| {
            let u = v.pointer("/params/update")?.clone();
            (u.get("sessionUpdate")?.as_str()? == kind).then(|| u.pointer("/content/text").and_then(Value::as_str).unwrap_or("").to_string())
        })
        .collect()
}

#[test]
fn every_harness_that_streams_chunks_has_them_joined_to_the_exact_text_and_nothing_else_changed() {
    let chunked: Vec<&Harness> = HARNESSES.iter().filter(|h| (h.turn)(0).iter().any(|x| x.contains("_chunk\""))).collect();
    // Muse speaks its own session protocol, not ACP: its stream is not `session/update` chunks, so it has none to join.
    let chunked: Vec<&Harness> = chunked.into_iter().filter(|h| h.id != "muse").collect();
    let ids: Vec<&str> = chunked.iter().map(|h| h.id).collect();
    assert_eq!(ids, ["copilot", "dsh", "grok", "pi", "opencode", "hermes", "agy"], "every ACP harness is covered");
    for h in chunked {
        let block = format!("blk-chunks-{}", h.id);
        super::live::forget(&block);
        let fs = Arc::new(FileStore::open_in_memory().unwrap());
        let raw: Vec<String> = (0..3).flat_map(long_stream).collect();
        write(&block, &fs, &raw);
        assert_eq!(stored(&fs, "output").lines().count(), raw.len(), "{}: the writer stores one line per chunk", h.id);
        for pass in 0..2 {
            let report = migrate_zone(&fs, ZONE, &quick(), &never());
            assert!(matches!(report.outcome, Outcome::Swapped { .. } | Outcome::AlreadyCompact), "{} pass {pass}: {:?}", h.id, report.outcome);
        }
        let got: Vec<String> = stored(&fs, "output").lines().map(str::to_string).collect();
        assert_eq!(got.len(), 3 * 6, "{}: per turn, the question, one thought, one reply, a tool call, its update and the answer", h.id);
        for kind in ["agent_message_chunk", "agent_thought_chunk"] {
            assert!(text_of(&got, kind) == text_of(&raw, kind), "{}: the {kind} text is not the byte-exact concatenation of its chunks", h.id);
        }
        let others = |ls: &[String]| ls.iter().filter(|x| !x.contains("_chunk\"")).cloned().collect::<Vec<_>>();
        assert_eq!(others(&got), others(&raw), "{}: tool calls, updates and answers are the lines they were", h.id);
        assert_eq!(migrate_zone(&fs, ZONE, &quick(), &never()).outcome, Outcome::AlreadyCompact, "{}", h.id);
    }
}
