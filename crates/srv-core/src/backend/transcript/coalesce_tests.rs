// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::transcript::compact::{compact_lines, verify};
use serde_json::json;

fn update(kind: &str, text: &str) -> String {
    json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "s1", "update": { "sessionUpdate": kind, "content": { "type": "text", "text": text } } } }).to_string()
}

fn msg(text: &str) -> String {
    update("agent_message_chunk", text)
}

fn thought(text: &str) -> String {
    update("agent_thought_chunk", text)
}

fn tool_call(id: &str) -> String {
    json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "s1", "update": { "sessionUpdate": "tool_call", "toolCallId": id, "title": "ls", "status": "in_progress", "rawInput": { "command": "ls" } } } }).to_string()
}

fn answer(n: u64) -> String {
    json!({ "jsonrpc": "2.0", "id": n, "result": { "stopReason": "end_turn" } }).to_string()
}

/// The text of a line that is a chunk.
fn text_of(line: &str) -> String {
    chunk_of(line).expect("a chunk").text
}

#[test]
fn a_run_of_chunks_becomes_one_line_with_the_exact_text_of_all_of_them() {
    let pieces = ["Hel", "lo ", "wörld — 日本語 🧑‍💻 ", "\"quoted\" \\ back\\slash \n newline \t tab \u{0} nul \u{7f}", "e\u{301}", ""];
    let lines: Vec<String> = pieces.iter().map(|p| msg(p)).collect();
    let found = runs(&lines, WindowEnd::Final);
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].first, found[0].last), (0, pieces.len() - 1));
    assert_eq!(text_of(&found[0].line), pieces.concat(), "every character, in order");
    let (first, joined_chunk) = (chunk_of(&lines[0]).unwrap(), chunk_of(&found[0].line).unwrap());
    assert_eq!(first.shape, joined_chunk.shape, "nothing but the text differs from the line it replaces");
}

#[test]
fn chunks_that_differ_in_anything_but_the_text_are_not_joined() {
    let with_meta = json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "s1", "update": { "sessionUpdate": "agent_message_chunk", "_meta": { "n": 1 }, "content": { "type": "text", "text": "b" } } } }).to_string();
    let with_annotation = json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "s1", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "c", "annotations": { "audience": ["user"] } } } } }).to_string();
    let other_id = json!({ "jsonrpc": "2.0", "id": 4, "method": "session/update", "params": { "sessionId": "s1", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "d" } } } }).to_string();
    let other_session = json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "s9", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "e" } } } }).to_string();
    for different in [thought("x"), with_meta, with_annotation, other_id, other_session] {
        let lines = vec![msg("a"), different.clone(), msg("z")];
        assert!(runs(&lines, WindowEnd::Final).is_empty(), "joined across {different}");
    }
}

#[test]
fn only_session_update_text_chunks_are_chunks() {
    let image = json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "s1", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "image", "data": "AAAA", "mimeType": "image/png" } } } }).to_string();
    let wrong_method = json!({ "jsonrpc": "2.0", "method": "session/other", "params": { "sessionId": "s1", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "x" } } } }).to_string();
    let user_chunk = update("user_message_chunk", "replayed");
    let not_json = "{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"update\":{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{\"type\":\"text\",\"text\":\"lone \\ud83d\"}}}}".to_string();
    for not_a_chunk in [image, wrong_method, user_chunk, not_json, tool_call("c1"), answer(3), "plain text".to_string()] {
        assert!(chunk_of(&not_a_chunk).is_none(), "{not_a_chunk}");
        let lines = vec![not_a_chunk.clone(), not_a_chunk.clone()];
        assert!(runs(&lines, WindowEnd::Final).is_empty());
        assert_eq!(canonical(&lines), lines, "kept as it is");
    }
}

#[test]
fn a_tool_call_or_any_other_line_ends_a_run_and_is_kept_byte_for_byte() {
    let lines = vec![msg("a"), msg("b"), tool_call("c1"), msg("c"), msg("d"), msg("e"), answer(1), msg("f")];
    let found = runs(&lines, WindowEnd::Final);
    assert_eq!(found.iter().map(|r| (r.first, r.last)).collect::<Vec<_>>(), [(0, 1), (3, 5)]);
    assert_eq!((text_of(&found[0].line), text_of(&found[1].line)), ("ab".to_string(), "cde".to_string()));
    let (out, plan) = compact_lines(&lines, WindowEnd::Final);
    assert_eq!(out.len(), 5);
    assert_eq!(out[1], lines[2], "the tool call is the line it was");
    assert_eq!(out[3], lines[6]);
    assert_eq!(out[4], lines[7], "a lone chunk is the line it was");
    assert_eq!((plan.stats.coalesced_runs, plan.stats.coalesced_chunks, plan.stats.interrupted_lines), (2, 5, 0));
    verify(&lines, &out).expect("a correct compact form");
}

