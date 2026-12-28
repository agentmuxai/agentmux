// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a pane's window sends by itself while, and after, its agent goes to another pane (`server::leaving_pane`). Each message
//! goes the way the window sends it.

use super::*;
use crate::backend::mps_events::WordsReturnedEvent;
use crate::backend::rpc_types::AttachmentRef;
use crate::server::agent_handlers::input::{agent_input, agent_withdraw};
use crate::server::agent_handlers::AgentTurnDeps;
use std::sync::{Arc, Mutex};

type Told = Arc<Mutex<Vec<WordsReturnedEvent>>>;

/// What the windows are told of words in a message box.
fn told(state: &AppState) -> Told {
    let told = Told::default();
    let sink = told.clone();
    state.broker.add_observer(Arc::new(move |e: &crate::backend::mps::MuxEvent| {
        if e.event == crate::backend::mps::EVENT_AGENT_WORDS_RETURNED {
            sink.lock().unwrap().push(serde_json::from_value(e.data.clone().unwrap()).unwrap());
        }
    }));
    told
}

/// Which box each message went to, in order.
fn boxes(told: &Told) -> Vec<(String, String)> {
    std::mem::take(&mut *told.lock().unwrap()).into_iter().flat_map(|e| e.messages.into_iter().map(move |m| (e.to_block.clone(), m.text))).collect()
}

/// Pane `id`'s window sends `text`. `held`: it was typed while the agent worked.
async fn send(state: &AppState, id: &str, text: &str, held: bool) -> Result<(), String> {
    let cmd = serde_json::json!({ "blockid": id, "message": text, "message_id": format!("id-{text}") });
    send_with(state, cmd, if held { serde_json::json!({ "held": true }) } else { serde_json::json!({}) }).await
}

async fn send_with(state: &AppState, mut cmd: serde_json::Value, more: serde_json::Value) -> Result<(), String> {
    cmd.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    agent_input(&AgentTurnDeps::from_state(state), &RpcContext::operator_for_tests(), serde_json::from_value(cmd).unwrap()).await
}

/// Pane `id` holds `row` for an outage.
fn hold(state: &AppState, id: &str, agent: &Agent, row: serde_json::Value) {
    state.mstore.set_person_text(id, "agent:held_input", Some(serde_json::json!({ "agentId": agent.uid, "messages": [row] }))).unwrap();
}

/// How many messages pane `id` holds for an outage.
fn holds(state: &AppState, id: &str) -> usize {
    crate::server::held_input::held_typed(&state.mstore.get::<Block>(id).unwrap().unwrap().meta).len()
}

const KINDS: [&str; 4] = ["acp", "msp", "app-server", "subprocess"];

/// The agent in a turn in one pane, and a second pane that says so.
async fn in_a_turn_there(state: &AppState, kind: &'static str) -> Option<(Agent, String, String)> {
    let agent = Agent::new(kind)?;
    let holder = agent.pane(state, None);
    show(state, &holder);
    if kind == "subprocess" {
        message(state, &holder).await.unwrap();
    }
    assert_eq!((agent.starts(1).await, status(&holder).as_str()), (1, "running"), "{kind}");
    let here = agent.pane(state, Some(&holder));
    show(state, &here);
    in_a_turn(&holder, true);
    Some((agent, holder, here))
}

fn move_to(state: &AppState, here: &str) -> tokio::task::JoinHandle<Result<crate::backend::rpc_types::AgentMoveHereResult, String>> {
    let (state, here) = (state.clone(), here.to_string());
    tokio::spawn(async move { crate::server::agent_move_here::move_here(&state, &here).await })
}

/// The window sends one message while the move waits for the turn, and one when the move is over. Both are in the message box
/// of the new pane, in order, each once with its files, and the agent is not started again in the pane it left.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_the_window_held_goes_after_the_agent_during_the_move_and_after_it() {
    let state = test_state();
    let told = told(&state);
    for kind in KINDS {
        let Some((agent, holder, here)) = in_a_turn_there(&state, kind).await else { return };
        let moving = move_to(&state, &here);
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        send(&state, &holder, "one", true).await.unwrap_or_else(|e| panic!("{kind}: {e}"));
        let picture = AttachmentRef { id: "a".repeat(64), name: "a.png".into() };
        let with_file = serde_json::json!({ "blockid": holder, "message": "two", "attachments": [picture.clone()] });
        agent_input(&AgentTurnDeps::from_state(&state), &RpcContext::operator_for_tests(), serde_json::from_value(with_file).unwrap()).await.unwrap();
        assert!(boxes(&told).is_empty() && !moving.is_finished(), "{kind}: the turn goes on");
        in_a_turn(&holder, false);
        assert_eq!(moving.await.unwrap().unwrap().from_block.as_deref(), Some(holder.as_str()), "{kind}");
        send(&state, &holder, "three", true).await.unwrap_or_else(|e| panic!("{kind}: {e}"));

        let files: Vec<AttachmentRef> = told.lock().unwrap().iter().flat_map(|e| e.messages.iter().flat_map(|m| m.files.clone())).collect();
        assert_eq!(files, [picture], "{kind}");
        let there = |text: &str| (here.clone(), text.to_string());
        assert_eq!(boxes(&told), [there("one"), there("two"), there("three")], "{kind}");
        let starts = if kind == "subprocess" { 1 } else { 2 };
        assert_eq!(agent.starts(starts).await, starts, "{kind}: not started again where it was");
        assert_ne!(status(&holder), "running", "{kind}");
        assert!(says_open_elsewhere(&state, &holder) && !says_open_elsewhere(&state, &here), "{kind}");
        end(&[&here, &holder]);
    }
}

