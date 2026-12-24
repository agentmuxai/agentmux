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

use super::{SubprocessController, SubprocessControllerInner, SubprocessSpawnConfig};
use crate::backend::blockcontroller::health::TriggerKind;

/// Whether `config` is the message the pane sent as `message_id`, typed by the person: not a jekt, a broadcast, a
/// schedule or one of AgentMux's own messages, whatever id it carries.
pub(super) fn typed_as(config: &SubprocessSpawnConfig, message_id: &str) -> bool {
    config.message_id.as_deref() == Some(message_id) && config.record.as_ref().is_some_and(|r| r.origin.kind == TriggerKind::User)
}

fn take(queue: &mut VecDeque<SubprocessSpawnConfig>, message_id: &str) -> bool {
    match queue.iter().position(|c| typed_as(c, message_id)) {
        Some(at) => queue.remove(at).is_some(),
        None => false,
    }
}

/// Remove the message from whichever queue it waits in. `true` when it was in one.
fn take_queued(inner: &mut SubprocessControllerInner, message_id: &str) -> bool {
    take(&mut inner.pending_messages, message_id)
        || take(&mut inner.held_after_stop, message_id)
        || take(&mut inner.queued_for_replacement, message_id)
}

impl SubprocessController {
    /// Remove the message the pane sent as `message_id` from the queues it can still be waiting in: behind the running
    /// process, held by a stop, or handed on to a replacement. `true` when it was there; nothing else changes.
    pub fn withdraw_queued(&self, message_id: &str) -> bool {
        let gone = take_queued(&mut self.inner.lock().unwrap(), message_id);
        if gone {
            tracing::info!(block_id = %self.block_id, "a queued message was taken back by the person");
            self.forget_kept(message_id);
        }
        gone
    }

    /// Give the message up to another pane that is taking it over: off this one's queues, its kept copy staying.
    /// `false` when it is being started here, and so is not to be taken.
    pub fn release_queued(&self, message_id: &str) -> bool {
        let mut inner = self.inner.lock().unwrap();
        if inner.starting.as_ref().is_some_and(|c| typed_as(c, message_id)) {
            return false;
        }
        take_queued(&mut inner, message_id);
        true
    }

    /// The pane is leaving its agent: the messages srv keeps a copy of leave this controller's queues, so the copy is
    /// the only one and the agent gets them where it is next opened. One without a copy stays: this is all there is.
    pub fn release_all_kept(&self) {
        let Some(store) = self.mstore.as_ref() else { return };
        let kept = |c: &SubprocessSpawnConfig| {
            let id = c.message_id.as_deref().filter(|id| typed_as(c, id));
            id.is_some_and(|id| store.held_message_kept(id).unwrap_or(false))
        };
        let mut inner = self.inner.lock().unwrap();
        inner.pending_messages.retain(|c| !kept(c));
        inner.held_after_stop.retain(|c| !kept(c));
        inner.queued_for_replacement.retain(|c| !kept(c));
        drop(inner);
        super::replace::drop_left_for_replacement(&self.block_id, &kept);
    }

    /// A queued message that will not be sent: its saved copy stays for the person, and the pane is told.
    pub(super) fn give_up_kept(&self, message_id: &str) {
        let Some(store) = self.mstore.as_ref() else { return };
        crate::backend::blockcontroller::saved_copy::give_up(store, self.broker.as_deref(), &self.block_id, message_id);
    }

    /// How many messages are ahead of the person's `message_id` in the queue it waits in, and none for the one being
    /// started from it; `None` once it has been accepted or given up.
    pub fn queued_ahead(&self, message_id: &str) -> Option<usize> {
        let inner = self.inner.lock().unwrap();
        if inner.starting.as_ref().is_some_and(|c| typed_as(c, message_id)) {
            return Some(0);
        }
        let ahead = [&inner.held_after_stop, &inner.pending_messages, &inner.queued_for_replacement]
            .into_iter()
            .find_map(|queue| queue.iter().position(|c| typed_as(c, message_id)));
        ahead
    }

