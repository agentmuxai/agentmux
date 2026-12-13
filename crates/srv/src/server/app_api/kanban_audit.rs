// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which fields hold the bytes of the board's list answer: one line in the host log now and then, field names and byte
//! counts only, never a task's text (SPEC_KANBAN_PERFORMANCE_2026_12_13.md, section 6: the audit comes before the next cut).

use std::sync::atomic::{AtomicI64, Ordering};

use serde_json::Value;

/// The least time between two lines.
const EVERY_MS: i64 = 600_000;
/// A board smaller than this is not worth a line.
const MIN_TASKS: usize = 100;
/// How many fields the line names.
const TOP: usize = 10;

static LAST_LOGGED_MS: AtomicI64 = AtomicI64::new(0);

/// The answer, unchanged; a line is logged about its fields when the board is big and none was logged lately.
pub(super) fn logged(answer: Value) -> Value {
    let now = agentmux_common::time::now_ms();
    let tasks = answer.get("tasks").and_then(Value::as_array).map_or(0, Vec::len);
    if tasks >= MIN_TASKS && due(&LAST_LOGGED_MS, now) {
        if let Some(rows) = answer.get("tasks").and_then(Value::as_array) {
            let sizes = field_sizes(rows);
            let total: usize = sizes.iter().map(|(_, n)| n).sum();
            let top: Vec<String> = sizes.iter().take(TOP).map(|(k, n)| format!("{k}={n}")).collect();
            tracing::info!(target: "kanban", "[perf] kanban-list fields tasks={tasks} field_bytes={total} top: {}", top.join(" "));
        }
    }
    answer
}

/// True once per `EVERY_MS`: the slot moves to `now` when it is.
fn due(last: &AtomicI64, now: i64) -> bool {
    let seen = last.load(Ordering::Relaxed);
    now - seen >= EVERY_MS && last.compare_exchange(seen, now, Ordering::Relaxed, Ordering::Relaxed).is_ok()
}

/// The serialized bytes of each field summed over `rows`, a task's `card` field by field (`card.note`), largest first.
fn field_sizes(rows: &[Value]) -> Vec<(String, usize)> {
    let mut sums: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for row in rows {
        let Some(fields) = row.as_object() else { continue };
        for (key, value) in fields {
            match (key.as_str(), value.as_object()) {
                ("card", Some(card)) => {
                    for (sub, v) in card {
                        *sums.entry(format!("card.{sub}")).or_default() += sub.len() + v.to_string().len();
                    }
                }
                _ => *sums.entry(key.clone()).or_default() += key.len() + value.to_string().len(),
            }
        }
    }
    let mut out: Vec<(String, usize)> = sums.into_iter().collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn fields_are_summed_over_the_rows_and_the_card_field_by_field_largest_first() {
        let rows = vec![
            json!({ "title": "a", "payload": "x".repeat(100), "card": { "note": "y".repeat(10), "num": 1 } }),
            json!({ "title": "b", "payload": "x".repeat(50), "card": { "note": "", "num": 2 } }),
        ];
        let sizes = field_sizes(&rows);
        assert_eq!(sizes[0].0, "payload");
        assert!(sizes[0].1 > 150, "{sizes:?}");
        let names: Vec<&str> = sizes.iter().map(|(k, _)| k.as_str()).collect();
        assert!(names.contains(&"card.note") && names.contains(&"card.num"), "{names:?}");
        assert!(!names.contains(&"card"), "the card is split into its fields: {names:?}");
        assert!(sizes.windows(2).all(|w| w[0].1 >= w[1].1), "{sizes:?}");
    }

    #[test]
    fn a_line_is_due_once_per_interval() {
        let slot = AtomicI64::new(0);
        assert!(due(&slot, EVERY_MS));
        assert!(!due(&slot, EVERY_MS + 1_000));
        assert!(due(&slot, 2 * EVERY_MS));
    }

    #[test]
    fn the_answer_comes_back_unchanged() {
        let answer = json!({ "tasks": [], "stamp": 1 });
        assert_eq!(logged(answer.clone()), answer);
    }
}
