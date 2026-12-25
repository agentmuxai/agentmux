// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A Stop on an agent's turn (the user's, or an agent's explicit stop of another), and the grace window after it. The
//! turn end a Stop causes is the user's own action: the notification router
//! sends no "finished" for it, and the Swarm Supervisor neither judges nor
//! continues it (SPEC_SWARM_SUPERVISOR_2026_10_16.md §3.4). Recorded by
//! `notify.emit`'s `TurnStopped` (`server/notify_handlers.rs`) at once, for the
//! Supervisor, and again by the notification router when it reaches that event
//! in its queue, so a turn start queued before the Stop can't erase it.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock};

/// How long after a user Stop the turn end it causes counts as the user's own
/// action.
pub const STOP_GRACE_MS: i64 = 15_000;

/// How long a Stop is remembered for [`stopped_since`]: longer than the longest the Supervisor waits before it looks at an
/// agent again (`supervisor:quiet`, a day).
const STOP_KEEP_MS: i64 = 25 * 60 * 60 * 1000;

/// block_id → when its turn was last stopped (epoch ms), and the agent that did it when it was not the user.
#[derive(Default)]
struct Stops(HashMap<String, (i64, Option<String>)>);

impl Stops {
    fn note(&mut self, block_id: &str, by: Option<&str>, now_ms: i64) {
        // Bounded: an entry past the grace window can't matter any more.
        self.0.retain(|_, (at, _)| now_ms - *at < STOP_KEEP_MS);
        // One stop is reported more than once, and only the first report knows who: the rest keep the name.
        let by = by.map(str::to_string).or_else(|| self.0.get(block_id).filter(|(at, _)| now_ms - at < STOP_GRACE_MS).and_then(|(_, by)| by.clone()));
        self.0.insert(block_id.to_string(), (now_ms, by));
    }

    fn by(&self, block_id: &str) -> Option<String> {
        self.0.get(block_id).and_then(|(_, by)| by.clone())
    }

    fn recent(&self, block_id: &str, now_ms: i64) -> bool {
        self.0.get(block_id).is_some_and(|(at, _)| now_ms - at < STOP_GRACE_MS)
    }

    fn since(&self, block_id: &str, since_ms: i64) -> bool {
        self.0.get(block_id).is_some_and(|(at, _)| *at >= since_ms)
    }

    fn forget(&mut self, block_id: &str) {
        self.0.remove(block_id);
    }
}

fn stops() -> MutexGuard<'static, Stops> {
    static STOPS: OnceLock<Mutex<Stops>> = OnceLock::new();
    STOPS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// The user pressed Stop on this block's turn, or an agent stopped its agent.
pub fn note_user_stop(block_id: &str) {
    stops().note(block_id, None, agentmux_common::time::now_ms());
}

/// The agent `who` stopped the agent in this block: the same stop as [`note_user_stop`] in all but whose it is said to be.
pub fn note_agent_stop(block_id: &str, who: &str) {
    stops().note(block_id, Some(who), agentmux_common::time::now_ms());
}

/// The agent that made this block's last stop; `None` when the user did.
pub fn stopped_by(block_id: &str) -> Option<String> {
    stops().by(block_id)
}

/// Whether the user stopped this block's turn within the grace window.
pub fn stopped_recently(block_id: &str) -> bool {
    stops().recent(block_id, agentmux_common::time::now_ms())
}

/// Whether the user stopped this block's turn at or after `since_ms` (epoch ms), however long
/// ago that is within [`STOP_KEEP_MS`]: a continuation that waited asks this, not the grace window.
pub fn stopped_since(block_id: &str, since_ms: i64) -> bool {
    stops().since(block_id, since_ms)
}

/// A new turn started on this block: an earlier Stop no longer applies to it.
pub fn forget(block_id: &str) {
    stops().forget(block_id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_keeps_the_name_of_the_agent_that_made_it_through_its_later_reports() {
        let mut stops = Stops::default();
        stops.note("b1", Some("builder"), 1_000);
        stops.note("b1", None, 2_000);
        assert_eq!(stops.by("b1").as_deref(), Some("builder"));
        // A stop long after is its own.
        stops.note("b1", None, 2_000 + STOP_GRACE_MS);
        assert_eq!(stops.by("b1"), None);
    }

    #[test]
    fn a_user_stop_holds_the_block_for_the_grace_window_only() {
        let mut stops = Stops::default();
        stops.note("b1", None, 1_000_000);
        assert!(stops.recent("b1", 1_000_000 + STOP_GRACE_MS - 1));
        assert!(!stops.recent("b1", 1_000_000 + STOP_GRACE_MS));
        assert!(!stops.recent("b2", 1_000_000));
    }

    #[test]
    fn a_new_turn_forgets_the_stop() {
        let mut stops = Stops::default();
        stops.note("b1", None, 1_000_000);
        stops.forget("b1");
        assert!(!stops.recent("b1", 1_000_001));
    }

    /// The order the router sees: `notify.emit` records the Stop, a turn start
    /// queued before it is processed (and forgets it), then the queued Stop
    /// records it again. The turn end that follows is still the user's.
    #[test]
    fn a_turn_start_queued_before_the_stop_does_not_erase_it() {
        let mut stops = Stops::default();
        stops.note("b1", None, 1_000_000);
        stops.forget("b1");
        stops.note("b1", None, 1_000_005);
        assert!(stops.recent("b1", 1_000_010));
    }

    #[test]
    fn stops_past_the_window_are_dropped_when_a_new_one_is_noted() {
        let mut stops = Stops::default();
        stops.note("old", None, 1_000_000);
        stops.note("new", None, 1_000_000 + STOP_KEEP_MS);
        assert!(!stops.0.contains_key("old"));
        assert!(stops.0.contains_key("new"));
    }

    #[test]
    fn the_shared_record_is_seen_by_every_reader() {
        let block = "user-stop-shared-record-test-block";
        note_user_stop(block);
        assert!(stopped_recently(block));
        forget(block);
        assert!(!stopped_recently(block));
    }

    #[test]
    fn a_stop_is_remembered_past_the_grace_window_for_a_waiting_continuation() {
        let mut stops = Stops::default();
        stops.note("b1", None, 1_000_000);
        let later = 1_000_000 + 5 * 60 * 1000;
        assert!(!stops.recent("b1", later), "the grace window is over");
        assert!(stops.since("b1", 1_000_000 - 1), "but a wait that began before the Stop still sees it");
        assert!(!stops.since("b1", 1_000_001), "a Stop before the wait began is not this wait's");
        assert!(!stops.since("other", 0));
        stops.note("b2", None, later);
        assert!(stops.since("b1", 0), "another pane's Stop doesn't erase it within the keep window");
    }
}
