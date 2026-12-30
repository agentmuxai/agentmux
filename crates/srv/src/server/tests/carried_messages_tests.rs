// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What others sent an agent that goes with it to another pane (`server::carried_messages`): when it is given, and when not.

use super::*;
use crate::backend::blockcontroller::waiting_others::{self, WaitingOther, MAX_TRIES};
use crate::backend::message_origin::MessageOrigin;
use crate::server::carried_messages::deliver;

fn other(text: &str) -> WaitingOther {
    WaitingOther { text: text.to_string(), origin: MessageOrigin::from_sender("agent1"), files: Vec::new(), notes: Vec::new(), recorded: false, expires_at_ms: None }
}

/// A file as one sent with a message is stored.
async fn stored_file(state: &AppState, bytes: &str) -> crate::backend::rpc_types::AttachmentRef {
    use sha2::Digest;
    let id = hex::encode(sha2::Sha256::digest(bytes.as_bytes()));
    let dir = tempfile::tempdir().unwrap();
    let tmp = dir.path().join("note.txt");
    std::fs::write(&tmp, bytes).unwrap();
    let file = crate::backend::rpc_types::AttachmentRef { id, name: "note.txt".into() };
    crate::server::attachments::start(state).store_undecoded(tmp, file.id.clone(), file.name.clone()).await.unwrap();
    file
}

fn next(agent: &Agent) -> Option<String> {
    waiting_others::next_for(&agent.uid).map(|m| m.text)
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

/// What another agent sends while the move waits for the turn starts nothing in the pane the agent leaves, by either way a
/// message takes. The agent gets it in its new pane, behind what waited before; what the person sent goes to the message box.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_others_send_during_a_move_goes_with_the_agent() {
    use crate::backend::attachments::prompt;
    use crate::backend::reactive::SenderDelivery;
    use crate::backend::supervisor::{send_gate, watcher};
    use crate::server::agent_handlers::{run_agent_turn, AgentTurnDeps, TurnRegistration};
    use crate::server::app_api::fleet::deliver_turn_with_files;
    use crate::bootstrap::{route_agent_message_from, AgentRoute};
    send_gate::set_leaving(crate::server::leaving_pane::is_leaving);
    for kind in ["acp", "msp", "app-server", "subprocess"] {
        let state = test_state();
        let Some(agent) = Agent::new(kind) else { return };
        let file = stored_file(&state, &format!("for {}", agent.uid)).await;
        let holder = agent.pane(&state, None);
        show(&state, &holder);
        if kind == "subprocess" {
            message(&state, &holder).await.unwrap();
        }
        assert_eq!(agent.starts(1).await, 1, "{kind}");
        from_agent(&state, &holder, "before").await;
        let here = agent.pane(&state, Some(&holder));
        show(&state, &here);
        in_a_turn(&holder, true);
        let moving = tokio::spawn({
            let (state, here) = (state.clone(), here.clone());
            async move { crate::server::agent_move_here::move_here(&state, &here).await }
        });
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        from_agent(&state, &holder, "during one").await;
        let route = route_agent_message_from(&holder, "during two", None, MessageOrigin::from_sender("agent1"), &[], None);
        assert!(matches!(route, Ok(AgentRoute::Sent(SenderDelivery::Deferred))), "{kind}: it waits");
        let deps = AgentTurnDeps::from_state(&state);
        deliver_turn_with_files(&deps, holder.clone(), "during three".into(), MessageOrigin::broadcast(), vec![file.clone()]).await.unwrap();
        // What the Supervisor wants continued ends with the move: dropped on both of its ways, and not carried either.
        let dropped = Err(send_gate::NO_LONGER_WANTED.to_string());
        assert_eq!(watcher::deliver(&holder, "go on").await, dropped, "{kind}");
        let turn = run_agent_turn(&deps, holder.clone(), "go on".into(), None, TurnRegistration::Skip, MessageOrigin::supervisor(), Vec::new());
        assert_eq!(turn.await, dropped, "{kind}");
        message(&state, &holder).await.unwrap();
        let left = blockcontroller::get_controller(&holder).unwrap();
        assert!(left.take_waiting_others().is_empty() && left.take_waiting_typed().is_empty(), "{kind}: nothing waits there");
        assert!(!moving.is_finished(), "{kind}");

        in_a_turn(&holder, false);
        moving.await.unwrap().unwrap();
        // The first starts a process of its own where each turn is one, and the others wait there for theirs.
        let wanted = if kind == "subprocess" { vec!["during one", "during two", "during three"] } else { vec!["before", "during one", "during two", "during three"] };
        let arrived = || blockcontroller::get_controller(&here).map(|c| c.take_waiting_others()).unwrap_or_default().into_iter().map(|m| m.text);
        let mut there = Vec::new();
        for _ in 0..200 {
            // A message is in the pane before it is off the list, so the list is read first: once it is empty, all that was given is there.
            let all_given = next(&agent).is_none();
            there.extend(arrived());
            if all_given && there.len() >= wanted.len() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        let with_file = there.last().and_then(|text| prompt::split(text)).unwrap_or_else(|| panic!("{kind}: no file came: {there:?}"));
        assert_eq!((with_file.text, with_file.files), ("during three", vec![file]), "{kind}");
        *there.last_mut().unwrap() = "during three".to_string();
        assert_eq!(there, wanted, "{kind}");
        assert_eq!(next(&agent), None, "{kind}: each once");
        assert_eq!(agent.starts(2).await, 2, "{kind}: once in each pane");
        assert_eq!(arrived().collect::<Vec<_>>(), Vec::<String>::new(), "{kind}: nothing comes after that");
        assert_ne!(status(&holder), "running", "{kind}");
        end(&[&here, &holder]);
    }
}

/// A message runs out of time after a try has failed, which the lead was told of: how it ended is told as well.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_that_expires_after_a_failed_try_is_followed_up() {
    use crate::backend::worker_failure_note::{note_queued_for_test, take_failed_note};
    let (state, uid) = (test_state(), format!("uid-{}", uuid::Uuid::new_v4()));
    let id = format!("msg-{uid}");
    let mut late = other("late");
    late.origin.msg_id = Some(id.clone());
    late.expires_at_ms = Some(agentmux_common::time::now_ms() - 1);
    waiting_others::carry(&uid, vec![late], agentmux_common::time::now_ms());
    note_queued_for_test(&id);
    deliver(&state, &uid, "no-pane").await;
    assert_eq!(take_failed_note(&id), None, "the note of the failed try was taken to be followed up");
    assert!(!waiting_others::agents().contains(&uid));
}

