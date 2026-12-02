// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The adapter between the Anthropic Messages API, which Claude Code speaks, and OpenAI-style Chat Completions, which
//! Amazon Ergo on Bedrock speaks (`docs/specs/SPEC_BEDROCK_MODEL_ROUTE_2026_12_01.md`, section 4.3). Pure: bytes in, bytes
//! out, with no network, no async and no server state, so each rule is tested on its own.
//!
//! * [`request_to_chat`] turns a Messages request into a Chat Completions request.
//! * [`StreamTranslator`] turns the upstream SSE answer into Messages SSE events, however the bytes are chunked.
//! * [`chat_json_to_message`] does the same for an answer that was not streamed.

use serde_json::{json, Map, Value};
use std::fmt;

/// The least output a request may ask for: Ergo reasons before it answers, so a small limit comes back empty.
pub const MIN_OUTPUT_TOKENS: u64 = 8_192;
/// The most output a request may ask for: the account's quota is reserved up front for the whole limit.
pub const MAX_OUTPUT_TOKENS: u64 = 32_768;

/// A thinking budget under this many tokens asks for low reasoning effort.
const LOW_EFFORT_BELOW: u64 = 4_000;
/// A thinking budget under this many tokens (and at least the low bound) asks for medium effort; more asks for high.
const MEDIUM_EFFORT_BELOW: u64 = 16_000;
/// The longest stream line held while waiting for its newline; a longer one is dropped rather than grown without end.
const MAX_LINE: usize = 8 * 1024 * 1024;
/// The words of the error that ends a stream which stopped before its answer was whole.
const CUT_OFF_MESSAGE: &str = "the model's answer was cut off before it finished";
/// The words of the error returned for an answer this module could not read.
const UNREADABLE_MESSAGE: &str = "the model returned something this gateway could not read";
/// The id of a message whose upstream chunks carry none.
const FALLBACK_MESSAGE_ID: &str = "msg_chat";

/// A Chat Completions request body, and whether the caller asked for a streamed answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatRequest {
    pub body: Vec<u8>,
    /// What the caller asked for. The upstream is asked for a stream exactly when this is true.
    pub stream: bool,
}

/// Why a Messages request cannot be sent to a text-only model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestError {
    NotJson,
    Images { count: usize, label: String },
}

impl fmt::Display for RequestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RequestError::NotJson => write!(f, "the request is not JSON"),
            RequestError::Images { count, label } => {
                let images = if *count == 1 { "1 image".to_string() } else { format!("{count} images") };
                write!(
                    f,
                    "{label} reads text only; this conversation has {images}. Pick a model that reads images, or compact the conversation first"
                )
            }
        }
    }
}

impl std::error::Error for RequestError {}

// ---------------------------------------------------------------------------------------------------------------------
// Request half
// ---------------------------------------------------------------------------------------------------------------------

/// Turn a Messages request body into a Chat Completions body for `upstream_model`. `model_label` is the name a person
/// reads in the refusal when the conversation holds images.
pub fn request_to_chat(messages_body: &[u8], upstream_model: &str, model_label: &str) -> Result<ChatRequest, RequestError> {
    let request: Value = serde_json::from_slice(messages_body).map_err(|_| RequestError::NotJson)?;
    if !request.is_object() {
        return Err(RequestError::NotJson);
    }
    let count = images_in_request(&request);
    if count > 0 {
        return Err(RequestError::Images { count, label: model_label.to_string() });
    }
    let stream = request.get("stream").and_then(Value::as_bool).unwrap_or(false);
    let mut chat = Map::new();
    chat.insert("model".into(), json!(upstream_model));
    chat.insert("messages".into(), Value::Array(chat_messages(&request)));
    chat.insert("stream".into(), json!(stream));
    if stream {
        chat.insert("stream_options".into(), json!({"include_usage": true}));
    }
    chat.insert("max_completion_tokens".into(), json!(output_limit(&request)));
    chat.insert("reasoning_effort".into(), json!(reasoning_effort(&request)));
    let tools = chat_tools(request.get("tools"));
    if !tools.is_empty() {
        chat.insert("tools".into(), Value::Array(tools));
        if let Some(choice) = chat_tool_choice(request.get("tool_choice")) {
            chat.insert("tool_choice".into(), choice);
        }
    }
    copy_sampling(&request, &mut chat);
    let body = serde_json::to_vec(&Value::Object(chat)).map_err(|_| RequestError::NotJson)?;
    Ok(ChatRequest { body, stream })
}

