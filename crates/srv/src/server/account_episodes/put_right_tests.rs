// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent that has no process keeps on its pane what its last turn failed on. Each way to put it on another account or model
//! route takes that off, one test for each.

use super::*;
use crate::backend::model_gateway::{catalog, launch, switch as route_switch};
use crate::server::app_api::agent_model::{switch_model, AgentModelSwitchReq};

const LIMIT: &str = "usage_limit";
const REFUSED: &str = "account_refused";
const SIGN_IN: &str = "auth";

/// Accounts `a` and `b`, and the agent `ag` on `a`.
fn accounts_and_agent(state: &AppState) {
    for id in ["a", "b"] {
        state.id_store.identity_upsert(&account(id, "claude", "valid")).unwrap();
    }
    agent_def(state, "ag");
    state.identity_store.agent_identity_link("ag", "a", "claude").unwrap();
}

fn failed_on(code: &str) -> Option<serde_json::Value> {
    Some(failure(code, (code == LIMIT).then(in_an_hour), None))
}

/// [`pane`] of an agent that has no process and no controller, as after a restart of AgentMux.
async fn stopped_pane(state: &AppState, tab: &str, agent: &str, account: &str, code: &str) -> String {
    let block = pane(state, tab, agent, agent, account, failed_on(code), false).await;
    blockcontroller::delete_controller(&block);
    block
}

fn left_on(state: &AppState, block: &str) -> Option<String> {
    stored_failure(state, block).and_then(|f| f["code"].as_str().map(str::to_string))
}

async fn link(state: &AppState, agent: &str, account: &str) {
    call_agent_handlers(state, "linkagentidentity", json!({ "agent_id": agent, "account_id": account, "provider": "claude" })).await.unwrap();
}

#[tokio::test]
async fn a_refused_account_is_off_the_pane_when_the_agent_gets_another_one() {
    let state = test_state();
    accounts_and_agent(&state);
    let tab = new_tab(&state).await;
    let block = stopped_pane(&state, &tab, "ag", "a", REFUSED).await;

    link(&state, "ag", "a").await;
    assert_eq!(left_on(&state, &block).as_deref(), Some(REFUSED), "the account it was refused on");
    link(&state, "ag", "b").await;
    assert_eq!(left_on(&state, &block), None);
}

/// A refused account is no episode: nothing moves an agent off it by itself.
#[tokio::test]
async fn a_refused_account_still_opens_no_episode() {
    let state = test_state();
    accounts_and_agent(&state);
    let tab = new_tab(&state).await;
    stopped_pane(&state, &tab, "ag", "a", REFUSED).await;
    assert!(scan(&state, agentmux_common::time::now_ms_u64()).is_empty());
}

/// The template `tpl` on `a`, and the agents `made` from it, with no link of their own.
fn template_on_a(state: &AppState, made: &[&str]) {
    let mut tpl = crate::backend::storage::agents::test_agent_def("tpl", "Template", "claude", "host", 1, "");
    tpl.is_seeded = 1;
    state.mstore.agent_def_insert(&mut tpl).unwrap();
    state.identity_store.agent_identity_link("tpl", "a", "claude").unwrap();
    for id in made {
        let mut def = crate::backend::storage::agents::test_agent_def(id, id, "claude", "host", 1, "");
        def.parent_id = "tpl".to_string();
        state.mstore.agent_def_insert(&mut def).unwrap();
    }
}

/// `kid` has no link of its own and uses its template's; `own` is made from the same template and has one; `runs` is like `kid`, and
/// its process is still on the old account.
#[tokio::test]
async fn an_agent_on_its_templates_account_loses_the_old_accounts_failure_when_the_template_gets_another() {
    let state = test_state();
    accounts_and_agent(&state);
    template_on_a(&state, &["kid", "own", "runs"]);
    state.identity_store.agent_identity_link("own", "a", "claude").unwrap();
    let tab = new_tab(&state).await;
    let (kid, refused) = (stopped_pane(&state, &tab, "kid", "a", LIMIT).await, stopped_pane(&state, &tab, "kid", "a", REFUSED).await);
    let own = stopped_pane(&state, &tab, "own", "a", LIMIT).await;
    let runs = pane(&state, &tab, "runs", "runs", "a", failed_on(LIMIT), false).await;

    link(&state, "tpl", "b").await;

    assert_eq!((left_on(&state, &kid), left_on(&state, &refused)), (None, None));
    assert_eq!(left_on(&state, &own).as_deref(), Some(LIMIT), "its own link is where it was");
    assert_eq!(left_on(&state, &runs).as_deref(), Some(LIMIT), "its process still runs on the old account");
    cleanup(&[&runs]);
}

/// A pane from before the account of a run was kept on it: it ran on the template's.
#[tokio::test]
async fn an_agent_on_its_templates_account_keeps_that_accounts_failure_when_the_template_is_linked_to_it_again() {
    let state = test_state();
    accounts_and_agent(&state);
    template_on_a(&state, &["kid"]);
    let tab = new_tab(&state).await;
    let (old, now) = (stopped_pane(&state, &tab, "kid", "", LIMIT).await, stopped_pane(&state, &tab, "kid", "a", LIMIT).await);

    link(&state, "tpl", "a").await;
    assert_eq!((left_on(&state, &old).as_deref(), left_on(&state, &now).as_deref()), (Some(LIMIT), Some(LIMIT)), "the same account");
    link(&state, "tpl", "b").await;
    assert_eq!((left_on(&state, &old), left_on(&state, &now)), (None, None));
}