/// Carried past its deadline, a message the hold keeps a copy of is given to nobody, and only the hold says that it expired:
/// its sender hears it once.
#[tokio::test]
async fn a_carried_message_past_its_deadline_is_left_to_the_hold() {
    use crate::backend::reactive::queued_copy::QueuedCopy;
    use crate::backend::reactive::types::InjectionRequest;
    use crate::backend::worker_failure_note::{note_queued_for_test, take_failed_note};
    let (state, uid) = (test_state(), format!("uid-{}", uuid::Uuid::new_v4()));
    let id = format!("msg-{uid}");
    let now = agentmux_common::time::now_ms();
    let request = InjectionRequest {
        target_agent: "busy".into(),
        message: "late".into(),
        source_agent: Some("tester".into()),
        delivery_tier: Some("host".into()),
        request_id: Some(id.clone()),
        audit_source_uid: "uid-tester".into(),
        expires_at_ms: Some(now - 1),
        ..Default::default()
    };
    let (copy, ticket) = QueuedCopy::new();
    copy.queued();
    crate::server::jekt_queued::keep(&state, &request, &id, &uid, ticket);
    let mut late = other("late");
    late.origin.msg_id = Some(id.clone());
    late.origin.copy = copy;
    waiting_others::carry(&uid, vec![late], now);
    note_queued_for_test(&id);

    deliver(&state, &uid, "no-pane").await;
    assert_eq!(waiting_others::next_for(&uid), None, "not given");
    assert!(take_failed_note(&id).is_some(), "the carried list told nobody");
    assert!(state.mstore.jekt_held_unread_get(&uid, &id).unwrap().is_some(), "the hold still has it");

    crate::server::jekt_queued::settle(&state).await;
    crate::server::jekt_held::drop_expired(&state, agentmux_common::time::now_ms()).await;
    assert!(state.mstore.jekt_held_unread_get(&uid, &id).unwrap().is_none(), "told and dropped by the hold");
}

