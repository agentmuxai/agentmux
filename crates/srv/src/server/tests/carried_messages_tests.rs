// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What others sent an agent that goes with it to another pane (`server::carried_messages`): when it is given, and when not.

use super::*;
use crate::backend::blockcontroller::waiting_others::{self, WaitingOther, MAX_TRIES};
use crate::backend::message_origin::MessageOrigin;
use crate::server::carried_messages::deliver;

fn other(text: &str) -> WaitingOther {
    WaitingOther { text: text.to_string(), origin: MessageOrigin::from_sender("agent1"), notes: Vec::new(), recorded: false, expires_at_ms: None }
}

fn next(agent: &Agent) -> Option<String> {
    waiting_others::next_for(&agent.uid, 0).map(|m| m.text)
}

/// The agent was handed to another computer, so every try is refused, for as long as that lasts. The pane says so once. The
/// messages are given up in the end; brought back before that, the agent has them, in order.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refusal_that_lasts_is_said_once_and_the_messages_are_given_up_in_the_end() {
    use crate::registry::{DefinitionStore, Handover};
    let Some(agent) = Agent::new("acp") else { return };
    let (state, other_channel, shared) = (test_state(), test_state(), tempfile::tempdir().unwrap());
    let records = std::sync::Arc::new(DefinitionStore::open(shared.path().join("definitions")).unwrap());
    other_channel.mstore.set_def_registry(records.clone());
    other_channel.mstore.agent_def_insert(&mut crate::backend::storage::agents::test_agent_def(&agent.uid, "Wanderer", "claude", "host", 1, "")).unwrap();
    state.mstore.set_def_registry(records);
    let said = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let sink = said.clone();
    state.broker.add_observer(std::sync::Arc::new(move |e: &crate::backend::mps::MuxEvent| {
        if e.event == crate::backend::mps::EVENT_AGENT_FAILURE {
            sink.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }));
    let said = || said.load(std::sync::atomic::Ordering::SeqCst);

    let pane = agent.pane(&state, None);
    assert_eq!(show(&state, &pane), "running");
    assert_eq!(agent.starts(1).await, 1);
    let crash = agent.dir.path().join("crash");
    std::fs::write(&crash, "").unwrap();
    until_status(&pane, "done").await;
    std::fs::remove_file(crash).unwrap();
    let mark = Handover { state: Handover::MOVED.to_string(), to: "Stockroom".into(), at_ms: 1, manifest_hash: String::new() };
    state.mstore.agent_handover_set(&agent.uid, Some(&mark)).unwrap();

    waiting_others::carry(&agent.uid, vec![other("first"), other("second")], agentmux_common::time::now_ms());
    let before = said();
    for tried in 1..MAX_TRIES {
        deliver(&state, &agent.uid, &pane).await;
        assert_eq!(next(&agent).as_deref(), Some("first"), "try {tried}");
        assert_eq!(said() - before, 1, "try {tried}");
    }
    assert!(!waiting_others::due(&agent.uid, agentmux_common::time::now_ms()), "not at every look");
    deliver(&state, &agent.uid, &pane).await;
    assert_eq!(next(&agent), None, "given up");
    assert_eq!((said() - before, agent.starts(1).await), (1, 1));

    waiting_others::carry(&agent.uid, vec![other("third"), other("fourth")], agentmux_common::time::now_ms());
    deliver(&state, &agent.uid, &pane).await;
    assert_eq!(next(&agent).as_deref(), Some("third"));
    state.mstore.agent_handover_set(&agent.uid, None).unwrap();
    deliver(&state, &agent.uid, &pane).await;
    assert_eq!((next(&agent), agent.starts(2).await), (None, 2), "brought back");
    let there: Vec<String> = blockcontroller::get_controller(&pane).unwrap().take_waiting_others().into_iter().map(|m| m.text).collect();
    assert_eq!(there, ["third", "fourth"]);
    end(&[&pane]);
}

/// Move here waits for the turn that runs. What others sent has been taken out of that pane by then, and a look at what waits
/// comes along: nothing is given to the pane the agent leaves, and the new one gets all of it, in order.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_is_given_to_the_pane_an_agent_is_leaving() {
    for kind in NO_LEASE {
        let state = test_state();
        let Some(agent) = Agent::new(kind) else { return };
        let holder = agent.pane(&state, None);
        assert_eq!(show(&state, &holder), "running", "{kind}");
        assert_eq!(agent.starts(1).await, 1, "{kind}");
        for text in ["first", "second"] {
            from_agent(&state, &holder, text).await;
        }
        let here = agent.pane(&state, Some(&holder));
        show(&state, &here);
        in_a_turn(&holder, true);
        let moving = tokio::spawn({
            let (state, here) = (state.clone(), here.clone());
            async move { crate::server::agent_move_here::move_here(&state, &here).await }
        });
        for _ in 0..200 {
            if next(&agent).is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        deliver(&state, &agent.uid, &holder).await;
        assert_eq!(next(&agent).as_deref(), Some("first"), "{kind}: it goes with the agent");
        let left = blockcontroller::get_controller(&holder).unwrap().take_waiting_others();
        assert!(left.is_empty(), "{kind}: {left:?}");

        in_a_turn(&holder, false);
        moving.await.unwrap().unwrap();
        for _ in 0..200 {
            if next(&agent).is_none() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        let there: Vec<String> = blockcontroller::get_controller(&here).unwrap().take_waiting_others().into_iter().map(|m| m.text).collect();
        assert_eq!(there, ["first", "second"], "{kind}");
        assert_eq!(agent.starts(2).await, 2, "{kind}: once in each pane");
        end(&[&here, &holder]);
    }
}
