// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The hand-off between a memory pass and the assistant that does it (SPEC_CONNECT_AN_ASSISTANT_REMOTE_MCP §6.1).
//!
//! A pass makes one model call per chunk. For an assistant, the call is parked here under the task's id: the pass
//! (`dream_ask`) waits, the assistant's `Dreams next` takes the prompt once, and its `Dreams submit` hands back the
//! answer. One answer per round: a second `submit` for the same round is refused, and a late one after the wait ran out
//! finds the pass gone on. The verdict of the checker comes back with the next `next`, first.
//!
//! Nothing here holds a thread: the waiting side is an async wait, so an unclaimed pass costs nothing.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use tokio::sync::Notify;
use tokio::time::Instant;

/// The most bytes a verdict told to the assistant may hold: rule names and short reasons, never note text.
const MAX_VERDICT: usize = 2_000;

#[derive(Default)]
struct Slot {
    /// The prompt of this round, until `next` takes it.
    prompt: Option<String>,
    /// `next` has taken this round's prompt.
    handed: bool,
    /// The assistant's answer, until the pass takes it.
    proposal: Option<String>,
    /// A `submit` was taken for this round.
    answered: bool,
    /// The wait for this round ran out, or the pass ended: no answer is taken any more.
    over: bool,
    /// What the checker said of the last proposal, told with the next `next`.
    verdict: Option<String>,
    /// The number of the current round, counted from 1 across the task's pass: `next` tells it and `submit` must give it back.
    round: u64,
}

#[derive(Default)]
struct Shared {
    slot: Mutex<Slot>,
    wake: Notify,
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What the pass got back from the assistant.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Asked {
    Proposal(String),
    /// The assistant did not answer within the wait.
    TimedOut,
    /// The pass was closed (the connection ended, or the walk was over) while it waited.
    Closed,
}

/// What `Dreams next` gets.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Next {
    /// The checker's verdict on the last proposal and/or the prompt of the new round, each once.
    Got { verdict: Option<String>, prompt: Option<String>, round: u64 },
    /// A prompt is parked but nothing is new: the previous round's is still being checked, or this round's prompt was taken.
    Nothing,
    /// The pass's task is made and its first round is not parked yet.
    Starting,
    /// No pass is waiting on this task.
    NoPass,
}

/// What `Dreams submit` gets.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Submitted {
    Taken,
    /// `next` was not called for this round, so there is nothing to answer.
    NotHanded,
    /// This round already has its answer.
    AlreadyAnswered,
    /// The proposal names another round than the current one: a late or repeated submit of an earlier round.
    Stale,
    /// The wait for this round ran out, or the pass is over.
    Over,
    NoPass,
}

#[derive(Default)]
pub(crate) struct Exchange {
    slots: Mutex<HashMap<String, Arc<Shared>>>,
}

impl Exchange {
    fn shared(&self, task: &str) -> Option<Arc<Shared>> {
        locked(&self.slots).get(task).cloned()
    }

    /// Parks `prompt` as a new round of the task's pass and waits at most `wait` for the assistant's proposal.
    pub(crate) async fn ask(&self, task: &str, prompt: String, wait: Duration) -> Asked {
        let shared = locked(&self.slots).entry(task.to_string()).or_default().clone();
        {
            let mut slot = locked(&shared.slot);
            let verdict = slot.verdict.take();
            let round = slot.round + 1;
            *slot = Slot { prompt: Some(prompt), verdict, round, ..Slot::default() };
        }
        let deadline = Instant::now() + wait;
        loop {
            {
                let mut slot = locked(&shared.slot);
                if let Some(proposal) = slot.proposal.take() {
                    return Asked::Proposal(proposal);
                }
                if slot.over {
                    return Asked::Closed;
                }
            }
            // One waiter only, so a wake that came before this line is kept as a permit and is not lost.
            if tokio::time::timeout_at(deadline, shared.wake.notified()).await.is_err() {
                let mut slot = locked(&shared.slot);
                // An answer that landed in the last instant still counts.
                if let Some(proposal) = slot.proposal.take() {
                    return Asked::Proposal(proposal);
                }
                slot.over = true;
                slot.prompt = None;
                return Asked::TimedOut;
            }
        }
    }

