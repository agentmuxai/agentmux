// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Taking back a message the person typed while it still waits behind the agent's running process (`agentwithdraw`,
//! the pane's ArrowUp on an empty composer).
//!
//! Every way out of the queue (the end of a turn, the wait for the Session Context block, a replace) takes the message
//! under the controller's lock, and so does this. A message is either still queued, and then it is gone for good once
//! this returns `true`, or it has been taken for delivery, and this returns `false`: there is no state in between, so
//! the pane never gets the text back for a message the agent also receives.

use std::collections::VecDeque;

use super::{SubprocessController, SubprocessSpawnConfig};
use crate::backend::blockcontroller::health::TriggerKind;

/// Whether `config` is the message the pane sent as `message_id`, typed by the person: not a jekt, a broadcast, a
/// schedule or one of AgentMux's own messages, whatever id it carries.
fn typed_as(config: &SubprocessSpawnConfig, message_id: &str) -> bool {
    config.message_id.as_deref() == Some(message_id) && config.record.as_ref().is_some_and(|r| r.origin.kind == TriggerKind::User)
}

fn take(queue: &mut VecDeque<SubprocessSpawnConfig>, message_id: &str) -> bool {
    match queue.iter().position(|c| typed_as(c, message_id)) {
        Some(at) => queue.remove(at).is_some(),
        None => false,
    }
}

impl SubprocessController {
    /// How many messages are in front of the one sent as `message_id`, while it is in one of those queues.
    pub fn ahead_of(&self, message_id: &str) -> Option<usize> {
        let inner = self.inner.lock().unwrap();
        let at = |queue: &VecDeque<SubprocessSpawnConfig>| queue.iter().position(|c| c.message_id.as_deref() == Some(message_id));
        at(&inner.pending_messages).or_else(|| at(&inner.held_after_stop)).or_else(|| at(&inner.queued_for_replacement))
    }

    /// Remove the message the pane sent as `message_id` from the queues it can still be waiting in: behind the running
    /// process, held by a stop, or handed on to a replacement. `true` when it was there; nothing else changes.
    pub fn withdraw_queued(&self, message_id: &str) -> bool {
        let mut inner = self.inner.lock().unwrap();
        let gone = take(&mut inner.pending_messages, message_id)
            || take(&mut inner.held_after_stop, message_id)
            || take(&mut inner.queued_for_replacement, message_id);
        if gone {
            tracing::info!(block_id = %self.block_id, "a queued message was taken back by the person");
        }
        gone
    }
}
