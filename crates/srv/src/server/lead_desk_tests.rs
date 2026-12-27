// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::*;
use crate::backend::blockcontroller::core::META_LAST_FAILURE;
use crate::sagas::park_agents_tests::{dispatch_apply, in_tab, seed_agent_block, seed_workspace};
use crate::server::tests::test_state;
use agentmux_common::ipc::Command;

// Each lead has an id of its own: who is registered is kept once for the whole process, which other tests may share.

/// Asked as `leader_waiting` asks it: on a plain thread that entered the runtime.
async fn started(state: &AppState, uid: &str) -> Result<(), String> {
    let (desk, uid, runtime) = (Desk(state.clone()), uid.to_string(), tokio::runtime::Handle::current());
    let thread = std::thread::spawn(move || {
        let _in_runtime = runtime.enter();
        desk.start(&uid)
    });
    tokio::task::spawn_blocking(move || thread.join().unwrap()).await.unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lead_with_an_open_pane_and_no_process_is_started_where_it_is_and_can_be_told() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let block = seed_agent_block(&state, &tabs[0], "ag-lead-open").await;
    assert!(!state.reactive_handler.has_uid_registration("ag-lead-open"));

    started(&state, "ag-lead-open").await.unwrap();

    assert_eq!(state.reactive_handler.block_for_uid("ag-lead-open"), Some(block.clone()), "a note reaches it in its own pane");
    assert_eq!(in_tab(&state, &block).await.as_deref(), Some(tabs[0].as_str()), "the pane stays where it was");
    started(&state, "ag-lead-open").await.expect("one that runs needs no start");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_that_is_refused_says_why() {
    let state = test_state();
    let (_ws, _tabs) = seed_workspace(&state, 1).await;
    let why = started(&state, "ag-not-there").await.unwrap_err();
    assert!(why.contains("ag-not-there"), "{why}");
}

#[tokio::test]
async fn a_lead_out_of_quota_cannot_work_and_the_reason_says_so() {
    let state = test_state();
    let resets = agentmux_common::time::now_ms_u64() + 3_600_000;
    let mut block = crate::backend::obj::Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    block.meta.insert(META_LAST_FAILURE.to_string(), serde_json::json!({"code": "usage_limit", "title": "Usage limit reached", "detail": "", "retryable": false, "resetsAtMs": resets}));
    state.mstore.insert(&mut block).unwrap();
    crate::backend::agent_state::test_support::register_stub(&block.oid, "persistent", "running", false);

    let why = Desk(state.clone()).cannot_work(&block.oid).expect("it can't work now");
    assert!(why.starts_with("Out of quota"), "{why}");

    block.meta.remove(META_LAST_FAILURE);
    state.mstore.update(&mut block).unwrap();
    assert_eq!(Desk(state).cannot_work(&block.oid), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_parked_lead_is_found_and_is_started_without_a_pane() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let block = seed_agent_block(&state, &tabs[0], "ag-lead-parked").await;
    dispatch_apply(&state, Command::ParkBlock { tab_id: tabs[0].clone(), block_id: block.clone() }).await;
    assert_eq!(Desk(state.clone()).block_of("ag-lead-parked"), Some(block.clone()));
    assert_eq!(Desk(state.clone()).block_of("ag-not-there"), None);

    started(&state, "ag-lead-parked").await.unwrap();

    assert_eq!(state.reactive_handler.block_for_uid("ag-lead-parked"), Some(block.clone()), "a note reaches it");
    assert_eq!(in_tab(&state, &block).await.as_deref(), Some(""), "it stays off the screen");
}

/// Two messages for one lead at the same time: the second comes while the start for the first is under way.
#[test]
fn messages_that_come_together_share_one_start_and_its_answer() {
    let (starts, ran) = (Starts::default(), AtomicUsize::new(0));
    let (second_asks, asks) = std::sync::mpsc::channel();
    std::thread::scope(|threads| {
        let (starts, ran) = (&starts, &ran);
        let first = threads.spawn(move || {
            starts.once("ag-lead", || {
                ran.fetch_add(1, Ordering::SeqCst);
                asks.recv().unwrap();
                std::thread::sleep(Duration::from_millis(300));
                Err("capacity: 8 agents run".to_string())
            })
        });
        while ran.load(Ordering::SeqCst) == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
        let second = threads.spawn(move || {
            second_asks.send(()).unwrap();
            starts.once("ag-lead", || {
                ran.fetch_add(1, Ordering::SeqCst);
                Err("it was started and did not come up".to_string())
            })
        });
        assert_eq!(first.join().unwrap(), Err("capacity: 8 agents run".to_string()));
        assert_eq!(second.join().unwrap(), Err("capacity: 8 agents run".to_string()), "the reason, and not that it did not come up");
    });
    assert_eq!(ran.load(Ordering::SeqCst), 1);
    // A message that comes later is a start of its own.
    assert_eq!(starts.once("ag-lead", || Ok(())), Ok(()));
}
