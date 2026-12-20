// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The tests of the Messages to Chat Completions adapter (`chat_adapter.rs`).

use super::*;
use crate::backend::model_gateway::usage::UsageTap;

// ---- request helpers ----

fn convert(request: Value) -> Value {
    let body = serde_json::to_vec(&request).expect("serialise");
    let chat = request_to_chat(&body, "global.amazon.ergo", "Amazon Ergo").expect("convert");
    serde_json::from_slice(&chat.body).expect("chat body is JSON")
}

fn convert_err(request: Value) -> RequestError {
    let body = serde_json::to_vec(&request).expect("serialise");
    request_to_chat(&body, "global.amazon.ergo", "Amazon Ergo").expect_err("refused")
}

fn user(text: &str) -> Value {
    json!({"role": "user", "content": text})
}

// ---- request half ----

#[test]
fn model_is_replaced_and_a_caller_stream_flag_is_recorded() {
    let body = br#"{"model":"claude-x","max_tokens":10,"stream":true,"messages":[{"role":"user","content":"hi"}]}"#;
    let chat = request_to_chat(body, "global.amazon.ergo", "Amazon Ergo").expect("convert");
    let sent: Value = serde_json::from_slice(&chat.body).expect("json");
    assert!(chat.stream);
    assert_eq!(sent["model"], "global.amazon.ergo");
    assert_eq!(sent["stream"], true);
    assert_eq!(sent["stream_options"], json!({"include_usage": true}));
}

#[test]
fn a_caller_that_did_not_stream_gets_no_stream_options() {
    let body = br#"{"model":"claude-x","messages":[{"role":"user","content":"hi"}]}"#;
    let chat = request_to_chat(body, "m", "Ergo").expect("convert");
    let sent: Value = serde_json::from_slice(&chat.body).expect("json");
    assert!(!chat.stream);
    assert_eq!(sent["stream"], false);
    assert!(sent.get("stream_options").is_none());
}

#[test]
fn a_body_that_is_not_json_is_refused() {
    assert_eq!(request_to_chat(b"not json", "m", "Ergo").unwrap_err(), RequestError::NotJson);
    assert_eq!(request_to_chat(b"[1,2]", "m", "Ergo").unwrap_err(), RequestError::NotJson);
    assert_eq!(RequestError::NotJson.to_string(), "the request is not JSON");
}

#[test]
fn system_as_a_string_is_the_first_message() {
    let sent = convert(json!({"system": "Be brief.", "messages": [user("hi")]}));
    assert_eq!(sent["messages"][0], json!({"role": "system", "content": "Be brief."}));
    assert_eq!(sent["messages"][1], json!({"role": "user", "content": "hi"}));
}

#[test]
fn system_as_blocks_joins_their_text_with_a_blank_line() {
    let system = json!([
        {"type": "text", "text": "One.", "cache_control": {"type": "ephemeral"}},
        {"type": "text", "text": "Two."}
    ]);
    let sent = convert(json!({"system": system, "messages": [user("hi")]}));
    assert_eq!(sent["messages"][0], json!({"role": "system", "content": "One.\n\nTwo."}));
}

#[test]
fn an_empty_system_prompt_is_left_out() {
    let sent = convert(json!({"system": [], "messages": [user("hi")]}));
    assert_eq!(sent["messages"].as_array().map(Vec::len), Some(1));
    assert_eq!(sent["messages"][0]["role"], "user");
}

#[test]
fn text_blocks_of_one_message_join_with_a_newline() {
    let content = json!([
        {"type": "text", "text": "first", "cache_control": {"type": "ephemeral"}},
        {"type": "text", "text": "second"}
    ]);
    let sent = convert(json!({"messages": [{"role": "user", "content": content}]}));
    assert_eq!(sent["messages"][0], json!({"role": "user", "content": "first\nsecond"}));
}

#[test]
fn thinking_blocks_are_dropped() {
    let content = json!([
        {"type": "thinking", "thinking": "hmm", "signature": "sig"},
        {"type": "redacted_thinking", "data": "xx"},
        {"type": "text", "text": "answer"}
    ]);
    let sent = convert(json!({"messages": [user("q"), {"role": "assistant", "content": content}]}));
    assert_eq!(sent["messages"][1], json!({"role": "assistant", "content": "answer"}));
}

#[test]
fn a_document_or_unknown_block_is_dropped_silently() {
    let content = json!([
        {"type": "document", "source": {"type": "text", "data": "x"}},
        {"type": "mystery"},
        {"type": "text", "text": "kept"}
    ]);
    let sent = convert(json!({"messages": [{"role": "user", "content": content}]}));
    assert_eq!(sent["messages"], json!([{"role": "user", "content": "kept"}]));
}

#[test]
fn a_tool_use_becomes_a_tool_call_with_arguments_as_a_json_string() {
    let content = json!([
        {"type": "text", "text": "reading"},
        {"type": "tool_use", "id": "toolu_1", "name": "read", "input": {"path": "a.rs"}}
    ]);
    let sent = convert(json!({"messages": [user("go"), {"role": "assistant", "content": content}]}));
    let message = &sent["messages"][1];
    assert_eq!(message["content"], "reading");
    let call = &message["tool_calls"][0];
    assert_eq!(call["id"], "toolu_1");
    assert_eq!(call["type"], "function");
    assert_eq!(call["function"]["name"], "read");
    let arguments = call["function"]["arguments"].as_str().expect("a string");
    assert_eq!(serde_json::from_str::<Value>(arguments).expect("json"), json!({"path": "a.rs"}));
}

#[test]
fn an_assistant_message_with_only_tool_calls_has_null_content() {
    let content = json!([{"type": "tool_use", "id": "t", "name": "n", "input": {}}]);
    let sent = convert(json!({"messages": [{"role": "assistant", "content": content}]}));
    assert!(sent["messages"][0]["content"].is_null());
    assert_eq!(sent["messages"][0]["tool_calls"].as_array().map(Vec::len), Some(1));
}