/// Until the agent is gone the person can take such a message back, and what AgentMux itself sends starts nothing there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_kept_for_the_move_can_be_taken_back() {
    let state = test_state();
    let told = told(&state);
    let Some((agent, holder, here)) = in_a_turn_there(&state, "acp").await else { return };
    let moving = move_to(&state, &here);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    send(&state, &holder, "one", true).await.unwrap();
    send(&state, &holder, "two", true).await.unwrap();
    let back = |id: &str| agent_withdraw(&RpcContext::operator_for_tests(), &serde_json::from_value(serde_json::json!({ "blockid": holder, "message_id": id })).unwrap()).unwrap().withdrawn;
    assert_eq!((back("id-one"), back("id-one"), back("id-other")), (true, false, false));
    let own = serde_json::json!({ "blockid": holder, "message": "a document", "system": true });
    let refused = agent_input(&AgentTurnDeps::from_state(&state), &RpcContext::operator_for_tests(), serde_json::from_value(own).unwrap()).await;
    assert!(refused.unwrap_err().contains(&here));
    in_a_turn(&holder, false);
    moving.await.unwrap().unwrap();
    assert_eq!(boxes(&told), [(here.clone(), "two".to_string())]);
    assert_eq!(agent.starts(2).await, 2);
    end(&[&here, &holder]);
}

/// The agent goes on to a third pane before the window of the first has sent what it held: the message is in the box of the
/// third, also when the agent was stopped there. When that pane is closed, it is in the box of the second.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_two_moves_what_the_first_window_held_goes_to_the_last_pane() {
    let state = test_state();
    let told = told(&state);
    for kind in KINDS {
        let Some((agent, first, second)) = in_a_turn_there(&state, kind).await else { return };
        in_a_turn(&first, false);
        move_to(&state, &second).await.unwrap().unwrap();
        if kind != "subprocess" {
            assert_eq!(agent.starts(2).await, 2, "{kind}: it runs in the second pane");
        }
        let third = agent.pane(&state, Some(&second));
        show(&state, &third);
        move_to(&state, &third).await.unwrap().unwrap();
        let starts = if kind == "subprocess" { 1 } else { 3 };
        assert_eq!(agent.starts(starts).await, starts, "{kind}");
        send(&state, &first, "one", true).await.unwrap_or_else(|e| panic!("{kind}: {e}"));
        assert_eq!(boxes(&told), [(third.clone(), "one".to_string())], "{kind}");
        end(&[&third]);
        send(&state, &first, "two", true).await.unwrap_or_else(|e| panic!("{kind}, stopped: {e}"));
        assert_eq!(boxes(&told), [(third.clone(), "two".to_string())], "{kind}, stopped");
        state.mstore.delete::<Block>(&third).unwrap();
        send(&state, &first, "three", true).await.unwrap_or_else(|e| panic!("{kind}, closed: {e}"));
        assert_eq!(boxes(&told), [(second.clone(), "three".to_string())], "{kind}, closed");
        assert_eq!(agent.starts(starts).await, starts, "{kind}: started nowhere else");
        end(&[&first, &second]);
    }
}

/// Moved to the second pane and back again: the first one is an ordinary pane, and a message there runs, held or not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn back_in_its_first_pane_the_agent_takes_messages_there_again() {
    let state = test_state();
    let told = told(&state);
    for kind in KINDS {
        let Some((agent, first, second)) = in_a_turn_there(&state, kind).await else { return };
        in_a_turn(&first, false);
        move_to(&state, &second).await.unwrap().unwrap();
        if kind != "subprocess" {
            assert_eq!(agent.starts(2).await, 2, "{kind}: it runs in the second pane");
        }
        move_to(&state, &first).await.unwrap().unwrap();
        for held in [false, true] {
            send(&state, &first, "hello again", held).await.unwrap_or_else(|e| panic!("{kind}, held: {held}: {e}"));
        }
        assert_eq!(boxes(&told), [], "{kind}");
        let starts = if kind == "subprocess" { 2 } else { 3 };
        assert_eq!((agent.starts(starts).await, status(&first).as_str()), (starts, "running"), "{kind}");
        assert!(!says_open_elsewhere(&state, &first), "{kind}");
        end(&[&first, &second]);
    }
}

