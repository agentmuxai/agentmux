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

fn held_for(block: &str) -> Vec<String> {
    held_notes::attach(block, "").1.note_texts()
}

/// [`pane`] of a container agent: the pane's `agentMode` is `container`.
async fn container_pane(state: &AppState, tab: &str, agent: &str, name: &str, account: &str, failure: Option<serde_json::Value>) -> String {
    container_pane_with(state, tab, agent, name, account, failure, json!({})).await
}

/// [`container_pane`] with more pane settings (a move queued, say).
async fn container_pane_with(state: &AppState, tab: &str, agent: &str, name: &str, account: &str, failure: Option<serde_json::Value>, extra: serde_json::Value) -> String {
    let mut meta = json!({
        "view": "agent", "agentId": agent, "agentName": name, "agentProvider": "claude", "agentMode": "container", "agent:run_account": account,
    });
    if let Some(f) = failure {
        meta[blockcontroller::core::META_LAST_FAILURE] = f;
    }
    for (k, v) in extra.as_object().into_iter().flatten() {
        meta[k] = v.clone();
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

/// `all limited` leaves a container agent where it is and says so; `any with quota` is not picked for one; a named move by a
/// person or lead is allowed, and the agent is told it needs a sign-in there.
#[tokio::test]
async fn an_identity_switch_does_not_pick_an_account_for_a_container_agent_but_a_named_one_is_allowed() {
    let _serial = serial();
    let state = test_state();
    accounts_and_agents(&state, "valid");
    let tab = new_tab(&state).await;
    let limit = || Some(failure("usage_limit", Some(in_an_hour()), Some("seven_day")));
    let host = pane(&state, &tab, "host", "Host", "a", limit(), false).await;
    let ctr = container_pane(&state, &tab, "ctr", "Ctr", "a", limit()).await;

    let all = switch::switch_all_limited(&state, "lead", &switch_req("", "any with quota", switch::AccountSwitchWhen::AfterTurn)).unwrap();
    let entry = |name: &str| all.agents.iter().find(|e| e.agent_name == name).unwrap_or_else(|| panic!("no entry for {name}: {all:?}"));
    assert!(entry("Host").result.is_some(), "the host agent is moved");
    let skipped = entry("Ctr").error.clone().expect("the container agent is skipped, and the entry says why");
    assert!(skipped.contains("container") && skipped.contains("name an account"), "{skipped}");
    assert_eq!((linked_account(&state, "host"), linked_account(&state, "ctr")), (vec!["b".to_string()], vec!["a".to_string()]));

    let e = switch::switch(&state, "lead", &switch_req("ctr", "any with quota", switch::AccountSwitchWhen::AfterTurn)).unwrap_err().to_string();
    assert!(e.contains("container") && e.contains("name one"), "{e}");
    assert_eq!(linked_account(&state, "ctr"), ["a"]);

    let moved = switch::switch(&state, "lead", &switch_req("ctr", "b", switch::AccountSwitchWhen::AfterTurn)).unwrap();
    assert_eq!(linked_account(&state, "ctr"), ["b"], "a named move is allowed: {:?}", moved.status);
    let notes = held_for(&ctr);
    assert!(notes.iter().any(|n| n.contains("sign in from your pane") && n.contains("signs in on its own")), "the agent is told: {notes:?}");
    cleanup(&[&host, &ctr]);
}

/// A move AgentMux queued by itself (failover, a lost login, a merge) before container agents had a sign-in of their own is
/// dropped when it comes due; one a person queued is carried out.
#[tokio::test]
async fn a_queued_automatic_move_of_a_container_agent_is_dropped_but_a_persons_is_not() {
    let _serial = serial();
    let state = test_state();
    accounts_and_agents(&state, "valid");
    agent_def(&state, "ctr2");
    state.identity_store.agent_identity_link("ctr2", "a", "claude").unwrap();
    let tab = new_tab(&state).await;
    let queued = |by: &str| json!({ switch::META_PENDING_ACCOUNT: "b", "agent:pending_account_by": by });
    let ctr = container_pane_with(&state, &tab, "ctr", "Ctr", "a", None, queued("failover")).await;
    let ctr2 = container_pane_with(&state, &tab, "ctr2", "Ctr2", "a", None, queued("operator")).await;

    switch::apply_pending(&state);

    assert_eq!(linked_account(&state, "ctr"), ["a"], "the automatic move is dropped");
    assert_eq!(pending_of(&state, &ctr), None, "and no longer waits");
    assert_eq!(linked_account(&state, "ctr2"), ["b"], "the person's move is carried out");
    cleanup(&[&ctr, &ctr2]);
}

/// With no pane at all, the definition says it: a merge of two logins reaches such agents too.
#[tokio::test]
async fn a_container_agent_with_no_pane_is_known_by_its_definition() {
    let state = test_state();
    agent_def(&state, "plain");
    let mut boxed = crate::backend::storage::agents::test_agent_def("boxed", "Boxed", "claude", "container", 1, "");
    state.mstore.agent_def_insert(&mut boxed).unwrap();

    assert!(switch::runs_in_container(&state, "boxed"));
    assert!(!switch::runs_in_container(&state, "plain"));
}

/// A container agent is found whether its pane is shown, parked (in no tab) or one of two.
#[tokio::test]
async fn a_container_agent_is_found_when_parked_and_when_it_has_two_panes() {
    let state = test_state();
    for id in ["shown", "parked", "twin", "host"] {
        agent_def(&state, id);
    }
    let tab = new_tab(&state).await;
    let shown = container_pane(&state, &tab, "shown", "Shown", "a", None).await;
    let twin1 = container_pane(&state, &tab, "twin", "Twin", "a", None).await;
    let twin2 = container_pane(&state, &tab, "twin", "Twin", "a", None).await;
    let host = pane(&state, &tab, "host", "Host", "a", None, false).await;
    let mut parked = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    for (k, v) in [("view", json!("agent")), ("agentId", json!("parked")), ("agentMode", json!("container")), (crate::persist_subscriber::parked::PARKED_META_KEY, json!(true))] {
        parked.meta.insert(k.to_string(), v);
    }
    state.mstore.insert(&mut parked).unwrap();

    for (agent, expected) in [("shown", true), ("parked", true), ("twin", true), ("host", false)] {
        assert_eq!(switch::runs_in_container(&state, agent), expected, "{agent}");
    }
    cleanup(&[&shown, &twin1, &twin2, &host]);
}

/// One sign-in serves every container agent of the account: they all stop saying they are signed out. A host agent's
/// sign-in is this computer's, and another account's container is not signed in by it.
#[tokio::test]
async fn a_container_sign_in_clears_the_other_container_panes_of_its_account_only() {
    let _serial = serial();
    let state = test_state();
    accounts_and_agents(&state, "valid");
    agent_def(&state, "ctr2");
    state.identity_store.agent_identity_link("ctr2", "b", "claude").unwrap();
    agent_def(&state, "signer");
    state.identity_store.agent_identity_link("signer", "a", "claude").unwrap();
    let tab = new_tab(&state).await;
    let refused = || Some(failure("auth", None, None));
    let host = pane(&state, &tab, "host", "Host", "a", refused(), false).await;
    let ctr = container_pane(&state, &tab, "ctr", "Ctr", "a", refused()).await;
    let other = container_pane(&state, &tab, "ctr2", "Ctr2", "b", refused()).await;
    let signer = container_pane(&state, &tab, "signer", "Signer", "a", refused()).await;

    assert_eq!(clear_signed_out_containers(&state.mstore, &state.identity_store, &state.event_bus, &signer), 2);

    assert!(stored_failure(&state, &ctr).is_none() && stored_failure(&state, &signer).is_none());
    assert!(stored_failure(&state, &host).is_some() && stored_failure(&state, &other).is_some());
    cleanup(&[&host, &ctr, &other, &signer]);
}
