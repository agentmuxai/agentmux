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

/// What a model asks of the request beyond Chat Completions itself. The default is Amazon Ergo's (spec 4.3): it reasons before
/// it answers, so a small output limit comes back empty and reasoning is never off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChatRules {
    /// The least output a request may ask for, and the most.
    pub min_output: u64,
    pub max_output: u64,
    /// Whether the request carries `reasoning_effort`; a model with no reasoning is not sent one.
    pub reasoning_effort: bool,
}

impl Default for ChatRules {
    fn default() -> Self {
        ChatRules { min_output: MIN_OUTPUT_TOKENS, max_output: MAX_OUTPUT_TOKENS, reasoning_effort: true }
    }
}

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
    request_to_chat_with(messages_body, upstream_model, model_label, ChatRules::default())
}

/// [`request_to_chat`] for a model with rules of its own.
pub fn request_to_chat_with(messages_body: &[u8], upstream_model: &str, model_label: &str, rules: ChatRules) -> Result<ChatRequest, RequestError> {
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
    chat.insert("max_completion_tokens".into(), json!(output_limit(&request, rules)));
    if rules.reasoning_effort {
        chat.insert("reasoning_effort".into(), json!(reasoning_effort(&request)));
    }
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

/// A Chat Completions request from a harness that speaks it (Hermes), made safe to send to a model with `rules`: the fields the
/// model takes, an output limit within the rules, a reasoning effort of the three it knows (when it takes one), and a stream that
/// carries its usage. Every other field is dropped, so a setting the upstream does not know cannot be the reason it refuses the
/// request. A conversation with images is refused for a text-only model, as a Messages one is.
pub fn chat_request_with(body: &[u8], upstream_model: &str, model_label: &str, rules: ChatRules) -> Result<ChatRequest, RequestError> {
    let request: Value = serde_json::from_slice(body).map_err(|_| RequestError::NotJson)?;
    if !request.is_object() {
        return Err(RequestError::NotJson);
    }
    let count = chat_images(&request);
    if count > 0 {
        return Err(RequestError::Images { count, label: model_label.to_string() });
    }
    let stream = request.get("stream").and_then(Value::as_bool).unwrap_or(false);
    let mut chat = Map::new();
    chat.insert("model".into(), json!(upstream_model));
    chat.insert("messages".into(), request.get("messages").filter(|m| m.is_array()).cloned().unwrap_or_else(|| json!([])));
    chat.insert("stream".into(), json!(stream));
    if stream {
        chat.insert("stream_options".into(), json!({"include_usage": true}));
    }
    let asked = ["max_completion_tokens", "max_tokens"].iter().find_map(|key| request.get(*key).and_then(Value::as_u64));
    chat.insert("max_completion_tokens".into(), json!(asked.map_or(rules.max_output, |n| n.clamp(rules.min_output, rules.max_output))));
    if rules.reasoning_effort {
        let effort = match request.get("reasoning_effort").and_then(Value::as_str) {
            Some("high" | "xhigh" | "max") => "high",
            Some("medium") => "medium",
            _ => "low",
        };
        chat.insert("reasoning_effort".into(), json!(effort));
    }
    if let Some(tools) = request.get("tools").filter(|t| t.as_array().is_some_and(|a| !a.is_empty())) {
        chat.insert("tools".into(), tools.clone());
        if let Some(choice) = request.get("tool_choice").filter(|c| c.is_string() || c.is_object()) {
            chat.insert("tool_choice".into(), choice.clone());
        }
    }
    for key in ["temperature", "top_p"] {
        if let Some(value) = request.get(key).filter(|v| v.is_number()) {
            chat.insert(key.into(), value.clone());
        }
    }
    if let Some(stop) = request.get("stop").filter(|s| s.is_string() || s.as_array().is_some_and(|a| a.iter().all(Value::is_string))) {
        chat.insert("stop".into(), stop.clone());
    }
    let body = serde_json::to_vec(&Value::Object(chat)).map_err(|_| RequestError::NotJson)?;
    Ok(ChatRequest { body, stream })
}

/// The image parts of a Chat Completions request's messages.
fn chat_images(request: &Value) -> usize {
    let parts = |message: &Value| {
        message.get("content").and_then(Value::as_array).map_or(0, |all| {
            all.iter().filter(|p| matches!(p.get("type").and_then(Value::as_str), Some("image_url" | "input_image"))).count()
        })
    };
    request.get("messages").and_then(Value::as_array).map_or(0, |all| all.iter().map(parts).sum())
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
fn output_limit(request: &Value, rules: ChatRules) -> u64 {
    match request.get("max_tokens").and_then(Value::as_u64) {
        Some(asked) => asked.clamp(rules.min_output, rules.max_output),
        None => rules.max_output,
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

/// An error that carries what the upstream says the generation used. The caller is told it failed, and the usage meter still
/// counts the generation, which was charged for whatever became of its answer.
fn error_with_usage(message: &str, usage: Usage) -> Value {
    let mut body = error_body(message);
    body["usage"] = usage.to_messages();
    body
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

/// The one reasoning or text block that is open at a time. A tool call is not one of them: it is held until it is whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Block {
    None,
    Thinking,
    Text,
}

/// A tool call as the upstream is sending it. Its pieces may arrive between those of another call, so it is kept until the
/// upstream says the answer is finished, and is handed on whole.
#[derive(Debug, Default)]
struct Call {
    /// The index the upstream gave it.
    index: u64,
    id: String,
    name: String,
    arguments: String,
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
    /// The tool calls so far, in the order they began.
    calls: Vec<Call>,
    stop_reason: Option<&'static str>,
    /// The answer was cut off and is to end in an error, once the usage that follows its finish reason has arrived.
    cut_off: bool,
    usage: Usage,
    /// The upstream has reported usage.
    usage_seen: bool,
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
            calls: Vec::new(),
            stop_reason: None,
            cut_off: false,
            usage: Usage::default(),
            usage_seen: false,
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
        if !self.started || self.cut_off || (!self.calls.is_empty() && self.stop_reason.is_none()) {
            self.fail(out);
        } else {
            self.close_message(out);
        }
    }

    /// The answer ends in an error, with the usage the upstream has reported so far.
    fn fail(&mut self, out: &mut Vec<u8>) {
        let error = if self.usage_seen { error_with_usage(CUT_OFF_MESSAGE, self.usage) } else { error_body(CUT_OFF_MESSAGE) };
        write_event(out, "error", &error);
        self.done = true;
    }

    /// An error the upstream sent in the stream ends the answer as an error with its own words.
    fn upstream_error(&mut self, error: &Value, out: &mut Vec<u8>) {
        self.close_block(out);
        let said = error.get("message").and_then(Value::as_str).or_else(|| error.as_str()).filter(|m| !m.is_empty());
        write_event(out, "error", &error_body(said.unwrap_or(UNREADABLE_MESSAGE)));
        self.done = true;
    }

    fn chunk(&mut self, chunk: &Value, out: &mut Vec<u8>) {
        if self.done || !chunk.is_object() {
            return;
        }
        if let Some(error) = chunk.get("error").filter(|e| e.is_object() || e.is_string()) {
            self.upstream_error(error, out);
            return;
        }
        self.start(chunk, out);
        let usage = Usage::read(chunk.get("usage"));
        if let Some(usage) = usage {
            self.usage = usage;
            self.usage_seen = true;
        }
        if let Some(choice) = chunk.get("choices").and_then(Value::as_array).and_then(|all| all.first()) {
            self.choice(choice, out);
        }
        if !self.done && usage.is_some() {
            if self.cut_off {
                self.fail(out);
            } else if self.stop_reason.is_some() {
                self.close_message(out);
            }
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
                self.tool_delta(call);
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

    /// A tool call delta: more of the call with this index, or a new call. A call is told from the one before it by its index,
    /// and by its id when the upstream gives every call the same index.
    fn tool_delta(&mut self, call: &Value) {
        let index = call.get("index").and_then(Value::as_u64).unwrap_or(0);
        let function = call.get("function");
        let given_id = text_of(call.get("id"));
        let held = self.calls.iter().rposition(|c| c.index == index).filter(|at| {
            let held_id = &self.calls[*at].id;
            given_id.is_empty() || held_id.is_empty() || held_id == given_id
        });
        let at = held.unwrap_or_else(|| {
            self.calls.push(Call { index, ..Call::default() });
            self.calls.len() - 1
        });
        let held = &mut self.calls[at];
        if held.id.is_empty() {
            held.id = given_id.to_string();
        }
        if held.name.is_empty() {
            held.name = text_of(function.and_then(|f| f.get("name"))).to_string();
        }
        held.arguments.push_str(text_of(function.and_then(|f| f.get("arguments"))));
    }

    /// A finish reason ends the answer: the open block closes, and the tool calls are handed on, each whole. A call whose
    /// arguments are not whole JSON was cut off, and is reported as that and not handed on.
    fn finish_reason(&mut self, reason: &str, out: &mut Vec<u8>) {
        self.close_block(out);
        if !self.calls.iter().all(|c| c.arguments.is_empty() || tool_args_whole(&c.arguments)) {
            // The usage of this generation follows its finish reason: the error waits for it.
            self.cut_off = true;
            return;
        }
        for (n, call) in std::mem::take(&mut self.calls).into_iter().enumerate() {
            let id = if call.id.is_empty() { format!("call_{}", n + 1) } else { call.id };
            let begin = json!({"type": "tool_use", "id": id, "name": call.name, "input": {}});
            let arguments = if call.arguments.is_empty() { "{}".to_string() } else { call.arguments };
            let index = self.next_index;
            self.next_index += 1;
            write_event(out, "content_block_start", &json!({"type": "content_block_start", "index": index, "content_block": begin}));
            let delta = json!({"type": "input_json_delta", "partial_json": arguments});
            write_event(out, "content_block_delta", &json!({"type": "content_block_delta", "index": index, "delta": delta}));
            write_event(out, "content_block_stop", &json!({"type": "content_block_stop", "index": index}));
        }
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
        let event = json!({"type": "content_block_stop", "index": self.next_index.saturating_sub(1)});
        write_event(out, "content_block_stop", &event);
        self.open = Block::None;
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
    // A tool call whose arguments are not whole JSON was cut off (the output limit, usually): it is reported, not made up.
    let Some(blocks) = content_blocks(choice.get("message").unwrap_or(&Value::Null)) else { return error_with_usage(CUT_OFF_MESSAGE, usage) };
    json!({
        "id": id,
        "type": "message",
        "role": "assistant",
        "model": model,
        "content": blocks,
        "stop_reason": reason,
        "stop_sequence": null,
        "usage": usage.to_messages(),
    })
}

/// The answer's blocks in the order thinking, text, tool calls; `None` when a tool call's arguments are not whole JSON.
fn content_blocks(message: &Value) -> Option<Vec<Value>> {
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
        let arguments = text_of(function.and_then(|f| f.get("arguments")));
        let input = if arguments.trim().is_empty() { json!({}) } else { serde_json::from_str::<Value>(arguments).ok()? };
        let name = text_of(function.and_then(|f| f.get("name")));
        blocks.push(json!({"type": "tool_use", "id": id, "name": name, "input": input}));
    }
    Some(blocks)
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
#[path = "chat_adapter_tests.rs"]
mod tests;
