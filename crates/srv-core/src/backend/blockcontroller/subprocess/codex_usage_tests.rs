// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::io::Write;

use serde_json::json;

use super::*;

const THREAD: &str = "01a16653-6ccb-7842-8746-7619c0f55215";

/// A `token_count` shaped like codex-cli 0.154.0's: `total` the thread's running input, `last` this call's.
fn count(at: &str, total: u64, last: u64, cached: u64) -> String {
    json!({ "timestamp": at, "type": "event_msg", "payload": { "type": "token_count", "info": {
        "total_token_usage": { "input_tokens": total, "cached_input_tokens": total / 2, "output_tokens": 50 },
        "last_token_usage": { "input_tokens": last, "cached_input_tokens": cached, "output_tokens": 5, "reasoning_output_tokens": 2 },
        "model_context_window": 258_400 } } })
    .to_string()
}

fn context(model: &str) -> String {
    json!({ "type": "turn_context", "payload": { "cwd": "/w", "model": model } }).to_string()
}

fn message() -> String {
    json!({ "type": "response_item", "payload": { "type": "message", "role": "assistant", "content": [{ "type": "output_text", "text": "token_count is in this reply" }] } }).to_string()
}

fn at(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms).unwrap().format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

fn append(path: &Path, lines: &[String]) {
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
    for l in lines {
        writeln!(f, "{l}").unwrap();
    }
}

fn buckets(f: &FoundCall) -> (u64, u64, u64, u64) {
    let b = f.call.buckets;
    (b.uncached_input, b.cache_read, b.output, b.reasoning)
}

#[test]
fn each_call_is_one_event_with_the_model_of_its_turn_and_a_cache_split_out() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rollout.jsonl");
    let t = 1_800_000_000_000;
    append(&path, &[context("gpt-a"), message(), count(&at(t), 100, 100, 40), context("gpt-b"), count(&at(t + 1000), 230, 130, 100)]);
    let (found, mark) = scan(&path, THREAD, None, 0);
    assert_eq!(found.len(), 2);
    assert_eq!(buckets(&found[0]), (60, 40, 3, 2), "cached taken out of input, reasoning out of output");
    assert_eq!(found[0].call.model.as_deref(), Some("gpt-a"));
    assert_eq!(found[1].call.model.as_deref(), Some("gpt-b"));
    assert_eq!(found[0].at_ms, t);
    assert!(found[0].id.starts_with("codex|01a16653") && found[0].id != found[1].id);
    assert!(mark.is_some_and(|m| m.offset > 0));
}

#[test]
fn a_read_after_the_mark_has_only_what_was_added_and_the_model_carries_over() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rollout.jsonl");
    let t = 1_800_000_000_000;
    append(&path, &[context("gpt-a"), count(&at(t), 100, 100, 0)]);
    let (first, mark) = scan(&path, THREAD, None, 0);
    assert_eq!(first.len(), 1);
    append(&path, &[message(), count(&at(t + 5000), 220, 120, 0)]);
    let (second, _) = scan(&path, THREAD, mark, 0);
    assert_eq!(second.len(), 1);
    assert_eq!(buckets(&second[0]).0, 120);
    assert_eq!(second[0].call.model.as_deref(), Some("gpt-a"), "the turn_context was before the mark");
}

#[test]
fn a_repeated_event_a_null_info_and_a_half_written_line_are_not_calls() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rollout.jsonl");
    let t = 1_800_000_000_000;
    let null_info = json!({ "type": "event_msg", "payload": { "type": "token_count", "info": null } }).to_string();
    append(&path, &[null_info, count(&at(t), 100, 100, 0), count(&at(t + 10), 100, 100, 0), count(&at(t + 20), 190, 90, 0)]);
    // A line still being written.
    let whole = count(&at(t + 30), 300, 110, 0);
    let (head, tail) = whole.split_at(40);
    std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(head.as_bytes()).unwrap();
    let (found, mark) = scan(&path, THREAD, None, 0);
    assert_eq!(found.iter().map(|f| buckets(f).0).collect::<Vec<_>>(), vec![100, 90]);
    // Once the line is finished it is read, from where it started.
    std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(format!("{tail}\n").as_bytes()).unwrap();
    let (more, _) = scan(&path, THREAD, mark, 0);
    assert_eq!(more.iter().map(|f| buckets(f).0).collect::<Vec<_>>(), vec![110]);
}

#[test]
fn without_a_mark_only_the_turns_own_events_count() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rollout.jsonl");
    let turn_start = 1_800_000_100_000;
    append(&path, &[context("gpt-a"), count(&at(turn_start - 60_000), 100, 100, 0), count(&at(turn_start + 2_000), 210, 110, 0)]);
    let (found, mark) = scan(&path, THREAD, None, turn_start - SLACK_MS);
    assert_eq!(found.len(), 1, "an earlier turn is not counted again");
    assert_eq!(buckets(&found[0]).0, 110);
    assert_eq!(found[0].call.model.as_deref(), Some("gpt-a"));
    // With a mark the filter is off: the file is read exactly.
    append(&path, &[count(&at(turn_start - 90_000), 320, 110, 0)]);
    assert_eq!(scan(&path, THREAD, mark, turn_start).0.len(), 1);
}

#[test]
fn a_file_shorter_than_the_mark_is_read_from_its_start() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rollout.jsonl");
    let t = 1_800_000_000_000;
    append(&path, &[count(&at(t), 100, 100, 0), count(&at(t + 1), 200, 100, 0)]);
    let (_, mark) = scan(&path, THREAD, None, 0);
    std::fs::write(&path, count(&at(t + 2), 50, 50, 0) + "\n").unwrap();
    let (found, _) = scan(&path, THREAD, mark, 0);
    assert_eq!(found.len(), 1, "read from the start");
    assert_eq!(buckets(&found[0]).0, 50);
    assert!(scan(&path, THREAD, None, t + 100).0.is_empty(), "and only the turn's own events count there");
}

#[test]
fn a_missing_file_gives_nothing_and_no_mark() {
    let dir = tempfile::tempdir().unwrap();
    let (found, mark) = scan(&dir.path().join("none.jsonl"), THREAD, None, 0);
    assert!(found.is_empty() && mark.is_none());
}
