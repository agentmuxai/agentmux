// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use serde_json::json;

fn line(v: Value) -> String {
    v.to_string()
}

fn ev(parent: Value, event: Value) -> String {
    line(json!({ "type": "stream_event", "session_id": "sess", "parent_tool_use_id": parent, "event": event }))
}

fn start(id: &str) -> String {
    ev(Value::Null, json!({ "type": "message_start", "message": { "id": id, "role": "assistant", "content": [] } }))
}

fn block_start(ix: u64, block: Value) -> String {
    ev(Value::Null, json!({ "type": "content_block_start", "index": ix, "content_block": block }))
}

fn delta(ix: u64, d: Value) -> String {
    ev(Value::Null, json!({ "type": "content_block_delta", "index": ix, "delta": d }))
}

fn text_delta(ix: u64, t: &str) -> String {
    delta(ix, json!({ "type": "text_delta", "text": t }))
}

fn stop(ix: u64) -> String {
    ev(Value::Null, json!({ "type": "content_block_stop", "index": ix }))
}

fn msg_end() -> Vec<String> {
    vec![ev(Value::Null, json!({ "type": "message_delta", "delta": { "stop_reason": "end_turn" } })), ev(Value::Null, json!({ "type": "message_stop" }))]
}

fn assistant(id: &str, blocks: Vec<Value>) -> String {
    line(json!({ "type": "assistant", "session_id": "sess", "message": { "id": id, "role": "assistant", "content": blocks } }))
}

fn user(text: &str) -> String {
    line(json!({ "type": "user", "session_id": "sess", "message": { "role": "user", "content": text } }))
}

fn tool_result(tool: &str, out: &str) -> String {
    line(json!({ "type": "user", "session_id": "sess", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": tool, "content": out }] } }))
}

fn result() -> String {
    line(json!({ "type": "result", "session_id": "sess", "subtype": "success", "usage": { "output_tokens": 3 } }))
}

fn init() -> String {
    line(json!({ "type": "system", "subtype": "init", "session_id": "sess" }))
}

/// One streamed text reply and its complete line.
fn text_reply(id: &str, text: &str) -> Vec<String> {
    let mut v = vec![start(id), block_start(0, json!({ "type": "text", "text": "" }))];
    let half = text.len() / 2;
    v.push(text_delta(0, &text[..half]));
    v.push(text_delta(0, &text[half..]));
    v.push(stop(0));
    v.push(assistant(id, vec![json!({ "type": "text", "text": text })]));
    v.extend(msg_end());
    v
}

fn tool_reply(id: &str, tool: &str, input: &Value) -> Vec<String> {
    let raw = input.to_string();
    let (a, b) = raw.split_at(raw.len() / 3);
    vec![
        start(id),
        block_start(0, json!({ "type": "tool_use", "id": tool, "name": "Bash", "input": {} })),
        delta(0, json!({ "type": "input_json_delta", "partial_json": a })),
        delta(0, json!({ "type": "input_json_delta", "partial_json": b })),
        stop(0),
        assistant(id, vec![json!({ "type": "tool_use", "id": tool, "name": "Bash", "input": input })]),
    ]
}

fn t_event(which: &str) -> Value {
    match which {
        "start" => json!({ "type": "message_start", "message": { "id": "m9", "role": "assistant", "content": [] } }),
        "block" => json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } }),
        _ => json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "hi" } }),
    }
}

fn kinds(lines: &[String]) -> Vec<String> {
    lines.iter().map(|l| parse(l).map_or("unparsed".to_string(), |v| line_type(&v).to_string())).collect()
}

fn check(old: &[String], end: WindowEnd) -> (Vec<String>, Plan) {
    let (new, plan) = compact_lines(old, end);
    verify(old, &new).unwrap_or_else(|e| panic!("verify failed: {e}"));
    (new, plan)
}

#[test]
fn a_streamed_text_reply_keeps_its_complete_line_and_loses_its_fragments() {
    let mut old = vec![user("hello")];
    old.extend(text_reply("m1", "the answer is 42"));
    old.push(result());
    let (new, plan) = check(&old, WindowEnd::Open);
    assert_eq!(kinds(&new), vec!["user", "assistant", "result"]);
    assert_eq!(new[0], old[0]);
    assert_eq!(new[2], old.last().unwrap().as_str());
    // The complete line is kept byte for byte.
    assert!(old.contains(&new[1]));
    assert_eq!(plan.stats.dropped_fragments, old.len() - 3);
    assert_eq!(plan.stats.interrupted_lines, 0);
    assert!(no_fragments(&new).is_ok());
}

