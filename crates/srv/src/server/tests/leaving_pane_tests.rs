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
/// pane holds it no more, and nothing starts there. `kept`: the agent's draft took it along. If it can't, the old pane goes on
/// holding it and no box has it: a send that comes later is refused, and of one srv had taken already the window is told.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_message_sent_as_its_agent_leaves_is_brought_along_once() {
    let state = test_state();
    let told = told(&state);
    for (kind, during, kept) in KINDS.into_iter().flat_map(|kind| [(kind, true, true), (kind, true, false), (kind, false, true), (kind, false, false)]) {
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
        let still_held: Vec<String> = told.lock().unwrap().iter().flat_map(|e| e.still_held.clone()).collect();
        assert_eq!(still_held, if during && !kept { vec!["held-1"] } else { vec![] }, "{text}");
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

/// The pane its agent left was given another agent since, which is open in a third pane. What the pane holds for that one is refused
/// and stays there: no move took it along, so it is not put in the third pane's box.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pane_given_another_agent_since_keeps_what_it_holds_for_it() {
    let state = test_state();
    let told = told(&state);
    let Some((_agent, first, second)) = in_a_turn_there(&state, "acp").await else { return };
    in_a_turn(&first, false);
    move_to(&state, &second).await.unwrap().unwrap();
    let Some(other) = Agent::new("acp") else { return };
    // Its box could take the message.
    state.mstore.agent_def_insert(&mut crate::backend::storage::agents::test_agent_def(&other.uid, "Other", "claude", "host", 1, "")).unwrap();
    let third = other.pane(&state, None);
    show(&state, &third);
    let mut block = state.mstore.must_get::<Block>(&first).unwrap();
    block.meta = state.mstore.must_get::<Block>(&other.pane(&state, Some(&third))).unwrap().meta;
    state.mstore.update(&mut block).unwrap();
    blockcontroller::delete_controller(&first);
    show(&state, &first);
    hold(&state, &first, &other, serde_json::json!({ "id": "held-1", "text": "one", "heldAt": 1 }));

    let refused = send_with(&state, serde_json::json!({ "blockid": first, "message": "one", "message_id": "m1" }), serde_json::json!({ "held_id": "held-1" })).await;
    assert!(refused.as_ref().is_err_and(|e| e.contains("already open in another pane")), "{refused:?}");
    assert_eq!((boxes(&told), holds(&state, &first)), (vec![], 1));
    end(&[&first, &second, &third]);
}

/// Claude Code's stand-in: a message is "queued" once read and "started" when it goes into the conversation, and is echoed with the
/// answer (measured with 2.1.354). One that comes during a turn waits for its end. A turn on "go on" has no end of its own: with a
/// file `ends` in its folder it is answered a moment after the end of input, and without one only a kill ends it. What was started
/// is in `began`. A "swallowed" message is read, and nothing more is ever said of it. Asked to, it says when it is idle.
const TELLS_WHEN_IT_BEGINS: &str = r#"const fs = require("fs"); fs.appendFileSync(__dirname + "/starts", process.pid + "\n");
const out = (o) => console.log(JSON.stringify({ session_id: "s", ...o })), waiting = []; let running = null, closed = false;
const text = (m) => { const c = m.message.content; return typeof c === "string" ? c : c.map((b) => b.text ?? "").join("\n"); };
const says = (m, state) => out({ type: "command_lifecycle", command_uuid: m.uuid, state });
const begin = (m) => { running = m; says(m, "started"); fs.appendFileSync(__dirname + "/began", JSON.stringify(text(m)) + "\n"); if (!text(m).includes("go on")) answer(); };
const answer = () => { out({ type: "user", uuid: running.uuid, isReplay: true, message: running.message });
  out({ type: "assistant", message: { role: "assistant", content: [{ type: "text", text: "ok" }] } });
  out({ type: "result", subtype: "success", is_error: false, result: "ok" }); says(running, "completed"); running = null;
  if (waiting.length) begin(waiting.shift()); else if (closed) process.exit(0); else if (process.env.CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS === "1") out({ type: "system", subtype: "session_state_changed", state: "idle" }); };
out({ type: "system", subtype: "init" });
require("readline").createInterface({ input: process.stdin }).on("line", (line) => {
  const m = JSON.parse(line); if (m.type !== "user") return;
  says(m, "queued"); if (text(m).includes("swallowed")) return; if (running) waiting.push(m); else begin(m);
}).on("close", () => { closed = true; if (!running) process.exit(0); if (fs.existsSync(__dirname + "/ends")) setTimeout(answer, 300); });
setInterval(() => {}, 1000);"#;

