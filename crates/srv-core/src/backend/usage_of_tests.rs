// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The fixtures are lines of each provider's shape. The Claude counts are those of two real calls written by Claude
//! Code 2.1.321 (2026-11-27), with the message and request ids replaced; the Codex lines have the shape codex-cli
//! 0.154.0 writes (measured 2026-10-22, as `codex_context.rs` records) with the counts made up, since Codex is not
//! installed on the host this was written on, so its two unconfirmed facts (cached tokens inside `input_tokens`,
//! reasoning inside `output_tokens`) are what the OpenAI protocol source and third-party parsers say, not a
//! measurement here. The route lines are the shapes `model_gateway/usage.rs` reads.

use serde_json::json;

use super::*;

/// A real call: 2 fresh, 57,022 written (all of the 1-hour kind), 13,402 read, 362 out of which 96 were thinking.
const CLAUDE_FRAME: &str = r#"{"type":"assistant","message":{"id":"msg_test_a","type":"message","role":"assistant","model":"claude-sonnet-5-5","content":[{"type":"tool_use","id":"toolu_1","name":"Bash","input":{"command":"ls"}}],"usage":{"input_tokens":2,"cache_creation_input_tokens":57022,"cache_read_input_tokens":13402,"output_tokens":362,"output_tokens_details":{"thinking_tokens":96},"server_tool_use":{"web_search_requests":0,"web_fetch_requests":0},"service_tier":"standard","cache_creation":{"ephemeral_1h_input_tokens":57022,"ephemeral_5m_input_tokens":0},"inference_geo":"global","iterations":[{"input_tokens":2,"output_tokens":362,"cache_read_input_tokens":13402,"cache_creation_input_tokens":57022,"type":"message"}],"speed":"standard","fallback_credit":null}},"parent_tool_use_id":null,"session_id":"s"}"#;

/// Another real call: 4 fresh, 764 written (1 hour), 80,012 read, 512 out, 413 of them thinking.
fn claude_file_line(sidechain: bool) -> String {
    json!({
        "isSidechain": sidechain, "type": "assistant", "requestId": "req_test_b",
        "message": { "id": "msg_test_b", "model": "claude-sonnet-5-5", "content": [{ "type": "thinking", "thinking": "" }],
            "usage": { "input_tokens": 4, "cache_creation_input_tokens": 764, "cache_read_input_tokens": 80012, "output_tokens": 512,
                "output_tokens_details": { "thinking_tokens": 413 },
                "cache_creation": { "ephemeral_1h_input_tokens": 764, "ephemeral_5m_input_tokens": 0 } } }
    })
    .to_string()
}

#[test]
fn a_claude_call_is_read_into_six_buckets_that_do_not_overlap() {
    let call = usage_of(CLAUDE_FRAME).expect("a call");
    assert_eq!(call.buckets, Buckets { uncached_input: 2, cache_read: 13_402, cache_write_5m: 0, cache_write_1h: 57_022, output: 266, reasoning: 96 });
    assert_eq!((call.buckets.prompt(), call.buckets.total()), (70_426, 70_788), "thinking is inside the 362 the line says, not on top of it");
    assert_eq!((call.model.as_deref(), call.message_id.as_deref(), call.kind, call.source), (Some("claude-sonnet-5-5"), Some("msg_test_a"), CallKind::Main, Source::Claude));
    assert!(call.reasoning_reported);
}

#[test]
fn the_same_call_repeated_per_content_block_reads_the_same() {
    let again = CLAUDE_FRAME.replace("\"tool_use\"", "\"text\"");
    assert_eq!(usage_of(CLAUDE_FRAME).map(|c| (c.buckets, c.message_id)), usage_of(&again).map(|c| (c.buckets, c.message_id)));
}

#[test]
fn a_sidechain_or_parented_line_is_a_subagents_call() {
    let file = usage_of(&claude_file_line(true)).unwrap();
    assert_eq!((file.kind, file.request_id.as_deref(), file.buckets.reasoning, file.buckets.output), (CallKind::Subagent, Some("req_test_b"), 413, 99));
    assert_eq!(usage_of(&claude_file_line(false)).unwrap().kind, CallKind::Main);
    let parented = CLAUDE_FRAME.replace("\"parent_tool_use_id\":null", "\"parent_tool_use_id\":\"toolu_9\"");
    assert_eq!(usage_of(&parented).unwrap().kind, CallKind::Subagent);
}

