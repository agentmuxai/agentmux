// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a response used, read from the bytes as they pass: the usage block of a Messages, Chat Completions or Responses
//! response, of the `message_start` and `message_delta` events of a Messages stream, of the chunk of a Chat Completions
//! stream that carries it, or of the event that ends a Responses stream. Nothing else in the body is kept.

use crate::agents::types::TokenCounts;
use serde_json::Value;

/// A body larger than this is not buffered to read its usage (a stream is read line by line instead).
const MAX_JSON_BODY: usize = 8 * 1024 * 1024;
/// A single stream line longer than this is dropped rather than held.
const MAX_LINE: usize = 1024 * 1024;

pub struct UsageTap {
    stream: bool,
    pending: Vec<u8>,
    body: Vec<u8>,
    counts: TokenCounts,
    model: Option<String>,
    /// The provider's own charge for the response, when it reports one
    /// (OpenRouter's `usage.cost`): the real figure, not a price-table
    /// estimate (#30143).
    cost_usd: Option<f64>,
    /// The five-minute and one-hour cache writes, when the usage block separates them.
    cache_split: Option<(u64, u64)>,
    /// How many bytes of the answer's own text (and reasoning, and tool arguments) have passed: what an unfinished stream's
    /// output is estimated from.
    read: usize,
    /// Whether the stream has given its closing count.
    counted: bool,
}

impl UsageTap {
    /// `stream`: the response is `text/event-stream`.
    pub fn new(stream: bool) -> Self {
        Self { stream, pending: Vec::new(), body: Vec::new(), counts: TokenCounts::default(), model: None, cost_usd: None, cache_split: None, read: 0, counted: false }
    }

    /// A stream that has not given its closing count: it was stopped, or the connection dropped.
    pub fn unfinished(&self) -> bool {
        self.stream && !self.counted
    }

    /// Bytes of the answer's text that have passed (see `read`).
    pub fn read_bytes(&self) -> usize {
        self.read
    }

    /// The closing event of a stream, or the chunk that carries its count. A count of nothing but zeros is none: a stream
    /// translated from one that ended without a count closes with that.
    fn closing(&mut self, usage: Option<&Value>) {
        self.counted |= usage.and_then(Value::as_object).is_some_and(|u| u.values().any(|v| v.as_u64().is_some_and(|n| n > 0)));
        self.usage(usage);
    }

    fn text(&mut self, holder: Option<&Value>, keys: &[&str]) {
        let Some(holder) = holder else { return };
        self.read += keys.iter().filter_map(|key| holder.get(key).and_then(Value::as_str)).map(str::len).sum::<usize>();
    }

