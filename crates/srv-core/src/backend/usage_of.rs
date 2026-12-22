// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The one reading of a provider's usage, for every place srv counts tokens
//! (`docs/specs/SPEC_TOKEN_ANALYSIS_PER_KANBAN_TASK_2026_11_22.md` section 4.5): the Audit, the context meter and
//! the agents translator read through it, and the per-task ledger counts from it.
//!
//! [`usage_of`] takes one output line and returns the call it reports, in six buckets that never overlap: fresh
//! input, cache read, cache write (5 minutes and 1 hour), output and reasoning. A line that reports no usage, or in a
//! shape this does not know, returns `None`: **not reported is never zero**. Nothing of the line is kept: no text, no
//! tool input, no path.
//!
//! Shapes read (the fixtures in `usage_of_tests.rs` are lines of each):
//! - **Claude stream-json**: an `assistant` frame, or a `stream_event` holding `message_start`; `parent_tool_use_id`
//!   (or `isSidechain`) marks a subagent's call. The same call is repeated per content block with the same message
//!   id, and only `output_tokens` grows: counting once per message id is the counter's job.
//! - **Codex session file**: an `event_msg` `token_count`, from its `last_token_usage`. Cached tokens are inside
//!   `input_tokens` there, so they are taken out of it here.
//! - **A model response** (a route model's, through the gateway): a Messages response body, or a `message_start`
//!   event of its stream.
//!
//! A turn's `result` line is not a call (its usage is the turn's sum): [`turn_total`] reads that.

use serde_json::Value;

/// A line longer than this is a big tool result and reports no call.
const LINE_MAX: usize = 2 * 1024 * 1024;

/// What a call used, in buckets that never overlap. The inclusive totals (OpenTelemetry's `input_tokens`) are sums
/// of these.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Buckets {
    /// Input not read from or written to the cache.
    pub uncached_input: u64,
    pub cache_read: u64,
    /// Cache writes of the 5-minute kind. A response that does not separate the two kinds is counted here, the
    /// provider's default lifetime.
    pub cache_write_5m: u64,
    pub cache_write_1h: u64,
    /// Output without the reasoning that a provider reports apart.
    pub output: u64,
    pub reasoning: u64,
}

impl Buckets {
    pub fn cache_write(&self) -> u64 {
        self.cache_write_5m + self.cache_write_1h
    }

    /// The whole prompt of the call: what its context held.
    pub fn prompt(&self) -> u64 {
        self.uncached_input + self.cache_read + self.cache_write()
    }

    pub fn total(&self) -> u64 {
        self.prompt() + self.output + self.reasoning
    }
}

/// Whose call it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallKind {
    /// The agent's own call.
    Main,
    /// A subagent's call, inside its parent's stream.
    Subagent,
    /// The call that summarises a conversation. One line cannot say so: the reader that follows the compaction
    /// markers sets it (`CallUsage::as_compaction`).
    Compaction,
}

/// Which shape the line had; a counter of lines it could not read is kept per source, so a provider's change shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Claude,
    Codex,
    Response,
    /// A call the DeepSeek Harness logged in its own session file (`dsh_spend.rs`).
    Dsh,
}

/// One call, as its line reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallUsage {
    pub buckets: Buckets,
    /// The provider reports reasoning apart from output (so a `0` in `buckets.reasoning` is a count, not a gap).
    pub reasoning_reported: bool,
    pub model: Option<String>,
    /// The id that repeats across the lines of one call.
    pub message_id: Option<String>,
    pub request_id: Option<String>,
    pub kind: CallKind,
    pub source: Source,
}

impl CallUsage {
    pub fn as_compaction(mut self) -> Self {
        self.kind = CallKind::Compaction;
        self
    }
}

/// The call that `line` reports, if it reports one.
pub fn usage_of(line: &str) -> Option<CallUsage> {
    // A cheap test first: nearly every line is a message or a tool result.
    if line.len() > LINE_MAX || !(line.contains("\"usage\"") || line.contains("token_count")) {
        return None;
    }
    usage_of_value(&serde_json::from_str::<Value>(line).ok()?)
}

/// [`usage_of`] for a line already parsed.
pub fn usage_of_value(line: &Value) -> Option<CallUsage> {
    match line.get("type").and_then(Value::as_str) {
        Some("assistant") => claude_call(line, line.get("message")?),
        Some("stream_event") if line.pointer("/event/type").and_then(Value::as_str) == Some("message_start") => claude_call(line, line.pointer("/event/message")?),
        Some("message_start") => call_from_message(line.get("message")?, CallKind::Main, Source::Response),
        Some("event_msg") => codex_call(line.get("payload")?),
        // A turn's end holds the turn's sum, not a call.
        Some("result") | Some("system") | Some("user") => None,
        // A response body: `{"model", "usage"}` with no frame type, or `"type":"message"`.
        None | Some("message") if line.get("usage").is_some() => call_from_message(line, CallKind::Main, Source::Response),
        _ => None,
    }
}

