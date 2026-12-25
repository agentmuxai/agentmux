// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the broker adds to a pane's failure event. The last one is kept and sent again to a window that subscribes
//! anew (a reload, a reconnect, a pane moved), so the event says when it was recorded and whether this copy is one of
//! those: a pane must not take an old failure for a new one and send the turn again.

use super::mps::{MuxEvent, EVENT_AGENT_FAILURE};

/// A failure event says when it was recorded (`atMs`, as the stored failure does).
pub(super) fn with_recorded_at(mut event: MuxEvent) -> MuxEvent {
    if event.event == EVENT_AGENT_FAILURE {
        if let Some(data) = event.data.as_mut().and_then(|d| d.as_object_mut()) {
            data.entry(crate::backend::blockcontroller::core::META_FAILURE_AT_MS)
                .or_insert_with(|| agentmux_common::time::now_ms_u64().into());
        }
    }
    event
}

/// A failure sent from the kept events says so (`replayed`).
pub(super) fn marked_replayed(mut event: MuxEvent) -> MuxEvent {
    if event.event == EVENT_AGENT_FAILURE {
        if let Some(data) = event.data.as_mut().and_then(|d| d.as_object_mut()) {
            data.insert("replayed".to_string(), true.into());
        }
    }
    event
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::backend::mps::{Broker, SubscriptionRequest, WpsClient};
    use crate::backend::mps_events::AgentFailed;

    struct Sent(Arc<Mutex<Vec<(String, MuxEvent)>>>);

    impl WpsClient for Sent {
        fn send_event(&self, route_id: &str, event: MuxEvent) {
            self.0.lock().unwrap().push((route_id.to_string(), event));
        }
    }

    #[test]
    fn a_failure_says_when_it_was_recorded_and_a_replayed_one_says_it_is_replayed() {
        let broker = Broker::new();
        let sent = Arc::new(Mutex::new(Vec::new()));
        broker.set_client(Box::new(Sent(Arc::clone(&sent))));
        let sub = || SubscriptionRequest {
            event: EVENT_AGENT_FAILURE.to_string(),
            scopes: vec!["block:a".to_string()],
            allscopes: false,
        };

        broker.subscribe("live", sub());
        let failure = crate::agents::failure::classify(None, None, "429 rate limit", None);
        broker.publish_event::<AgentFailed>(&failure, vec!["block:a".to_string()], 1);
        broker.subscribe("late", sub());

        let events = sent.lock().unwrap().clone();
        assert_eq!(events.len(), 2);
        let data = |n: usize| events[n].1.data.clone().unwrap();
        assert!(data(0)["atMs"].as_u64().unwrap() > 0, "{}", data(0));
        assert!(data(0).get("replayed").is_none(), "{}", data(0));
        assert_eq!(data(1)["replayed"], true, "{}", data(1));
        assert_eq!(data(1)["atMs"], data(0)["atMs"], "the kept event keeps its own time");
        let kept = broker.read_event_history(EVENT_AGENT_FAILURE, "block:a", 1);
        assert!(kept[0].data.as_ref().unwrap().get("replayed").is_none(), "only the copy sent to the late route is marked");
    }
}
