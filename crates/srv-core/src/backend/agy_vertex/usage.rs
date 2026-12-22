// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What an Antigravity turn says it used.
//!
//! agy's `initialize` answer advertises `_meta.antigravity.turnUsage: true`: the answer to a `session/prompt` carries
//! the tokens the turn used. The spend ledger settles with them when they are there, and with an estimate when they
//! are not. The shape is read loosely (names differ between the places Google's own APIs and ACP use them), and a
//! report that is there but cannot be read is said once in the log with its text, so the next change is a one-line edit.

use serde_json::Value;

/// Where a turn's usage may sit in the answer to `session/prompt`, most specific first.
const PLACES: [&str; 6] = ["/_meta/antigravity/turnUsage", "/_meta/antigravity/usage", "/_meta/turnUsage", "/_meta/usage", "/turnUsage", "/usage"];
const INPUT: [&str; 6] = ["inputTokens", "input_tokens", "promptTokens", "prompt_tokens", "promptTokenCount", "inputTokenCount"];
const OUTPUT: [&str; 5] = ["outputTokens", "output_tokens", "completionTokens", "completion_tokens", "candidatesTokenCount"];
/// Reasoning is billed at the output price.
const THOUGHTS: [&str; 5] = ["thoughtTokens", "thought_tokens", "thoughtsTokenCount", "reasoningTokens", "reasoning_tokens"];

fn first(object: &Value, names: &[&str]) -> Option<u64> {
    names.iter().find_map(|name| object.get(*name).and_then(Value::as_u64))
}

/// The usage object of a `session/prompt` answer (`result`), when it has one: the first place that holds an object.
pub fn report(result: &Value) -> Option<&Value> {
    PLACES.iter().find_map(|place| result.pointer(place).filter(|v| v.is_object()))
}

/// The input and output tokens the turn used, reasoning counted as output. `None` when the answer carries no usage, one
/// that cannot be read, or one that says nothing was used (a turn that ran is never free).
pub fn turn_usage(result: &Value) -> Option<(u64, u64)> {
    let report = report(result)?;
    let input = first(report, &INPUT)?;
    let output = first(report, &OUTPUT)?.saturating_add(first(report, &THOUGHTS).unwrap_or(0));
    (input > 0 || output > 0).then_some((input, output))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_turns_usage_is_read_from_the_places_agy_and_google_use() {
        let meta = json!({ "stopReason": "end_turn", "_meta": { "antigravity": { "turnUsage": { "inputTokens": 1200, "outputTokens": 300 } } } });
        assert_eq!(turn_usage(&meta), Some((1200, 300)));
        let snake = json!({ "usage": { "input_tokens": 10, "output_tokens": 5, "thought_tokens": 7 } });
        assert_eq!(turn_usage(&snake), Some((10, 12)), "reasoning is billed as output");
        let google = json!({ "_meta": { "usage": { "promptTokenCount": 40, "candidatesTokenCount": 8, "thoughtsTokenCount": 2 } } });
        assert_eq!(turn_usage(&google), Some((40, 10)));
    }

    #[test]
    fn no_usage_an_unreadable_one_or_one_that_says_nothing_was_used_is_not_a_reading() {
        assert_eq!(turn_usage(&json!({ "stopReason": "end_turn" })), None);
        assert_eq!(turn_usage(&json!({ "_meta": { "antigravity": { "turnUsage": true } } })), None, "the capability flag is not a report");
        let odd = json!({ "_meta": { "antigravity": { "turnUsage": { "tokens": 5 } } } });
        assert_eq!(turn_usage(&odd), None);
        assert!(report(&odd).is_some(), "an unreadable report is still seen, so it can be logged");
        assert_eq!(turn_usage(&json!({ "usage": { "inputTokens": 0, "outputTokens": 0 } })), None);
        assert_eq!(turn_usage(&json!({ "usage": { "inputTokens": 5 } })), None, "both sides or nothing");
    }
}
