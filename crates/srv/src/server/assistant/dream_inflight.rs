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
//! Nothing here outlives the process: a restart ends every pass the sweep at startup finds `running`, as it always has.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

#[derive(Default)]
struct Inflight {
    /// Dreams whose pass has used an assistant and has not ended.
    passes: HashSet<String>,
    /// Dreams that are waiting for an assistant to claim the task right now, by how many waits.
    claims: HashMap<String, usize>,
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