#[test]
fn a_tool_call_whose_input_arrived_in_pieces_is_proven_against_its_complete_line() {
    let input = json!({ "command": "ls -la", "description": "list" });
    let mut old = vec![user("go")];
    old.extend(tool_reply("m1", "toolu_1", &input));
    old.extend(msg_end());
    old.push(tool_result("toolu_1", "file-a\nfile-b"));
    old.push(result());
    let (new, _) = check(&old, WindowEnd::Open);
    assert_eq!(kinds(&new), vec!["user", "assistant", "user", "result"]);
    // The tool input and the tool output are both still there, whole.
    assert!(new[1].contains("ls -la"));
    assert!(new[2].contains("file-a\\nfile-b"));
}

#[test]
fn thinking_with_its_signature_and_one_complete_line_per_block() {
    let old: Vec<String> = vec![
        start("m1"),
        block_start(0, json!({ "type": "thinking", "thinking": "", "signature": "" })),
        delta(0, json!({ "type": "thinking_delta", "thinking": "let me " })),
        delta(0, json!({ "type": "thinking_delta", "thinking": "think" })),
        delta(0, json!({ "type": "signature_delta", "signature": "SIG==" })),
        stop(0),
        assistant("m1", vec![json!({ "type": "thinking", "thinking": "let me think", "signature": "SIG==" })]),
        block_start(1, json!({ "type": "text", "text": "" })),
        text_delta(1, "done"),
        stop(1),
        assistant("m1", vec![json!({ "type": "text", "text": "done" })]),
        result(),
    ];
    let (new, plan) = check(&old, WindowEnd::Open);
    assert_eq!(kinds(&new), vec!["assistant", "assistant", "result"]);
    assert_eq!(plan.stats.unproven_fragments, 0);
}

#[test]
fn a_reply_cut_off_before_its_complete_line_becomes_one_interrupted_line() {
    let old: Vec<String> = vec![
        user("go"),
        start("m1"),
        block_start(0, json!({ "type": "text", "text": "" })),
        text_delta(0, "half an ans"),
        text_delta(0, "wer"),
        block_start(1, json!({ "type": "tool_use", "id": "toolu_9", "name": "Edit", "input": {} })),
        delta(1, json!({ "type": "input_json_delta", "partial_json": "{\"file\":\"a" })),
        init(),
        user("again"),
    ];
    let (new, plan) = check(&old, WindowEnd::Open);
    assert_eq!(kinds(&new), vec!["user", "assistant", "system", "user"]);
    let v: Value = serde_json::from_str(&new[1]).unwrap();
    assert_eq!(v["interrupted"], true);
    assert_eq!(v["message"]["id"], "m1");
    assert_eq!(v["message"]["content"][0]["text"], "half an answer");
    assert_eq!(v["message"]["content"][1]["name"], "Edit");
    assert_eq!(v["message"]["content"][1]["partial_input_json"], "{\"file\":\"a");
    assert_eq!(plan.stats.interrupted_lines, 1);
    assert_eq!(v["session_id"], "sess");
    assert_eq!(plan.synth[0].after, 6, "after the message's last fragment");
}

#[test]
fn a_message_that_may_still_complete_is_pending_in_an_open_window_and_interrupted_at_the_end() {
    let old: Vec<String> = vec![start("m1"), block_start(0, json!({ "type": "text", "text": "" })), text_delta(0, "so far")];
    let (open, p) = check(&old, WindowEnd::Open);
    assert_eq!(open, old, "an open window leaves a message without a boundary alone");
    assert_eq!(p.stats.pending_fragments, 3);
    let (fin, p) = check(&old, WindowEnd::Final);
    assert_eq!(kinds(&fin), vec!["assistant"]);
    assert_eq!(p.stats.interrupted_lines, 1);
}

#[test]
fn a_fragment_that_differs_from_its_complete_line_is_not_lost() {
    let mut old = vec![start("m1"), block_start(0, json!({ "type": "text", "text": "" })), text_delta(0, "one thing"), stop(0)];
    old.push(assistant("m1", vec![json!({ "type": "text", "text": "another thing" })]));
    old.push(result());
    let (new, plan) = check(&old, WindowEnd::Open);
    // The block has no counterpart, the turn is over: it is interrupted, with its fragments' own text; the complete line stays.
    assert!(new.iter().any(|l| l.contains("another thing")));
    assert!(new.iter().any(|l| l.contains("one thing") && l.contains("interrupted")));
    assert_eq!(plan.stats.unproven_fragments, 0);
    assert!(no_fragments(&new).is_ok());
}

