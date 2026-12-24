// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A turn that ended in an error (a usage limit, a lost sign-in, an API error, a process that died). The end a turn is
//! published with reads as finished for a process that stays up, so the harness driver marks the pane before it publishes
//! one that failed. The Supervisor takes the mark when it hears of the end: such a turn says nothing about what a reminder
//! of an initiative led to.

use std::collections::HashSet;
use std::sync::{Mutex, MutexGuard, OnceLock};

fn failed() -> MutexGuard<'static, HashSet<String>> {
    static FAILED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    FAILED.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// The turn now ending on this pane failed.
pub fn note(block_id: &str) {
    failed().insert(block_id.to_string());
}

/// Whether the turn that ended on this pane failed; the mark is gone afterwards.
pub fn take(block_id: &str) -> bool {
    failed().remove(block_id)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_mark_is_taken_once_and_is_the_panes_own() {
        super::note("turn-failed-a");
        assert!(!super::take("turn-failed-b"));
        assert!(super::take("turn-failed-a"));
        assert!(!super::take("turn-failed-a"));
    }
}
