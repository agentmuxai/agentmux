// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One outcome per ambient call, logged and counted.
//!
//! The module used to be silent: its failure paths logged at debug, so a rejected,
//! empty or failed title left no trace, and diagnosing the `(none yet)` swarm row
//! took a database copy (docs/specs/SPEC_AMBIENT_SWARM_SUMMARY_HARDENING_2026_10_02.md
//! section 2.1 defect 6, section 5.8). Every call now ends in exactly one
//! [`Outcome`], written as one structured info line and counted per purpose, and
//! the counts are readable over the `ambient.outcomes` RPC (the token popover's AgentMux internal row).
//! The rejected text is logged, truncated, because rejected values are the corpus
//! the title predicate is tuned with.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

/// How an ambient call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The reply passed validation and was used.
    Accepted,
    /// The model answered `SKIP` (`reply`): nothing to write, or for a title, no
    /// change. A healthy answer.
    Skipped,
    /// No model call: a check in code already showed there is nothing to write
    /// (for a suggestion, the assistant's last message waits for the user).
    Gated,
    /// The reply was refused; the reason says by which rule.
    Rejected(RejectReason),
    /// There was nothing to send: no conversation in the digest, or no message
    /// and no title to work from. No model call was made.
    EmptyDigest,
    /// A newer request for the same key replaced this one, before or during the
    /// call.
    Superseded,
    /// The CLI could not be run or failed.
    CliFailed,
    /// The CLI ran past its time limit.
    Timeout,
    /// Admitted, then given up before any model call: the block or its CLI path
    /// could not be resolved, or a purpose found nothing to do. Recorded when an
    /// admitted call is dropped without running (`call::Slot`'s `Drop`).
    NotRun,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectReason {
    /// Blank after trimming.
    Empty,
    /// Refused by the purpose's own check after a well-formed `ANSWER:` (too
    /// long, a placeholder title, a risky suggestion).
    Other,
    /// Not in the reply format (`reply`): no `ANSWER:` prefix and not `SKIP`.
    Format,
}

impl Outcome {
    /// The stable label used in the log line and the counters.
    pub fn label(&self) -> &'static str {
        match self {
            Outcome::Accepted => "accepted",
            Outcome::Skipped => "skipped",
            Outcome::Gated => "gated",
            Outcome::Rejected(RejectReason::Format) => "rejected:format",
            Outcome::Rejected(RejectReason::Empty) => "rejected:empty",
            Outcome::Rejected(RejectReason::Other) => "rejected:other",
            Outcome::EmptyDigest => "empty_digest",
            Outcome::Superseded => "superseded",
            Outcome::CliFailed => "cli_failed",
            Outcome::Timeout => "timeout",
            Outcome::NotRun => "not_run",
        }
    }
}

/// Separates an error's own words from the end of the child's stderr that follows it.
pub const CHILD_OUTPUT_MARK: &str = " | stderr: ";

/// Classify a failed CLI call. `cancelled` is whether the gateway cancelled it
/// because a newer request superseded it.
pub fn classify_error(error: &str, cancelled: bool) -> Outcome {
    if cancelled {
        return Outcome::Superseded;
    }
    // Only our own words decide: what the child wrote to stderr (after `CHILD_OUTPUT_MARK`) cannot change the label.
    let ours = error.split(CHILD_OUTPUT_MARK).next().unwrap_or(error);
    let lower = ours.to_ascii_lowercase();
    if lower.contains("timeout") || lower.contains("timed out") {
        Outcome::Timeout
    } else {
        Outcome::CliFailed
    }
}

type Counts = BTreeMap<&'static str, BTreeMap<&'static str, u64>>;

fn counts() -> &'static Mutex<Counts> {
    static COUNTS: OnceLock<Mutex<Counts>> = OnceLock::new();
    COUNTS.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// How long a call waited and ran, for the outcome line. Both in milliseconds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Timing {
    /// Waiting for a concurrency permit, from admission.
    pub queued_ms: u64,
    /// The CLI call itself, spawn to exit (or cancellation, or the time limit).
    pub run_ms: u64,
}

/// Record one outcome without timings: count it, and log it at info with the
/// purpose and entity. See [`record_timed`].
pub fn record(purpose: &'static str, entity: &str, outcome: Outcome, text: Option<&str>) {
    record_timed(purpose, entity, outcome, text, None);
}

