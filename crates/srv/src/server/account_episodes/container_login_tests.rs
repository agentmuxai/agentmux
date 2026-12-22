// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A container agent signs in on its own (`backend::container::own_login`), so what its login does says nothing of the host's
//! account, and nothing the host's account does moves it: a refused container login marks no account signed out and starts no
//! failover for the host's agents, and the automatic moves leave a container agent where it is.

use super::*;
use crate::backend::reactive::held_notes;

fn now() -> u64 {
    agentmux_common::time::now_ms_u64()
}

/// The tests share the process's record of logins told about.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    let guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    login_expiry::TOLD.lock().unwrap_or_else(|e| e.into_inner()).clear();
    guard
}

fn held_for(block: &str) -> Vec<String> {
    held_notes::attach(block, "").1.note_texts()
}

/// [`pane`] of a container agent: the pane's `agentMode` is `container`.
async fn container_pane(state: &AppState, tab: &str, agent: &str, name: &str, account: &str, failure: Option<serde_json::Value>) -> String {
    let mut meta = json!({
        "view": "agent", "agentId": agent, "agentName": name, "agentProvider": "claude", "agentMode": "container", "agent:run_account": account,
    });
    if let Some(f) = failure {
        meta[blockcontroller::core::META_LAST_FAILURE] = f;
    }
    let block = dispatch_apply(state, Command::CreateBlock { tab_id: tab.to_string(), meta })
        .await
        .iter()
        .find_map(|e| match e {
            Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
            _ => None,
        })
        .unwrap();
    register_stub(&block, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, false);
    block
}

/// Accounts `a` (status `status`) and `b` (valid), a host agent `host` and a container agent `ctr`, both linked to `a`.
fn accounts_and_agents(state: &AppState, status: &str) {
    for a in [mail("a", status, "a@x.com"), mail("b", "valid", "b@x.com")] {
        state.id_store.identity_upsert(&a).unwrap();
    }
    for agent in ["host", "ctr"] {
        agent_def(state, agent);
        state.identity_store.agent_identity_link(agent, "a", "claude").unwrap();
    }
}

/// One refused turn of a container agent's own login used to mark the whole account signed out: the host's agents were held
/// and failover moved every agent on it. It is the container's alone now.
#[tokio::test]
async fn a_refused_container_login_marks_no_account_signed_out_and_starts_no_failover_for_the_hosts_agents() {
    let _serial = serial();
    let state = test_state();
    accounts_and_agents(&state, "valid");
    let tab = new_tab(&state).await;
    let host = pane(&state, &tab, "host", "Host", "a", None, false).await;
    let ctr = container_pane(&state, &tab, "ctr", "Ctr", "a", Some(failure("auth", None, None))).await;

    let panes = scan(&state, now());
    assert!(panes.iter().all(|p| p.block_id != ctr), "its refused login opens no episode on the account: {panes:?}");
    let accounts = state.id_store.identity_list(None).unwrap();
    let blocked = crate::server::app_api::agent_spawn::account_blocks_at(&state, &accounts, now());
    assert!(!blocked.contains_key("a"), "no spawn on the account is refused for it: {blocked:?}");
    failover::run(&state, &panes);
    login_expiry::run(&state, &panes);
    assert_eq!(linked_account(&state, "host"), ["a"], "the host's agent is not moved");
    assert_eq!(linked_account(&state, "ctr"), ["a"]);
    assert!(held_for(&host).is_empty(), "and is told nothing");
    assert!(stored_failure(&state, &ctr).is_some(), "the container's own failure stays on its own pane");
    cleanup(&[&host, &ctr]);
}

/// A host agent's refused login still does (the other side of the rule).
#[tokio::test]
async fn a_refused_host_login_still_opens_an_episode_on_its_account() {
    let _serial = serial();
    let state = test_state();
    accounts_and_agents(&state, "valid");
    let tab = new_tab(&state).await;
    let host = pane(&state, &tab, "host", "Host", "a", Some(failure("auth", None, None)), false).await;

    assert!(scan(&state, now()).iter().any(|p| p.block_id == host));
    cleanup(&[&host]);
}

/// A container agent that hits the plan's limit waits for it to lift, rather than being moved to an account whose container
/// login nobody has made and called working. A host agent in the same case moves.
#[tokio::test]
async fn failover_does_not_move_a_container_agent() {
    let _serial = serial();
    let state = test_state();
    accounts_and_agents(&state, "valid");
    let tab = new_tab(&state).await;
    let limit = || Some(failure("usage_limit", Some(in_an_hour()), Some("seven_day")));
    let host = pane(&state, &tab, "host", "Host", "a", limit(), false).await;
    let ctr = container_pane(&state, &tab, "ctr", "Ctr", "a", limit()).await;

    failover::run(&state, &scan(&state, now()));

    assert_eq!(linked_account(&state, "host"), ["b"]);
    assert_eq!(linked_account(&state, "ctr"), ["a"], "its sign-in is its own: another account says nothing of it");
    assert!(stored_failure(&state, &ctr).is_some() && held_for(&ctr).is_empty());
    cleanup(&[&host, &ctr]);
}

/// The host's login being lost moves the host's agents; a container agent has a login of its own, which that does not touch.
#[tokio::test]
async fn a_lost_host_login_does_not_move_a_container_agent() {
    let _serial = serial();
    let state = test_state();
    accounts_and_agents(&state, "needs_reauth");
    let tab = new_tab(&state).await;
    let host = pane(&state, &tab, "host", "Host", "a", None, false).await;
    let ctr = container_pane(&state, &tab, "ctr", "Ctr", "a", None).await;

    login_expiry::run(&state, &scan(&state, now()));

    assert_eq!(linked_account(&state, "host"), ["b"]);
    assert_eq!(linked_account(&state, "ctr"), ["a"]);
    cleanup(&[&host, &ctr]);
}
