// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A message that so far waits only in memory, and how it left there. A controller that queues one says so
//! ([`QueuedCopy::queued`]) and says when it has written it ([`QueuedCopy::written`]); whoever keeps the disk copy
//! holds the [`CopyTicket`]. The marker travels inside the message's `MessageOrigin`, so a queue that drops the message
//! (a stop, a shutdown, any path) ends it as [`QueuedEnd::Lost`] without saying anything, or as [`QueuedEnd::TryFailed`]
//! once a turn has begun with it.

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
}

/// Keeps the disk copy of a queued message: the request, its id, the target's UID and the ticket.
pub type CopyKeeper = Arc<dyn Fn(&InjectionRequest, &str, &str, CopyTicket) + Send + Sync>;

#[derive(Debug, Default)]
struct State {
    queued: bool,
    turn_began: bool,
    end: Option<QueuedEnd>,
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

/// What the keeper of the disk copy asks.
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
}