/// Every image block in the request, also inside a tool result.
fn images_in_request(request: &Value) -> usize {
    let in_messages: usize =
        request.get("messages").and_then(Value::as_array).map_or(0, |all| all.iter().map(|m| images_in_content(m.get("content"))).sum());
    in_messages + images_in_content(request.get("system"))
}

fn images_in_content(content: Option<&Value>) -> usize {
    let Some(blocks) = content.and_then(Value::as_array) else { return 0 };
    blocks
        .iter()
        .map(|block| match block_type(block) {
            "image" => 1,
            "tool_result" => images_in_content(block.get("content")),
            _ => 0,
        })
        .sum()
}

fn block_type(block: &Value) -> &str {
    block.get("type").and_then(Value::as_str).unwrap_or("")
}

/// The chat messages: the system prompt first, then the conversation.
fn chat_messages(request: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    let system = system_text(request.get("system"));
    if !system.is_empty() {
        out.push(json!({"role": "system", "content": system}));
    }
    for message in request.get("messages").and_then(Value::as_array).into_iter().flatten() {
        push_message(&mut out, message);
    }
    out
}

/// The system prompt as one string: text blocks are joined with a blank line.
fn system_text(system: Option<&Value>) -> String {
    match system {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n"),
        _ => String::new(),
    }
}

/// The text blocks of one message, joined with a newline. `cache_control` and every other field is left behind.
fn blocks_text(blocks: &[Value]) -> String {
    blocks
        .iter()
        .filter(|block| block_type(block) == "text")
        .filter_map(|block| block.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n")
}

fn push_message(out: &mut Vec<Value>, message: &Value) {
    let assistant = message.get("role").and_then(Value::as_str) == Some("assistant");
    match message.get("content") {
        Some(Value::String(text)) if !text.is_empty() => {
            out.push(json!({"role": if assistant { "assistant" } else { "user" }, "content": text}));
        }
        Some(Value::Array(blocks)) if assistant => push_assistant_blocks(out, blocks),
        Some(Value::Array(blocks)) => push_user_blocks(out, blocks),
        _ => {}
    }
}

/// An assistant message: its text, and its tool uses as `tool_calls`. Thinking blocks are dropped, because their
/// signatures mean nothing to another model.
fn push_assistant_blocks(out: &mut Vec<Value>, blocks: &[Value]) {
    let text = blocks_text(blocks);
    let calls: Vec<Value> = blocks.iter().filter(|block| block_type(block) == "tool_use").filter_map(tool_call).collect();
    if calls.is_empty() {
        if !text.is_empty() {
            out.push(json!({"role": "assistant", "content": text}));
        }
        return;
    }
    let content = if text.is_empty() { Value::Null } else { json!(text) };
    out.push(json!({"role": "assistant", "content": content, "tool_calls": calls}));
}

fn tool_call(block: &Value) -> Option<Value> {
    let id = block.get("id").and_then(Value::as_str)?;
    let name = block.get("name").and_then(Value::as_str)?;
    let input = block.get("input").cloned().unwrap_or_else(|| json!({}));
    let arguments = serde_json::to_string(&input).unwrap_or_else(|_| "{}".to_string());
    Some(json!({"id": id, "type": "function", "function": {"name": name, "arguments": arguments}}))
}

/// A user message: each tool result becomes its own `tool` message, in order, and the text that is left follows as a
/// user message. The order matters: a tool result must come right after the assistant message that asked for it.
fn push_user_blocks(out: &mut Vec<Value>, blocks: &[Value]) {
    for block in blocks.iter().filter(|block| block_type(block) == "tool_result") {
        let Some(id) = block.get("tool_use_id").and_then(Value::as_str) else { continue };
        out.push(json!({"role": "tool", "tool_call_id": id, "content": tool_result_text(block)}));
    }
    let text = blocks_text(blocks);
    if !text.is_empty() {
        out.push(json!({"role": "user", "content": text}));
    }
}

fn tool_result_text(block: &Value) -> String {
    let text = match block.get("content") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => blocks_text(blocks),
        _ => String::new(),
    };
    if block.get("is_error").and_then(Value::as_bool).unwrap_or(false) {
        format!("Error: {text}")
    } else {
        text
    }
}