    /// A pass whose task is made: its slot is there before the first round, so a `next` in between is told to wait.
    pub(crate) fn expect(&self, task: &str) {
        locked(&self.slots).entry(task.to_string()).or_default();
    }

    /// The assistant asks for what is waiting: the verdict first, then the prompt of the round, each once.
    pub(crate) fn next(&self, task: &str) -> Next {
        let Some(shared) = self.shared(task) else { return Next::NoPass };
        let mut slot = locked(&shared.slot);
        if slot.over && slot.verdict.is_none() {
            return Next::NoPass;
        }
        if slot.round == 0 && !slot.over && slot.verdict.is_none() {
            return Next::Starting;
        }
        let verdict = slot.verdict.take();
        let prompt = if slot.over { None } else { slot.prompt.take() };
        if prompt.is_some() {
            slot.handed = true;
        }
        if verdict.is_none() && prompt.is_none() {
            return Next::Nothing;
        }
        Next::Got { verdict, prompt, round: slot.round }
    }

    /// The assistant hands in its proposal for `round`, the number `next` told it.
    pub(crate) fn submit(&self, task: &str, round: u64, proposal: String) -> Submitted {
        let Some(shared) = self.shared(task) else { return Submitted::NoPass };
        let mut slot = locked(&shared.slot);
        if slot.over {
            return Submitted::Over;
        }
        if round != slot.round {
            return Submitted::Stale;
        }
        if slot.answered {
            return Submitted::AlreadyAnswered;
        }
        if !slot.handed {
            return Submitted::NotHanded;
        }
        slot.answered = true;
        slot.proposal = Some(proposal);
        drop(slot);
        shared.wake.notify_one();
        Submitted::Taken
    }

    /// What the checker said, to be told with the next `next`. Rule names and short reasons only: it is cut at a bound.
    pub(crate) fn set_verdict(&self, task: &str, verdict: &str) {
        let Some(shared) = self.shared(task) else { return };
        let mut end = verdict.len().min(MAX_VERDICT);
        while !verdict.is_char_boundary(end) {
            end -= 1;
        }
        locked(&shared.slot).verdict = Some(verdict[..end].to_string());
    }

    /// The walk is over (any outcome): a waiting `ask` returns `Closed`, and the task's slot is dropped once its last
    /// verdict has been read or the pass has no one left to read it.
    pub(crate) fn close(&self, task: &str) {
        let Some(shared) = self.shared(task) else { return };
        {
            let mut slot = locked(&shared.slot);
            slot.over = true;
            slot.prompt = None;
        }
        shared.wake.notify_one();
    }

    /// Drops a closed task's slot, verdict included.
    pub(crate) fn forget(&self, task: &str) {
        locked(&self.slots).remove(task);
    }
}