#[test]
fn what_the_module_cannot_reassemble_is_kept_whole() {
    let old: Vec<String> = vec![
        start("m1"),
        block_start(0, json!({ "type": "future_block", "id": "f_1" })),
        delta(0, json!({ "type": "future_delta", "x": 1 })),
        stop(0),
        assistant("m1", vec![json!({ "type": "future_block", "id": "f_1", "x": 1 })]),
        start("m2"),
        block_start(0, json!({ "type": "text", "text": "" })),
        delta(0, json!({ "type": "future_delta", "x": 2 })),
        stop(0),
        assistant("m2", vec![json!({ "type": "text", "text": "" })]),
        result(),
    ];
    let (new, plan) = check(&old, WindowEnd::Final);
    assert_eq!(new, old, "an unknown block or delta kind keeps every fragment");
    assert_eq!(plan.stats.unproven_fragments, 8);
    assert_eq!(no_fragments(&new), Err(8));
}

#[test]
fn a_user_role_stream_message_is_not_an_assistant_reply_and_stays() {
    let old: Vec<String> = vec![
        ev(Value::Null, json!({ "type": "message_start", "message": { "id": "u1", "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "t", "content": "x" }] } })),
        ev(Value::Null, json!({ "type": "message_stop" })),
        result(),
    ];
    let (new, plan) = check(&old, WindowEnd::Final);
    assert_eq!(new, old);
    assert_eq!(plan.stats.unproven_fragments, 2);
}

#[test]
fn fragments_with_no_message_start_are_orphans_and_stay() {
    let old: Vec<String> = vec![text_delta(0, "tail of something"), stop(0), user("hi")];
    let (new, plan) = check(&old, WindowEnd::Final);
    assert_eq!(new, old);
    assert_eq!(plan.stats.orphan_fragments, 2);
}

#[test]
fn a_subagent_stream_interleaved_with_the_main_one_is_told_apart_by_its_parent_tool_use() {
    let sub = |e: Value| ev(json!("toolu_parent"), e);
    let old: Vec<String> = vec![
        start("main1"),
        sub(json!({ "type": "message_start", "message": { "id": "sub1", "role": "assistant", "content": [] } })),
        block_start(0, json!({ "type": "text", "text": "" })),
        sub(json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } })),
        text_delta(0, "main text"),
        sub(json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "sub text" } })),
        assistant("sub1", vec![json!({ "type": "text", "text": "sub text" })]),
        assistant("main1", vec![json!({ "type": "text", "text": "main text" })]),
        result(),
    ];
    let (new, plan) = check(&old, WindowEnd::Open);
    assert_eq!(kinds(&new), vec!["assistant", "assistant", "result"]);
    assert_eq!(plan.stats.dropped_fragments, 6);
}

#[test]
fn every_other_line_is_kept_byte_for_byte_including_replays_and_unknown_kinds() {
    let replay = line(json!({ "type": "user", "isReplay": true, "uuid": "u-card", "message": { "role": "user", "content": "<local-command-stdout>Compacted</local-command-stdout>" } }));
    let old: Vec<String> = vec![
        "not json at all".to_string(),
        "{\"type\":\"user\" ".to_string(),
        replay.clone(),
        line(json!({ "type": "a_future_kind", "payload": [1, 2, 3] })),
        line(json!({ "type": "system", "subtype": "compact_boundary", "compact_metadata": { "trigger": "auto" } })),
        line(json!({ "type": "rate_limit_event", "info": {} })),
        line(json!({ "type": "assistant", "partial": true, "message": { "id": "m1", "content": [{ "type": "text", "text": "snapshot" }] } })),
        "".to_string(),
        result(),
    ];
    let (new, plan) = check(&old, WindowEnd::Final);
    assert_eq!(new, old);
    assert_eq!(plan.stats.kept, old.len());
    assert!(DROP_RULES.iter().all(|r| r.line_type == "stream_event"), "only fragments are ever named");
}