/// The function tools. A tool with a `type` other than `custom` is one Anthropic runs on its side (web search, bash,
/// text editor); nobody here can run it, so the model never sees it.
fn chat_tools(tools: Option<&Value>) -> Vec<Value> {
    tools.and_then(Value::as_array).map(|all| all.iter().filter_map(chat_tool).collect()).unwrap_or_default()
}

fn chat_tool(tool: &Value) -> Option<Value> {
    match tool.get("type") {
        None | Some(Value::Null) => {}
        Some(Value::String(kind)) if kind == "custom" => {}
        Some(_) => return None,
    }
    let name = tool.get("name").and_then(Value::as_str)?;
    let mut function = Map::new();
    function.insert("name".into(), json!(name));
    if let Some(description) = tool.get("description").and_then(Value::as_str) {
        function.insert("description".into(), json!(description));
    }
    let parameters = tool.get("input_schema").cloned().unwrap_or_else(|| json!({"type": "object", "properties": {}}));
    function.insert("parameters".into(), parameters);
    Some(json!({"type": "function", "function": function}))
}

fn chat_tool_choice(choice: Option<&Value>) -> Option<Value> {
    let choice = choice?;
    match choice.get("type").and_then(Value::as_str)? {
        "auto" => Some(json!("auto")),
        "any" => Some(json!("required")),
        "none" => Some(json!("none")),
        "tool" => {
            let name = choice.get("name").and_then(Value::as_str)?;
            Some(json!({"type": "function", "function": {"name": name}}))
        }
        _ => None,
    }
}

/// The caller's `max_tokens` held between the least an answer needs and the most the quota may be asked to reserve.
fn output_limit(request: &Value) -> u64 {
    match request.get("max_tokens").and_then(Value::as_u64) {
        Some(asked) => asked.clamp(MIN_OUTPUT_TOKENS, MAX_OUTPUT_TOKENS),
        None => MAX_OUTPUT_TOKENS,
    }
}

/// Never `none`: Ergo answers badly, or not at all, with reasoning off. Thinking off or absent asks for `low`.
fn reasoning_effort(request: &Value) -> &'static str {
    let Some(thinking) = request.get("thinking") else { return "low" };
    if thinking.get("type").and_then(Value::as_str) != Some("enabled") {
        return "low";
    }
    match thinking.get("budget_tokens").and_then(Value::as_u64) {
        Some(budget) if budget >= MEDIUM_EFFORT_BELOW => "high",
        Some(budget) if budget >= LOW_EFFORT_BELOW => "medium",
        _ => "low",
    }
}