/// The one exchange of this srv.
pub(crate) fn exchange() -> &'static Exchange {
    static EXCHANGE: OnceLock<Exchange> = OnceLock::new();
    EXCHANGE.get_or_init(Exchange::default)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHORT: Duration = Duration::from_millis(60);

    #[tokio::test]
    async fn a_prompt_is_taken_once_and_the_proposal_comes_back() {
        let ex = Arc::new(Exchange::default());
        let asker = {
            let ex = ex.clone();
            tokio::spawn(async move { ex.ask("t1", "the pass".into(), Duration::from_secs(5)).await })
        };
        // Wait for the prompt to be parked.
        let mut got = Next::Nothing;
        for _ in 0..100 {
            got = ex.next("t1");
            if matches!(got, Next::Got { .. }) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(got, Next::Got { verdict: None, prompt: Some("the pass".into()), round: 1 });
        assert_eq!(ex.next("t1"), Next::Nothing, "the prompt is returned once");
        assert_eq!(ex.submit("t1", 1, "{\"ops\":[]}".into()), Submitted::Taken);
        assert_eq!(ex.submit("t1", 1, "again".into()), Submitted::AlreadyAnswered);
        assert_eq!(asker.await.unwrap(), Asked::Proposal("{\"ops\":[]}".into()));
    }

    #[tokio::test]
    async fn a_submit_before_next_is_refused_and_does_not_answer() {
        let ex = Arc::new(Exchange::default());
        let asker = {
            let ex = ex.clone();
            tokio::spawn(async move { ex.ask("t2", "p".into(), SHORT).await })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert_eq!(ex.submit("t2", 1, "x".into()), Submitted::NotHanded);
        assert_eq!(asker.await.unwrap(), Asked::TimedOut);
    }

    #[tokio::test]
    async fn a_silent_assistant_times_out_and_a_late_submit_finds_the_pass_gone() {
        let ex = Exchange::default();
        assert_eq!(ex.ask("t3", "p".into(), SHORT).await, Asked::TimedOut);
        assert_eq!(ex.submit("t3", 1, "late".into()), Submitted::Over);
        assert_eq!(ex.next("t3"), Next::NoPass);
        assert_eq!(ex.submit("nobody", 1, "x".into()), Submitted::NoPass);
        assert_eq!(ex.next("nobody"), Next::NoPass);
    }

    #[tokio::test]
    async fn closing_the_pass_ends_the_wait_and_the_verdict_is_told_first_on_the_next_round() {
        let ex = Arc::new(Exchange::default());
        let first = {
            let ex = ex.clone();
            tokio::spawn(async move { ex.ask("t4", "one".into(), Duration::from_secs(5)).await })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(matches!(ex.next("t4"), Next::Got { prompt: Some(_), .. }));
        assert_eq!(ex.submit("t4", 1, "p1".into()), Submitted::Taken);
        assert_eq!(first.await.unwrap(), Asked::Proposal("p1".into()));
        ex.set_verdict("t4", "refused by rule: no deletes");
        // The next chunk: the verdict first, with the new prompt, then nothing.
        let second = {
            let ex = ex.clone();
            tokio::spawn(async move { ex.ask("t4", "two".into(), Duration::from_secs(5)).await })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert_eq!(ex.next("t4"), Next::Got { verdict: Some("refused by rule: no deletes".into()), prompt: Some("two".into()), round: 2 });
        ex.close("t4");
        assert_eq!(second.await.unwrap(), Asked::Closed);
        assert_eq!(ex.submit("t4", 2, "x".into()), Submitted::Over);
        ex.forget("t4");
        assert_eq!(ex.next("t4"), Next::NoPass);
    }

    #[tokio::test]
    async fn a_submit_of_an_earlier_round_is_stale_and_never_answers_the_current_one() {
        let ex = Arc::new(Exchange::default());
        let first = {
            let ex = ex.clone();
            tokio::spawn(async move { ex.ask("t6", "one".into(), Duration::from_secs(5)).await })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(matches!(ex.next("t6"), Next::Got { round: 1, .. }));
        assert_eq!(ex.submit("t6", 1, "p1".into()), Submitted::Taken);
        assert_eq!(first.await.unwrap(), Asked::Proposal("p1".into()));
        let second = {
            let ex = ex.clone();
            tokio::spawn(async move { ex.ask("t6", "two".into(), Duration::from_secs(5)).await })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(matches!(ex.next("t6"), Next::Got { round: 2, .. }));
        // A retried submit of the first round arrives now: refused, and the current round still waits for its own answer.
        assert_eq!(ex.submit("t6", 1, "p1 again".into()), Submitted::Stale);
        assert_eq!(ex.submit("t6", 3, "from the future".into()), Submitted::Stale);
        assert_eq!(ex.submit("t6", 2, "p2".into()), Submitted::Taken);
        assert_eq!(second.await.unwrap(), Asked::Proposal("p2".into()));
    }

    #[test]
    fn a_verdict_is_cut_at_its_bound() {
        let ex = Exchange::default();
        locked(&ex.slots).insert("t5".into(), Arc::new(Shared::default()));
        ex.set_verdict("t5", &"x".repeat(MAX_VERDICT + 500));
        match ex.next("t5") {
            Next::Got { verdict: Some(v), prompt: None, .. } => assert_eq!(v.len(), MAX_VERDICT),
            other => panic!("{other:?}"),
        }
        // Counted in bytes, and cut on a letter's edge.
        ex.set_verdict("t5", &"é".repeat(MAX_VERDICT));
        match ex.next("t5") {
            Next::Got { verdict: Some(v), .. } => assert!(v.len() <= MAX_VERDICT && v.chars().all(|c| c == 'é')),
            other => panic!("{other:?}"),
        }
    }
}
