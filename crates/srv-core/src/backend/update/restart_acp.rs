// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a restart does about an ACP harness that is in a turn.
//!
//! The restart waits for every agent in the middle of a turn, and a turn of a harness like the DeepSeek Harness can go on
//! for a quarter of an hour. Unlike a Claude agent, whose turn is a stream of steps AgentMux can wait out, an ACP harness
//! cannot be asked to pause or told the restart is waiting: all the protocol offers is `session/cancel`, which ends the turn
//! and keeps the session. So the restart gives such a turn [`GRACE`] to finish by itself, then cancels it; a harness that has
//! not ended the turn [`CANCEL_ANSWER`] after that is stopped as the Stop button stops it (the session is taken back by
//! the next message). Nothing is cut short before the grace, and "Now" and Cancel work as they always did.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// How long a restart lets an ACP turn finish by itself.
pub const GRACE: Duration = Duration::from_secs(120);
/// How long a harness has to end its turn after `session/cancel` before it is stopped.
pub const CANCEL_ANSWER: Duration = Duration::from_secs(30);

/// What the restart does to a controller's turn on this pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Send `session/cancel`.
    Cancel(String),
    /// The harness did not end its turn: stop it as the Stop button does.
    Stop(String),
}

#[derive(Debug)]
struct Turn {
    /// When the controller's turn started (`TurnActivityTracker::pass_started_ms`): a different value is another turn.
    pass: Option<i64>,
    first_seen: Instant,
    cancelled_at: Option<Instant>,
    stopped: bool,
}

/// The ACP turns a restart has been waiting for, and for how long.
#[derive(Debug, Default)]
pub struct AcpTurns {
    turns: HashMap<String, Turn>,
}

impl AcpTurns {
    /// One pass: `in_turn` are the ACP controllers in a turn now, each with when its turn started. A turn that has ended
    /// is forgotten, and so is one that was replaced by another between two passes (a queued message the harness took
    /// straight after the end of the turn that was cancelled), so each turn gets its own grace.
    pub fn step(&mut self, now: Instant, in_turn: &[(String, Option<i64>)]) -> Vec<Action> {
        self.turns.retain(|block, turn| in_turn.iter().any(|(b, pass)| b == block && *pass == turn.pass));
        let mut actions = Vec::new();
        for (block, pass) in in_turn {
            let turn = self.turns.entry(block.clone()).or_insert(Turn { pass: *pass, first_seen: now, cancelled_at: None, stopped: false });
            match turn.cancelled_at {
                None if now.duration_since(turn.first_seen) >= GRACE => {
                    turn.cancelled_at = Some(now);
                    actions.push(Action::Cancel(block.clone()));
                }
                Some(at) if !turn.stopped && now.duration_since(at) >= CANCEL_ANSWER => {
                    turn.stopped = true;
                    actions.push(Action::Stop(block.clone()));
                }
                _ => {}
            }
        }
        actions
    }

    /// The cancel failed to send: the turn is stopped on this pass instead of waiting for an answer that cannot come.
    pub fn cancel_failed(&mut self, block: &str) -> Action {
        if let Some(turn) = self.turns.get_mut(block) {
            turn.stopped = true;
        }
        Action::Stop(block.to_string())
    }

