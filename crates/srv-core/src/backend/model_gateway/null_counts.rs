// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Null token counts in a Messages stream, taken out on the way to the harness.
//!
//! OpenRouter answers in the Messages format, and for a model that does not report cache use it sends the counts as `null`
//! (`"cache_read_input_tokens":null` in the `usage` of `message_start` and `message_delta`). A harness that reads those
//! counts as plain unsigned numbers (Grok) refuses the whole reply with "invalid type: null, expected u32". A `usage` entry
//! that is `null` says the same as one that is not there, so it is dropped; every other byte of the stream is passed on as it came.

use serde_json::Value;

/// A stream line longer than this is passed on unread rather than held.
const MAX_LINE: usize = 1024 * 1024;

/// Whether a route's answers need it: the ones that come from OpenRouter, not Anthropic or Bedrock.
pub fn applies_to(route: &str) -> bool {
    route == "openrouter"
}

/// The lines of a `text/event-stream` body, read as they arrive.
#[derive(Default)]
pub struct NullCounts {
    pending: Vec<u8>,
}

impl NullCounts {
    /// A chunk of the body in; the complete lines in it (and before it) out, with the null counts of any `usage` removed.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<u8> {
        self.pending.extend_from_slice(chunk);
        let mut out = Vec::with_capacity(self.pending.len());
        while let Some(end) = self.pending.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=end).collect();
            out.extend_from_slice(&scrub_line(&line).unwrap_or(line));
        }
        if self.pending.len() > MAX_LINE {
            out.append(&mut self.pending);
        }
        out
    }

    /// The end of the body: a last line that had no newline.
    pub fn finish(&mut self) -> Vec<u8> {
        let rest = std::mem::take(&mut self.pending);
        scrub_line(&rest).unwrap_or(rest)
    }
}

/// The line without its null counts, or `None` when there is nothing to take out of it.
fn scrub_line(line: &[u8]) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(line).ok()?;
    let data = text.trim_end().strip_prefix("data:")?;
    if !data.contains("null") {
        return None;
    }
    let mut event: Value = serde_json::from_str(data.trim()).ok()?;
    if !drop_nulls(&mut event) {
        return None;
    }
    let ending = &text[text.trim_end().len()..];
    Some(format!("data: {event}{ending}").into_bytes())
}

/// Removes the `null` entries of the event's `usage` (and of a `message_start`'s `message.usage`); whether any went.
fn drop_nulls(event: &mut Value) -> bool {
    let mut changed = false;
    for usage in [event.pointer_mut("/usage"), event.pointer_mut("/message/usage")].into_iter().flatten() {
        if let Some(entries) = usage.as_object_mut() {
            let before = entries.len();
            entries.retain(|_, v| !v.is_null());
            changed |= entries.len() != before;
        }
    }
    changed
}

#[cfg(test)]
#[path = "null_counts_tests.rs"]
mod tests;
