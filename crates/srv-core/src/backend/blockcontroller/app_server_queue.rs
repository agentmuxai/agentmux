// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What waits for the App Server's next turn, and the disk copy of the message a turn was started with
//! (`reactive::queued_copy`).

use super::{AppServerController, QueuedMessage};

impl AppServerController {
    /// Drop the messages waiting for a turn that another person under one of `person_ids` sent.
    pub fn drop_queued_from(&self, person_ids: &[String]) -> usize {
        let mut inner = self.inner.lock().unwrap();
        let before = inner.pending_messages.len();
        inner.pending_messages.retain(|m| {
            let theirs = m.record.as_ref().filter(|r| r.from_other_person_in(person_ids));
            theirs.inspect(|r| r.origin.copy.discarded()).is_none()
        });
        before - inner.pending_messages.len()
    }

    /// The next waiting message to start a turn with: one that is over (stopped, expired, given up) is left out.
    pub(super) fn next_pending(&self) -> Option<QueuedMessage> {
        let mut inner = self.inner.lock().unwrap();
        loop {
            let next = inner.pending_messages.pop_front()?;
            if !next.record.as_ref().is_some_and(|r| r.origin.copy.is_over()) {
                return Some(next);
            }
        }
    }

    /// A turn is being started with `message`: a Stop of it ends the message's copy.
    pub(super) fn turn_takes(&self, message: &QueuedMessage) {
        let Some(record) = message.record.as_ref() else { return };
        record.origin.copy.turn_began();
        record.origin.copy.own_turn(true);
        let mut inner = self.inner.lock().unwrap();
        inner.turn_copies.retain(|c| c.end().is_none());
        inner.turn_copies.extend(record.origin.copy.ticket());
    }

    /// `message` was refused because a turn is already running: a Stop of that turn is not about it.
    pub(super) fn turn_left(&self, message: &QueuedMessage) {
        message.record.iter().for_each(|r| r.origin.copy.own_turn(false));
        let Some(own) = message.record.as_ref().and_then(|r| r.origin.copy.ticket()) else { return };
        self.inner.lock().unwrap().turn_copies.retain(|c| !c.same(&own));
    }

    /// The person is stopping: what a turn was started with is not to be started again. Before the process is killed.
    pub(super) fn end_the_turns_copies(&self) {
        let copies = std::mem::take(&mut self.inner.lock().unwrap().turn_copies);
        copies.iter().for_each(|c| c.stop());
    }
}
