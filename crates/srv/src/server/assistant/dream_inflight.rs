// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which memory passes are in the hands of an assistant, in this srv's memory only.
//!
//! A pass an assistant takes is a task on its connection's board, claimed whenever someone or something runs the assistant,
//! which can be hours after it is filed. The loop does not wait for that (it runs each round of passes on a task of its own),
//! but two rules of the loop would still read such a pass as a stuck or a busy one, so they ask here:
//! - the sweep of dead passes (`dream_run::sweep_interrupted`) leaves a pass that took an assistant alone until it ends;
//! - the one-pass-at-a-time rule does not count a pass that is only waiting for its assistant to claim the task, so the other
//!   agents' dreams keep running meanwhile.
//!
//! The loop also runs one round of passes at a time in its busy phase: a round holds the slot (`Rounds::begin`) until it ends
//! or until its pass starts waiting for a claim, so the next tick can start a round again while an assistant takes its time, and
//! two ordinary passes never run at once because a slow round had not yet marked its dream running.
//!
//! Nothing here outlives the process: a restart ends every pass the sweep at startup finds `running`, as it always has.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

tokio::task_local! {
    /// The round (`Rounds::begin`) the current task runs, so the pass inside it can hand the slot on.
    static ROUND_ID: u64;
}

/// Who holds the slot of the loop's busy phase: a round's number, or 0 when no round does.
#[derive(Default)]
pub(crate) struct Rounds {
    held_by: AtomicU64,
    last: AtomicU64,
}

impl Rounds {
    /// Take the slot for a new round, or `None` while another round holds it.
    pub(crate) fn begin(&self) -> Option<Round<'_>> {
        let id = self.last.fetch_add(1, Ordering::Relaxed) + 1;
        self.held_by.compare_exchange(0, id, Ordering::AcqRel, Ordering::Acquire).ok().map(|_| Round { rounds: self, id })
    }

    /// The round this task runs gives the slot up (its pass now waits for an assistant): the next tick may start a round.
    /// Does nothing outside a round, or when the slot has already passed to another round.
    pub(crate) fn release_for_this_task(&self) {
        if let Ok(id) = ROUND_ID.try_with(|id| *id) {
            let _ = self.held_by.compare_exchange(id, 0, Ordering::AcqRel, Ordering::Acquire);
        }
    }
}

/// A round's hold on the slot, until it ends or hands it on.
pub(crate) struct Round<'a> {
    rounds: &'a Rounds,
    id: u64,
}

impl Round<'_> {
    /// Run the round's work as this round: a pass inside it can hand the slot on.
    pub(crate) async fn run<F: Future>(self, work: F) -> F::Output {
        ROUND_ID.scope(self.id, work).await
    }
}

impl Drop for Round<'_> {
    fn drop(&mut self) {
        let _ = self.rounds.held_by.compare_exchange(self.id, 0, Ordering::AcqRel, Ordering::Acquire);
    }
}

/// The loop's slot.
pub(crate) fn rounds() -> &'static Rounds {
    static ROUNDS: OnceLock<Rounds> = OnceLock::new();
    ROUNDS.get_or_init(Rounds::default)
}

#[derive(Default)]
struct Inflight {
    /// Dreams whose pass has used an assistant and has not ended.
    passes: HashSet<String>,
    /// Dreams that are waiting for an assistant to claim the task right now, by how many waits.
    claims: HashMap<String, usize>,
    /// Dreams the person stopped while they waited: no runner is to take them up.
    stops: HashSet<String>,
}

fn inflight() -> MutexGuard<'static, Inflight> {
    static STATE: OnceLock<Mutex<Inflight>> = OnceLock::new();
    STATE.get_or_init(Mutex::default).lock().unwrap_or_else(PoisonError::into_inner)
}

/// The pass of this dream has taken an assistant.
pub(crate) fn note_pass(dream_id: &str) {
    inflight().passes.insert(dream_id.to_string());
}

/// The pass of this dream is over, whatever became of it.
pub(crate) fn end_pass(dream_id: &str) {
    let mut now = inflight();
    now.passes.remove(dream_id);
    now.claims.remove(dream_id);
    now.stops.remove(dream_id);
}

/// End this dream's pass instead of waiting on, or going on to another runner.
pub(crate) fn request_stop(dream_id: &str) {
    inflight().stops.insert(dream_id.to_string());
}

