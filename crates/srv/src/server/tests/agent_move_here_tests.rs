// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Move here (`server::agent_move_here`) against real persistent panes: the holder is told to stop
//! and left with a notice, the claimant waits for the lease. They need `AppState` and the move, which
//! belong to the layer above `backend::blockcontroller`, so they live here and not with the
//! controller's single-live-instance tests (SPEC_AGENT_SINGLE_LIVE_INSTANCE_2026_09_24.md Phase 1).

use std::sync::Arc;

use crate::backend::blockcontroller::persistent::PersistentSubprocessController;
use crate::backend::blockcontroller::Controller;

/// An agent's lease store in a temp registry, and panes that take its lease.
struct Fixture {
    _tmp: tempfile::TempDir,
    registry: Arc<crate::registry::Registry>,
    uid: String,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let registry = Arc::new(crate::registry::Registry::open(tmp.path().to_path_buf()).unwrap());
        Self { _tmp: tmp, registry, uid: format!("uid-{}", uuid::Uuid::new_v4()) }
    }

    fn store(&self) -> Arc<crate::registry::LeaseStore> {
        crate::backend::agent_admission::lease_store_for(Some(Arc::clone(&self.registry))).unwrap()
    }

    fn controller(&self, boot: &str) -> Arc<PersistentSubprocessController> {
        self.controller_in(boot, format!("block-{}", uuid::Uuid::new_v4()))
    }

    /// A controller for a block id the store can address (`ORef` wants a bare UUID).
    fn controller_in(&self, boot: &str, block_id: String) -> Arc<PersistentSubprocessController> {
        Arc::new(
            PersistentSubprocessController::new("tab".to_string(), block_id, None, None, None, None)
                .with_agent_lease_store(Some(Arc::clone(&self.registry)), Arc::from(boot)),
        )
    }
}

/// What `stopped` gives once the holder pane was told to stop. A move that never tells it fails the test, which would wait for ever.
async fn told_to_stop<T>(stopped: tokio::task::JoinHandle<T>) -> T {
    tokio::time::timeout(std::time::Duration::from_secs(10), stopped).await.expect("the holder pane was never told to stop").unwrap()
}

/// Move here: the holder pane is told to stop (gracefully), the claimant waits until the agent is
/// free, and the holder pane is left with the same notice, pointing back at the claimant.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn moving_the_agent_here_stops_the_holder_pane_and_waits_for_its_lease() {
    let f = Fixture::new();
    let state = crate::server::tests::test_state();
    let holder = f.controller_in("this-srv", uuid::Uuid::new_v4().to_string());
    let claimant = f.controller_in("this-srv", uuid::Uuid::new_v4().to_string());
    let held = crate::backend::agent_admission::acquire(
        &f.store(), &f.uid, "Agent3", &Arc::from("this-srv"), holder.block_id(), None, |_| {},
    )
    .unwrap();
    let stop = holder.hold_lease_for_test(held);
    crate::backend::blockcontroller::register_controller(holder.block_id(), holder.clone());
    for (block_id, uid) in [(holder.block_id(), &f.uid), (claimant.block_id(), &f.uid)] {
        let mut pane = crate::backend::obj::Block { oid: block_id.to_string(), ..Default::default() };
        pane.meta.insert("agentId".to_string(), serde_json::json!(uid));
        if block_id == claimant.block_id() {
            // The claimant was refused for the agent being open elsewhere, and was bound with Open here.
            pane.meta.insert("agent:last_failure".to_string(), serde_json::json!({ "code": "open_in_other_pane", "holderBlockId": holder.block_id() }));
            pane.meta.insert("agent:open_here".to_string(), serde_json::json!(true));
        }
        state.mstore.insert(&mut pane).unwrap();
    }
    // The holder's process exits when told to stop; its lease drops with it.
    let exiting = Arc::clone(&holder);
    let stopped = tokio::spawn(async move {
        let graceful = stop.was_graceful().await;
        exiting.drop_lease_for_test();
        graceful
    });

    // The refusal was also published, kept for a window that loads the pane later (the broker replays it on subscribe).
    let scope = format!("block:{}", claimant.block_id());
    let refusal = crate::agents::failure::classify(None, None, &crate::backend::blockcontroller::persistent::held_elsewhere_error(holder.block_id(), false), None);
    state.broker.publish_event::<crate::backend::mps_events::AgentFailed>(&refusal, vec![scope.clone()], 1);
    let kept = |scope: &str| state.broker.read_event_history(<crate::backend::mps_events::AgentFailed as crate::backend::mps_events::Event>::NAME, scope, 1).len();
    assert_eq!(kept(&scope), 1, "the refusal is kept for replay before the move");
    let moved = crate::server::agent_move_here::move_here(&state, claimant.block_id()).await;
    let graceful = told_to_stop(stopped).await;
    assert_eq!(kept(&scope), 0, "a window that loads the pane after the move is not replayed the refusal");
    let notice = state.mstore.get::<crate::backend::obj::Block>(holder.block_id()).unwrap().unwrap();
    crate::backend::blockcontroller::delete_controller(holder.block_id());

    assert_eq!(moved.unwrap().from_block.as_deref(), Some(holder.block_id()));
    let claimant_pane = state.mstore.get::<crate::backend::obj::Block>(claimant.block_id()).unwrap().unwrap();
    assert!(!claimant_pane.meta.contains_key("agent:last_failure"), "the pane that has the agent now keeps no refusal for a reload to show");
    assert!(!claimant_pane.meta.contains_key("agent:open_here"), "the Open here mark has done its work");
    assert!(graceful, "a graceful stop, not a kill");
    let failure = notice.meta.get("agent:last_failure").map(|v| v.to_string()).unwrap_or_else(|| format!("no failure in {:?}", notice.meta));
    assert!(failure.contains("open_in_other_pane") && failure.contains(claimant.block_id()), "got: {failure}");
}

