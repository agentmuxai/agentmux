// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What became of a message a pane sent (`agentmessagestates`). The pane hears it from `agent-message-queued` and
//! `agent-message-accepted`, which are published once and not kept: what is published while the window's connection is
//! down never reaches it. After a reconnect the pane asks here instead.
//!
//! The queues say what still waits. What has left them is remembered by id when its event is published, so that a message
//! the agent has is told apart from one this srv never had (it restarted, and its queues went with it).

use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex, MutexGuard};

use crate::backend::rpc_types::MessageState;

/// How many messages are remembered. A pane asks about the few it still lists.
const REMEMBERED: usize = 1_000;

#[derive(Default)]
struct Told {
    last: HashMap<String, MessageState>,
    order: VecDeque<String>,
}

impl Told {
    fn note(&mut self, message_id: &str, state: MessageState) {
        if let Some(had) = self.last.get_mut(message_id) {
            // The notice that it was queued is published after the queue's lock is let go, so it can come after what
            // became of the message. That stays.
            if state != MessageState::Starting {
                *had = state;
            }
            return;
        }
        self.last.insert(message_id.to_string(), state);
        self.order.push_back(message_id.to_string());
        if self.order.len() > REMEMBERED {
            if let Some(oldest) = self.order.pop_front() {
                self.last.remove(&oldest);
            }
        }
    }
}

static TOLD: LazyLock<Mutex<Told>> = LazyLock::new(Default::default);

fn told() -> MutexGuard<'static, Told> {
    TOLD.lock().unwrap_or_else(|e| e.into_inner())
}

/// The event that says so is about to be published.
pub(super) fn note_accepted(message_id: &str) {
    told().note(message_id, MessageState::Accepted);
}

/// As [`note_accepted`], for a message that is put in a queue.
pub(super) fn note_queued(message_id: &str) {
    told().note(message_id, MessageState::Starting);
}

/// The message was taken from its queue to be put back in a message box or the agent's draft.
pub fn note_returned(message_id: &str) {
    told().note(message_id, MessageState::Returned);
}

/// The person took the message back: srv has it no more, and the agent never will.
pub fn forget(message_id: &str) {
    let mut told = told();
    if told.last.remove(message_id).is_some() {
        told.order.retain(|id| id != message_id);
    }
}

/// Where the message pane `block_id` sent as `message_id` is. Its queue is asked first: a message taken off it between
/// the two looks is `Starting` or `Accepted`, never `Unknown`.
pub fn message_state(block_id: &str, message_id: &str) -> MessageState {
    let ahead = super::get_controller(block_id)
        .and_then(|ctrl| ctrl.as_any().downcast_ref::<super::subprocess::SubprocessController>().and_then(|c| c.ahead_of(message_id)));
    if let Some(ahead) = ahead {
        return MessageState::Waiting { ahead };
    }
    told().last.get(message_id).cloned().unwrap_or(MessageState::Unknown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_no_queue_holds_is_told_by_its_last_event_and_one_never_heard_of_is_unknown() {
        let state = || message_state("no-such-pane", "states-1");
        assert_eq!(state(), MessageState::Unknown);
        note_queued("states-1");
        assert_eq!(state(), MessageState::Starting, "off its queue, and the agent has not taken it yet");
        forget("states-1");
        assert_eq!(state(), MessageState::Unknown, "taken back");
        note_queued("states-1");
        note_returned("states-1");
        assert_eq!(state(), MessageState::Returned);
        note_queued("states-1");
        assert_eq!(state(), MessageState::Returned, "a late queued notice does not put it back in the queue");
        note_accepted("states-1");
        assert_eq!(state(), MessageState::Accepted);
        note_queued("states-1");
        assert_eq!(state(), MessageState::Accepted, "a late queued notice does not take it back from the agent");
    }

    #[test]
    fn only_the_latest_are_remembered() {
        let mut told = Told::default();
        for n in 0..=REMEMBERED {
            told.note(&n.to_string(), MessageState::Accepted);
            told.note(&n.to_string(), MessageState::Accepted);
        }
        assert_eq!((told.last.len(), told.order.len()), (REMEMBERED, REMEMBERED));
        assert!(!told.last.contains_key("0") && told.last.contains_key(&REMEMBERED.to_string()));
    }
}