#[test]
fn tool_results_come_first_in_order_then_the_user_text() {
    let content = json!([
        {"type": "text", "text": "and then?"},
        {"type": "tool_result", "tool_use_id": "t1", "content": "one"},
        {"type": "tool_result", "tool_use_id": "t2", "content": [{"type": "text", "text": "two"}, {"type": "text", "text": "more"}]}
    ]);
    let sent = convert(json!({"messages": [{"role": "user", "content": content}]}));
    let messages = sent["messages"].as_array().expect("array");
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[0], json!({"role": "tool", "tool_call_id": "t1", "content": "one"}));
    assert_eq!(messages[1], json!({"role": "tool", "tool_call_id": "t2", "content": "two\nmore"}));
    assert_eq!(messages[2], json!({"role": "user", "content": "and then?"}));
}

#[test]
fn a_tool_result_without_text_gets_no_user_message_and_an_error_is_marked() {
    let content = json!([
        {"type": "tool_result", "tool_use_id": "t1", "is_error": true, "content": "no such file"},
        {"type": "tool_result", "tool_use_id": "t2"}
    ]);
    let sent = convert(json!({"messages": [{"role": "user", "content": content}]}));
    assert_eq!(
        sent["messages"],
        json!([
            {"role": "tool", "tool_call_id": "t1", "content": "Error: no such file"},
            {"role": "tool", "tool_call_id": "t2", "content": ""}
        ])
    );
}

#[test]
fn one_image_is_refused_in_the_exact_words() {
    let content = json!([{"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AA"}}]);
    let error = convert_err(json!({"messages": [{"role": "user", "content": content}]}));
    assert_eq!(error, RequestError::Images { count: 1, label: "Amazon Ergo".into() });
    assert_eq!(
        error.to_string(),
        "Amazon Ergo reads text only; this conversation has 1 image. Pick a model that reads images, or compact the conversation first"
    );
}

#[test]
fn two_images_count_together_also_inside_a_tool_result() {
    let top = json!([{"type": "image", "source": {"type": "url", "url": "x"}}]);
    let inner = json!([
        {"type": "tool_result", "tool_use_id": "t", "content": [{"type": "text", "text": "shot"}, {"type": "image", "source": {}}]}
    ]);
    let error = convert_err(json!({"messages": [
        {"role": "user", "content": top},
        {"role": "user", "content": inner}
    ]}));
    assert_eq!(
        error.to_string(),
        "Amazon Ergo reads text only; this conversation has 2 images. Pick a model that reads images, or compact the conversation first"
    );
}

#[test]
fn a_request_error_is_a_std_error() {
    let error: Box<dyn std::error::Error> = Box::new(RequestError::NotJson);
    assert_eq!(error.to_string(), "the request is not JSON");
}

#[test]
fn tools_become_function_tools() {
    let tools = json!([
        {"name": "read", "description": "Read a file", "input_schema": {"type": "object", "properties": {"path": {"type": "string"}}}},
        {"type": "custom", "name": "grep", "description": "Search", "input_schema": {"type": "object"}}
    ]);
    let sent = convert(json!({"messages": [user("x")], "tools": tools}));
    assert_eq!(
        sent["tools"][0],
        json!({"type": "function", "function": {
            "name": "read",
            "description": "Read a file",
            "parameters": {"type": "object", "properties": {"path": {"type": "string"}}}
        }})
    );
    assert_eq!(sent["tools"][1]["function"]["name"], "grep");
}

#[test]
fn a_server_side_tool_is_dropped_and_no_tool_left_omits_tools_and_choice() {
    let tools = json!([
        {"type": "web_search_20250305", "name": "web_search", "max_uses": 5},
        {"type": "bash_20250124", "name": "bash"}
    ]);
    let sent = convert(json!({"messages": [user("x")], "tools": tools, "tool_choice": {"type": "auto"}}));
    assert!(sent.get("tools").is_none());
    assert!(sent.get("tool_choice").is_none());
    let mixed = json!([
        {"type": "web_search_20250305", "name": "web_search"},
        {"name": "read", "input_schema": {"type": "object"}}
    ]);
    let sent = convert(json!({"messages": [user("x")], "tools": mixed, "tool_choice": {"type": "any"}}));
    assert_eq!(sent["tools"].as_array().map(Vec::len), Some(1));
    assert_eq!(sent["tools"][0]["function"]["name"], "read");
    assert_eq!(sent["tool_choice"], "required");
}

#[test]
fn tool_choice_is_mapped() {
    let tools = json!([{"name": "read", "input_schema": {"type": "object"}}]);
    let choice = |tool_choice: Value| convert(json!({"messages": [user("x")], "tools": tools, "tool_choice": tool_choice}));
    assert_eq!(choice(json!({"type": "auto"}))["tool_choice"], "auto");
    assert_eq!(choice(json!({"type": "any", "disable_parallel_tool_use": true}))["tool_choice"], "required");
    assert_eq!(choice(json!({"type": "none"}))["tool_choice"], "none");
    assert_eq!(
        choice(json!({"type": "tool", "name": "read"}))["tool_choice"],
        json!({"type": "function", "function": {"name": "read"}})
    );
    let without = convert(json!({"messages": [user("x")], "tools": tools}));
    assert!(without.get("tool_choice").is_none());
}

#[test]
fn max_tokens_is_clamped() {
    let limit = |max: Value| convert(json!({"messages": [user("x")], "max_tokens": max}))["max_completion_tokens"].clone();
    assert_eq!(limit(json!(100)), 8_192);
    assert_eq!(limit(json!(8_192)), 8_192);
    assert_eq!(limit(json!(20_000)), 20_000);
    assert_eq!(limit(json!(1_000_000)), 32_768);
    let absent = convert(json!({"messages": [user("x")]}));
    assert_eq!(absent["max_completion_tokens"], 32_768);
    assert!(absent.get("max_tokens").is_none());
}