#[test]
fn a_compaction_is_marked_by_the_reader_that_sees_the_marker() {
    assert_eq!(usage_of(CLAUDE_FRAME).unwrap().as_compaction().kind, CallKind::Compaction);
}

#[test]
fn message_start_is_read_wrapped_in_a_stream_event_or_bare() {
    let start = json!({ "id": "msg_x", "model": "claude-sonnet-5-5", "usage": { "input_tokens": 10, "cache_read_input_tokens": 90, "output_tokens": 1 } });
    let wrapped = json!({ "type": "stream_event", "event": { "type": "message_start", "message": start } }).to_string();
    let bare = json!({ "type": "message_start", "message": start }).to_string();
    let a = usage_of(&wrapped).unwrap();
    assert_eq!((a.buckets.uncached_input, a.buckets.cache_read, a.buckets.output, a.source), (10, 90, 1, Source::Claude));
    let b = usage_of(&bare).unwrap();
    assert_eq!((b.buckets, b.message_id.as_deref(), b.source), (a.buckets, Some("msg_x"), Source::Response));
    let delta = json!({ "type": "stream_event", "event": { "type": "message_delta", "usage": { "output_tokens": 50 } } }).to_string();
    assert_eq!(usage_of(&delta), None, "a delta has no id: the call is counted from its start and its frames");
}

#[test]
fn cache_writes_without_a_split_count_as_the_default_kind_and_a_split_that_falls_short_adds_the_rest() {
    let plain = json!({ "type": "message", "model": "m", "usage": { "input_tokens": 1, "cache_creation_input_tokens": 300 } }).to_string();
    let b = usage_of(&plain).unwrap().buckets;
    assert_eq!((b.cache_write_5m, b.cache_write_1h), (300, 0));
    let short = json!({ "model": "m", "usage": { "cache_creation_input_tokens": 300, "cache_creation": { "ephemeral_5m_input_tokens": 100, "ephemeral_1h_input_tokens": 150 } } }).to_string();
    let b = usage_of(&short).unwrap().buckets;
    assert_eq!((b.cache_write_5m, b.cache_write_1h, b.cache_write()), (150, 150, 300));
}

#[test]
fn thinking_never_exceeds_the_output_it_is_part_of() {
    let odd = json!({ "model": "m", "usage": { "output_tokens": 10, "output_tokens_details": { "thinking_tokens": 99 } } }).to_string();
    let b = usage_of(&odd).unwrap().buckets;
    assert_eq!((b.output, b.reasoning, b.total()), (0, 10, 10));
}

#[test]
fn what_reports_no_usage_is_not_a_call_and_is_never_zero() {
    let synthetic = CLAUDE_FRAME.replace("claude-sonnet-5-5", "<synthetic>");
    for line in [
        synthetic.as_str(),
        r#"{"type":"assistant","message":{"id":"m","content":[]}}"#,
        r#"{"type":"assistant","message":{"id":"m","usage":{}}}"#,
        r#"{"type":"assistant","message":{"id":"m","usage":{"input_tokens":"7"}}}"#,
        r#"{"type":"assistant","message":{"id":"m","usage":{"tokens":7}}}"#,
        r#"{"type":"assistant","message":{"id":"m","usage":"none"}}"#,
        r#"{"type":"user","message":{"usage":{"input_tokens":1}}}"#,
        r#"{"type":"system","subtype":"compact_boundary","usage":{"input_tokens":1}}"#,
        r#"{"usage":null}"#,
        "not json at all with \"usage\" in it",
        "",
    ] {
        assert_eq!(usage_of(line), None, "{line}");
    }
    assert_eq!(usage_of(&format!("{{\"type\":\"assistant\",\"message\":{{\"usage\":{{\"input_tokens\":1}},\"x\":\"{}\"}}}}", "u".repeat(LINE_MAX))), None, "a long line is a tool result");
}