/// What the stand-in of `agent` began with, once that is `least` messages, and a moment later.
async fn until_began(agent: &Agent, least: usize) -> Vec<String> {
    let began = || -> Vec<String> {
        let lines = std::fs::read_to_string(agent.dir.path().join("began")).unwrap_or_default();
        let words = lines.lines().map(|l| serde_json::from_str::<String>(l).unwrap());
        words.map(|text| ["go on", "typed", "from another", "hello", "swallowed"].into_iter().find(|w| text.contains(w)).unwrap_or("?").to_string()).collect()
    };
    for _ in 0..400 {
        if began().len() >= least {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    began()
}

/// Pane `holder`'s process holds the lease of `agent`: a move asks the one that does to go.
fn lease(agent: &Agent, holder: &str) {
    let leases = crate::registry::LeaseStore::open(agent.dir.path()).unwrap();
    let held = crate::backend::agent_admission::acquire(&Arc::new(leases), &agent.uid, "Agent3", &Arc::from("this-srv"), holder, None, |_| {}).unwrap();
    let ctrl = blockcontroller::get_controller(holder).unwrap();
    ctrl.as_any().downcast_ref::<blockcontroller::persistent::PersistentSubprocessController>().unwrap().give_lease_for_test(held);
}

/// Claude read a message and said nothing more of it, then took an ordinary one and answered. The first is not waiting any more:
/// a later move brings nothing along, neither what was typed nor what another agent sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_claude_dealt_with_in_silence_does_not_come_back_at_a_later_move() {
    let state = test_state();
    let told = told(&state);
    let Some(agent) = Agent::new("persistent") else { return };
    std::fs::write(agent.dir.path().join("cli.js"), TELLS_WHEN_IT_BEGINS).unwrap();
    let holder = agent.pane(&state, None);
    show(&state, &holder);
    send(&state, &holder, "swallowed, typed", false).await.unwrap();
    lease(&agent, &holder);
    from_agent(&state, &holder, "swallowed, of another").await;
    send(&state, &holder, "hello", true).await.unwrap();
    assert_eq!(until_began(&agent, 1).await, ["hello"]);
    let here = agent.pane(&state, Some(&holder));
    show(&state, &here);

    crate::server::agent_move_here::move_here(&state, &here).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    assert_eq!(until_began(&agent, 1).await, ["hello"], "nothing is given again");
    assert_eq!(boxes(&told), []);
    assert_ne!(status(&holder), "running");
    end(&[&here, &holder]);
}

/// Messages that the window and another agent sent during Claude's turn are with its process already when Move here ends the turn.
/// What it never began with is not lost: the typed one is in the new pane's box, and the agent gets the other one there. When the
/// turn ends in time, Claude reads both before it goes, and neither comes a second time.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_claude_was_given_during_a_turn_and_never_began_with_goes_along() {
    for ends in [false, true] {
        let state = test_state();
        let told = told(&state);
        let Some(agent) = Agent::new("persistent") else { return };
        std::fs::write(agent.dir.path().join("cli.js"), TELLS_WHEN_IT_BEGINS).unwrap();
        if ends {
            std::fs::write(agent.dir.path().join("ends"), "").unwrap();
        }
        let holder = agent.pane(&state, None);
        show(&state, &holder);
        send(&state, &holder, "go on", false).await.unwrap();
        lease(&agent, &holder);
        assert_eq!(until_began(&agent, 1).await, ["go on"], "ends: {ends}");
        send(&state, &holder, "typed", true).await.unwrap();
        from_agent(&state, &holder, "from another").await;
        assert_eq!(until_began(&agent, 1).await, ["go on"], "ends: {ends}: they wait for the turn");
        let here = agent.pane(&state, Some(&holder));
        show(&state, &here);

        crate::server::agent_move_here::move_here(&state, &here).await.unwrap();
        let (box_of, all) = if ends { (vec![], vec!["go on", "typed", "from another"]) } else { (vec![(here.clone(), "typed".to_string())], vec!["go on", "from another"]) };
        assert_eq!(until_began(&agent, all.len()).await, all, "ends: {ends}: the other agent's reached Claude once");
        assert_eq!(boxes(&told), box_of, "ends: {ends}: the typed one");
        assert_ne!(status(&holder), "running", "ends: {ends}");
        end(&[&here, &holder]);
    }
}