#[test]
fn a_model_with_rules_of_its_own_is_asked_within_them_and_without_reasoning_it_does_not_have() {
    let rules = ChatRules { min_output: 1, max_output: 8_192, reasoning_effort: false };
    let ask = |max: u64| {
        let body = serde_json::to_vec(&json!({"messages": [user("x")], "max_tokens": max, "thinking": {"type": "enabled", "budget_tokens": 20_000}})).unwrap();
        let chat = request_to_chat_with(&body, "deepseek.v3.2", "DeepSeek V3.2", rules).unwrap();
        serde_json::from_slice::<Value>(&chat.body).unwrap()
    };
    assert_eq!(ask(64_000)["max_completion_tokens"], 8_192);
    assert_eq!(ask(512)["max_completion_tokens"], 512, "a small limit is not raised for a model that does not reason first");
    assert!(ask(512).get("reasoning_effort").is_none());
}

#[test]
fn reasoning_effort_follows_the_thinking_budget_and_is_never_none() {
    let effort = |thinking: Option<Value>| {
        let mut request = json!({"messages": [user("x")]});
        if let Some(thinking) = thinking {
            request["thinking"] = thinking;
        }
        convert(request)["reasoning_effort"].clone()
    };
    assert_eq!(effort(None), "low");
    assert_eq!(effort(Some(json!({"type": "disabled"}))), "low");
    assert_eq!(effort(Some(json!({"type": "adaptive"}))), "low");
    assert_eq!(effort(Some(json!("odd"))), "low");
    assert_eq!(effort(Some(json!({"type": "enabled"}))), "low");
    assert_eq!(effort(Some(json!({"type": "enabled", "budget_tokens": 3_999}))), "low");
    assert_eq!(effort(Some(json!({"type": "enabled", "budget_tokens": 4_000}))), "medium");
    assert_eq!(effort(Some(json!({"type": "enabled", "budget_tokens": 15_999}))), "medium");
    assert_eq!(effort(Some(json!({"type": "enabled", "budget_tokens": 16_000}))), "high");
    assert_eq!(effort(Some(json!({"type": "enabled", "budget_tokens": 64_000}))), "high");
}

#[test]
fn sampling_fields_pass_through_and_the_rest_is_dropped() {
    let sent = convert(json!({
        "messages": [user("x")],
        "temperature": 0.2,
        "top_p": 0.9,
        "stop_sequences": ["END", "STOP"],
        "top_k": 40,
        "metadata": {"user_id": "u"},
        "container": "c"
    }));
    assert_eq!(sent["temperature"], 0.2);
    assert_eq!(sent["top_p"], 0.9);
    assert_eq!(sent["stop"], json!(["END", "STOP"]));
    for dropped in ["top_k", "metadata", "container", "stop_sequences", "max_tokens"] {
        assert!(sent.get(dropped).is_none(), "{dropped} is not sent");
    }
    let plain = convert(json!({"messages": [user("x")], "temperature": "hot", "stop_sequences": []}));
    assert!(plain.get("temperature").is_none());
    assert!(plain.get("stop").is_none());
}

// ---- streaming helpers ----

const TEXT_STREAM: &str = concat!(
    "data: {\"id\":\"chatcmpl-1\",\"model\":\"ergo\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"\"},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"chatcmpl-1\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hello \"},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"chatcmpl-1\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"world\"},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"chatcmpl-1\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
    "data: {\"id\":\"chatcmpl-1\",\"choices\":[],\"usage\":{\"prompt_tokens\":120,\"completion_tokens\":57,\"prompt_tokens_details\":{\"cached_tokens\":40}}}\n\n",
    "data: [DONE]\n\n",
);

const REASONING_STREAM: &str = concat!(
    ": keep-alive\n",
    "event: message\n",
    "data: {\"id\":\"c2\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"reasoning_content\":\"Let me \"}}]}\n",
    "data: {\"id\":\"c2\",\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"think.\"}}]}\n",
    "data: {\"id\":\"c2\",\"choices\":[{\"index\":0,\"delta\":{\"reasoning\":\" Done.\"}}]}\n",
    "data: {\"id\":\"c2\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"The answer.\"}}]}\n",
    "data: not json at all\n",
    "data: {\"id\":\"c2\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":20}}\n",
    "data: [DONE]\n",
);

const TOOL_HEAD: &str = concat!(
    "data: {\"id\":\"c3\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":null,\"tool_calls\":[{\"index\":0,\"id\":\"call_a\",\"type\":\"function\",\"function\":{\"name\":\"read\",\"arguments\":\"\"}}]}}]}\n\n",
    "data: {\"id\":\"c3\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"pa\"}}]}}]}\n\n",
    "data: {\"id\":\"c3\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"th\\\":\\\"a.rs\\\"}\"}}]}}]}\n\n",
    "data: {\"id\":\"c3\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":1,\"id\":\"call_b\",\"type\":\"function\",\"function\":{\"name\":\"grep\",\"arguments\":\"{\\\"q\\\":\"}}]}}]}\n\n",
    "data: {\"id\":\"c3\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":1,\"function\":{\"arguments\":\"\\\"x\\\"}\"}}]}}]}\n\n",
);

const TOOL_TAIL: &str = concat!(
    "data: {\"id\":\"c3\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
    "data: {\"id\":\"c3\",\"choices\":[],\"usage\":{\"prompt_tokens\":50,\"completion_tokens\":9}}\n\n",
    "data: [DONE]\n\n",
);

const UTF8_STREAM: &str = concat!(
    "data: {\"id\":\"c4\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"H\u{e9}llo w\u{f6}rld \u{1f642} \u{4e16}\u{754c}\"}}]}\n",
    "data: {\"id\":\"c4\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n",
    "data: [DONE]\n",
);