/// The agent moves to the catalog's first route, as the panel does once the key is in the Vault.
fn onto_a_route(state: &AppState) -> route_switch::Moved {
    let route = catalog::ROUTES.iter().find(|r| r.serves("claude")).unwrap();
    route_switch::move_to(&state.mstore, "ag", "claude", route_switch::Target::Route { route: route.id, model: "" }, |_| true).unwrap()
}

#[tokio::test]
async fn an_agent_put_on_a_model_route_leaves_its_accounts_failures_and_the_account_keeps_them_for_others() {
    let state = test_state();
    accounts_and_agent(&state);
    agent_def(&state, "other");
    state.identity_store.agent_identity_link("other", "a", "claude").unwrap();
    let tab = new_tab(&state).await;
    let mut blocks = Vec::new();
    for code in [LIMIT, SIGN_IN, REFUSED] {
        blocks.push((code, stopped_pane(&state, &tab, "ag", "a", code).await));
    }
    let other = stopped_pane(&state, &tab, "other", "a", LIMIT).await;

    let moved = onto_a_route(&state);
    assert_eq!(after_route_change(&state, "ag", &moved, false), 3);

    for (code, block) in &blocks {
        assert_eq!(left_on(&state, block), None, "{code}");
    }
    assert_eq!(left_on(&state, &other).as_deref(), Some(LIMIT), "another agent on the account");
    let accounts = state.id_store.identity_list(None).unwrap();
    assert!(crate::server::app_api::agent_spawn::account_blocks(&state, &accounts).contains_key("a"), "the account is still out of quota");
}

/// Back on its own sign-in, the agent leaves what the route failed on.
#[tokio::test]
async fn an_agent_taken_off_a_model_route_by_its_panel_leaves_the_routes_failures() {
    let state = test_state();
    accounts_and_agent(&state);
    let tab = new_tab(&state).await;
    onto_a_route(&state);
    let block = stopped_pane(&state, &tab, "ag", "a", LIMIT).await;
    let mut credits = failure(LIMIT, Some(in_an_hour()), None);
    credits["title"] = json!(crate::agents::failure::ROUTE_CREDITS_TITLE);
    let mut stored = state.mstore.get::<Block>(&block).unwrap().unwrap();
    stored.meta.insert(blockcontroller::core::META_LAST_FAILURE.to_string(), credits);
    state.mstore.update(&mut stored).unwrap();

    let req = AgentModelSwitchReq { blockid: block.clone(), route: String::new(), model: String::new(), restart: true, fresh: false, handoff: None };
    assert!(switch_model(&state, &req).unwrap().changed);

    assert!(launch::choice_of(&state.mstore, "ag").is_none());
    assert_eq!(left_on(&state, &block), None);
}

/// A pane whose process runs is on the old place until it is relaunched, and another model on the same route has the same key.
#[tokio::test]
async fn a_route_change_leaves_a_running_pane_until_its_relaunch_and_a_model_change_leaves_every_pane() {
    let state = test_state();
    accounts_and_agent(&state);
    let tab = new_tab(&state).await;
    let runs = pane(&state, &tab, "ag", "ag", "a", failed_on(LIMIT), false).await;

    let moved = onto_a_route(&state);
    assert_eq!(after_route_change(&state, "ag", &moved, false), 0, "no relaunch was asked for");
    assert_eq!(left_on(&state, &runs).as_deref(), Some(LIMIT));
    assert_eq!(after_route_change(&state, "ag", &moved, true), 1, "it is relaunched on the route");

    let block = stopped_pane(&state, &tab, "ag", "a", LIMIT).await;
    let same = route_switch::Moved { from: moved.to.clone(), to: moved.to.clone().map(|c| launch::Choice { model: "another".into(), ..c }) };
    assert_eq!(after_route_change(&state, "ag", &same, false), 0);
    assert_eq!(left_on(&state, &block).as_deref(), Some(LIMIT));
    cleanup(&[&runs]);
}

/// No sign-in is needed on a route, and leaving one says nothing of it. A failure that is no account's stays either way.
#[tokio::test]
async fn an_agent_whose_launch_waits_for_a_sign_in_waits_no_longer_on_a_model_route() {
    let state = test_state();
    accounts_and_agent(&state);
    let tab = new_tab(&state).await;
    let mut blocks = Vec::new();
    for code in [None, Some(LIMIT), Some("unknown")] {
        let block = pane(&state, &tab, "ag", "ag", "a", code.and_then(failed_on), false).await;
        blockcontroller::delete_controller(&block);
        mark_launch_blocked(&state, &block, json!({}));
        blocks.push(block);
    }

    let onto = onto_a_route(&state);
    let off = route_switch::Moved { from: onto.to.clone(), to: None };
    assert_eq!(after_route_change(&state, "ag", &off, false), 1, "the one that is out of quota");
    assert_eq!(left_on(&state, &blocks[1]), None);
    assert!(blocks.iter().all(|b| marked(&state, b)), "its own sign-in is still needed");
    assert_eq!(after_route_change(&state, "ag", &onto, false), 3);
    assert!(!blocks.iter().any(|b| marked(&state, b)));
    assert_eq!(left_on(&state, &blocks[2]).as_deref(), Some("unknown"), "a crash");
}