/// A message the person sent while Claude was starting in the holder pane waits in its queue, which a stop empties: on Move
/// here, and when another instance takes the agent over, it is in the agent's draft and told to the pane's window, once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_that_waits_for_claude_comes_along_when_the_agent_leaves_its_pane() {
    use crate::backend::mps_events::WordsReturnedEvent;
    for moved_here in [true, false] {
        let f = Fixture::new();
        let state = crate::server::tests::test_state();
        let mut def = crate::backend::storage::agents::test_agent_def(&f.uid, "Waiter", "claude", "agent", 1, "");
        state.mstore.agent_def_insert(&mut def).unwrap();
        let [holder, claimant] = [(); 2].map(|_| f.controller_in("this-srv", uuid::Uuid::new_v4().to_string()));
        let held = crate::backend::agent_admission::acquire(&f.store(), &f.uid, "Waiter", &Arc::from("this-srv"), holder.block_id(), None, |_| {}).unwrap();
        let stop = holder.hold_lease_for_test(held);
        crate::backend::blockcontroller::register_controller(holder.block_id(), holder.clone());
        for id in [holder.block_id(), claimant.block_id()] {
            let mut pane = crate::backend::obj::Block { oid: id.to_string(), ..Default::default() };
            pane.meta.insert("agentId".to_string(), serde_json::json!(f.uid));
            state.mstore.insert(&mut pane).unwrap();
        }
        let exiting = Arc::clone(&holder);
        let stopped = tokio::spawn(async move {
            stop.was_graceful().await;
            exiting.drop_lease_for_test();
        });
        let told = Arc::new(std::sync::Mutex::new(Vec::<WordsReturnedEvent>::new()));
        let sink = told.clone();
        state.broker.add_observer(Arc::new(move |e: &crate::backend::mps::MuxEvent| {
            if e.event == crate::backend::mps::EVENT_AGENT_WORDS_RETURNED {
                sink.lock().unwrap().push(serde_json::from_value(e.data.clone().unwrap()).unwrap());
            }
        }));
        holder.queue_for_test("[USER:FROM=user TS=1798400000]\nfirst");
        holder.queue_for_test("[USER:FROM=user TS=1798400001]\nsecond");

        let to = if moved_here { claimant.block_id() } else { holder.block_id() };
        if moved_here {
            crate::server::agent_move_here::move_here(&state, claimant.block_id()).await.unwrap();
        } else {
            crate::server::agent_takeover::release_block(&state, holder.block_id(), "another").unwrap();
        }
        told_to_stop(stopped).await;
        crate::backend::blockcontroller::delete_controller(holder.block_id());
        crate::backend::agent_admission::clear_handover_hold(&f.uid);

        let draft = state.mstore.input_draft_get(&f.uid).unwrap();
        assert_eq!(draft.as_deref(), Some("first\n\nsecond"), "Move here: {moved_here}");
        let told = told.lock().unwrap();
        let texts: Vec<_> = told.iter().flat_map(|e| &e.messages).map(|m| m.text.as_str()).collect();
        assert_eq!((told.len(), texts, told[0].to_block.as_str()), (1, vec!["first", "second"], to), "Move here: {moved_here}");
    }
}