/// A turn's sum, from the `usage` of its `result` line.
pub fn turn_total(result_line: &Value) -> Option<Buckets> {
    buckets_of(result_line.get("usage")?).map(|(buckets, _)| buckets)
}

fn claude_call(frame: &Value, message: &Value) -> Option<CallUsage> {
    let sub = frame.get("parent_tool_use_id").is_some_and(|p| !p.is_null()) || frame.get("isSidechain").and_then(Value::as_bool) == Some(true);
    let mut call = call_from_message(message, if sub { CallKind::Subagent } else { CallKind::Main }, Source::Claude)?;
    call.request_id = ["requestId", "request_id"].iter().find_map(|k| frame.get(*k)).and_then(Value::as_str).map(str::to_string);
    Some(call)
}

fn call_from_message(message: &Value, kind: CallKind, source: Source) -> Option<CallUsage> {
    let model = message.get("model").and_then(Value::as_str).filter(|m| !m.is_empty());
    // The CLI's own stand-in for a call that never reached the API (a rate-limit answer): no spend.
    if model == Some("<synthetic>") {
        return None;
    }
    let (buckets, reasoning_reported) = buckets_of(message.get("usage")?)?;
    Some(CallUsage {
        buckets,
        reasoning_reported,
        model: model.map(str::to_string),
        message_id: message.get("id").and_then(Value::as_str).filter(|i| !i.is_empty()).map(str::to_string),
        request_id: None,
        kind,
        source,
    })
}

/// The buckets of an Anthropic-style `usage` object, and whether it reports reasoning apart. `None` when it holds
/// none of the four counts: a field that is missing among them is 0, an object with none of them is not a reading.
pub fn buckets_of(usage: &Value) -> Option<(Buckets, bool)> {
    let usage = usage.as_object()?;
    let count = |key: &str| usage.get(key).and_then(Value::as_u64);
    let (input, output, read, written) = (count("input_tokens"), count("output_tokens"), count("cache_read_input_tokens"), count("cache_creation_input_tokens"));
    let split = usage.get("cache_creation").and_then(Value::as_object).map(|s| {
        let part = |key: &str| s.get(key).and_then(Value::as_u64).unwrap_or(0);
        (part("ephemeral_5m_input_tokens"), part("ephemeral_1h_input_tokens"))
    });
    if input.is_none() && output.is_none() && read.is_none() && written.is_none() && split.is_none() {
        return None;
    }
    let (w5, w1) = match (split, written) {
        // Whatever the split does not account for is of the default kind.
        (Some((w5, w1)), Some(total)) => (w5 + total.saturating_sub(w5 + w1), w1),
        (Some(split), None) => split,
        (None, total) => (total.unwrap_or(0), 0),
    };
    let thinking = usage.get("output_tokens_details").and_then(|d| d.get("thinking_tokens")).and_then(Value::as_u64);
    let output = output.unwrap_or(0);
    let reasoning = thinking.unwrap_or(0).min(output);
    let buckets = Buckets { uncached_input: input.unwrap_or(0), cache_read: read.unwrap_or(0), cache_write_5m: w5, cache_write_1h: w1, output: output - reasoning, reasoning };
    Some((buckets, thinking.is_some()))
}

/// A Codex `token_count`: the last call's usage. `info` is null before the first call, and a repeated event is the
/// counter's to ignore (it carries no id).
fn codex_call(payload: &Value) -> Option<CallUsage> {
    if payload.get("type").and_then(Value::as_str) != Some("token_count") {
        return None;
    }
    let last = payload.pointer("/info/last_token_usage")?.as_object()?;
    let count = |key: &str| last.get(key).and_then(Value::as_u64);
    let input = count("input_tokens")?;
    let (cached, written) = (count("cached_input_tokens").unwrap_or(0), count("cache_write_input_tokens").unwrap_or(0));
    let output = count("output_tokens").unwrap_or(0);
    let reasoning = count("reasoning_output_tokens");
    let reasoning_n = reasoning.unwrap_or(0).min(output);
    let buckets = Buckets {
        uncached_input: input.saturating_sub(cached + written),
        cache_read: cached,
        cache_write_5m: written,
        cache_write_1h: 0,
        output: output - reasoning_n,
        reasoning: reasoning_n,
    };
    Some(CallUsage { buckets, reasoning_reported: reasoning.is_some(), model: None, message_id: None, request_id: None, kind: CallKind::Main, source: Source::Codex })
}

#[cfg(test)]
#[path = "usage_of_tests.rs"]
mod tests;
