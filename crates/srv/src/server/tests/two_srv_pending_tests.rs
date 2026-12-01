// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What waits in an agent, as a paired device is told it over the real pinned listener
//! (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §2): a `pending` event
//! after the snapshot and at every change, with the open request's id and kind and how many messages wait, never
//! their text.

use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use super::two_srv::{start_host, start_viewer, Feed};
use crate::backend::blockcontroller::{self, Controller, PendingFacts, PendingRequest};

/// A controller whose pending facts the test sets.
struct Waiting(String, Arc<Mutex<PendingFacts>>);

impl Controller for Waiting {
    fn start(&self, _: crate::backend::obj::MetaMapType, _: Option<Value>, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn stop(&self, _: bool, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn get_runtime_status(&self) -> blockcontroller::BlockControllerRuntimeStatus {
        blockcontroller::BlockControllerRuntimeStatus { blockid: self.0.clone(), ..Default::default() }
    }
    fn send_input(&self, _: blockcontroller::BlockInputUnion, _: Option<u64>) -> Result<(), String> {
        Ok(())
    }
    fn controller_type(&self) -> &str {
        "stub"
    }
    fn block_id(&self) -> &str {
        &self.0
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn pending_for_devices(&self) -> PendingFacts {
        self.1.lock().unwrap().clone()
    }
}

/// The next `pending` event's data, past any other.
async fn next_pending(feed: &mut Feed) -> Value {
    loop {
        let (event, _, data) = feed.next_event().await.expect("a pending event");
        if event == "pending" {
            return data;
        }
        assert_ne!(event, "reset", "{data}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_is_told_what_waits_after_the_snapshot_and_at_each_change() {
    let host = start_host();
    let viewer = start_viewer(&host);
    let agent = host.seed_agent("two-srv-pending");
    let facts = Arc::new(Mutex::new(PendingFacts {
        open: Some(PendingRequest { id: "toolu_01".into(), kind: "question" }),
        queued: 2,
    }));
    blockcontroller::register_controller(&agent.block_id, Arc::new(Waiting(agent.block_id.clone(), facts.clone())));
    let device = viewer.pair(&host, "laptop").await.unwrap();

    let mut feed = viewer.open_feed(&device, &agent.name).await.unwrap();
    assert_eq!(feed.next_event().await.expect("the snapshot").0, "snapshot");
    assert_eq!(next_pending(&mut feed).await, json!({ "open": { "id": "toolu_01", "kind": "question" }, "queued": 2 }));

    *facts.lock().unwrap() = PendingFacts::default();
    assert_eq!(next_pending(&mut feed).await, json!({ "queued": 0 }), "the question was answered and the queue sent");
    blockcontroller::delete_controller(&agent.block_id);
}
