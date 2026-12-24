// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! srv's saved copy of a person's message (`storage/agent_held_messages.rs`) on its way into the conversation. It is
//! deleted where the message is written there ([`SavedCopy::delivered`]). A delivery that ends without that (a process
//! that can't start, a container that isn't ready, a stop, a closed pane) leaves the copy, unsent, and tells the pane.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::backend::mps::Broker;
use crate::backend::storage::store::Store;

/// The ids with a delivery under way, and how many: they may be in no queue, and are not to be sent again.
static IN_HAND: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);

/// Whether a delivery of `message_id` is under way.
pub fn in_hand(message_id: &str) -> bool {
    IN_HAND.lock().unwrap().as_ref().is_some_and(|ids| ids.contains_key(message_id))
}

pub(crate) struct SavedCopy {
    store: Arc<Store>,
    broker: Option<Arc<Broker>>,
    block_id: String,
    message_id: String,
    delivered: AtomicBool,
}

impl SavedCopy {
    /// The copy of `message_id`, for a delivery about to be tried; `None` when srv keeps none.
    pub(crate) fn of(store: Option<&Arc<Store>>, broker: Option<&Arc<Broker>>, block_id: &str, message_id: Option<&str>) -> Option<Self> {
        let (store, id) = (store?, message_id?);
        if !store.held_message_kept(id).unwrap_or(false) {
            return None;
        }
        *IN_HAND.lock().unwrap().get_or_insert_with(HashMap::new).entry(id.to_string()).or_default() += 1;
        Some(Self {
            store: store.clone(),
            broker: broker.cloned(),
            block_id: block_id.to_string(),
            message_id: id.to_string(),
            delivered: AtomicBool::new(false),
        })
    }

    /// The message is in the conversation: its copy goes, and the pane is told.
    pub(crate) fn delivered(&self) {
        self.delivered.store(true, Ordering::SeqCst);
        if let Err(e) = self.store.held_message_remove(&self.message_id) {
            tracing::warn!(block_id = %self.block_id, error = %e, "couldn't forget a delivered message");
        }
        // Said again here: a page reloaded since the start of the delivery shows the message as waiting until told.
        if let Some(broker) = &self.broker {
            super::publish_message_accepted(broker, &self.block_id, &self.message_id);
        }
    }
}

/// Act on what became of messages: the copies of those the agent took go, the others stay unsent. Writes to the store,
/// so a controller calls it once it has let go of its lock.
pub(crate) fn settle(copies: Vec<(SavedCopy, bool)>) {
    for (copy, taken) in copies {
        if taken {
            copy.delivered();
        }
    }
}

impl Drop for SavedCopy {
    fn drop(&mut self) {
        if let Some(ids) = IN_HAND.lock().unwrap().as_mut() {
            if let Some(count) = ids.get_mut(&self.message_id) {
                *count -= 1;
                if *count == 0 {
                    ids.remove(&self.message_id);
                }
            }
        }
        if !self.delivered.load(Ordering::SeqCst) {
            give_up(&self.store, self.broker.as_deref(), &self.block_id, &self.message_id);
        }
    }
}

impl std::fmt::Debug for SavedCopy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SavedCopy").field("message_id", &self.message_id).finish_non_exhaustive()
    }
}

/// The message will not be sent: its copy stays for the person, and the pane is told.
pub(crate) fn give_up(store: &Store, broker: Option<&Broker>, block_id: &str, message_id: &str) {
    match store.held_message_mark_unsent(message_id) {
        Ok(true) => {
            if let Some(broker) = broker {
                super::publish_message_unsent(broker, block_id, message_id);
            }
        }
        Ok(false) => {}
        Err(e) => tracing::warn!(block_id = %block_id, error = %e, "couldn't mark a kept message unsent"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::mps;
    use crate::backend::storage::agent_held_messages::HeldMessage;

    struct Seen(Arc<Mutex<Vec<String>>>);

    impl mps::WpsClient for Seen {
        fn send_event(&self, _route_id: &str, event: mps::MuxEvent) {
            self.0.lock().unwrap().push(event.event);
        }
    }

    #[test]
    fn a_delivery_tells_the_pane_the_message_was_taken() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store.conn().lock().unwrap().execute("INSERT INTO db_agents (id, name, provider) VALUES ('a', 'A', 'claude')", []).unwrap();
        let kept = HeldMessage { message_id: "m-told".into(), text: "hi".into(), attachments: "[]".into(), resend: false, queued_at_ms: 0, block_id: String::new(), unsent: false };
        store.held_message_add("a", &kept, 1).unwrap();
        let broker = Arc::new(mps::Broker::new());
        let seen = Arc::new(Mutex::new(Vec::new()));
        broker.set_client(Box::new(Seen(seen.clone())));
        broker.subscribe("route", mps::SubscriptionRequest { event: mps::EVENT_AGENT_MESSAGE_ACCEPTED.to_string(), scopes: vec!["block:b".to_string()], allscopes: false });
        // A container that takes minutes to be ready: a page reloaded meanwhile missed the first "accepted".
        let copy = SavedCopy::of(Some(&store), Some(&broker), "b", Some("m-told")).unwrap();
        assert!(seen.lock().unwrap().is_empty());

        copy.delivered();

        assert_eq!(*seen.lock().unwrap(), [mps::EVENT_AGENT_MESSAGE_ACCEPTED]);
        assert!(store.held_messages("a").unwrap().is_empty());
    }
}