/// Feed `fixture` in pieces of `size` bytes, then end the stream; the whole output.
fn run(fixture: &str, size: usize) -> String {
    let mut translator = StreamTranslator::new("amazon.ergo");
    let mut out = Vec::new();
    for piece in fixture.as_bytes().chunks(size) {
        out.extend(translator.push(piece));
    }
    out.extend(translator.finish());
    String::from_utf8(out).expect("the output is UTF-8")
}

/// The `(event name, data)` pairs of an output.
fn events(output: &str) -> Vec<(String, Value)> {
    output
        .split("\n\n")
        .filter(|block| !block.is_empty())
        .map(|block| {
            let (name, data) = block.split_once("\ndata: ").expect("an event has a name line and a data line");
            (name.strip_prefix("event: ").expect("event: prefix").to_string(), serde_json::from_str(data).expect("data is JSON"))
        })
        .collect()
}

fn names(events: &[(String, Value)]) -> Vec<&str> {
    events.iter().map(|(name, _)| name.as_str()).collect()
}

/// The `partial_json` pieces of the block at `index`, joined.
fn tool_json(events: &[(String, Value)], index: u64) -> String {
    events
        .iter()
        .filter(|(name, data)| name == "content_block_delta" && data["index"] == index)
        .filter_map(|(_, data)| data["delta"]["partial_json"].as_str())
        .collect()
}

// ---- streaming ----

#[test]
fn a_text_answer_with_usage_in_a_later_chunk() {
    let all = events(&run(TEXT_STREAM, 4096));
    assert_eq!(
        names(&all),
        ["message_start", "content_block_start", "content_block_delta", "content_block_delta", "content_block_stop", "message_delta", "message_stop"]
    );
    let start = &all[0].1["message"];
    assert_eq!(start["id"], "msg_chatcmpl-1");
    assert_eq!(start["model"], "amazon.ergo");
    assert_eq!(start["role"], "assistant");
    assert_eq!(start["content"], json!([]));
    assert_eq!(start["usage"], json!({"input_tokens": 0, "output_tokens": 1}));
    assert_eq!(all[1].1, json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}));
    assert_eq!(all[2].1["delta"], json!({"type": "text_delta", "text": "Hello "}));
    assert_eq!(all[3].1["delta"], json!({"type": "text_delta", "text": "world"}));
    assert_eq!(all[4].1, json!({"type": "content_block_stop", "index": 0}));
    assert_eq!(all[5].1["delta"], json!({"stop_reason": "end_turn", "stop_sequence": null}));
    assert_eq!(all[5].1["usage"], json!({"input_tokens": 80, "output_tokens": 57, "cache_read_input_tokens": 40}));
}

#[test]
fn no_empty_text_block_is_opened_for_an_empty_content_delta() {
    let all = events(&run(TEXT_STREAM, 4096));
    let starts = all.iter().filter(|(name, _)| name == "content_block_start").count();
    assert_eq!(starts, 1);
}

#[test]
fn reasoning_then_text_makes_two_blocks_in_order() {
    let all = events(&run(REASONING_STREAM, 4096));
    assert_eq!(
        names(&all),
        [
            "message_start",
            "content_block_start",
            "content_block_delta",
            "content_block_delta",
            "content_block_delta",
            "content_block_stop",
            "content_block_start",
            "content_block_delta",
            "content_block_stop",
            "message_delta",
            "message_stop"
        ]
    );
    assert_eq!(all[1].1["content_block"], json!({"type": "thinking", "thinking": "", "signature": ""}));
    assert_eq!(all[4].1["delta"], json!({"type": "thinking_delta", "thinking": " Done."}));
    assert_eq!(all[6].1["index"], 1);
    assert_eq!(all[6].1["content_block"], json!({"type": "text", "text": ""}));
    assert_eq!(all[7].1["delta"], json!({"type": "text_delta", "text": "The answer."}));
    assert_eq!(all[9].1["usage"], json!({"input_tokens": 10, "output_tokens": 20, "cache_read_input_tokens": 0}));
    assert_eq!(all[9].1["delta"]["stop_reason"], "end_turn");
}

#[test]
fn parallel_tool_calls_with_split_arguments() {
    let all = events(&run(&format!("{TOOL_HEAD}{TOOL_TAIL}"), 4096));
    assert_eq!(
        names(&all),
        [
            "message_start",
            "content_block_start",
            "content_block_delta",
            "content_block_stop",
            "content_block_start",
            "content_block_delta",
            "content_block_stop",
            "message_delta",
            "message_stop"
        ]
    );
    assert_eq!(all[1].1["content_block"], json!({"type": "tool_use", "id": "call_a", "name": "read", "input": {}}));
    assert_eq!(all[4].1["content_block"], json!({"type": "tool_use", "id": "call_b", "name": "grep", "input": {}}));
    assert_eq!(all[4].1["index"], 1);
    let first: Value = serde_json::from_str(&tool_json(&all, 0)).expect("whole JSON");
    let second: Value = serde_json::from_str(&tool_json(&all, 1)).expect("whole JSON");
    assert_eq!(first, json!({"path": "a.rs"}));
    assert_eq!(second, json!({"q": "x"}));
    assert_eq!(all[7].1["delta"]["stop_reason"], "tool_use");
}

#[test]
fn a_call_with_a_new_id_is_a_new_block_even_when_the_upstream_reuses_the_index() {
    let stream = concat!(
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_a\",\"function\":{\"name\":\"read\",\"arguments\":\"{\\\"p\\\":1}\"}}]}}]}\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_a\",\"function\":{\"arguments\":\"\"}}]}}]}\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_b\",\"function\":{\"name\":\"grep\",\"arguments\":\"{\\\"q\\\":2}\"}}]}}]}\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n",
        "data: [DONE]\n",
    );
    let all = events(&run(stream, 4096));
    let starts: Vec<&Value> = all.iter().filter(|(n, _)| n == "content_block_start").map(|(_, d)| &d["content_block"]).collect();
    assert_eq!(starts.len(), 2, "{all:?}");
    assert_eq!((starts[0]["id"].as_str(), starts[1]["id"].as_str()), (Some("call_a"), Some("call_b")));
    assert_eq!(serde_json::from_str::<Value>(&tool_json(&all, 0)).unwrap(), json!({"p": 1}));
    assert_eq!(serde_json::from_str::<Value>(&tool_json(&all, 1)).unwrap(), json!({"q": 2}));
}