/// Record one outcome: count it, and log it at info with the purpose, the entity
/// and, when the call ran, how long it queued and ran. `text` (the reply, or the
/// reason a call failed) is logged by its length only: it is model output about a
/// conversation, and no log level carries that
/// (`docs/specs/SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md` section 3 row 10).
pub fn record_timed(purpose: &'static str, entity: &str, outcome: Outcome, text: Option<&str>, timing: Option<Timing>) {
    if let Ok(mut map) = counts().lock() {
        *map.entry(purpose)
            .or_default()
            .entry(outcome.label())
            .or_default() += 1;
    }
    // The reply is model output about a conversation: its length is logged, never its text.
    let text_chars = text.map(|t| t.chars().count());
    let queued_ms = timing.map(|t| t.queued_ms);
    let run_ms = timing.map(|t| t.run_ms);
    tracing::info!(
        purpose,
        entity,
        outcome = outcome.label(),
        text_chars,
        queued_ms,
        run_ms,
        "ambient outcome"
    );
}

/// Count how a result the person saw ended, beside the call outcomes of the same purpose (the ghost-text
/// suggestion: taken with Tab, or dismissed). Not an [`Outcome`]: no call ended, and the label is one the
/// pane reported, from a fixed set (`suggestion::feedback_label`). Counts only, no text.
pub fn record_feedback(purpose: &'static str, label: &'static str) {
    if let Ok(mut map) = counts().lock() {
        *map.entry(purpose).or_default().entry(label).or_default() += 1;
    }
    tracing::info!(purpose, feedback = label, "ambient feedback");
}

/// Every count since this srv started, by purpose then outcome label.
pub fn snapshot() -> BTreeMap<String, BTreeMap<String, u64>> {
    let Ok(map) = counts().lock() else {
        return BTreeMap::new();
    };
    map.iter()
        .map(|(purpose, by)| {
            (
                purpose.to_string(),
                by.iter()
                    .map(|(label, n)| (label.to_string(), *n))
                    .collect(),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_is_superseded_timed_out_or_a_cli_failure() {
        assert_eq!(classify_error("cancelled", true), Outcome::Superseded);
        assert_eq!(
            classify_error("haiku call timed out after 15s", false),
            Outcome::Timeout
        );
        assert_eq!(
            classify_error("spawn failed: not found", false),
            Outcome::CliFailed
        );
    }

    #[test]
    fn what_the_child_wrote_cannot_change_the_label() {
        let failed = format!("ambient CLI exited with status 1{CHILD_OUTPUT_MARK}request timed out, connection timeout");
        assert_eq!(classify_error(&failed, false), Outcome::CliFailed);
        let slow = format!("ambient CLI timed out after 45s{CHILD_OUTPUT_MARK}x");
        assert_eq!(classify_error(&slow, false), Outcome::Timeout);
    }

    #[test]
    fn outcomes_are_counted_per_purpose() {
        // A purpose no other test uses, so parallel tests cannot disturb it.
        let p = "test_purpose_outcome_counts";
        record(p, "b1", Outcome::Accepted, None);
        record(p, "b1", Outcome::Accepted, None);
        record(p, "b2", Outcome::Rejected(RejectReason::Format), Some("(none yet)"));
        record(p, "b3", Outcome::Skipped, Some("SKIP"));
        let snap = snapshot();
        let by = &snap[p];
        assert_eq!(by["accepted"], 2);
        assert_eq!(by["rejected:format"], 1);
        assert_eq!(by["skipped"], 1);
    }

    #[test]
    fn feedback_is_counted_beside_the_outcomes_of_its_purpose() {
        let p = "test_purpose_feedback_counts";
        record(p, "b1", Outcome::Accepted, None);
        record_feedback(p, "tab_taken");
        record_feedback(p, "dismissed");
        record_feedback(p, "dismissed");
        let snap = snapshot();
        let by = &snap[p];
        assert_eq!((by["accepted"], by["tab_taken"], by["dismissed"]), (1, 1, 2));
    }

    #[test]
    fn an_outcome_is_logged_by_the_replys_length_never_by_its_text() {
        const MARKER: &str = "OUTCOME-MARKER-the-reply-text";
        for outcome in [Outcome::Accepted, Outcome::Rejected(RejectReason::Format), Outcome::CliFailed, Outcome::Timeout, Outcome::Skipped] {
            let log = crate::test_support::captured_log(|| {
                record_timed("test_purpose_outcome_log", "b9", outcome, Some(MARKER), Some(Timing { queued_ms: 1, run_ms: 2 }))
            });
            assert!(log.contains("ambient outcome") && log.contains("test_purpose_outcome_log"), "{log}");
            assert!(log.contains(&format!("text_chars={}", MARKER.chars().count())), "{log}");
            assert!(!log.contains(MARKER), "{log}");
        }
    }
}
