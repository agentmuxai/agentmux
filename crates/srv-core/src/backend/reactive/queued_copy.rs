// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A message that waits only in a controller's memory, and how it left there. The controller says when it queues one
//! ([`QueuedCopy::queued`]) and when it has written it ([`QueuedCopy::written`]); the keeper of the disk copy holds the
//! [`CopyTicket`]. The mark travels in the message's `MessageOrigin`, so any path that drops the message ends it as
//! [`QueuedEnd::Lost`], or [`QueuedEnd::TryFailed`] once a turn began with it. But a turn a person stopped never starts its message
//! again ([`CopyTicket::stop`]), and no turn starts with a message that is over ([`QueuedCopy::is_over`]).

use std::sync::{Arc, Mutex, MutexGuard};

use super::types::InjectionRequest;

/// How a queued message left its queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueuedEnd {
    /// Written to the agent's process.
    Written,
    /// Dropped unwritten.
    Lost,
    /// A turn began with it and ended without writing it.
    TryFailed,
    /// Its process ended before doing anything with it: it is given again, saying it is the same message. `counted`:
    /// that was a failed try.
    Again { counted: bool },
    /// Its turn was refused before doing anything: no failed try, and it is given again once its agent has waited.
    Refused,
    /// Removed on purpose, and nobody is owed a word: its copy goes too.
    Discarded,
    /// Given up: its copy goes, and whoever sent it is told why.
    Undelivered(Undelivered),
}

/// Why a message was given up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Undelivered {
    /// The agent is set up in a way that can't run it, so no try would get through.
    Refused,
    /// Its time to be delivered passed.
    Expired,
    /// Every try failed.
    Failed,
    /// A person stopped the turn it was in.
    Stopped,
}

/// Keeps the disk copy of a queued message: the request, its id, the target's UID and the ticket.
pub type CopyKeeper = Arc<dyn Fn(&InjectionRequest, &str, &str, CopyTicket) + Send + Sync>;

#[derive(Debug, Default)]
struct State {
    queued: bool,
    turn_began: bool,
    end: Option<QueuedEnd>,
    /// After this it is not started any more.
    deadline_ms: Option<i64>,
    /// The agent's program has it: its time no longer runs out.
    handed_over: bool,
    /// The turn it is in holds nothing else. Not set when that can't be told.
    own_turn: bool,
    /// The job run this message is: a person's Stop ends it. Another sender's message waits on.
    job_run: Option<String>,
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(|e| e.into_inner())
}

/// The first end stands. Wakes the replay, which settles the copy.
fn finish(state: &Mutex<State>, how: QueuedEnd) {
    let wake = {
        let mut state = lock(state);
        if state.end.is_some() {
            return;
        }
        state.end = Some(how);
        state.queued
    };
    if wake {
        super::held_jekt_wake().notify_one();
    }
}

fn past(state: &State, now_ms: i64) -> bool {
    state.deadline_ms.is_some_and(|at| at <= now_ms)
}

/// What the keeper of the disk copy asks, and what a controller holds of the turn it runs. It does not keep the message.
#[derive(Clone, Debug)]
pub struct CopyTicket(Arc<Mutex<State>>);

impl CopyTicket {
    /// A controller took the message into its queue and will say when it writes it.
    pub fn is_queued(&self) -> bool {
        lock(&self.0).queued
    }

    pub fn end(&self) -> Option<QueuedEnd> {
        lock(&self.0).end
    }

    /// A person stopped the turn this message is in: said before anything is killed, so that nothing the kill brings on
    /// can give it again.
    pub fn stop(&self) {
        finish(&self.0, QueuedEnd::Undelivered(Undelivered::Stopped));
    }

    pub fn set_deadline(&self, at_ms: i64) {
        lock(&self.0).deadline_ms = Some(at_ms);
    }

    /// Its run was stopped: no turn starts with it and it is never given again. `true` when a turn of its own has it,
    /// which the caller is to end; a turn that may hold other work is left alone.
    pub fn call_back(&self) -> bool {
        let own = {
            let state = lock(&self.0);
            state.own_turn && matches!(state.end, None | Some(QueuedEnd::Written))
        };
        finish(&self.0, QueuedEnd::Discarded);
        own
    }

    /// Whether both are of one message.
    pub fn same(&self, other: &CopyTicket) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Its time passed while it waited: it goes back to the hold, whose sweep drops it and tells the sender. A message a
    /// turn has begun with is left to that turn.
    pub fn expire(&self, now_ms: i64) {
        let due = {
            let state = lock(&self.0);
            !state.turn_began && !state.handed_over && past(&state, now_ms)
        };
        if due {
            finish(&self.0, QueuedEnd::Lost);
        }
    }
}

#[derive(Debug)]
struct Marker(Arc<Mutex<State>>);

impl Drop for Marker {
    fn drop(&mut self) {
        let how = if lock(&self.0).turn_began { QueuedEnd::TryFailed } else { QueuedEnd::Lost };
        finish(&self.0, how);
    }
}

/// Travels with the message. The last clone dropped unwritten is [`QueuedEnd::Lost`], or [`QueuedEnd::TryFailed`] after
/// [`QueuedCopy::turn_began`]. Empty for any other message.
#[derive(Clone, Debug, Default)]
pub struct QueuedCopy(Option<Arc<Marker>>);