#[test]
fn a_tool_call_without_arguments_gets_an_empty_object_and_a_missing_id_a_counter_id() {
    let stream = concat!(
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"name\":\"ls\"}}]}}]}\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n",
        "data: [DONE]\n",
    );
    let all = events(&run(stream, 4096));
    assert_eq!(all[0].1["message"]["id"], "msg_chat");
    assert_eq!(all[1].1["content_block"]["id"], "call_1");
    assert_eq!(tool_json(&all, 0), "{}");
}

#[test]
fn a_tool_call_is_handed_on_after_the_text_that_came_while_it_was_being_sent() {
    let stream = concat!(
        "data: {\"id\":\"x\",\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\n",
        "data: {\"id\":\"x\",\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"t\",\"function\":{\"name\":\"n\",\"arguments\":\"{}\"}}]}}]}\n",
        "data: {\"id\":\"x\",\"choices\":[{\"delta\":{\"content\":\"b\"},\"finish_reason\":\"stop\"}]}\n",
        "data: [DONE]\n",
    );
    let all = events(&run(stream, 4096));
    let kinds: Vec<&str> = names(&all);
    assert_eq!(
        kinds,
        [
            "message_start",
            "content_block_start",
            "content_block_delta",
            "content_block_delta",
            "content_block_stop",
            "content_block_start",
            "content_block_delta",
            "content_block_stop",
            "message_delta",
            "message_stop"
        ]
    );
    assert_eq!(all[1].1["content_block"]["type"], "text");
    assert_eq!(all[5].1["content_block"]["type"], "tool_use");
}

#[test]
fn finish_reasons_map_to_stop_reasons() {
    for (finish, expected) in [
        ("stop", "end_turn"),
        ("length", "max_tokens"),
        ("tool_calls", "tool_use"),
        ("content_filter", "end_turn"),
        ("something_new", "end_turn"),
    ] {
        let stream = format!(
            "data: {{\"id\":\"x\",\"choices\":[{{\"delta\":{{\"content\":\"hi\"}},\"finish_reason\":\"{finish}\"}}]}}\ndata: [DONE]\n"
        );
        let all = events(&run(&stream, 4096));
        let delta = all.iter().find(|(name, _)| name == "message_delta").expect("a message_delta");
        assert_eq!(delta.1["delta"]["stop_reason"], expected, "finish_reason {finish}");
    }
}

#[test]
fn usage_with_cached_tokens_splits_the_prompt() {
    let all = events(&run(TEXT_STREAM, 4096));
    let delta = all.iter().find(|(name, _)| name == "message_delta").expect("a message_delta");
    assert_eq!(delta.1["usage"]["input_tokens"], 80);
    assert_eq!(delta.1["usage"]["cache_read_input_tokens"], 40);
    assert_eq!(delta.1["usage"]["output_tokens"], 57);
    let stream = concat!(
        "data: {\"id\":\"x\",\"choices\":[{\"delta\":{\"content\":\"hi\"},\"finish_reason\":\"stop\"}]}\n",
        "data: {\"id\":\"x\",\"choices\":[],\"usage\":{\"prompt_tokens\":5,\"completion_tokens\":1,\"prompt_tokens_details\":{\"cached_tokens\":9}}}\n",
    );
    let all = events(&run(stream, 4096));
    let delta = all.iter().find(|(name, _)| name == "message_delta").expect("a message_delta");
    assert_eq!(delta.1["usage"]["input_tokens"], 0, "the subtraction does not go below zero");
}

#[test]
fn the_message_ends_at_done_with_zero_usage_when_none_was_sent() {
    let stream = "data: {\"id\":\"x\",\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\ndata: [DONE]\n";
    let all = events(&run(stream, 4096));
    assert_eq!(names(&all).last().copied(), Some("message_stop"));
    let delta = all.iter().find(|(name, _)| name == "message_delta").expect("a message_delta");
    assert_eq!(delta.1["usage"], json!({"input_tokens": 0, "output_tokens": 0, "cache_read_input_tokens": 0}));
    assert_eq!(delta.1["delta"]["stop_reason"], "end_turn");
}

#[test]
fn a_stream_cut_mid_tool_call_ends_in_an_error_and_no_message_stop() {
    let output = run(TOOL_HEAD, 4096);
    let all = events(&output);
    let (name, data) = all.last().expect("events");
    assert_eq!(name, "error");
    assert_eq!(
        *data,
        json!({"type": "error", "error": {"type": "api_error", "message": "the model's answer was cut off before it finished"}})
    );
    assert!(!names(&all).contains(&"message_stop"));
    assert!(!names(&all).contains(&"message_delta"));
    assert!(!names(&all).contains(&"content_block_start"), "a call that is not whole is not started");
}

#[test]
fn a_tool_call_cut_by_the_length_limit_is_an_error() {
    let stream = concat!(
        "data: {\"id\":\"c\",\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"t\",\"function\":{\"name\":\"n\",\"arguments\":\"{\\\"pa\"}}]}}]}\n",
        "data: {\"id\":\"c\",\"choices\":[{\"delta\":{},\"finish_reason\":\"length\"}]}\n",
        "data: [DONE]\n",
    );
    let all = events(&run(stream, 4096));
    assert_eq!(all.last().map(|(name, _)| name.as_str()), Some("error"));
    assert!(!names(&all).contains(&"message_stop"));
}

