// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Two copies of one message at the same time, through the steps a request takes here: the agent gets it once, and it is not lost when
//! the first copy fails.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::*;
use crate::backend::reactive::types::SenderDelivery;
use crate::server::tests::test_state;

/// A running agent, and what it was given.
struct Rig {
    state: AppState,
    agent: String,
    given: Arc<Mutex<Vec<String>>>,
}

fn running_agent() -> Rig {
    let mut state = test_state();
    state.reactive_handler = Box::leak(Box::new(crate::backend::reactive::handler::ReactiveHandler::new()));
    let given: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = given.clone();
    state.reactive_handler.set_message_sender(Arc::new(move |_, message, _, _, _| {
        sink.lock().unwrap().push(message.to_string());
        Ok(SenderDelivery::Delivered)
    }));
    let agent = format!("once-{}", &uuid::Uuid::new_v4().to_string()[..8]);
    state.reactive_handler.register_agent(&agent, &format!("block-{agent}"), None).unwrap();
    Rig { state, agent, given }
}

impl Rig {
    /// A copy of the one message, from the network and with no proof that holds: how another person's message is claimed too.
    fn copy(&self) -> InjectionRequest {
        InjectionRequest {
            target_agent: self.agent.clone(),
            source_agent: Some("robin@someone".into()),
            request_id: Some(format!("m-{}", self.agent)),
            message: "the words".into(),
            delivery_tier: Some("lan".into()),
            ..Default::default()
        }
    }

    /// The second copy, sent as a request of its own.
    fn send(&self) -> tokio::task::JoinHandle<serde_json::Value> {
        let (state, copy) = (self.state.clone(), self.copy());
        tokio::spawn(async move { deliver(&state, crate::server::ReactiveAuthVia::FullAuthKey, "", copy).await })
    }

    fn times_given(&self) -> usize {
        self.given.lock().unwrap().len()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_copies_at_once_are_delivered_once() {
    let rig = running_agent();
    let mut first = replay::reserve_in_turn(&mut rig.copy()).await.unwrap();
    let second = rig.send();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!second.is_finished(), "it waits for how the first ends");
    assert_eq!(rig.times_given(), 0);
    first.delivered();
    let answer = second.await.unwrap();
    assert_eq!((answer["success"].as_bool(), answer["duplicate"].as_bool()), (Some(true), Some(true)), "{answer}");
    assert_eq!(rig.times_given(), 0, "the first was delivered; the second is not");
}

/// The claims of two proven copies at the same moment: the second waits until the first is delivered, and is then dropped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_proven_second_copy_waits_and_is_dropped_once_the_first_is_delivered() {
    let copy = || InjectionRequest {
        target_agent: "once-proven".into(),
        source_agent: Some("sevi".into()),
        request_id: Some("m-once-proven".into()),
        message: "the words".into(),
        delivery_tier: Some("lan".into()),
        lan_verified: Some(true),
        ..Default::default()
    };
    let mut first = replay::reserve_in_turn(&mut copy()).await.unwrap();
    let second = tokio::spawn(async move {
        let mut again = copy();
        let claim = replay::reserve_in_turn(&mut again).await.unwrap();
        (claim.is_redelivery(), again.lan_verified)
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!second.is_finished(), "it waits while the first is on its way");
    first.delivered();
    assert_eq!(second.await.unwrap(), (true, Some(true)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_copy_is_delivered_when_the_first_fails() {
    let rig = running_agent();
    let first = replay::reserve_in_turn(&mut rig.copy()).await.unwrap();
    let second = rig.send();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!((second.is_finished(), rig.times_given()), (false, 0));
    drop(first);
    let answer = second.await.unwrap();
    assert_eq!((answer["success"].as_bool(), answer["duplicate"].as_bool()), (Some(true), None), "{answer}");
    assert_eq!(rig.times_given(), 1);
    // A third finds it delivered.
    let answer = rig.send().await.unwrap();
    assert_eq!(answer["duplicate"], true, "{answer}");
    assert_eq!(rig.times_given(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_copies_at_once_are_delivered_once_and_every_sender_is_told_delivered() {
    let rig = running_agent();
    let copies: Vec<_> = (0..8).map(|_| rig.send()).collect();
    for copy in copies {
        let answer = copy.await.unwrap();
        assert_eq!(answer["success"], true, "{answer}");
    }
    assert_eq!(rig.times_given(), 1);
}

/// The files route takes the same claim: a message with files that was delivered is not delivered again when its sender sends it again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_with_files_that_was_delivered_is_answered_and_not_delivered_again() {
    use agentmux_common::jekt_files::{bind_msgid, JektFile};
    let rig = running_agent();
    let files = vec![JektFile { sha256: "0".repeat(64), name: "notes.txt".into(), size: 3 }];
    let copy = InjectionRequest { request_id: Some(bind_msgid(&format!("m-{}", rig.agent), &files)), files: Some(files), ..rig.copy() };
    replay::reserve_in_turn(&mut copy.clone()).await.unwrap().delivered();
    let mut body: &[u8] = b"abc";
    let answer = crate::server::jekt_files::receive(&rig.state, crate::server::ReactiveAuthVia::FullAuthKey, "", copy, &mut body).await;
    assert_eq!((answer["success"].as_bool(), answer["duplicate"].as_bool()), (Some(true), Some(true)), "{answer}");
    assert_eq!((body.len(), rig.times_given()), (3, 0), "answered before a byte is read");
}
