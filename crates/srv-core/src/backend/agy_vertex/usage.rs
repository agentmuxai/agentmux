// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What an Antigravity turn says it used.
//!
//! agy's `initialize` answer advertises `_meta.antigravity.turnUsage: true`. Two places carry the numbers (agy ACP server
//! 1.6.1, read from a live turn):
//! - the answer to `session/prompt`: `result.usage`, for example `{ inputTokens: 38926, outputTokens: 603, cachedReadTokens:
//!   36315, cachedWriteTokens: 0, thoughtTokens: 215, totalTokens: 75844 }`;
//! - every `usage_update` notification: `params.update._meta.antigravity.turnUsage`, the same numbers, growing through
//!   the turn, so the last one stands for a turn that is stopped before it answers.
//!
//! `inputTokens` leaves out the cached reads (38926 + 603 + 36315 = 75844), and `thoughtTokens` is already inside
//! `outputTokens` (the total does not add it), so neither is added again here. The spend ledger settles with these when
//! it has them and with an estimate when it has not; a report that is there but cannot be read is said once in the log.

use serde_json::Value;

/// The tokens a turn used, by how Google bills them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TurnUsage {
    /// Input read fresh (cached reads are apart).
    pub input_tokens: u64,
    /// Input served from the cache, which is billed at a lower price.
    pub cached_read_tokens: u64,
    pub cached_write_tokens: u64,
    /// Output, reasoning included.
    pub output_tokens: u64,
}

impl TurnUsage {
    fn is_empty(&self) -> bool {
        *self == TurnUsage::default()
    }
}

/// Where a turn's usage may sit in a `session/prompt` answer or a `usage_update`'s update, most specific first.
const PLACES: [&str; 5] = ["/_meta/antigravity/turnUsage", "/_meta/antigravity/usage", "/_meta/turnUsage", "/usage", "/turnUsage"];

fn count(object: &Value, names: &[&str]) -> Option<u64> {
    names.iter().find_map(|name| object.get(*name).and_then(Value::as_u64))
}

/// The usage object in `holder` (a `session/prompt` result, or the `update` of a `usage_update`), when it has one: the
/// first place that holds an object.
pub fn report(holder: &Value) -> Option<&Value> {
    PLACES.iter().find_map(|place| holder.pointer(place).filter(|v| v.is_object()))
}

/// The usage `holder` carries. `None` when it carries none, one that cannot be read, or one that says nothing was used (a
/// turn that ran is never free).
pub fn turn_usage(holder: &Value) -> Option<TurnUsage> {
    let report = report(holder)?;
    // Both sides or nothing: a renamed field must not settle a turn on its output alone, far under the bill.
    let (input, output) = (count(report, &["inputTokens", "input_tokens"])?, count(report, &["outputTokens", "output_tokens"])?);
    let usage = TurnUsage {
        input_tokens: input,
        cached_read_tokens: count(report, &["cachedReadTokens", "cached_read_tokens"]).unwrap_or(0),
        cached_write_tokens: count(report, &["cachedWriteTokens", "cached_write_tokens"]).unwrap_or(0),
        output_tokens: output,
    };
    (!usage.is_empty()).then_some(usage)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// agy ACP server 1.6.1 on Gemini 4 Argon, one live turn.
    fn live_answer() -> Value {
        json!({
            "stopReason": "end_turn",
            "usage": { "inputTokens": 38926, "outputTokens": 603, "cachedReadTokens": 36315, "cachedWriteTokens": 0, "thoughtTokens": 215, "totalTokens": 75844 }
        })
    }

    #[test]
    fn a_live_turns_answer_is_read_with_its_cached_reads_and_its_thinking_counted_once() {
        let usage = turn_usage(&live_answer()).unwrap();
        assert_eq!(usage, TurnUsage { input_tokens: 38926, cached_read_tokens: 36315, cached_write_tokens: 0, output_tokens: 603 });
        let total = usage.input_tokens + usage.cached_read_tokens + usage.output_tokens;
        assert_eq!(total, 75844, "the parts add up to the total agy reports, so thinking is inside the output");
    }

    #[test]
    fn a_usage_update_carries_the_same_numbers_under_meta() {
        let update = json!({ "sessionUpdate": "usage_update", "used": 41000, "_meta": { "antigravity": { "turnUsage": { "inputTokens": 10, "outputTokens": 4, "cachedReadTokens": 90 } } } });
        assert_eq!(turn_usage(&update), Some(TurnUsage { input_tokens: 10, cached_read_tokens: 90, cached_write_tokens: 0, output_tokens: 4 }));
        let snake = json!({ "usage": { "input_tokens": 7, "output_tokens": 3 } });
        assert_eq!(turn_usage(&snake), Some(TurnUsage { input_tokens: 7, cached_read_tokens: 0, cached_write_tokens: 0, output_tokens: 3 }));
    }

    #[test]
    fn no_usage_an_unreadable_one_or_one_that_says_nothing_was_used_is_not_a_reading() {
        assert_eq!(turn_usage(&json!({ "stopReason": "end_turn" })), None);
        assert_eq!(turn_usage(&json!({ "_meta": { "antigravity": { "turnUsage": true } } })), None, "the capability flag is not a report");
        let odd = json!({ "_meta": { "antigravity": { "turnUsage": { "tokens": 5 } } } });
        assert_eq!(turn_usage(&odd), None);
        assert!(report(&odd).is_some(), "an unreadable report is still seen, so it can be logged");
        assert_eq!(turn_usage(&json!({ "usage": { "inputTokens": 0, "outputTokens": 0, "cachedReadTokens": 0 } })), None);
        assert_eq!(turn_usage(&json!({ "usage": { "inputTokens": 5 } })), None, "both sides or nothing");
        assert_eq!(turn_usage(&json!({ "usage": { "outputTokens": 5, "cachedReadTokens": 9 } })), None, "a renamed input is not a turn with none");
    }
}