#[test]
fn an_error_the_upstream_sends_in_the_stream_ends_the_answer_as_an_error_with_its_words() {
    let midway = concat!(
        "data: {\"id\":\"e\",\"choices\":[{\"delta\":{\"content\":\"Part\"}}]}\n",
        "data: {\"error\":{\"message\":\"Internal server error\"}}\n",
        "data: [DONE]\n",
    );
    for size in [1, 4096] {
        let all = events(&run(midway, size));
        let (name, data) = all.last().expect("events");
        assert_eq!(name, "error");
        assert_eq!(data["error"]["message"], "Internal server error");
        assert!(!names(&all).contains(&"message_stop"), "{all:?}");
        assert_eq!(names(&all).iter().filter(|n| **n == "content_block_stop").count(), 1, "the open text block is closed first");
    }
    let first = "data: {\"error\":\"overloaded\"}\ndata: [DONE]\n";
    let all = events(&run(first, 4096));
    assert_eq!(names(&all), ["error"], "{all:?}");
    assert_eq!(all[0].1["error"]["message"], "overloaded");
}

#[test]
fn a_call_cut_by_the_output_limit_is_an_error_that_still_carries_what_the_generation_used() {
    let stream = concat!(
        "data: {\"id\":\"c\",\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"t\",\"function\":{\"name\":\"n\",\"arguments\":\"{\\\"pa\"}}]}}]}\n",
        "data: {\"id\":\"c\",\"choices\":[{\"delta\":{},\"finish_reason\":\"length\"}]}\n",
        "data: {\"id\":\"c\",\"choices\":[],\"usage\":{\"prompt_tokens\":900,\"completion_tokens\":8192,\"prompt_tokens_details\":{\"cached_tokens\":100}}}\n",
        "data: [DONE]\n",
    );
    for size in [1, 4096] {
        let output = run(stream, size);
        let all = events(&output);
        let (name, data) = all.last().expect("events");
        assert_eq!(name, "error");
        assert_eq!(data["usage"], json!({"input_tokens": 800, "output_tokens": 8192, "cache_read_input_tokens": 100}));
        assert!(!names(&all).contains(&"message_stop") && !names(&all).contains(&"content_block_start"), "{all:?}");
        let mut tap = UsageTap::new(true);
        tap.push(output.as_bytes());
        let (tokens, _, _) = tap.finish();
        assert_eq!((tokens.input, tokens.output, tokens.cache_read), (800, 8192, 100), "the meter counts what was charged");
    }
}

#[test]
fn a_whole_answer_cut_off_in_a_tool_call_is_an_error_that_carries_its_usage() {
    let chat = json!({
        "choices": [{"finish_reason": "length", "message": {"tool_calls": [{"id": "t", "function": {"name": "write", "arguments": "{\"pa"}}]}}],
        "usage": {"prompt_tokens": 50, "completion_tokens": 8192}
    });
    let body = chat_json_to_message(&serde_json::to_vec(&chat).expect("json"), "m");
    let message: Value = serde_json::from_slice(&body).expect("json");
    assert_eq!(message["type"], "error");
    assert_eq!(message["usage"], json!({"input_tokens": 50, "output_tokens": 8192, "cache_read_input_tokens": 0}));
    let mut tap = UsageTap::new(false);
    tap.push(&body);
    let (tokens, _, _) = tap.finish();
    assert_eq!((tokens.input, tokens.output), (50, 8192));
}

#[test]
fn lines_after_done_in_the_same_push_are_ignored() {
    let stream = format!("{TEXT_STREAM}data: {{\"id\":\"x\",\"choices\":[{{\"delta\":{{\"content\":\"late\"}}}}]}}\n");
    assert_eq!(run(&stream, stream.len()), run(TEXT_STREAM, 1));
}

#[test]
fn a_stream_with_nothing_in_it_is_an_error() {
    for stream in ["", "data: [DONE]\n", ": comment only\n\n"] {
        let all = events(&run(stream, 4096));
        assert_eq!(names(&all), ["error"], "stream {stream:?}");
    }
}

#[test]
fn a_stream_cut_while_only_text_is_open_finishes_as_end_turn() {
    let stream = "data: {\"id\":\"x\",\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n";
    let all = events(&run(stream, 4096));
    assert_eq!(
        names(&all),
        ["message_start", "content_block_start", "content_block_delta", "content_block_stop", "message_delta", "message_stop"]
    );
    assert_eq!(all[4].1["delta"]["stop_reason"], "end_turn");
}

#[test]
fn a_last_line_without_a_newline_is_still_read() {
    let stream = "data: {\"id\":\"x\",\"choices\":[{\"delta\":{\"content\":\"tail\"},\"finish_reason\":\"stop\"}]}";
    let all = events(&run(stream, 4096));
    assert_eq!(all[2].1["delta"]["text"], "tail");
    assert_eq!(names(&all).last().copied(), Some("message_stop"));
}

#[test]
fn nothing_is_written_once_the_message_is_complete() {
    let mut translator = StreamTranslator::new("m");
    let first = translator.push(TEXT_STREAM.as_bytes());
    assert!(String::from_utf8_lossy(&first).contains("message_stop"));
    assert!(translator.push(b"data: {\"id\":\"x\",\"choices\":[{\"delta\":{\"content\":\"late\"}}]}\n").is_empty());
    assert!(translator.finish().is_empty());
    assert!(translator.finish().is_empty());
}

#[test]
fn nothing_is_written_after_an_error_either() {
    let mut translator = StreamTranslator::new("m");
    let _ = translator.push(TOOL_HEAD.as_bytes());
    assert!(String::from_utf8_lossy(&translator.finish()).contains("event: error"));
    assert!(translator.push(TOOL_TAIL.as_bytes()).is_empty());
    assert!(translator.finish().is_empty());
}