/// With no move, a message that was held goes where any message goes: to the agent that runs, and to one that was stopped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_move_a_held_message_is_like_any_other() {
    let state = test_state();
    let told = told(&state);
    for kind in KINDS {
        for held in [false, true] {
            let Some(agent) = Agent::new(kind) else { return };
            let pane = agent.pane(&state, None);
            show(&state, &pane);
            send(&state, &pane, "one", held).await.unwrap_or_else(|e| panic!("{kind}, held: {held}: {e}"));
            assert_eq!(agent.starts(1).await, 1, "{kind}, held: {held}");
            blockcontroller::get_controller(&pane).unwrap().stop(true, "done").unwrap();
            until_status(&pane, "done").await;
            send(&state, &pane, "two", held).await.unwrap_or_else(|e| panic!("{kind}, held: {held}: {e}"));
            assert_eq!((agent.starts(2).await, status(&pane).as_str()), (2, "running"), "{kind}, held: {held}");
            assert_eq!(boxes(&told), [], "{kind}, held: {held}");
            end(&[&pane]);
        }
    }
}

/// A message the pane held for an outage goes out by itself as the turn ends, so its send comes during the move or right after
/// it, also from a window that has not stored yet that it is sending it. It is in the message box of the new pane once, the old
/// pane holds it no more, and nothing starts there. `kept`: the agent's draft took it along. If it can't, the send is refused,
/// the old pane goes on holding it, and no box has it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_message_sent_as_its_agent_leaves_is_brought_along_once() {
    let state = test_state();
    let told = told(&state);
    for (kind, during, kept) in KINDS.into_iter().flat_map(|kind| [(kind, true, true), (kind, false, true), (kind, false, false)]) {
        let Some((agent, holder, here)) = in_a_turn_there(&state, kind).await else { return };
        // The draft takes a held message only for an agent it knows.
        let mut def = crate::backend::storage::agents::test_agent_def(&agent.uid, "Holder", "claude", "host", 1, "");
        if kept {
            state.mstore.agent_def_insert(&mut def).unwrap();
        }
        let text = format!("{kind} {during} {kept}");
        let row = serde_json::json!({ "id": "held-1", "text": text, "heldAt": 1 });
        let sends = || send_with(&state, serde_json::json!({ "blockid": holder, "message": text, "message_id": "m1" }), serde_json::json!({ "held_id": "held-1" }));
        hold(&state, &holder, &agent, row);
        let moving = move_to(&state, &here);
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        if during {
            sends().await.unwrap_or_else(|e| panic!("{text}: {e}"));
        }
        in_a_turn(&holder, false);
        moving.await.unwrap().unwrap();
        if !during {
            let sent = sends().await;
            assert_eq!(sent.is_ok(), kept, "{text}: {sent:?}");
        }
        assert_eq!(boxes(&told), if kept { vec![(here.clone(), text.clone())] } else { vec![] }, "{text}");
        assert_eq!(holds(&state, &holder), usize::from(!kept), "{text}");
        assert_ne!(status(&holder), "running", "{text}");
        let starts = if kind == "subprocess" { 1 } else { 2 };
        assert_eq!(agent.starts(starts).await, starts, "{text}");
        end(&[&here, &holder]);
    }
}

/// A second pane only says that the agent is open in another one, and never had it. What it holds for an outage is refused and
/// stays there, and is not put in the other pane's box. Once nothing runs the agent, it starts here with that message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_pane_the_agent_never_ran_in_holds_stays_there() {
    let state = test_state();
    let told = told(&state);
    for kind in KINDS {
        let Some((agent, holder, second)) = in_a_turn_there(&state, kind).await else { return };
        state.mstore.agent_def_insert(&mut crate::backend::storage::agents::test_agent_def(&agent.uid, "Holder", "claude", "host", 1, "")).unwrap();
        hold(&state, &second, &agent, serde_json::json!({ "id": "held-1", "text": "one", "heldAt": 1 }));
        let sends = || send_with(&state, serde_json::json!({ "blockid": second, "message": "one", "message_id": "m1" }), serde_json::json!({ "held_id": "held-1" }));
        let refused = sends().await.unwrap_err();
        assert!(refused.contains("already open in another pane"), "{kind}: {refused}");
        assert_eq!((boxes(&told), holds(&state, &second)), (vec![], 1), "{kind}");

        blockcontroller::get_controller(&holder).unwrap().stop(true, "done").unwrap();
        until_status(&holder, "done").await;
        // Known by name only for the box above; a named agent needs an account to start.
        state.mstore.agent_def_delete(&agent.uid).unwrap();
        sends().await.unwrap_or_else(|e| panic!("{kind}, stopped: {e}"));
        assert_eq!((agent.starts(2).await, status(&second).as_str()), (2, "running"), "{kind}");
        assert_eq!(boxes(&told), [], "{kind}");
        end(&[&holder, &second]);
    }
}