#[test]
fn compacting_a_compact_window_changes_nothing() {
    let mut old = vec![user("a")];
    old.extend(text_reply("m1", "first reply"));
    old.extend(tool_reply("m2", "toolu_2", &json!({ "command": "echo hi" })));
    old.push(tool_result("toolu_2", "hi"));
    old.push(start("m3"));
    old.push(block_start(0, json!({ "type": "text", "text": "" })));
    old.push(text_delta(0, "cut off"));
    old.push(result());
    let (once, _) = check(&old, WindowEnd::Final);
    let (twice, plan) = check(&once, WindowEnd::Final);
    assert_eq!(once, twice);
    assert_eq!(plan.stats.dropped_fragments, 0);
}

#[test]
fn the_checker_refuses_each_kind_of_wrong_result() {
    let mut old = vec![user("hello")];
    old.extend(text_reply("m1", "the answer"));
    old.push(result());
    let (good, _) = check(&old, WindowEnd::Open);

    // L1: a line reordered.
    let mut reordered = good.clone();
    reordered.swap(0, 1);
    assert!(matches!(verify(&old, &reordered), Err(CheckFailure::L1 { .. })));
    // L1: a line altered by one byte.
    let mut altered = good.clone();
    altered[0].push(' ');
    assert!(matches!(verify(&old, &altered), Err(CheckFailure::L1 { .. })));
    // L1: a complete line dropped.
    let mut missing = good.clone();
    missing.remove(1);
    assert!(matches!(verify(&old, &missing), Err(CheckFailure::L1 { .. })));
    // L2/L3: a fragment dropped that the complete line does not cover.
    let mut lossy_old = old.clone();
    lossy_old.insert(4, text_delta(0, " and more"));
    let lossy_new = good.clone();
    assert!(matches!(verify(&lossy_old, &lossy_new), Err(CheckFailure::L2 { .. })));
    // L3: a session id that only the dropped fragments carried.
    let only_frag = |t: &str| line(json!({ "type": "stream_event", "session_id": "only-in-fragments", "parent_tool_use_id": null, "event": t_event(t) }));
    let sess_old: Vec<String> = vec![
        only_frag("start"),
        only_frag("block"),
        only_frag("delta"),
        line(json!({ "type": "assistant", "message": { "id": "m9", "content": [{ "type": "text", "text": "hi" }] } })),
        result(),
    ];
    let (sess_new, _) = compact_lines(&sess_old, WindowEnd::Open);
    assert!(matches!(verify(&sess_old, &sess_new), Err(CheckFailure::L3 { .. })), "the session id would be in no kept line");
    // The right answer passes.
    assert_eq!(verify(&old, &good), Ok(()));
}

#[test]
fn the_checker_refuses_an_interrupted_line_that_does_not_match_its_fragments() {
    let old: Vec<String> = vec![start("m1"), block_start(0, json!({ "type": "text", "text": "" })), text_delta(0, "received text"), result()];
    let (good, _) = check(&old, WindowEnd::Open);
    assert_eq!(kinds(&good), vec!["assistant", "result"]);
    let forged = good[0].replace("received text", "invented text");
    let bad = vec![forged, good[1].clone()];
    assert!(matches!(verify(&old, &bad), Err(CheckFailure::L2 { .. })));
    // A kept fragment that the old window did not have is refused too.
    let mut extra = good.clone();
    extra.insert(0, text_delta(0, "never there"));
    assert!(matches!(verify(&old, &extra), Err(CheckFailure::L1 { .. })));
}

#[test]
fn a_survivor_fragment_fails_l4() {
    let lines = vec![user("x"), text_delta(0, "left over")];
    assert_eq!(no_fragments(&lines), Err(1));
    assert_eq!(no_fragments(&[user("x")]), Ok(()));
}

#[test]
fn a_block_that_starts_with_text_already_in_it_is_proven_by_the_checker_too() {
    let old: Vec<String> = vec![
        start("m1"),
        block_start(0, json!({ "type": "text", "text": "ab" })),
        text_delta(0, "cd"),
        block_start(1, json!({ "type": "thinking", "thinking": "th", "signature": "S" })),
        delta(1, json!({ "type": "thinking_delta", "thinking": "ink" })),
        assistant("m1", vec![json!({ "type": "text", "text": "abcd" }), json!({ "type": "thinking", "thinking": "think", "signature": "S" })]),
        result(),
    ];
    let (new, plan) = check(&old, WindowEnd::Open);
    assert_eq!(kinds(&new), vec!["assistant", "result"]);
    assert_eq!(plan.stats.dropped_fragments, 5);
}