/// What another agent sent Claude that waits in the holder pane is taken along, in order and with its marker, and is not in
/// the message box. The pane it goes to can't take it here, as it has no controller: it waits for the agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_agents_messages_that_wait_for_claude_go_with_it() {
    use crate::backend::blockcontroller::waiting_others;
    let f = Fixture::new();
    let state = crate::server::tests::test_state();
    let mut def = crate::backend::storage::agents::test_agent_def(&f.uid, "Waiter", "claude", "agent", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    let [holder, claimant] = [(); 2].map(|_| f.controller_in("this-srv", uuid::Uuid::new_v4().to_string()));
    let held = crate::backend::agent_admission::acquire(&f.store(), &f.uid, "Waiter", &Arc::from("this-srv"), holder.block_id(), None, |_| {}).unwrap();
    let stop = holder.hold_lease_for_test(held);
    crate::backend::blockcontroller::register_controller(holder.block_id(), holder.clone());
    for id in [holder.block_id(), claimant.block_id()] {
        let mut pane = crate::backend::obj::Block { oid: id.to_string(), ..Default::default() };
        pane.meta.insert("agentId".to_string(), serde_json::json!(f.uid));
        state.mstore.insert(&mut pane).unwrap();
    }
    let exiting = Arc::clone(&holder);
    let stopped = tokio::spawn(async move {
        stop.was_graceful().await;
        exiting.drop_lease_for_test();
    });
    let sent = ["[JEKT:FROM=agent1 TO=Waiter MSGID=m1]\nfirst", "[JEKT:FROM=agent1 TO=Waiter MSGID=m2]\nsecond"];
    holder.defer_for_test(sent[0], "agent1", "[AgentMux] a note");
    holder.queue_for_test("[USER:FROM=user TS=1798400000]\ntyped");
    holder.defer_for_test(sent[1], "agent1", "[AgentMux] a note");

    crate::server::agent_move_here::move_here(&state, claimant.block_id()).await.unwrap();
    told_to_stop(stopped).await;
    crate::backend::blockcontroller::delete_controller(holder.block_id());

    assert_eq!(state.mstore.input_draft_get(&f.uid).unwrap().as_deref(), Some("typed"));
    for text in sent {
        let next = waiting_others::next_for(&f.uid).unwrap_or_else(|| panic!("{text} is gone"));
        assert_eq!((next.text.as_str(), next.origin.from.as_deref()), (text, Some("agent1")));
        assert_eq!(next.notes, [("a-key".to_string(), "[AgentMux] a note".to_string())]);
        waiting_others::given(&f.uid, &next);
    }
    assert_eq!(waiting_others::next_for(&f.uid), None);
}