#[test]
fn the_output_does_not_depend_on_the_chunking() {
    let tools = format!("{TOOL_HEAD}{TOOL_TAIL}");
    for fixture in [TEXT_STREAM, REASONING_STREAM, tools.as_str(), UTF8_STREAM, TOOL_HEAD] {
        let whole = run(fixture, fixture.len().max(1));
        assert!(!whole.is_empty());
        for size in [1, 3, 7, 64] {
            assert_eq!(run(fixture, size), whole, "chunks of {size}");
        }
    }
}

#[test]
fn a_multi_byte_character_split_across_pushes_comes_out_whole() {
    let all = events(&run(UTF8_STREAM, 1));
    assert_eq!(all[2].1["delta"]["text"], "H\u{e9}llo w\u{f6}rld \u{1f642} \u{4e16}\u{754c}");
}

#[test]
fn crlf_lines_and_event_lines_are_tolerated() {
    let stream = "event: x\r\ndata: {\"id\":\"x\",\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\r\n\r\ndata: [DONE]\r\n";
    let all = events(&run(stream, 4096));
    assert_eq!(all[2].1["delta"]["text"], "ok");
    assert_eq!(names(&all).last().copied(), Some("message_stop"));
}

#[test]
fn the_usage_tap_reads_the_translated_stream() {
    for size in [1, 64, 4096] {
        let output = run(TEXT_STREAM, size);
        let mut tap = UsageTap::new(true);
        tap.push(output.as_bytes());
        let (counts, model, _) = tap.finish();
        assert_eq!((counts.input, counts.output, counts.cache_read), (80, 57, 40), "chunks of {size}");
        assert_eq!(model.as_deref(), Some("amazon.ergo"));
    }
}

// ---- not streamed ----

#[test]
fn a_whole_answer_with_thinking_text_and_a_tool_call() {
    let chat = json!({
        "id": "chatcmpl-9",
        "model": "ergo",
        "choices": [{
            "index": 0,
            "finish_reason": "tool_calls",
            "message": {
                "role": "assistant",
                "reasoning_content": "I should read it.",
                "content": "Reading.",
                "tool_calls": [
                    {"id": "call_a", "type": "function", "function": {"name": "read", "arguments": "{\"path\":\"a.rs\"}"}},
                    {"id": "call_b", "type": "function", "function": {"name": "grep", "arguments": ""}}
                ]
            }
        }],
        "usage": {"prompt_tokens": 100, "completion_tokens": 30, "prompt_tokens_details": {"cached_tokens": 25}}
    });
    let body = chat_json_to_message(&serde_json::to_vec(&chat).expect("json"), "amazon.ergo");
    let message: Value = serde_json::from_slice(&body).expect("a JSON body");
    assert_eq!(message["id"], "msg_chatcmpl-9");
    assert_eq!(message["type"], "message");
    assert_eq!(message["role"], "assistant");
    assert_eq!(message["model"], "amazon.ergo");
    assert_eq!(message["stop_reason"], "tool_use");
    assert!(message["stop_sequence"].is_null());
    assert_eq!(
        message["content"],
        json!([
            {"type": "thinking", "thinking": "I should read it.", "signature": ""},
            {"type": "text", "text": "Reading."},
            {"type": "tool_use", "id": "call_a", "name": "read", "input": {"path": "a.rs"}},
            {"type": "tool_use", "id": "call_b", "name": "grep", "input": {}}
        ])
    );
    assert_eq!(message["usage"], json!({"input_tokens": 75, "output_tokens": 30, "cache_read_input_tokens": 25}));
}

#[test]
fn a_whole_answer_with_a_tool_call_cut_off_is_an_error_and_not_an_empty_call() {
    let chat = json!({"choices": [{"finish_reason": "length", "message": {"tool_calls": [{"id": "t", "function": {"name": "write", "arguments": "{\"path\": \"a.r"}}]}}]});
    let body = chat_json_to_message(&serde_json::to_vec(&chat).expect("json"), "m");
    let message: Value = serde_json::from_slice(&body).expect("json");
    assert_eq!(message["type"], "error");
    assert_eq!(message["error"]["message"], "the model's answer was cut off before it finished");
}

#[test]
fn calls_whose_pieces_are_interleaved_come_out_whole_and_in_the_order_they_began() {
    let stream = concat!(
        "data: {\"id\":\"c\",\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_a\",\"function\":{\"name\":\"read\",\"arguments\":\"{\\\"p\\\":\"}}]}}]}\n",
        "data: {\"id\":\"c\",\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":1,\"id\":\"call_b\",\"function\":{\"name\":\"grep\",\"arguments\":\"{\\\"q\\\":\"}}]}}]}\n",
        "data: {\"id\":\"c\",\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"1}\"}}]}}]}\n",
        "data: {\"id\":\"c\",\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":1,\"function\":{\"arguments\":\"2}\"}}]}}]}\n",
        "data: {\"id\":\"c\",\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n",
        "data: [DONE]\n",
    );
    for size in [1, 5, 4096] {
        let all = events(&run(stream, size));
        let starts: Vec<&Value> = all.iter().filter(|(n, _)| n == "content_block_start").map(|(_, d)| &d["content_block"]).collect();
        assert_eq!(starts.len(), 2, "{all:?}");
        assert_eq!(
            (starts[0]["id"].as_str(), starts[0]["name"].as_str(), starts[1]["id"].as_str(), starts[1]["name"].as_str()),
            (Some("call_a"), Some("read"), Some("call_b"), Some("grep"))
        );
        assert_eq!(serde_json::from_str::<Value>(&tool_json(&all, 0)).unwrap(), json!({"p": 1}));
        assert_eq!(serde_json::from_str::<Value>(&tool_json(&all, 1)).unwrap(), json!({"q": 2}));
    }
}

#[test]
fn a_whole_answer_maps_the_length_stop_and_reads_the_reasoning_alias() {
    let chat = json!({"choices": [{"finish_reason": "length", "message": {"reasoning": "hm", "content": "cut"}}]});
    let body = chat_json_to_message(&serde_json::to_vec(&chat).expect("json"), "m");
    let message: Value = serde_json::from_slice(&body).expect("json");
    assert_eq!(message["stop_reason"], "max_tokens");
    assert_eq!(message["content"][0]["thinking"], "hm");
    assert_eq!(message["usage"], json!({"input_tokens": 0, "output_tokens": 0, "cache_read_input_tokens": 0}));
}