#[test]
fn recovery_does_not_mistake_a_legacy_fragment_in_the_tail_for_a_stored_line() {
    // The tail of `output` from before fragments were held back: a message_start naming the assistant role.
    let tail: Vec<String> = vec![start("old"), assistant("m1", vec![json!({ "type": "text", "text": "stored whole" })])];
    let live: Vec<String> = vec![start("m2"), block_start(0, json!({ "type": "text", "text": "" })), text_delta(0, "cut here")];
    let emits = recover_live(&tail, &live);
    assert_eq!(emits.len(), 1, "only the interrupted line: no copy of a live fragment, no empty line");
    let Emit::Interrupted(l) = &emits[0] else { panic!("not an interrupted line: {emits:?}") };
    assert!(l.contains("cut here") && l.contains("\"m2\""));
    // A block already stored whole adds nothing.
    let stored = vec![start("m3"), block_start(0, json!({ "type": "text", "text": "" })), text_delta(0, "whole")];
    assert!(recover_live(&[assistant("m3", vec![json!({ "type": "text", "text": "whole" })])], &stored).is_empty());
}

#[test]
fn the_last_quiet_line_is_where_every_message_with_fragments_has_its_complete_line() {
    let mut lines = vec![init(), user("q")];
    lines.extend(text_reply("a", "first"));
    let first_end = lines.len() - 1;
    // A second reply: its fragments and no complete line yet.
    let mut open = text_reply("b", "second");
    let complete_b = open.pop().unwrap();
    lines.extend(open);
    assert_eq!(last_quiet_line(&lines), Some(first_end), "a reply in flight is not a place to cut");
    lines.push(complete_b);
    assert_eq!(last_quiet_line(&lines), Some(lines.len() - 1));
    assert_eq!(last_quiet_line::<String>(&[]), None);
    // A turn boundary closes a reply that never got its complete line.
    let mut cut_off = vec![start("c"), block_start(0, json!({ "type": "text", "text": "" })), text_delta(0, "x")];
    cut_off.push(result());
    assert_eq!(last_quiet_line(&cut_off), Some(3));
}

/// The quiet-cut rule (`SPEC_TRANSCRIPT_STORE_COMPACT_PASS_HOLD_2026_12_03.md` §8(a), the
/// mismatched complete line): at a cut with no turn boundary, `Open` leaves the fragments of a
/// message whose complete line proves different content as pending, while `Final` closes the
/// message there and writes the interrupted line a whole-file compaction would.
#[test]
fn a_quiet_cut_compacted_as_open_keeps_the_fragments_of_a_mismatched_complete_line() {
    let old: Vec<String> = vec![
        start("m1"),
        block_start(0, json!({ "type": "text", "text": "" })),
        text_delta(0, "one thing"),
        stop(0),
        assistant("m1", vec![json!({ "type": "text", "text": "another thing" })]),
    ];
    let (open, p) = check(&old, WindowEnd::Open);
    assert_eq!(open, old, "Open leaves a quiet cut's fragments where they are");
    assert_eq!(p.stats.pending_fragments, 4);
    let (fin, p) = check(&old, WindowEnd::Final);
    assert!(no_fragments(&fin).is_ok(), "{fin:?}");
    assert_eq!(p.stats.dropped_fragments, 4);
    assert_eq!(p.stats.interrupted_lines, 1);
    assert!(fin.iter().any(|l| l.contains("another thing")), "the complete line stays");
    assert!(fin.iter().any(|l| l.contains("one thing") && l.contains("interrupted")));
}

/// A complete line of another message on the stream a reply is in flight on says the reply will not finish (#51011):
/// its fragments are settled in an open window, with the interrupted line a turn boundary would have written.
#[test]
fn a_complete_line_of_another_message_on_the_stream_ends_a_reply_that_never_finished() {
    let old: Vec<String> = vec![
        start("m1"),
        block_start(0, json!({ "type": "text", "text": "" })),
        text_delta(0, "cut off here"),
        assistant("m2", vec![json!({ "type": "text", "text": "the next reply" })]),
    ];
    let (open, p) = check(&old, WindowEnd::Open);
    assert!(no_fragments(&open).is_ok(), "{open:?}");
    assert_eq!(p.stats.pending_fragments, 0);
    assert_eq!(p.stats.interrupted_lines, 1);
    assert!(open.iter().any(|l| l.contains("cut off here") && l.contains("interrupted")));
    assert!(open.iter().any(|l| l.contains("the next reply")), "the complete line stays");
}