/// Claude's pane holds what the person typed during a turn in its window, which sends it once the turn is over: one as Claude's
/// process ends, one when the move is done. Both are in the message box of the new pane, in order, once. When the process
/// does not end the agent stays, and what was sent meanwhile is in the box of its own pane, which is an ordinary one again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_claudes_window_sends_when_the_turn_ends_goes_after_it() {
    use crate::backend::mps_events::WordsReturnedEvent;
    use crate::server::agent_handlers::{input::agent_input, AgentTurnDeps};
    for lets_go in [true, false] {
        let f = Fixture::new();
        let state = crate::server::tests::test_state();
        let mut def = crate::backend::storage::agents::test_agent_def(&f.uid, "Waiter", "claude", "agent", 1, "");
        state.mstore.agent_def_insert(&mut def).unwrap();
        let [holder, claimant] = [(); 2].map(|_| f.controller_in("this-srv", uuid::Uuid::new_v4().to_string()));
        let held = crate::backend::agent_admission::acquire(&f.store(), &f.uid, "Waiter", &Arc::from("this-srv"), holder.block_id(), None, |_| {}).unwrap();
        let stop = holder.hold_lease_for_test(held);
        crate::backend::blockcontroller::register_controller(holder.block_id(), holder.clone());
        for id in [holder.block_id(), claimant.block_id()] {
            let mut pane = crate::backend::obj::Block { oid: id.to_string(), ..Default::default() };
            pane.meta.insert("agentId".to_string(), serde_json::json!(f.uid));
            state.mstore.insert(&mut pane).unwrap();
        }
        let told = Arc::new(std::sync::Mutex::new(Vec::<(String, String)>::new()));
        let sink = told.clone();
        state.broker.add_observer(Arc::new(move |e: &crate::backend::mps::MuxEvent| {
            if e.event == crate::backend::mps::EVENT_AGENT_WORDS_RETURNED {
                let e: WordsReturnedEvent = serde_json::from_value(e.data.clone().unwrap()).unwrap();
                sink.lock().unwrap().extend(e.messages.into_iter().map(|m| (e.to_block.clone(), m.text)));
            }
        }));
        let deps = AgentTurnDeps::from_state(&state);
        let message = |text: &str| -> crate::backend::rpc_types::CommandAgentInputData {
            serde_json::from_value(serde_json::json!({ "blockid": holder.block_id(), "message": text, "message_id": text, "held": true })).unwrap()
        };
        let window = crate::backend::rpc_types::RpcContext::operator_for_tests();
        let (exiting, first, sends, asks) = (Arc::clone(&holder), message("one"), deps.clone(), window.clone());
        let stopped = tokio::spawn(async move {
            stop.was_graceful().await;
            agent_input(&sends, &asks, first).await.unwrap();
            if lets_go {
                exiting.drop_lease_for_test();
            }
        });
        let moved = crate::server::agent_move_here::move_here(&state, claimant.block_id()).await;
        told_to_stop(stopped).await;
        assert_eq!(moved.is_ok(), lets_go, "{moved:?}");
        if lets_go {
            agent_input(&deps, &window, message("two")).await.unwrap();
        } else {
            assert!(crate::server::leaving_pane::catch(&deps, &message("two")).is_none(), "the agent is still there: it gets the message");
            holder.drop_lease_for_test();
        }
        crate::backend::blockcontroller::delete_controller(holder.block_id());

        let (at, texts) = if lets_go { (claimant.block_id(), vec!["one", "two"]) } else { (holder.block_id(), vec!["one"]) };
        assert_eq!(state.mstore.input_draft_get(&f.uid).unwrap(), Some(texts.join("\n\n")), "lets go: {lets_go}");
        let expected: Vec<_> = texts.iter().map(|t| (at.to_string(), t.to_string())).collect();
        assert_eq!(*told.lock().unwrap(), expected, "lets go: {lets_go}");
    }
}

/// Nobody else holds the agent: nothing to move, and the caller just retries.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn moving_an_agent_nobody_else_holds_is_a_no_op() {
    let f = Fixture::new();
    let state = crate::server::tests::test_state();
    let claimant = f.controller("this-srv");
    let mut pane = crate::backend::obj::Block { oid: claimant.block_id().to_string(), ..Default::default() };
    pane.meta.insert("agentId".to_string(), serde_json::json!(f.uid));
    state.mstore.insert(&mut pane).unwrap();
    let moved = crate::server::agent_move_here::move_here(&state, claimant.block_id()).await.unwrap();
    assert_eq!(moved.from_block, None);
}