/// A container is readied for one pane's turn, which can take minutes, and a message comes for the agent in a second pane: that
/// one is refused and says where the agent is. A second message in the first pane is not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_per_turn_agent_whose_turn_is_being_prepared_is_not_started_in_a_second_pane() {
    let state = test_state();
    let Some(agent) = Agent::new("subprocess") else { return };
    let (first, second) = (agent.pane(&state, None), agent.pane(&state, None));
    show(&state, &first);
    show(&state, &second);
    let meta = state.mstore.must_get::<Block>(&first).unwrap().meta;
    let prepared = blockcontroller::one_live_pane::claim_turn(&state.mstore, &first, &meta).unwrap();
    let refused = message(&state, &second).await.unwrap_err();
    assert!(refused.contains("already open in another pane"), "{refused}");
    assert!(says_open_elsewhere(&state, &second));
    message(&state, &first).await.unwrap();
    assert_eq!(agent.starts(1).await, 1);
    drop(prepared);
    let refused = message(&state, &second).await.unwrap_err();
    assert!(refused.contains("already open in another pane"), "now the process says it: {refused}");
    end(&[&first, &second]);
}

/// Move here, asked for while the other pane prepares a turn: there is no process to stop yet, and one would start there after the
/// move. The move waits for it, and leaves the agent where it is when that takes too long.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_waits_for_a_turn_that_is_being_prepared_in_the_other_pane() {
    use crate::server::agent_move_here::move_here;
    let state = test_state();
    let Some(agent) = Agent::new("subprocess") else { return };
    let (first, second) = (agent.pane(&state, None), agent.pane(&state, None));
    show(&state, &first);
    show(&state, &second);
    let meta = state.mstore.must_get::<Block>(&first).unwrap().meta;
    let prepared = blockcontroller::one_live_pane::claim_turn(&state.mstore, &first, &meta).unwrap();
    message(&state, &second).await.unwrap_err();
    let refused = move_here(&state, &second).await.unwrap_err();
    assert!(refused.contains("did not let go in time"), "{refused}");
    assert!(says_open_elsewhere(&state, &second) && !says_open_elsewhere(&state, &first), "it stays in the first");

    let moving = tokio::spawn({
        let (state, second) = (state.clone(), second.clone());
        async move { move_here(&state, &second).await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!moving.is_finished());
    message(&state, &first).await.unwrap();
    assert_eq!(agent.starts(1).await, 1);
    drop(prepared);
    in_a_turn(&first, false);
    assert_eq!(moving.await.unwrap().unwrap().from_block.as_deref(), Some(first.as_str()));
    assert_ne!(status(&first), "running");
    message(&state, &second).await.unwrap();
    assert_eq!((agent.starts(2).await, status(&second).as_str()), (2, "running"));
    end(&[&first, &second]);
}

/// Given to an agent whose session is not open, a message waits in its queue: its copy on disk stays until it is written.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_given_to_a_queue_keeps_its_copy_until_written() {
    use crate::backend::reactive::queued_copy::QueuedCopy;
    for kind in ["acp", "msp", "app-server"] {
        let state = test_state();
        let Some(agent) = Agent::new(kind) else { return };
        let pane = agent.pane(&state, None);
        assert_eq!(show(&state, &pane), "running", "{kind}");
        assert_eq!(agent.starts(1).await, 1, "{kind}");
        let (copy, ticket) = QueuedCopy::new();
        let mut message = other("first");
        message.origin.copy = copy;
        waiting_others::carry(&agent.uid, vec![message], agentmux_common::time::now_ms());
        deliver(&state, &agent.uid, &pane).await;
        assert_eq!(next(&agent), None, "{kind}: given");
        assert!(ticket.is_queued(), "{kind}");
        assert_eq!(ticket.end(), None, "{kind}: not written, so its copy stays");
        end(&[&pane]);
    }
}

/// A message sent to a pane its agent is leaving waits in memory too.
#[test]
fn a_message_for_a_pane_being_left_keeps_its_copy() {
    use crate::backend::reactive::queued_copy::QueuedCopy;
    let _leaving = crate::server::leaving_pane::Leaving::start("copy-leaving-agent", "copy-leaving-block", "copy-leaving-to");
    let (copy, ticket) = QueuedCopy::new();
    let mut origin = MessageOrigin::from_sender("an-agent");
    origin.copy = copy;
    assert!(crate::server::leaving_pane::keep("copy-leaving-block", "hi", &origin, &[], None, false));
    assert!(ticket.is_queued());
    assert_eq!(ticket.end(), None, "not written, so its copy stays");
}