/// The same message's own complete lines (one per finished block) do not end it, and a line of a sub-agent's stream
/// is not the main stream's.
#[test]
fn a_reply_still_streaming_is_not_ended_by_its_own_complete_line_or_another_stream_s() {
    let own: Vec<String> = vec![
        start("m1"),
        block_start(0, json!({ "type": "text", "text": "" })),
        text_delta(0, "one"),
        stop(0),
        assistant("m1", vec![json!({ "type": "text", "text": "one" })]),
        block_start(1, json!({ "type": "text", "text": "" })),
        text_delta(1, "two"),
    ];
    let (open, p) = check(&own, WindowEnd::Open);
    assert_eq!(open, own, "the second block is still streaming");
    assert!(p.stats.pending_fragments > 0);
    let mut other_stream = own.clone();
    other_stream.push(line(json!({
        "type": "assistant", "session_id": "sess", "parent_tool_use_id": "toolu_sub",
        "message": { "id": "sub1", "role": "assistant", "content": [{ "type": "text", "text": "a sub-agent's reply" }] }
    })));
    let (open, p) = check(&other_stream, WindowEnd::Open);
    assert_eq!(open, other_stream);
    assert!(p.stats.pending_fragments > 0, "another stream's complete line does not end the main stream's reply");
}

/// The same rule for a reply a newer message took the stream from (§8(a), the superseded reply).
#[test]
fn a_quiet_cut_compacted_as_open_keeps_a_superseded_reply_s_fragments() {
    let old: Vec<String> = vec![
        start("m1"),
        block_start(0, json!({ "type": "text", "text": "" })),
        text_delta(0, "first reply"),
        stop(0),
        // m2 starts on the same stream: m1 will never get a complete line.
        start("m2"),
        block_start(0, json!({ "type": "text", "text": "" })),
        text_delta(0, "second reply"),
        stop(0),
    ];
    let (open, p) = check(&old, WindowEnd::Open);
    assert_eq!(open, old, "Open keeps both replies' fragments");
    assert_eq!(p.stats.pending_fragments, 8);
    let (fin, p) = check(&old, WindowEnd::Final);
    assert!(no_fragments(&fin).is_ok(), "{fin:?}");
    assert_eq!(p.stats.interrupted_lines, 2);
    assert!(fin.iter().any(|l| l.contains("first reply") && l.contains("interrupted")));
    assert!(fin.iter().any(|l| l.contains("second reply") && l.contains("interrupted")));
}

#[test]
fn a_kind_with_a_proof_is_dropped_with_its_complete_line_and_a_kind_without_one_is_named() {
    // The kinds a real stream carries that the reduce did not rebuild: a server tool, citations on a text block, a result block
    // that came whole in its start event, a ping, and an event of a kind nobody has heard of.
    let search_result = json!({ "type": "web_search_tool_result", "tool_use_id": "srv_1", "content": [{ "type": "web_search_result", "url": "u" }] });
    let old: Vec<String> = vec![
        user("go"),
        start("m1"),
        ev(Value::Null, json!({ "type": "ping" })),
        block_start(0, json!({ "type": "server_tool_use", "id": "srv_1", "name": "web_search", "input": {} })),
        delta(0, json!({ "type": "input_json_delta", "partial_json": "{\"q\":\"x\"}" })),
        stop(0),
        block_start(1, search_result.clone()),
        stop(1),
        block_start(2, json!({ "type": "text", "text": "" })),
        delta(2, json!({ "type": "text_delta", "text": "found it" })),
        delta(2, json!({ "type": "citations_delta", "citation": { "url": "u" } })),
        stop(2),
        ev(Value::Null, json!({ "type": "future_event", "x": 1 })),
        assistant(
            "m1",
            vec![
                json!({ "type": "server_tool_use", "id": "srv_1", "name": "web_search", "input": { "q": "x" } }),
                search_result,
                json!({ "type": "text", "text": "found it", "citations": [{ "url": "u" }] }),
            ],
        ),
        result(),
    ];
    let (new, plan) = check(&old, WindowEnd::Final);
    assert_eq!(no_fragments(&new), Ok(()), "{new:?}");
    assert_eq!(plan.stats.unproven_fragments, 0);
    assert_eq!(plan.stats.unknown_kinds.get("event:future_event"), Some(&1));
    assert_eq!(plan.stats.unknown_kinds.len(), 1, "a ping is a known event with nothing in it: {:?}", plan.stats.unknown_kinds);
}