/// The sampling fields Chat Completions shares with Messages; every other field is dropped.
fn copy_sampling(request: &Value, chat: &mut Map<String, Value>) {
    for key in ["temperature", "top_p"] {
        if let Some(value) = request.get(key).filter(|v| v.is_number()) {
            chat.insert(key.into(), value.clone());
        }
    }
    let stops: Vec<Value> = request
        .get("stop_sequences")
        .and_then(Value::as_array)
        .map(|all| all.iter().filter(|s| s.is_string()).cloned().collect())
        .unwrap_or_default();
    if !stops.is_empty() {
        chat.insert("stop".into(), Value::Array(stops));
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Shared by both response paths
// ---------------------------------------------------------------------------------------------------------------------

/// The stop reason a Chat Completions `finish_reason` becomes.
fn stop_reason(finish_reason: &str) -> &'static str {
    match finish_reason {
        "length" => "max_tokens",
        "tool_calls" => "tool_use",
        _ => "end_turn",
    }
}

/// What the upstream reports it used.
#[derive(Debug, Default, Clone, Copy)]
struct Usage {
    prompt: u64,
    completion: u64,
    cached: u64,
}

impl Usage {
    /// Read a `usage` object; `None` for anything else (`null` on most chunks).
    fn read(usage: Option<&Value>) -> Option<Usage> {
        let usage = usage.filter(|u| u.is_object())?;
        let number = |value: Option<&Value>| value.and_then(Value::as_u64).unwrap_or(0);
        Some(Usage {
            prompt: number(usage.get("prompt_tokens")),
            completion: number(usage.get("completion_tokens")),
            cached: number(usage.get("prompt_tokens_details").and_then(|d| d.get("cached_tokens"))),
        })
    }

    /// The Messages usage block: the cached part of the prompt is counted apart from the rest.
    fn to_messages(self) -> Value {
        json!({
            "input_tokens": self.prompt.saturating_sub(self.cached),
            "output_tokens": self.completion,
            "cache_read_input_tokens": self.cached,
        })
    }
}

/// Write one Server-Sent Event.
fn write_event(out: &mut Vec<u8>, name: &str, data: &Value) {
    out.extend_from_slice(format!("event: {name}\ndata: {}\n\n", serde_json::to_string(data).unwrap_or_default()).as_bytes());
}

fn error_body(message: &str) -> Value {
    json!({"type": "error", "error": {"type": "api_error", "message": message}})
}

fn text_of(value: Option<&Value>) -> &str {
    value.and_then(Value::as_str).unwrap_or("")
}

/// The reasoning text of a message or delta: providers call the field `reasoning_content` or `reasoning`.
fn reasoning_of(part: &Value) -> &str {
    let content = text_of(part.get("reasoning_content"));
    if content.is_empty() {
        text_of(part.get("reasoning"))
    } else {
        content
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Response half, streaming
// ---------------------------------------------------------------------------------------------------------------------

/// The one content block that is open at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Block {
    None,
    Thinking,
    Text,
    /// A tool call, by the index the upstream gave it.
    Tool(u64),
}

/// Turns the upstream's Chat Completions SSE into Messages SSE. Feed it the bytes as they arrive, in any chunking; what
/// comes out does not depend on where the chunks were cut.
pub struct StreamTranslator {
    model: String,
    /// Bytes of a line whose newline has not arrived.
    pending: Vec<u8>,
    started: bool,
    /// The message is complete (or ended in an error): nothing more is written.
    done: bool,
    open: Block,
    /// The index the next content block gets.
    next_index: u64,
    /// The arguments received so far for the open tool call, to tell a whole call from a cut one.
    tool_args: String,
    /// The id the open tool call came with, to tell a second call from more of the first when the upstream gives both
    /// the same index.
    tool_id: String,
    tool_calls: u64,
    stop_reason: Option<&'static str>,
    usage: Usage,
}

impl StreamTranslator {
    /// `model` is the name the caller sees in `message_start`.
    pub fn new(model: &str) -> Self {
        Self {
            model: model.to_string(),
            pending: Vec::new(),
            started: false,
            done: false,
            open: Block::None,
            next_index: 0,
            tool_args: String::new(),
            tool_id: String::new(),
            tool_calls: 0,
            stop_reason: None,
            usage: Usage::default(),
        }
    }

    /// Upstream bytes in, Messages SSE bytes out. A line is read once its newline has arrived.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        if self.done {
            return out;
        }
        self.pending.extend_from_slice(chunk);
        while let Some(end) = self.pending.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=end).collect();
            self.line(&line, &mut out);
        }
        if self.pending.len() > MAX_LINE {
            self.pending.clear();
        }
        out
    }

    /// The upstream ended, with or without `[DONE]`: close what is open, or say the answer was cut off.
    pub fn finish(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        let rest = std::mem::take(&mut self.pending);
        if !rest.is_empty() {
            self.line(&rest, &mut out);
        }
        self.end(&mut out);
        out
    }

    fn line(&mut self, raw: &[u8], out: &mut Vec<u8>) {
        let Ok(text) = std::str::from_utf8(raw) else { return };
        let Some(data) = text.trim().strip_prefix("data:") else { return };
        let data = data.trim();
        if data == "[DONE]" {
            self.end(out);
        } else if let Ok(chunk) = serde_json::from_str::<Value>(data) {
            self.chunk(&chunk, out);
        }
    }

    /// The upstream is finished. A message that never started, or a tool call that is still open, cannot be closed into
    /// something the caller may act on, so those end in an error; anything else is closed with the stop reason it has.
    fn end(&mut self, out: &mut Vec<u8>) {
        if self.done {
            return;
        }
        if !self.started || matches!(self.open, Block::Tool(_)) {
            self.fail(out);
        } else {
            self.close_message(out);
        }
    }

    fn fail(&mut self, out: &mut Vec<u8>) {
        write_event(out, "error", &error_body(CUT_OFF_MESSAGE));
        self.done = true;
    }

    fn chunk(&mut self, chunk: &Value, out: &mut Vec<u8>) {
        if self.done || !chunk.is_object() {
            return;
        }
        self.start(chunk, out);
        let usage = Usage::read(chunk.get("usage"));
        if let Some(usage) = usage {
            self.usage = usage;
        }
        if let Some(choice) = chunk.get("choices").and_then(Value::as_array).and_then(|all| all.first()) {
            self.choice(choice, out);
        }
        if !self.done && self.stop_reason.is_some() && usage.is_some() {
            self.close_message(out);
        }
    }

    /// `message_start`, once, before the first content event.
    fn start(&mut self, chunk: &Value, out: &mut Vec<u8>) {
        if self.started {
            return;
        }
        self.started = true;
        let id = match text_of(chunk.get("id")) {
            "" => FALLBACK_MESSAGE_ID.to_string(),
            id => format!("msg_{id}"),
        };
        let message = json!({
            "id": id,
            "type": "message",
            "role": "assistant",
            "model": self.model,
            "content": [],
            "stop_reason": null,
            "stop_sequence": null,
            "usage": {"input_tokens": 0, "output_tokens": 1},
        });
        write_event(out, "message_start", &json!({"type": "message_start", "message": message}));
    }

    fn choice(&mut self, choice: &Value, out: &mut Vec<u8>) {
        if let Some(delta) = choice.get("delta") {
            self.text_delta(Block::Thinking, reasoning_of(delta), out);
            self.text_delta(Block::Text, text_of(delta.get("content")), out);
            for call in delta.get("tool_calls").and_then(Value::as_array).into_iter().flatten() {
                self.tool_delta(call, out);
            }
        }
        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
            self.finish_reason(reason, out);
        }
    }

    /// Reasoning or answer text: continue the open block of that kind, or close the open one and begin a new one.
    fn text_delta(&mut self, kind: Block, text: &str, out: &mut Vec<u8>) {
        if text.is_empty() {
            return;
        }
        if self.open != kind {
            let begin = if kind == Block::Thinking {
                json!({"type": "thinking", "thinking": "", "signature": ""})
            } else {
                json!({"type": "text", "text": ""})
            };
            self.open_block(kind, begin, out);
        }
        let delta = if kind == Block::Thinking {
            json!({"type": "thinking_delta", "thinking": text})
        } else {
            json!({"type": "text_delta", "text": text})
        };
        self.block_delta(delta, out);
    }

    /// A tool call delta: a new index begins a `tool_use` block, the same index continues it with more arguments.
    fn tool_delta(&mut self, call: &Value, out: &mut Vec<u8>) {
        let upstream = call.get("index").and_then(Value::as_u64).unwrap_or(0);
        let function = call.get("function");
        let given_id = text_of(call.get("id"));
        let another_call = self.open != Block::Tool(upstream) || (!given_id.is_empty() && given_id != self.tool_id);
        if another_call {
            self.tool_calls += 1;
            let id = if given_id.is_empty() { format!("call_{}", self.tool_calls) } else { given_id.to_string() };
            let name = text_of(function.and_then(|f| f.get("name")));
            self.open_block(Block::Tool(upstream), json!({"type": "tool_use", "id": id, "name": name, "input": {}}), out);
            self.tool_id = id;
        }
        let arguments = text_of(function.and_then(|f| f.get("arguments")));
        if !arguments.is_empty() {
            self.tool_args.push_str(arguments);
            self.block_delta(json!({"type": "input_json_delta", "partial_json": arguments}), out);
        }
    }

    /// A finish reason closes the open block. A tool call cut by the length limit has arguments that are not whole JSON,
    /// and is reported as cut off rather than handed on.
    fn finish_reason(&mut self, reason: &str, out: &mut Vec<u8>) {
        if reason == "length" && matches!(self.open, Block::Tool(_)) && !tool_args_whole(&self.tool_args) {
            self.fail(out);
            return;
        }
        self.close_block(out);
        self.stop_reason = Some(stop_reason(reason));
    }

    fn open_block(&mut self, kind: Block, begin: Value, out: &mut Vec<u8>) {
        self.close_block(out);
        let event = json!({"type": "content_block_start", "index": self.next_index, "content_block": begin});
        write_event(out, "content_block_start", &event);
        self.open = kind;
        self.next_index += 1;
    }

    fn block_delta(&mut self, delta: Value, out: &mut Vec<u8>) {
        let event = json!({"type": "content_block_delta", "index": self.next_index.saturating_sub(1), "delta": delta});
        write_event(out, "content_block_delta", &event);
    }

    fn close_block(&mut self, out: &mut Vec<u8>) {
        if self.open == Block::None {
            return;
        }
        if matches!(self.open, Block::Tool(_)) && self.tool_args.is_empty() {
            self.block_delta(json!({"type": "input_json_delta", "partial_json": "{}"}), out);
        }
        let event = json!({"type": "content_block_stop", "index": self.next_index.saturating_sub(1)});
        write_event(out, "content_block_stop", &event);
        self.open = Block::None;
        self.tool_args.clear();
    }

    /// `message_delta` with the stop reason and usage, then `message_stop`.
    fn close_message(&mut self, out: &mut Vec<u8>) {
        self.close_block(out);
        let delta = json!({"stop_reason": self.stop_reason.unwrap_or("end_turn"), "stop_sequence": null});
        write_event(out, "message_delta", &json!({"type": "message_delta", "delta": delta, "usage": self.usage.to_messages()}));
        write_event(out, "message_stop", &json!({"type": "message_stop"}));
        self.done = true;
    }
}

