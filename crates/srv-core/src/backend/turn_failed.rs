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

/// For a driver's test: what the pane's mark was when `health` first published each turn as ended, which is as early as the
/// Supervisor can hear of it. The publisher takes the mark.
#[cfg(test)]
pub(crate) fn marks_at_end(health: &crate::backend::blockcontroller::health::TurnActivityTracker, block_id: &str) -> std::sync::Arc<Mutex<Vec<bool>>> {
    use crate::backend::blockcontroller::health::TurnLedger;
    let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
    let (marks, block_id, last) = (seen.clone(), block_id.to_string(), Mutex::new(0u64));
    health.set_ledger_publisher(std::sync::Arc::new(move |ledger: &TurnLedger| {
        let mut last = last.lock().unwrap();
        if ledger.end.is_some() && *last != ledger.turn_id {
            *last = ledger.turn_id;
            marks.lock().unwrap().push(take(&block_id));
        }
    }));
    seen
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