#[test]
fn an_error_event_and_a_cut_off_reply_with_an_unknown_event_are_kept() {
    let with_error: Vec<String> = vec![
        start("m1"),
        block_start(0, json!({ "type": "text", "text": "" })),
        text_delta(0, "hi"),
        stop(0),
        ev(Value::Null, json!({ "type": "error", "error": { "type": "overloaded_error" } })),
        assistant("m1", vec![json!({ "type": "text", "text": "hi" })]),
        result(),
    ];
    let (new, plan) = check(&with_error, WindowEnd::Final);
    assert_eq!(new, with_error, "an error is data no complete line holds");
    assert_eq!(plan.stats.unproven_by_cause.get("error_event"), Some(&5));
    // A reply cut off (no complete line) that also names an unknown event: not rebuilt, since nothing says the event holds nothing.
    let cut_off: Vec<String> = vec![start("m2"), block_start(0, json!({ "type": "text", "text": "" })), text_delta(0, "half"), ev(Value::Null, json!({ "type": "future_event" })), result()];
    let (new, plan) = check(&cut_off, WindowEnd::Final);
    assert_eq!(new, cut_off);
    assert_eq!(plan.stats.unproven_by_cause.get("cut_off_message_with_unknown_event"), Some(&4));
}

#[test]
fn a_reply_cut_off_after_citations_is_kept_and_an_interrupted_line_cannot_stand_for_it() {
    let cited = |with_citation: bool| {
        let mut v = vec![start("m1"), block_start(0, json!({ "type": "text", "text": "" })), text_delta(0, "see")];
        if with_citation {
            v.push(delta(0, json!({ "type": "citations_delta", "citation": { "url": "u" } })));
        }
        v.push(result());
        v
    };
    // Cut off with a citation: no complete line can carry it, and an interrupted line would drop it, so the fragments stay.
    let with = cited(true);
    let (new, plan) = check(&with, WindowEnd::Final);
    assert_eq!(new, with);
    assert_eq!(plan.stats.unproven_by_cause.get("cut_off_block_with_citations"), Some(&4));
    // The same reply without the citation is rebuilt as an interrupted line, and the checker refuses that line for the cited one.
    let (rebuilt, _) = check(&cited(false), WindowEnd::Final);
    assert!(rebuilt.iter().any(|l| l.contains("\"interrupted\":true")), "{rebuilt:?}");
    assert!(verify(&with, &rebuilt).is_err(), "the checker must fail when an interrupted line stands in for a cited block");
}

#[test]
fn a_cited_block_is_dropped_only_for_a_complete_block_with_the_same_citations() {
    let streamed = |complete: Value| {
        vec![
            user("go"),
            start("m1"),
            block_start(0, json!({ "type": "text", "text": "" })),
            text_delta(0, "see"),
            delta(0, json!({ "type": "citations_delta", "citation": { "url": "a" } })),
            delta(0, json!({ "type": "citations_delta", "citation": { "url": "b" } })),
            stop(0),
            assistant("m1", vec![complete]),
            result(),
        ]
    };
    let same = json!({ "type": "text", "text": "see", "citations": [{ "url": "a" }, { "url": "b" }] });
    let old = streamed(same);
    let (new, plan) = check(&old, WindowEnd::Final);
    assert_eq!(no_fragments(&new), Ok(()), "the same citations, in order, prove the block: {new:?}");
    assert_eq!(plan.stats.unproven_fragments, 0);
    // The text alone is not the proof: missing, other, fewer, reordered and extra citations keep the fragments.
    let wrong = [
        json!({ "type": "text", "text": "see" }),
        json!({ "type": "text", "text": "see", "citations": [{ "url": "a" }, { "url": "c" }] }),
        json!({ "type": "text", "text": "see", "citations": [{ "url": "a" }] }),
        json!({ "type": "text", "text": "see", "citations": [{ "url": "b" }, { "url": "a" }] }),
        json!({ "type": "text", "text": "see", "citations": [{ "url": "a" }, { "url": "b" }, { "url": "c" }] }),
    ];
    for complete in wrong {
        let old = streamed(complete.clone());
        let (new, _) = check(&old, WindowEnd::Final);
        assert_eq!(new, old, "the fragments stay for {complete}");
        // The checker, apart from the planner: a window that dropped them anyway is refused.
        let dropped: Vec<String> = old.iter().filter(|l| !is_fragment(l)).cloned().collect();
        assert!(verify(&old, &dropped).is_err(), "the checker must refuse a drop for {complete}");
    }
}