fn tool_args_whole(arguments: &str) -> bool {
    serde_json::from_str::<Value>(arguments).is_ok()
}

// ---------------------------------------------------------------------------------------------------------------------
// Response half, not streamed
// ---------------------------------------------------------------------------------------------------------------------

/// Turn a Chat Completions answer into one Messages body. An answer that is not JSON, or that is an error, becomes a
/// Messages error body.
pub fn chat_json_to_message(body: &[u8], model: &str) -> Vec<u8> {
    let message = match serde_json::from_slice::<Value>(body) {
        Ok(chat) => message_from_chat(&chat, model),
        Err(_) => error_body(UNREADABLE_MESSAGE),
    };
    serde_json::to_vec(&message).unwrap_or_default()
}

fn message_from_chat(chat: &Value, model: &str) -> Value {
    if let Some(error) = chat.get("error").filter(|e| e.is_object() || e.is_string()) {
        let message = error.get("message").and_then(Value::as_str).or_else(|| error.as_str());
        return error_body(message.filter(|m| !m.is_empty()).unwrap_or(UNREADABLE_MESSAGE));
    }
    let Some(choice) = chat.get("choices").and_then(Value::as_array).and_then(|all| all.first()) else {
        return error_body(UNREADABLE_MESSAGE);
    };
    let id = match text_of(chat.get("id")) {
        "" => FALLBACK_MESSAGE_ID.to_string(),
        id => format!("msg_{id}"),
    };
    let usage = Usage::read(chat.get("usage")).unwrap_or_default();
    let reason = stop_reason(text_of(choice.get("finish_reason")));
    json!({
        "id": id,
        "type": "message",
        "role": "assistant",
        "model": model,
        "content": content_blocks(choice.get("message").unwrap_or(&Value::Null)),
        "stop_reason": reason,
        "stop_sequence": null,
        "usage": usage.to_messages(),
    })
}

