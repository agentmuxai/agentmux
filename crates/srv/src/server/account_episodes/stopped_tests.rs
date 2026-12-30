// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent stopped on purpose stays stopped: the automatic moves (a usage-limit failover, an expired login) relink it and
//! leave it where it is, a move a person asks for starts it, and a sign-in does not start it to say it is signed in.

use super::*;
use crate::backend::reactive::held_notes;
use crate::server::app_api::agent_attach::{desired_of, set_desired, DESIRED_RUNNING, DESIRED_STOPPED};

fn now() -> u64 {
    agentmux_common::time::now_ms_u64()
}

fn desired(state: &AppState, block: &str) -> Option<String> {
    desired_of(&state.mstore.get::<Block>(block).unwrap().unwrap())
}

/// Accounts `a` (status `status`) and `b` (valid), and agent `ag` linked to `a`.
fn accounts_and_agent(state: &AppState, status: &str) {
    for a in [mail("a", status, "a@x.com"), mail("b", "valid", "b@x.com")] {
        state.id_store.identity_upsert(&a).unwrap();
    }
    agent_def(state, "ag");
    state.identity_store.agent_identity_link("ag", "a", "claude").unwrap();
}

/// A usage limit moves the agent that was stopped to the other account without starting it.
#[tokio::test]
async fn a_failover_relinks_a_stopped_agent_and_leaves_it_stopped() {
    let state = test_state();
    accounts_and_agent(&state, "valid");
    let tab = new_tab(&state).await;
    let block = pane(&state, &tab, "ag", "Ag", "a", Some(failure("usage_limit", Some(in_an_hour()), Some("seven_day"))), false).await;
    set_desired(&state, &block, DESIRED_STOPPED);

    failover::run(&state, &scan(&state, now()));

    assert_eq!(linked_account(&state, "ag"), ["b"], "it is on the account that has quota when it is next started");
    assert_eq!(desired(&state, &block).as_deref(), Some(DESIRED_STOPPED), "and nothing started it");
    cleanup(&[&block]);
}

/// The same for the move off a login that expired.
#[tokio::test]
async fn an_expired_login_relinks_a_stopped_agent_and_leaves_it_stopped() {
    let _serial = serial();
    let state = test_state();
    accounts_and_agent(&state, "needs_reauth");
    let tab = new_tab(&state).await;
    let block = pane(&state, &tab, "ag", "Ag", "a", None, false).await;
    set_desired(&state, &block, DESIRED_STOPPED);

    login_expiry::run(&state, &scan(&state, now()));

    assert_eq!(linked_account(&state, "ag"), ["b"]);
    assert_eq!(desired(&state, &block).as_deref(), Some(DESIRED_STOPPED));
    cleanup(&[&block]);
}

/// Of an agent's two panes only the stopped one is left alone: the one that runs restarts on the new account.
#[tokio::test]
async fn an_automatic_move_restarts_the_panes_that_run_and_not_the_stopped_ones() {
    let _serial = serial();
    let state = test_state();
    accounts_and_agent(&state, "needs_reauth");
    let tab = new_tab(&state).await;
    let stopped = pane(&state, &tab, "ag", "Ag", "a", None, false).await;
    let running = pane(&state, &tab, "ag", "Ag", "a", None, false).await;
    set_desired(&state, &stopped, DESIRED_STOPPED);

    login_expiry::run(&state, &scan(&state, now()));

    assert_eq!(linked_account(&state, "ag"), ["b"]);
    assert_eq!(desired(&state, &stopped).as_deref(), Some(DESIRED_STOPPED));
    assert_eq!(desired(&state, &running).as_deref(), Some(DESIRED_RUNNING));
    cleanup(&[&stopped, &running]);
}

/// A move a person asks for starts a stopped agent: it is the one way a move does.
#[tokio::test]
async fn a_move_a_person_asks_for_starts_a_stopped_agent() {
    let state = test_state();
    accounts_and_agent(&state, "valid");
    let tab = new_tab(&state).await;
    let block = pane(&state, &tab, "ag", "Ag", "a", None, false).await;
    set_desired(&state, &block, DESIRED_STOPPED);

    let req = IdentityAccountMoveAgentsReq { from: "a".into(), to: "b".into(), block_ids: vec![block.clone()] };
    moves::move_agents(&state, &req).unwrap();

    assert_eq!(linked_account(&state, "ag"), ["b"]);
    assert_eq!(desired(&state, &block).as_deref(), Some(DESIRED_RUNNING));
    cleanup(&[&block]);
}

/// A sign-in tells the agents whose turn failed on it, by a turn of their own; a stopped agent has its controller still
/// registered, and the note waits for its next turn instead of starting one.
#[tokio::test]
async fn a_sign_in_does_not_start_a_stopped_agent_to_tell_it() {
    let state = test_state();
    let tab = new_tab(&state).await;
    let block = pane(&state, &tab, "ag", "Ag", "a", None, false).await;
    set_desired(&state, &block, DESIRED_STOPPED);

    assert_eq!(resume::tell(&block, "Signed in again at 09:05."), resume::Told::Held);

    let (message, _held) = held_notes::attach(&block, "hello");
    assert!(message.contains("Signed in again at 09:05."), "{message}");
    cleanup(&[&block]);
}

/// The same after a restart, when the stop is only on the pane's record: its pane registered a controller again.
#[tokio::test]
async fn a_sign_in_does_not_start_an_agent_stopped_before_a_restart() {
    let state = test_state();
    let tab = new_tab(&state).await;
    let block = pane(&state, &tab, "ag", "Ag", "a", None, false).await;
    crate::server::prep::set_block_meta(&state, &[block.as_str()], &[("agent:desired", json!("stopped"))]);

    assert_eq!(resume::tell_with(Some(state.mstore.as_ref()), &block, "Signed in again at 09:05."), resume::Told::Held);

    let (message, _held) = held_notes::attach(&block, "hello");
    assert!(message.contains("Signed in again at 09:05."), "{message}");
    cleanup(&[&block]);
}

/// The same through `run()`: an agent recorded as stopped before a restart is not started by a sign-in.
#[tokio::test]
async fn a_sign_in_does_not_start_an_agent_stopped_before_a_restart_through_run() {
    let state = test_state();
    let _guard = resume::with_test_store(state.mstore.clone());
    let tab = new_tab(&state).await;
    let block = pane(&state, &tab, "ag", "Ag", "a", None, false).await;
    crate::server::prep::set_block_meta(&state, &[block.as_str()], &[("agent:desired", json!("stopped"))]);

    let f = resume::Failed {
        block_id: block.clone(),
        failed_at_ms: Some(1_700_000_000_000),
        reason: resume::FailedReason::LoginExpired,
    };
    let told = resume::run(vec![f], 1_700_000_100_000).await;
    assert_eq!(told, vec![(block.clone(), resume::Told::Held)]);

    let (message, _held) = held_notes::attach(&block, "hello");
    assert!(message.contains("Signed in again at "), "{message}");
    cleanup(&[&block]);
}

/// A change to the agent's model or key restarts its panes; a stopped one takes the change when it is next started.
#[tokio::test]
async fn a_change_that_restarts_an_agents_panes_leaves_a_stopped_one_stopped() {
    let state = test_state();
    let tab = new_tab(&state).await;
    let block = pane(&state, &tab, "ag", "Ag", "a", None, false).await;
    set_desired(&state, &block, DESIRED_STOPPED);

    assert_eq!(restart_panes_of(&state, "ag"), (0, 1, Vec::new()));

    assert_eq!(desired(&state, &block).as_deref(), Some(DESIRED_STOPPED));
    cleanup(&[&block]);
}