#[test]
fn a_turns_end_is_a_sum_read_apart_from_calls() {
    let result = json!({ "type": "result", "subtype": "success", "total_cost_usd": 0.25,
        "usage": { "input_tokens": 100, "cache_creation_input_tokens": 20, "cache_read_input_tokens": 5000, "output_tokens": 300 } });
    assert_eq!(usage_of(&result.to_string()), None, "the sum is not a call");
    let b = turn_total(&result).unwrap();
    assert_eq!((b.uncached_input, b.cache_write(), b.cache_read, b.output, b.reasoning), (100, 20, 5000, 300, 0));
    assert_eq!(turn_total(&json!({ "type": "result", "usage": { "surprise": 1 } })), None);
    assert_eq!(turn_total(&json!({ "type": "result" })), None);
}

fn codex(info: serde_json::Value) -> String {
    json!({ "timestamp": "2026-10-23T01:15:23.217Z", "type": "event_msg", "payload": { "type": "token_count", "info": info } }).to_string()
}

#[test]
fn a_codex_call_has_its_cached_tokens_taken_out_of_its_input() {
    let line = codex(json!({
        "total_token_usage": { "input_tokens": 42_939, "cached_input_tokens": 40_939, "output_tokens": 15 },
        "last_token_usage": { "input_tokens": 14_331, "cached_input_tokens": 14_080, "output_tokens": 5, "reasoning_output_tokens": 2, "total_tokens": 14_336 },
        "model_context_window": 258_400 }));
    let call = usage_of(&line).expect("a call");
    assert_eq!(call.buckets, Buckets { uncached_input: 251, cache_read: 14_080, cache_write_5m: 0, cache_write_1h: 0, output: 3, reasoning: 2 });
    assert_eq!((call.source, call.kind, call.model, call.message_id, call.reasoning_reported), (Source::Codex, CallKind::Main, None, None, true));
    assert_eq!(call.buckets.prompt(), 14_331, "the call's whole prompt, as the context meter reads it");
}

#[test]
fn a_codex_cache_write_is_taken_out_of_its_input_too_and_a_missing_reasoning_is_not_zero() {
    let line = codex(json!({ "last_token_usage": { "input_tokens": 1000, "cached_input_tokens": 600, "cache_write_input_tokens": 300, "output_tokens": 8 } }));
    let call = usage_of(&line).unwrap();
    assert_eq!((call.buckets.uncached_input, call.buckets.cache_read, call.buckets.cache_write_5m, call.buckets.output), (100, 600, 300, 8));
    assert!(!call.reasoning_reported);
}

#[test]
fn a_codex_count_with_no_info_or_no_last_usage_is_not_a_call() {
    assert_eq!(usage_of(&codex(json!(null))), None, "info is null before the first call");
    assert_eq!(usage_of(&codex(json!({ "total_token_usage": { "input_tokens": 5 } }))), None);
    assert_eq!(usage_of(&codex(json!({ "last_token_usage": { "output_tokens": 5 } }))), None, "no input count: not a reading");
    let other = json!({ "type": "event_msg", "payload": { "type": "agent_message", "usage": 1 } }).to_string();
    assert_eq!(usage_of(&other), None);
    let turn = json!({ "type": "turn_context", "payload": { "model": "gpt-6-astra", "usage": {} } }).to_string();
    assert_eq!(usage_of(&turn), None);
}

#[test]
fn a_route_response_body_is_read_with_the_providers_charge_left_out() {
    let body = r#"{"id":"gen-1","model":"deepseek/deepseek-v4.1-flash-1017","usage":{"input_tokens":120,"cache_read_input_tokens":40,"output_tokens":57,"cost":0.00123}}"#;
    let call = usage_of(body).unwrap();
    assert_eq!(call.buckets, Buckets { uncached_input: 120, cache_read: 40, output: 57, ..Buckets::default() });
    assert_eq!((call.model.as_deref(), call.message_id.as_deref(), call.source, call.kind), (Some("deepseek/deepseek-v4.1-flash-1017"), Some("gen-1"), Source::Response, CallKind::Main));
    let typed = body.replacen("{\"id\"", "{\"type\":\"message\",\"id\"", 1);
    assert_eq!(usage_of(&typed).map(|c| c.buckets), Some(call.buckets));
    assert_eq!(usage_of(r#"{"model":"m","usage":{"cost":0.5}}"#), None, "a charge alone is not a count");
}