/// The answer's blocks in the order thinking, text, tool calls.
fn content_blocks(message: &Value) -> Vec<Value> {
    let mut blocks = Vec::new();
    let reasoning = reasoning_of(message);
    if !reasoning.is_empty() {
        blocks.push(json!({"type": "thinking", "thinking": reasoning, "signature": ""}));
    }
    let text = answer_text(message.get("content"));
    if !text.is_empty() {
        blocks.push(json!({"type": "text", "text": text}));
    }
    for (n, call) in message.get("tool_calls").and_then(Value::as_array).into_iter().flatten().enumerate() {
        let id = match text_of(call.get("id")) {
            "" => format!("call_{}", n + 1),
            id => id.to_string(),
        };
        let function = call.get("function");
        let input = serde_json::from_str::<Value>(text_of(function.and_then(|f| f.get("arguments")))).unwrap_or_else(|_| json!({}));
        let name = text_of(function.and_then(|f| f.get("name")));
        blocks.push(json!({"type": "tool_use", "id": id, "name": name, "input": input}));
    }
    blocks
}

/// The answer text: a string, or a list of text parts.
fn answer_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => parts.iter().filter_map(|part| part.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join(""),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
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
                "content_block_delta",
                "content_block_stop",
                "content_block_start",
                "content_block_delta",
                "content_block_delta",
                "content_block_stop",
                "message_delta",
                "message_stop"
            ]
        );
        assert_eq!(all[1].1["content_block"], json!({"type": "tool_use", "id": "call_a", "name": "read", "input": {}}));
        assert_eq!(all[5].1["content_block"], json!({"type": "tool_use", "id": "call_b", "name": "grep", "input": {}}));
        assert_eq!(all[5].1["index"], 1);
        let first: Value = serde_json::from_str(&tool_json(&all, 0)).expect("whole JSON");
        let second: Value = serde_json::from_str(&tool_json(&all, 1)).expect("whole JSON");
        assert_eq!(first, json!({"path": "a.rs"}));
        assert_eq!(second, json!({"q": "x"}));
        assert_eq!(all[9].1["delta"]["stop_reason"], "tool_use");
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
    fn text_after_a_tool_call_closes_it_first() {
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
                "content_block_stop",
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
        assert_eq!(names(&all).iter().filter(|n| **n == "content_block_stop").count(), 1, "the open call is not closed");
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
                        {"id": "call_b", "type": "function", "function": {"name": "grep", "arguments": "not json"}}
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
}