#[test]
fn a_whole_answer_that_is_an_error_becomes_a_messages_error() {
    let chat = json!({"error": {"message": "Too many requests", "type": "throttling"}});
    let body = chat_json_to_message(&serde_json::to_vec(&chat).expect("json"), "m");
    let message: Value = serde_json::from_slice(&body).expect("json");
    assert_eq!(message, json!({"type": "error", "error": {"type": "api_error", "message": "Too many requests"}}));
    let no_message = chat_json_to_message(br#"{"error":{"code":500}}"#, "m");
    let parsed: Value = serde_json::from_slice(&no_message).expect("json");
    assert_eq!(parsed["error"]["message"], "the model returned something this gateway could not read");
}

#[test]
fn a_whole_answer_that_is_not_json_becomes_a_messages_error() {
    for body in [&b"<html>bad gateway</html>"[..], b"{}", br#"{"choices":[]}"#] {
        let message: Value = serde_json::from_slice(&chat_json_to_message(body, "m")).expect("json");
        assert_eq!(
            message,
            json!({"type": "error", "error": {"type": "api_error", "message": "the model returned something this gateway could not read"}})
        );
    }
}

// ---- a request from a harness that speaks Chat Completions ----

fn chat_in(request: Value, rules: ChatRules) -> Result<(Value, bool), RequestError> {
    let body = serde_json::to_vec(&request).expect("serialise");
    chat_request_with(&body, "global.amazon.ergo", "Amazon Ergo", rules).map(|c| (serde_json::from_slice(&c.body).expect("chat body is JSON"), c.stream))
}

#[test]
fn a_chat_request_keeps_its_messages_and_tools_and_names_the_upstream_model() {
    let tools = json!([{"type": "function", "function": {"name": "read", "parameters": {"type": "object"}}}]);
    let (sent, stream) = chat_in(
        json!({"model": "amazon.ergo-1.0", "messages": [user("hi")], "tools": tools, "tool_choice": "auto", "temperature": 0.2, "stop": ["x"]}),
        ChatRules::default(),
    )
    .unwrap();
    assert!(!stream);
    assert_eq!(sent["model"], "global.amazon.ergo");
    assert_eq!(sent["messages"], json!([user("hi")]));
    assert_eq!((sent["tools"].clone(), sent["tool_choice"].clone()), (tools, json!("auto")));
    assert_eq!((sent["temperature"].clone(), sent["stop"].clone()), (json!(0.2), json!(["x"])));
    assert_eq!(sent["stream"], false);
    assert!(sent.get("stream_options").is_none());
}

#[test]
fn a_chat_request_drops_the_fields_the_upstream_does_not_take() {
    let (sent, _) = chat_in(
        json!({"messages": [], "parallel_tool_calls": true, "user": "u", "n": 3, "logit_bias": {}, "store": true, "metadata": {}, "tools": [], "tool_choice": "auto"}),
        ChatRules::default(),
    )
    .unwrap();
    let keys: Vec<&str> = sent.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys.iter().copied().collect::<std::collections::BTreeSet<_>>(), ["max_completion_tokens", "messages", "model", "reasoning_effort", "stream"].into_iter().collect());
}

#[test]
fn a_streamed_chat_request_asks_for_its_usage() {
    let (sent, stream) = chat_in(json!({"messages": [user("hi")], "stream": true, "stream_options": {"include_usage": false}}), ChatRules::default()).unwrap();
    assert!(stream);
    assert_eq!(sent["stream_options"], json!({"include_usage": true}));
}

#[test]
fn a_chat_request_asks_for_an_output_within_the_models_rules() {
    let rules = ChatRules::default();
    let limit = |request: Value| chat_in(request, rules).unwrap().0["max_completion_tokens"].clone();
    assert_eq!(limit(json!({"messages": []})), json!(rules.max_output));
    assert_eq!(limit(json!({"messages": [], "max_tokens": 10})), json!(rules.min_output));
    assert_eq!(limit(json!({"messages": [], "max_tokens": 10_000_000})), json!(rules.max_output));
    assert_eq!(limit(json!({"messages": [], "max_completion_tokens": 9_000, "max_tokens": 20_000})), json!(9_000));
}

#[test]
fn a_chat_request_asks_for_one_of_the_three_efforts_and_none_for_a_model_with_no_reasoning() {
    let effort = |asked: Option<&str>| {
        let mut request = json!({"messages": []});
        if let Some(e) = asked {
            request["reasoning_effort"] = json!(e);
        }
        chat_in(request, ChatRules::default()).unwrap().0["reasoning_effort"].clone()
    };
    assert_eq!(effort(None), json!("low"));
    assert_eq!(effort(Some("none")), json!("low"), "Ergo is never asked with reasoning off");
    assert_eq!(effort(Some("medium")), json!("medium"));
    assert_eq!(effort(Some("xhigh")), json!("high"));
    let plain = ChatRules { min_output: 1, max_output: 8_192, reasoning_effort: false };
    assert!(chat_in(json!({"messages": [], "reasoning_effort": "high"}), plain).unwrap().0.get("reasoning_effort").is_none());
}

#[test]
fn a_chat_request_with_an_image_is_refused_for_a_text_only_model() {
    let message = json!({"role": "user", "content": [{"type": "text", "text": "see"}, {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA"}}]});
    let refused = chat_in(json!({"messages": [message]}), ChatRules::default()).unwrap_err();
    assert_eq!(refused, RequestError::Images { count: 1, label: "Amazon Ergo".to_string() });
    assert_eq!(chat_request_with(b"nope", "m", "M", ChatRules::default()).unwrap_err(), RequestError::NotJson);
}