#[test]
fn a_run_that_reaches_the_end_of_an_open_window_waits_for_the_rest_of_it() {
    let lines = vec![msg("a"), msg("b"), tool_call("c1"), msg("c"), msg("d")];
    let open = runs(&lines, WindowEnd::Open);
    assert_eq!(open.iter().map(|r| (r.first, r.last)).collect::<Vec<_>>(), [(0, 1)], "the run at the end is left");
    let (out, _) = compact_lines(&lines, WindowEnd::Open);
    assert_eq!(out[2..], lines[3..], "its chunks are the lines they were");
    assert_eq!(runs(&lines, WindowEnd::Final).len(), 2, "a final window joins it");
}

#[test]
fn the_check_agrees_with_a_correct_plan_and_fails_on_a_wrong_one() {
    let lines = vec![msg("one "), msg("two "), msg("three"), tool_call("c1"), thought("hm "), thought("mm"), answer(2)];
    let (good, _) = compact_lines(&lines, WindowEnd::Final);
    verify(&lines, &good).expect("the plan's own result passes");
    assert!(verify(&lines, &lines).is_ok(), "lines that were not joined are the same text");
    // A character lost from the text.
    let lost: Vec<String> = good.iter().map(|l| l.replace("three", "thre")).collect();
    assert!(verify(&lines, &lost).is_err(), "a lost character");
    // A chunk dropped, one added, two moved.
    let mut dropped = lines.clone();
    dropped.remove(1);
    assert!(verify(&lines, &dropped).is_err(), "a dropped chunk");
    let mut doubled = lines.clone();
    doubled.insert(1, msg("two "));
    assert!(verify(&lines, &doubled).is_err(), "a chunk twice");
    let mut moved = good.clone();
    moved.swap(0, 2);
    assert!(verify(&lines, &moved).is_err(), "lines in another order");
    // A tool call lost, and a joined line that took the text of a different kind.
    let mut no_tool = good.clone();
    no_tool.remove(1);
    assert!(verify(&lines, &no_tool).is_err(), "a tool call dropped");
    let wrong_kind = vec![thought("one two three"), good[1].clone(), good[2].clone(), good[3].clone()];
    assert!(verify(&lines, &wrong_kind).is_err(), "a reply written as reasoning");
}

#[test]
fn joining_is_idempotent_and_a_split_run_is_the_same_text_as_a_whole_one() {
    let lines: Vec<String> = ["a", "b", "c", "d", "e"].iter().map(|t| msg(t)).collect();
    let (once, _) = compact_lines(&lines, WindowEnd::Final);
    let (twice, plan) = compact_lines(&once, WindowEnd::Final);
    assert_eq!(once, twice);
    assert_eq!(plan.stats.coalesced_runs, 0);
    // A pass that stopped in the middle of a run (two windows) leaves two lines whose text is the whole.
    let (head, _) = compact_lines(&lines[..2], WindowEnd::Final);
    let (tail, _) = compact_lines(&lines[2..], WindowEnd::Final);
    let split: Vec<String> = head.into_iter().chain(tail).collect();
    assert_eq!(split.len(), 2);
    verify(&lines, &split).expect("two joined lines are the text of five chunks");
    assert_eq!(canonical(&split), once, "and are one run to the check");
}

#[test]
fn the_counts_say_what_a_pass_would_join() {
    let lines = vec![msg("a"), msg("b"), tool_call("c1"), msg("c"), answer(1)];
    assert_eq!(joinable(&lines), 2);
    assert_eq!(joinable(&[answer(1)]), 0);
}

#[test]
fn a_withheld_value_split_across_pieces_is_masked_in_the_joined_line() {
    let secret = "s3cret-split-across-chunks-7ab";
    crate::backend::transcript::withhold::hold("coalesce-test", secret, None);
    let lines = vec![msg(&format!("the key is {}", &secret[..10])), msg(&secret[10..])];
    let (new, _) = compact_lines(&lines, WindowEnd::Final);
    let checked = verify(&lines, &new);
    crate::backend::transcript::withhold::release("coalesce-test");
    assert_eq!(new.len(), 1);
    assert!(!new[0].contains(secret) && new[0].contains(crate::backend::transcript::withhold::MARK), "{}", new[0]);
    assert!(checked.is_ok(), "the masked line is what the check compares: {checked:?}");
}