/// Not part of what a message says about itself.
impl PartialEq for QueuedCopy {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}
impl Eq for QueuedCopy {}

impl QueuedCopy {
    pub fn new() -> (QueuedCopy, CopyTicket) {
        let state = Arc::new(Mutex::new(State::default()));
        (QueuedCopy(Some(Arc::new(Marker(state.clone())))), CopyTicket(state))
    }

    /// Whether this message has a disk copy: it is another sender's, and owed its delivery.
    pub fn is_kept(&self) -> bool {
        self.0.is_some()
    }

    /// The ticket of this message, for a controller to stop its turn by. `None` for any other message.
    pub fn ticket(&self) -> Option<CopyTicket> {
        self.0.as_ref().map(|marker| CopyTicket(marker.0.clone()))
    }

    /// Whether a queue must leave it out of a turn: it was stopped, dropped or given up, or its time has passed.
    pub fn is_over(&self) -> bool {
        let Some(marker) = &self.0 else { return false };
        let state = lock(&marker.0);
        state.end.is_some_and(|end| end != QueuedEnd::Written) || past(&state, agentmux_common::time::now_ms())
    }

    pub fn set_job_run(&self, run_id: &str) {
        if let Some(marker) = &self.0 {
            lock(&marker.0).job_run = Some(run_id.to_string());
        }
    }

    pub fn job_run(&self) -> Option<String> {
        self.0.as_ref().and_then(|marker| lock(&marker.0).job_run.clone())
    }

    pub fn queued(&self) {
        if let Some(marker) = &self.0 {
            lock(&marker.0).queued = true;
        }
    }

    /// A turn, or a process it waits on, has begun with it and will say when it writes it: dropped unwritten from now on,
    /// that was a failed try.
    pub fn turn_began(&self) {
        if let Some(marker) = &self.0 {
            let mut state = lock(&marker.0);
            (state.queued, state.turn_began) = (true, true);
        }
    }

    /// Written to a program that will say what it does with it: the copy stays until then.
    pub fn handed_over(&self) {
        if let Some(marker) = &self.0 {
            let mut state = lock(&marker.0);
            (state.queued, state.handed_over) = (true, true);
        }
    }

    /// The program that had it is gone without taking it up: its time runs out again while it waits.
    pub fn taken_back(&self) {
        if let Some(marker) = &self.0 {
            lock(&marker.0).handed_over = false;
        }
    }

    /// Whether the turn it goes in is its own: written into an idle program, or it starts a turn now.
    pub fn own_turn(&self, own: bool) {
        if let Some(marker) = &self.0 {
            lock(&marker.0).own_turn = own;
        }
    }

    pub fn refused(&self) {
        if let Some(marker) = &self.0 {
            finish(&marker.0, QueuedEnd::Refused);
        }
    }

    pub fn again(&self, counted: bool) {
        if let Some(marker) = &self.0 {
            finish(&marker.0, QueuedEnd::Again { counted });
        }
    }

    pub fn written(&self) {
        if let Some(marker) = &self.0 {
            finish(&marker.0, QueuedEnd::Written);
        }
    }

    pub fn undelivered(&self, why: Undelivered) {
        if let Some(marker) = &self.0 {
            finish(&marker.0, QueuedEnd::Undelivered(why));
        }
    }

    pub fn discarded(&self) {
        if let Some(marker) = &self.0 {
            finish(&marker.0, QueuedEnd::Discarded);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_clone_dropped_unwritten_is_lost_and_the_first_end_stands() {
        let (copy, ticket) = QueuedCopy::new();
        let other = copy.clone();
        drop(copy);
        assert_eq!(ticket.end(), None, "a clone still has it");
        drop(other);
        assert_eq!(ticket.end(), Some(QueuedEnd::Lost));

        let (copy, ticket) = QueuedCopy::new();
        copy.turn_began();
        drop(copy);
        assert_eq!(ticket.end(), Some(QueuedEnd::TryFailed));

        let (copy, ticket) = QueuedCopy::new();
        copy.written();
        drop(copy);
        assert_eq!(ticket.end(), Some(QueuedEnd::Written));
    }

    /// Stopped is the end whatever the kill brings on after it; past its time, a message no turn has begun with is over.
    #[test]
    fn a_stopped_or_expired_message_is_over() {
        let (copy, ticket) = QueuedCopy::new();
        copy.turn_began();
        ticket.stop();
        assert!(copy.is_over());
        copy.written();
        drop(copy);
        assert_eq!(ticket.end(), Some(QueuedEnd::Undelivered(Undelivered::Stopped)));

        let now = agentmux_common::time::now_ms();
        let (copy, ticket) = QueuedCopy::new();
        ticket.set_deadline(now + 60_000);
        ticket.expire(now);
        assert!(!copy.is_over(), "not yet");
        ticket.set_deadline(now - 1);
        assert!(copy.is_over());
        ticket.expire(now);
        assert_eq!(ticket.end(), Some(QueuedEnd::Lost), "back to the hold");

        let (copy, ticket) = QueuedCopy::new();
        ticket.set_deadline(now - 1);
        copy.turn_began();
        ticket.expire(now);
        assert_eq!(ticket.end(), None, "its turn has it");
    }
}