/// Take a stop back: the pass turned out to be already worked on.
pub(crate) fn withdraw_stop(dream_id: &str) {
    inflight().stops.remove(dream_id);
}

/// Whether [`request_stop`] was asked for this dream's pass.
pub(crate) fn stop_requested(dream_id: &str) -> bool {
    inflight().stops.contains(dream_id)
}

/// Whether this dream's pass has taken an assistant and not ended.
pub(crate) fn is_assistant_pass(dream_id: &str) -> bool {
    inflight().passes.contains(dream_id)
}

/// Whether this dream's pass is only waiting for an assistant to claim its task.
pub(crate) fn waiting_for_claim(dream_id: &str) -> bool {
    inflight().claims.contains_key(dream_id)
}

/// A wait for a claim, until it is dropped.
pub(crate) struct ClaimWait(String);

pub(crate) fn wait_for_claim(dream_id: &str) -> ClaimWait {
    // The pass is not busy while it waits: the next round of the loop may start.
    rounds().release_for_this_task();
    *inflight().claims.entry(dream_id.to_string()).or_insert(0) += 1;
    ClaimWait(dream_id.to_string())
}

impl Drop for ClaimWait {
    fn drop(&mut self) {
        let mut now = inflight();
        if let Some(n) = now.claims.get_mut(&self.0) {
            *n -= 1;
            if *n == 0 {
                now.claims.remove(&self.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_one_round_holds_the_slot_and_it_is_free_again_when_the_round_ends() {
        let rounds = Rounds::default();
        let first = rounds.begin().expect("a free slot");
        assert!(rounds.begin().is_none(), "a round is already busy");
        drop(first);
        assert!(rounds.begin().is_some(), "the slot is free again");
    }

    #[tokio::test]
    async fn a_round_whose_pass_waits_for_a_claim_hands_the_slot_on_and_cannot_take_the_next_ones_back() {
        let rounds: &'static Rounds = Box::leak(Box::default());
        let first = rounds.begin().unwrap();
        let inner = rounds;
        let next_round = first
            .run(async move {
                assert!(inner.begin().is_none());
                inner.release_for_this_task();
                // The next tick's round takes the slot while this one still runs.
                let next = inner.begin().expect("the slot was handed on");
                // A second hand-on by the same round does not release the next round's hold.
                inner.release_for_this_task();
                assert!(inner.begin().is_none(), "the next round still holds it");
                next
            })
            .await;
        // The first round has ended; its end does not free the slot the next round holds.
        assert!(rounds.begin().is_none());
        drop(next_round);
        assert!(rounds.begin().is_some());
    }

    #[test]
    fn handing_the_slot_on_outside_a_round_does_nothing() {
        let rounds = Rounds::default();
        let held = rounds.begin().unwrap();
        rounds.release_for_this_task();
        assert!(rounds.begin().is_none(), "no round runs in this task, so nothing was released");
        drop(held);
    }

    #[test]
    fn a_pass_that_took_an_assistant_is_known_until_it_ends() {
        assert!(!is_assistant_pass("d-inflight-1"));
        note_pass("d-inflight-1");
        assert!(is_assistant_pass("d-inflight-1"));
        assert!(!is_assistant_pass("d-inflight-other"));
        end_pass("d-inflight-1");
        assert!(!is_assistant_pass("d-inflight-1"));
    }

    #[test]
    fn a_pass_counts_as_waiting_only_while_a_claim_is_awaited() {
        let wait = wait_for_claim("d-inflight-2");
        assert!(waiting_for_claim("d-inflight-2"));
        let second = wait_for_claim("d-inflight-2");
        drop(wait);
        assert!(waiting_for_claim("d-inflight-2"), "another wait of the same pass is still open");
        drop(second);
        assert!(!waiting_for_claim("d-inflight-2"));
    }

    #[test]
    fn the_end_of_a_pass_clears_its_waits_too() {
        let wait = wait_for_claim("d-inflight-3");
        note_pass("d-inflight-3");
        end_pass("d-inflight-3");
        assert!(!waiting_for_claim("d-inflight-3") && !is_assistant_pass("d-inflight-3"));
        drop(wait);
        assert!(!waiting_for_claim("d-inflight-3"));
    }
}