    pub fn push(&mut self, chunk: &[u8]) {
        if !self.stream {
            if self.body.len() + chunk.len() <= MAX_JSON_BODY {
                self.body.extend_from_slice(chunk);
            }
            return;
        }
        self.pending.extend_from_slice(chunk);
        while let Some(end) = self.pending.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=end).collect();
            self.line(&line);
        }
        if self.pending.len() > MAX_LINE {
            self.pending.clear();
        }
    }

    fn line(&mut self, line: &[u8]) {
        let Ok(text) = std::str::from_utf8(line) else { return };
        let Some(data) = text.trim().strip_prefix("data:") else { return };
        if let Ok(event) = serde_json::from_str::<Value>(data.trim()) {
            self.event(&event);
        }
    }

    fn event(&mut self, event: &Value) {
        match event.get("type").and_then(Value::as_str) {
            Some("message_start") => {
                let message = event.get("message").unwrap_or(&Value::Null);
                self.model = message.get("model").and_then(Value::as_str).map(str::to_string);
                self.usage(message.get("usage"));
            }
            Some("content_block_delta") => self.text(event.get("delta"), &["text", "partial_json", "thinking"]),
            Some("message_delta") => self.closing(event.get("usage")),
            // An answer the gateway ended in an error was still generated and charged: its error carries what it used.
            Some("error") => self.closing(event.get("usage")),
            // The event that ends a Responses stream holds the whole response.
            Some("response.completed" | "response.incomplete" | "response.failed") => {
                let response = event.get("response").unwrap_or(&Value::Null);
                if let Some(model) = response.get("model").and_then(Value::as_str) {
                    self.model = Some(model.to_string());
                }
                self.closing(response.get("usage"));
            }
            // A Chat Completions chunk has no `type`; its usage is `null` until the last one.
            None => {
                if let Some(model) = event.get("model").and_then(Value::as_str) {
                    self.model = Some(model.to_string());
                }
                for choice in event.get("choices").and_then(Value::as_array).into_iter().flatten() {
                    let delta = choice.get("delta");
                    self.text(delta, &["content", "reasoning", "reasoning_content"]);
                    for call in delta.and_then(|d| d.get("tool_calls")).and_then(Value::as_array).into_iter().flatten() {
                        self.text(call.get("function"), &["arguments"]);
                    }
                }
                self.closing(event.get("usage"));
            }
            // The other events of a Responses stream that add to the answer (`response.output_text.delta` and its kin).
            Some(kind) if kind.ends_with(".delta") => self.text(Some(event), &["delta"]),
            _ => {}
        }
    }

    /// Later counts replace earlier ones: a stream reports running totals, and a field it leaves out keeps its value.
    fn usage(&mut self, usage: Option<&Value>) {
        let Some(usage) = usage else { return };
        let read = |key: &str| usage.get(key).and_then(Value::as_u64);
        if let Some(n) = read("input_tokens") {
            self.counts.input = n;
        }
        if let Some(n) = read("output_tokens") {
            self.counts.output = n;
        }
        if let Some(n) = read("cache_creation_input_tokens") {
            self.counts.cache_creation = n;
        }
        if let Some(n) = read("cache_read_input_tokens") {
            self.counts.cache_read = n;
        }
        // Chat Completions counts what the cache served and wrote inside `prompt_tokens`; here they are kept apart, as
        // Messages keeps them.
        if let Some(prompt) = read("prompt_tokens") {
            let detail = |key: &str| usage.get("prompt_tokens_details").and_then(|d| d.get(key)).and_then(Value::as_u64).unwrap_or(0);
            let (cached, written) = (detail("cached_tokens"), detail("cache_write_tokens"));
            self.counts.input = prompt.saturating_sub(cached + written);
            self.counts.cache_read = cached;
            self.counts.cache_creation = written;
        }
        // Responses counts what the cache served inside `input_tokens`, and says how much in `input_tokens_details`.
        if let (Some(all), Some(details)) = (read("input_tokens"), usage.get("input_tokens_details")) {
            let cached = details.get("cached_tokens").and_then(Value::as_u64).unwrap_or(0);
            self.counts.input = all.saturating_sub(cached);
            self.counts.cache_read = cached;
        }
        if let Some(n) = read("completion_tokens") {
            self.counts.output = n;
        }
        if let Some(split) = usage.get("cache_creation").filter(|v| v.is_object()) {
            let part = |key: &str| split.get(key).and_then(Value::as_u64).unwrap_or(0);
            self.cache_split = Some((part("ephemeral_5m_input_tokens"), part("ephemeral_1h_input_tokens")));
        }
        if let Some(cost) = usage.get("cost").and_then(Value::as_f64).filter(|c| c.is_finite() && *c >= 0.0) {
            self.cost_usd = Some(cost);
        }
    }

    /// The counts, the model the upstream says answered, and its own charge
    /// for the response when it reported one.
    pub fn finish(self) -> (TokenCounts, Option<String>, Option<f64>) {
        let (counts, model, cost, _) = self.finish_with_split();
        (counts, model, cost)
    }

    /// [`finish`](Self::finish), and the five-minute and one-hour cache writes when the response separated them.
    pub fn finish_with_split(mut self) -> (TokenCounts, Option<String>, Option<f64>, Option<(u64, u64)>) {
        if !self.stream {
            if let Ok(body) = serde_json::from_slice::<Value>(&self.body) {
                self.model = body.get("model").and_then(Value::as_str).map(str::to_string);
                self.usage(body.get("usage"));
            }
        }
        (self.counts, self.model, self.cost_usd, self.cache_split)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stream_that_closes_with_a_count_of_zeros_has_given_none() {
        let mut tap = UsageTap::new(true);
        tap.push(b"data: {\"type\":\"content_block_delta\",\"delta\":{\"text\":\"half an ans\"}}\n");
        tap.push(b"data: {\"type\":\"message_delta\",\"usage\":{\"input_tokens\":0,\"output_tokens\":0}}\n");
        assert!(tap.unfinished());
        assert_eq!(tap.read_bytes(), 11);
        tap.push(b"data: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":3}}\n");
        assert!(!tap.unfinished());
    }

    const STREAM: &str = concat!(
        "event: message_start\n",
        "data: {\"type\":\"message_start\",\"message\":{\"model\":\"deepseek/deepseek-v4.1-flash-1017\",\"usage\":{\"input_tokens\":120,\"cache_read_input_tokens\":40,\"output_tokens\":1}}}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"delta\":{\"text\":\"hi\"}}\n\n",
        "event: message_delta\n",
        "data: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":57,\"cost\":0.00123}}\n\n",
    );

    #[test]
    fn a_stream_is_read_whatever_the_chunking() {
        for size in [1, 7, 64, STREAM.len()] {
            let mut tap = UsageTap::new(true);
            for chunk in STREAM.as_bytes().chunks(size) {
                tap.push(chunk);
            }
            let (counts, model, cost) = tap.finish();
            assert_eq!((counts.input, counts.output, counts.cache_read), (120, 57, 40), "chunks of {size}");
            assert_eq!(model.as_deref(), Some("deepseek/deepseek-v4.1-flash-1017"));
            assert_eq!(cost, Some(0.00123), "the provider's own charge rides the stream");
        }
    }

    #[test]
    fn a_responses_stream_counts_what_the_cache_served_apart() {
        let mut tap = UsageTap::new(true);
        tap.push(b"data: {\"type\":\"response.created\",\"response\":{\"model\":\"m\",\"usage\":null}}\n\n");
        tap.push(b"data: {\"type\":\"response.completed\",\"response\":{\"model\":\"m\",\"usage\":{\"input_tokens\":500,\"input_tokens_details\":{\"cached_tokens\":100},\"output_tokens\":20,\"cost\":0.002}}}\n\n");
        let (counts, model, cost) = tap.finish();
        assert_eq!((counts.input, counts.cache_read, counts.output), (400, 100, 20));
        assert_eq!((model.as_deref(), cost), (Some("m"), Some(0.002)));
    }

    #[test]
    fn the_five_minute_and_one_hour_cache_writes_are_read_when_the_usage_separates_them() {
        let mut tap = UsageTap::new(false);
        tap.push(br#"{"model":"m","usage":{"input_tokens":9,"output_tokens":3,"cache_creation_input_tokens":300,"cache_creation":{"ephemeral_5m_input_tokens":100,"ephemeral_1h_input_tokens":200}}}"#);
        let (counts, _, _, split) = tap.finish_with_split();
        assert_eq!((counts.cache_creation, split), (300, Some((100, 200))));
        let mut plain = UsageTap::new(false);
        plain.push(br#"{"usage":{"cache_creation_input_tokens":300}}"#);
        assert_eq!(plain.finish_with_split().3, None, "not separated: the dearest rate counts");
    }

    #[test]
    fn a_plain_response_is_read_at_the_end() {
        let mut tap = UsageTap::new(false);
        tap.push(br#"{"model":"m","usage":{"input_tokens":9,"output_tokens":3}"#);
        tap.push(b"}");
        let (counts, model, cost) = tap.finish();
        assert_eq!((counts.input, counts.output, model.as_deref()), (9, 3, Some("m")));
        assert_eq!(cost, None, "no charge reported: the price table estimates it");
    }

    #[test]
    fn a_chat_completions_stream_is_read_from_its_last_chunk() {
        let stream = concat!(
            "data: {\"model\":\"a/m\",\"choices\":[{\"delta\":{\"content\":\"hi\"}}],\"usage\":null}\n\n",
            "data: {\"model\":\"a/m\",\"choices\":[],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":7,\"prompt_tokens_details\":{\"cached_tokens\":30,\"cache_write_tokens\":10},\"cost\":0.002}}\n\n",
            "data: [DONE]\n\n",
        );
        let mut tap = UsageTap::new(true);
        tap.push(stream.as_bytes());
        let (counts, model, cost) = tap.finish();
        assert_eq!((counts.input, counts.output, counts.cache_read, counts.cache_creation), (60, 7, 30, 10));
        assert_eq!((model.as_deref(), cost), (Some("a/m"), Some(0.002)));
    }

    #[test]
    fn a_plain_chat_completions_response_is_read() {
        let mut tap = UsageTap::new(false);
        tap.push(br#"{"model":"a/m","usage":{"prompt_tokens":9,"completion_tokens":3}}"#);
        let (counts, _, _) = tap.finish();
        assert_eq!((counts.input, counts.output, counts.cache_read), (9, 3, 0));
    }

    #[test]
    fn text_that_is_not_an_event_is_ignored() {
        let mut tap = UsageTap::new(true);
        tap.push(b": keep-alive\n\ndata: not json\n\ndata: [DONE]\n");
        assert_eq!(tap.finish().0, TokenCounts::default());
    }
}