#[test]
fn the_fragments_kept_as_unproven_are_counted_by_why() {
    // A message of another role, and a reply with a delta of a kind this module cannot reassemble.
    let other_role = ev(Value::Null, json!({ "type": "message_start", "message": { "id": "u", "role": "user", "content": [] } }));
    let mut lines = vec![other_role];
    lines.extend([start("w"), block_start(0, json!({ "type": "text", "text": "" })), delta(0, json!({ "type": "future_delta", "x": 1 }))]);
    lines.push(assistant("w", vec![json!({ "type": "text", "text": "x" })]));
    lines.push(result());
    let plan = plan_window(&lines, WindowEnd::Open);
    assert_eq!(plan.stats.unproven_fragments, 4);
    assert_eq!(plan.stats.unproven_by_cause.get("message_of_another_role"), Some(&1));
    assert_eq!(plan.stats.unproven_by_cause.get("unknown_delta_kind"), Some(&3));
}

#[test]
fn a_reply_whose_withheld_value_arrived_in_pieces_is_stored_once() {
    let value = "s3cret-split-across-deltas-84f1";
    crate::backend::transcript::withhold::hold("compact-split-test", value, None);
    let said = format!("the key is {value}, keep it");
    let input = json!({ "command": value }); // split by `tool_reply` inside the value
    // Stored as append stores it: each line masked on its own, so the pieces stay and the complete line does not.
    let mut old = vec![user("go")];
    old.extend(text_reply("m1", &said));
    old.extend(tool_reply("m2", "toolu_1", &input));
    old.extend(msg_end());
    old.push(result());
    let old: Vec<String> = old.iter().map(|l| crate::backend::transcript::withhold::text(l).into_owned()).collect();
    let (new, plan) = check(&old, WindowEnd::Open);
    crate::backend::transcript::withhold::release("compact-split-test");
    assert_eq!(kinds(&new), vec!["user", "assistant", "assistant", "result"]);
    assert_eq!(plan.stats.interrupted_lines, 0);
}

#[test]
fn a_reply_holding_a_whole_key_of_several_lines_is_stored_once() {
    // The last line is too short to be masked on its own.
    let body = ["MIIEvQIBADANBgkqhkiG9w0BAQEFAASC0001", "q8Yt3mZr0VbXc5Lp2nAa9Ds7Fg4Hj6Kk0002", "Zx9Cv7Bn5Mm3As1Df2Gh4Jk6Lz8Qw0Er0003", "Qx9="];
    let key = format!("-----BEGIN TEST KEY-----\n{}\n-----END TEST KEY-----", body.join("\n"));
    crate::backend::transcript::withhold::hold("compact-key-test", &key, None);
    let said = format!("here it is:\n{key}\ndone");
    let input = json!({ "command": format!("echo '{key}'") });
    // Stored as append stores it: a piece that holds a whole line of the key has that line masked, and the complete
    // line has one mark for the whole key.
    let mut old = vec![user("go")];
    old.extend(text_reply("m1", &said));
    old.extend(tool_reply("m2", "toolu_1", &input));
    old.extend(msg_end());
    old.push(result());
    let old: Vec<String> = old.iter().map(|l| crate::backend::transcript::withhold::text(l).into_owned()).collect();
    let (new, plan) = check(&old, WindowEnd::Open);
    crate::backend::transcript::withhold::release("compact-key-test");
    assert_eq!(kinds(&new), vec!["user", "assistant", "assistant", "result"]);
    assert_eq!(plan.stats.interrupted_lines, 0);
}

#[test]
fn what_stands_under_a_mark_may_only_be_what_masking_in_pieces_leaves() {
    let kept = "a sentence the person would want to keep";
    assert!(!stored_as("[withheld]", &format!("{kept} [withheld]")));
    assert!(!stored_as("[withheld]", &format!("[withheld] {kept}")));
    assert!(!stored_as("[withheld]", &format!("[withheld]\n{kept}\n[withheld]")));
    assert!(!stored_as("[withheld]", "-----BEGIN TEST KEY-----\nno mark in it"));
    assert!(stored_as("key: [withheld] end", "key: -----BEGIN TEST KEY-----\n[withheld]\nQx9=\n-----END TEST KEY----- end"));
    // As a JSON input holds its line breaks.
    assert!(stored_as(r#"{"a":"[withheld]"}"#, r#"{"a":"[withheld]\n[withheld]\r\nQx9="}"#));
}