    /// The message left the queue (delivered, taken back or given up): the copy kept for a reload goes with it
    /// (`agent.held-messages`).
    pub(super) fn forget_kept(&self, message_id: &str) {
        let Some(store) = self.mstore.as_ref() else { return };
        if let Err(e) = store.held_message_remove(message_id) {
            tracing::warn!(block_id = %self.block_id, error = %e, "couldn't forget a kept message");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::backend::message_origin::{MessageOrigin, RecordOrigin};
    use crate::backend::storage::agent_held_messages::HeldMessage;
    use crate::backend::storage::store::Store;

    fn typed(id: &str) -> SubprocessSpawnConfig {
        SubprocessSpawnConfig { message_id: Some(id.into()), record: Some(RecordOrigin::new(MessageOrigin::user())), ..Default::default() }
    }

    #[test]
    fn a_message_being_started_from_the_queue_still_counts_as_waiting() {
        let ctrl = SubprocessController::new("tab".into(), "block-start".into(), None, None, None, None, None, Arc::from("boot"));
        ctrl.start_queued(
            Some(typed("m-1")),
            |_| {
                assert_eq!(ctrl.queued_ahead("m-1"), Some(0), "not accepted yet, so a reload must not send it again");
                assert!(!ctrl.withdraw_queued("m-1"), "too late to take back");
                assert!(!ctrl.release_queued("m-1"), "nor for another pane to take over");
                Ok(())
            },
            |_| {},
        );
        assert_eq!(ctrl.queued_ahead("m-1"), None);
    }

    #[test]
    fn a_message_released_to_another_pane_leaves_this_queue_and_stays_kept() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store.conn().lock().unwrap().execute("INSERT INTO db_agents (id, name, provider) VALUES ('a', 'A', 'codex')", []).unwrap();
        let kept = HeldMessage { message_id: "m-9".into(), text: "hi".into(), attachments: "[]".into(), resend: false, queued_at_ms: 0, block_id: String::new(), unsent: false };
        store.held_message_add("a", &kept, 1).unwrap();
        let ctrl = SubprocessController::new("tab".into(), "block-left".into(), None, None, Some(store.clone()), None, None, Arc::from("boot"));
        // Where a stop holds it: what a pane does when the person leaves its agent.
        ctrl.inner.lock().unwrap().held_after_stop.push_back(typed("m-9"));

        assert!(ctrl.release_queued("m-9"));

        assert_eq!(ctrl.queued_ahead("m-9"), None, "so the other pane's send is not refused as already queued");
        assert_eq!(store.held_messages("a").unwrap().len(), 1, "the other pane still has it to send");
    }

    fn keeping(ids: &[&str]) -> Arc<Store> {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store.conn().lock().unwrap().execute("INSERT INTO db_agents (id, name, provider) VALUES ('a', 'A', 'codex')", []).unwrap();
        for id in ids {
            let message = HeldMessage { message_id: (*id).into(), text: (*id).into(), attachments: "[]".into(), resend: false, queued_at_ms: 0, block_id: String::new(), unsent: false };
            store.held_message_add("a", &message, 1).unwrap();
        }
        store
    }

    fn controller(block: &str, store: &Arc<Store>) -> SubprocessController {
        SubprocessController::new("tab".into(), block.into(), None, None, Some(store.clone()), None, None, Arc::from("boot"))
    }

    #[test]
    fn a_stop_keeps_the_copy_of_what_was_queued() {
        let store = keeping(&["m-1"]);
        let ctrl = controller("block-stop", &store);
        ctrl.inner.lock().unwrap().pending_messages.push_back(typed("m-1"));
        ctrl.hold_queue_for_stop();
        assert_eq!(ctrl.queued_ahead("m-1"), Some(0));
        assert_eq!(store.held_messages("a").unwrap().len(), 1);
    }

    #[test]
    fn a_pane_leaving_its_agent_lets_go_of_every_message_it_has_a_copy_of() {
        let store = keeping(&["m-1", "m-2", "m-3"]);
        let ctrl = controller("block-back", &store);
        // One is with what a replaced controller left for the block's next one.
        ctrl.inner.lock().unwrap().held_after_stop.push_back(typed("m-3"));
        ctrl.hand_over_held_to_replacement();
        {
            let mut inner = ctrl.inner.lock().unwrap();
            inner.pending_messages.push_back(typed("m-1"));
            inner.held_after_stop.push_back(typed("m-2"));
            inner.queued_for_replacement.push_back(typed("no-copy"));
        }

        ctrl.release_all_kept();

        assert_eq!((ctrl.queued_ahead("m-1"), ctrl.queued_ahead("m-2")), (None, None), "the next agent here can't get them");
        assert_eq!(ctrl.queued_ahead("no-copy"), Some(0), "nothing else holds it");
        assert!(!super::super::left_for_replacement_holds("m-3"), "nor the next controller of this block");
        assert_eq!(store.held_messages("a").unwrap().len(), 3, "the agent gets them where it is next opened");
    }

    #[test]
    fn a_queued_message_that_cannot_start_is_reported_and_kept_unsent() {
        let store = keeping(&["m-1"]);
        let ctrl = controller("block-fail", &store);
        let mut reported = Vec::new();
        // As a host turn does: accepted, and then the CLI doesn't start.
        let start = |config: SubprocessSpawnConfig| -> Result<(), String> {
            ctrl.emit_message_accepted(&config);
            Err("no CLI".into())
        };
        ctrl.start_queued(Some(typed("m-1")), start, |e| reported.push(e.to_string()));
        assert_eq!(reported, ["no CLI"]);
        assert_eq!(ctrl.queued_ahead("m-1"), None);
        assert!(store.held_messages("a").unwrap()[0].unsent, "the person still has its text");
    }

    #[test]
    fn a_delivery_that_ends_before_the_message_is_in_the_conversation_leaves_the_copy_unsent() {
        use crate::backend::blockcontroller::delivery_in_hand;
        let store = keeping(&["m-drop"]);
        let ctrl = controller("block-drop", &store);
        // A container being readied: the turn holds the sink, and may never write it.
        let sink = ctrl.user_record_sink(Some("m-drop"), None);
        assert!(delivery_in_hand("m-drop"), "in no queue and not written: not to be sent again");

        drop(sink);

        assert!(!delivery_in_hand("m-drop"));
        assert!(store.held_messages("a").unwrap()[0].unsent);
    }

    #[test]
    fn a_waiting_messages_kept_copy_stays_until_it_is_delivered_or_taken_back() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store
            .conn()
            .lock()
            .unwrap()
            .execute("INSERT INTO db_agents (id, name, provider) VALUES ('a', 'A', 'codex')", [])
            .unwrap();
        for id in ["m-1", "m-2"] {
            let message = HeldMessage { message_id: id.into(), text: id.into(), attachments: "[]".into(), resend: false, queued_at_ms: 0, block_id: String::new(), unsent: false };
            store.held_message_add("a", &message, 1).unwrap();
        }
        store.insert(&mut crate::backend::obj::Block { oid: "block".into(), ..Default::default() }).unwrap();
        let ctrl = SubprocessController::new("tab".into(), "block".into(), None, None, Some(store.clone()), None, None, Arc::from("boot"));
        ctrl.inner.lock().unwrap().pending_messages.extend([typed("m-1"), typed("m-2")]);

        assert_eq!(ctrl.queued_ahead("m-2"), Some(1));
        assert_eq!(store.held_messages("a").unwrap().len(), 2, "waiting is not delivered: both are kept");

        assert!(ctrl.withdraw_queued("m-1"));
        let next = ctrl.inner.lock().unwrap().pending_messages.pop_front().unwrap();
        ctrl.emit_message_accepted(&next);
        assert_eq!(store.held_messages("a").unwrap().len(), 1, "accepted is not yet in the conversation");
        ctrl.user_record_sink(next.message_id.as_deref(), None).write("m-2");

        assert_eq!(ctrl.queued_ahead("m-2"), None);
        assert!(store.held_messages("a").unwrap().is_empty(), "taken back and delivered are both forgotten");
    }
}