    /// Seconds until the turn is cancelled: 0 once it has been asked to end.
    pub fn cancel_in_s(&self, block: &str, now: Instant) -> u32 {
        match self.turns.get(block) {
            Some(turn) if turn.cancelled_at.is_none() => GRACE.saturating_sub(now.duration_since(turn.first_seen)).as_secs().try_into().unwrap_or(u32::MAX),
            _ => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocks(ids: &[&str]) -> Vec<(String, Option<i64>)> {
        ids.iter().map(|s| (s.to_string(), Some(1))).collect()
    }

    fn pass(block: &str, pass: i64) -> Vec<(String, Option<i64>)> {
        vec![(block.to_string(), Some(pass))]
    }

    #[test]
    fn a_turn_that_never_ends_is_cancelled_after_the_grace_and_then_stopped() {
        let mut turns = AcpTurns::default();
        let t0 = Instant::now();
        assert!(turns.step(t0, &blocks(&["b"])).is_empty());
        assert!(turns.step(t0 + GRACE - Duration::from_secs(1), &blocks(&["b"])).is_empty(), "nothing is cut short before the grace");
        assert_eq!(turns.step(t0 + GRACE, &blocks(&["b"])), [Action::Cancel("b".into())]);
        assert!(turns.step(t0 + GRACE + Duration::from_secs(5), &blocks(&["b"])).is_empty(), "the cancel is sent once");
        assert_eq!(turns.step(t0 + GRACE + CANCEL_ANSWER, &blocks(&["b"])), [Action::Stop("b".into())]);
        assert!(turns.step(t0 + GRACE + CANCEL_ANSWER * 3, &blocks(&["b"])).is_empty(), "and so is the stop");
    }

    #[test]
    fn a_turn_that_ends_by_itself_is_never_touched_and_the_next_one_gets_its_own_grace() {
        let mut turns = AcpTurns::default();
        let t0 = Instant::now();
        turns.step(t0, &blocks(&["b"]));
        assert!(turns.step(t0 + GRACE / 2, &[]).is_empty(), "it ended");
        assert!(turns.step(t0 + GRACE, &blocks(&["b"])).is_empty(), "a new turn starts its wait again");
        assert_eq!(turns.step(t0 + GRACE * 2, &blocks(&["b"])), [Action::Cancel("b".into())]);
    }

    #[test]
    fn each_agent_has_its_own_clock() {
        let mut turns = AcpTurns::default();
        let t0 = Instant::now();
        turns.step(t0, &blocks(&["old"]));
        let later = t0 + GRACE - Duration::from_secs(10);
        assert!(turns.step(later, &blocks(&["old", "new"])).is_empty());
        let actions = turns.step(t0 + GRACE, &blocks(&["old", "new"]));
        assert_eq!(actions, [Action::Cancel("old".into())], "only the one that has waited the grace");
    }

    #[test]
    fn a_cancel_that_could_not_be_sent_stops_the_turn_at_once_and_only_once() {
        let mut turns = AcpTurns::default();
        let t0 = Instant::now();
        turns.step(t0, &blocks(&["b"]));
        assert_eq!(turns.step(t0 + GRACE, &blocks(&["b"])), [Action::Cancel("b".into())]);
        assert_eq!(turns.cancel_failed("b"), Action::Stop("b".into()));
        assert!(turns.step(t0 + GRACE + CANCEL_ANSWER, &blocks(&["b"])).is_empty(), "already stopped");
    }

    #[test]
    fn the_seconds_left_count_down_and_are_zero_once_asked() {
        let mut turns = AcpTurns::default();
        let t0 = Instant::now();
        turns.step(t0, &blocks(&["b"]));
        assert_eq!(turns.cancel_in_s("b", t0 + Duration::from_secs(20)), 100);
        turns.step(t0 + GRACE, &blocks(&["b"]));
        assert_eq!(turns.cancel_in_s("b", t0 + GRACE), 0);
        assert_eq!(turns.cancel_in_s("unknown", t0), 0);
    }

    #[test]
    fn a_queued_message_that_starts_the_next_turn_between_two_passes_gets_its_own_grace() {
        let mut turns = AcpTurns::default();
        let t0 = Instant::now();
        turns.step(t0, &pass("b", 100));
        assert_eq!(turns.step(t0 + GRACE, &pass("b", 100)), [Action::Cancel("b".into())]);
        // The harness obeyed the cancel and started its queued message before the restart looked again.
        assert!(turns.step(t0 + GRACE + Duration::from_secs(2), &pass("b", 200)).is_empty());
        assert!(turns.step(t0 + GRACE + CANCEL_ANSWER, &pass("b", 200)).is_empty(), "not stopped as if it had ignored the cancel");
        assert_eq!(turns.cancel_in_s("b", t0 + GRACE + Duration::from_secs(22)), 100, "its seconds start again");
        assert_eq!(turns.step(t0 + GRACE * 2 + Duration::from_secs(2), &pass("b", 200)), [Action::Cancel("b".into())], "the new turn's grace");
    }
}
