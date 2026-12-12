// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use serde_json::json;

/// What OpenRouter sent for a free model: the first event of a real reply.
const MESSAGE_START: &str = r#"data: {"type":"message_start","message":{"id":"msg_1","type":"message","role":"assistant","container":null,"content":[],"model":"meta/muse-ember-1.1:free","stop_reason":null,"usage":{"input_tokens":0,"output_tokens":0,"output_tokens_details":null,"cache_creation_input_tokens":null,"cache_read_input_tokens":null,"cache_creation":null,"server_tool_use":null,"service_tier":null,"speed":"standard"}}}"#;
const MESSAGE_DELTA: &str = r#"data: {"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"input_tokens":11983,"output_tokens":51,"cache_creation_input_tokens":null,"cache_read_input_tokens":116,"cost":0}}"#;

fn data(line: &str) -> Value {
    serde_json::from_str(line.strip_prefix("data: ").unwrap().trim()).unwrap()
}

fn run(body: &str) -> String {
    let mut scrub = NullCounts::default();
    let mut out = scrub.push(body.as_bytes());
    out.extend(scrub.finish());
    String::from_utf8(out).unwrap()
}

#[test]
fn a_message_start_loses_its_null_counts_and_keeps_the_rest() {
    let out = run(&format!("event: message_start\n{MESSAGE_START}\n\n"));
    let event = data(out.lines().nth(1).unwrap());
    assert_eq!(event["message"]["usage"], json!({"input_tokens": 0, "output_tokens": 0, "speed": "standard"}));
    assert_eq!(event["message"]["model"], "meta/muse-ember-1.1:free");
    assert!(event["message"]["container"].is_null(), "only usage is touched");
    assert!(out.starts_with("event: message_start\n") && out.ends_with("\n\n"));
}

#[test]
fn a_message_delta_keeps_the_counts_that_are_numbers() {
    let out = run(&format!("{MESSAGE_DELTA}\n"));
    let event = data(out.lines().next().unwrap());
    assert_eq!(event["usage"], json!({"input_tokens": 11983, "output_tokens": 51, "cache_read_input_tokens": 116, "cost": 0}));
    assert!(event["delta"]["stop_sequence"].is_null());
}

#[test]
fn a_stream_with_nothing_to_remove_comes_out_byte_for_byte() {
    let body = "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"text\":\"a null\"}}\r\n\r\n: ping\n\ndata: [DONE]\n\n";
    assert_eq!(run(body), body);
}

#[test]
fn a_line_split_across_chunks_is_read_whole() {
    let line = format!("{MESSAGE_START}\n");
    let (a, b) = line.as_bytes().split_at(97);
    let mut scrub = NullCounts::default();
    assert!(scrub.push(a).is_empty(), "nothing goes out until the line ends");
    let out = String::from_utf8(scrub.push(b)).unwrap();
    assert!(!out.contains("cache_read_input_tokens"));
}

#[test]
fn a_last_line_without_a_newline_is_scrubbed_at_the_end() {
    assert!(!run(MESSAGE_DELTA).contains("cache_creation_input_tokens"));
}

#[test]
fn a_crlf_line_keeps_its_ending() {
    let out = run(&format!("{MESSAGE_DELTA}\r\n\r\n"));
    assert!(out.ends_with("}\r\n\r\n"), "{out:?}");
}

#[test]
fn a_line_that_is_not_json_or_not_text_passes_on() {
    let body = "data: {not json null\n";
    assert_eq!(run(body), body);
    let mut scrub = NullCounts::default();
    assert_eq!(scrub.push(&[0xff, 0xfe, b'\n']), vec![0xff, 0xfe, b'\n']);
}

#[test]
fn only_openrouter_answers_are_changed() {
    assert!(applies_to("openrouter"));
    assert!(!applies_to("bedrock") && !applies_to("anthropic") && !applies_to("deepseek"));
}
