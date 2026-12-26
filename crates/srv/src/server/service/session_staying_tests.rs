// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! "Keep running after all windows are closed": the host says so with `CloseWindow`'s second argument. The last
//! main window's agents then go on without it, the session record names them, and the next window puts them back
//! (`docs/specs/SPEC_CLOSING_PARKS_AGENTS_SHUTDOWN_IS_EXPLICIT_2026_10_30.md` §3: closing never ends an agent).

use serde_json::json;

use super::*;
use crate::backend::agent_state::test_support::register_stub;
use crate::backend::blockcontroller::{self, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING};
use crate::persist_subscriber::parked::PARKED_META_KEY;
use crate::sagas::park_agents_tests::{in_tab, seed_agent_block, set_always_available};
use super::tests::{add_user_pane, block_ids, close, closed_ids, fresh_state, open_tray_window, open_window, rpc};

/// The close a host sends when it stays running after its windows (`true`), or ends with them.
async fn host_close(state: &AppState, window_id: &str, stays_running: bool) {
    let ret = rpc(state, "CloseWindow", vec![json!(window_id), json!(stays_running)]).await;
    assert!(ret.success, "CloseWindow failed: {:?}", ret.error);
}

/// The only main window, with a running agent in its tab, beside a terminal when `with_terminal`.
struct OneWindow {
    state: AppState,
    main: crate::backend::obj::Window,
    tab: String,
    agent: String,
}

async fn last_window_with_an_agent(id: &str, with_terminal: bool) -> OneWindow {
    let state = fresh_state().await;
    set_always_available(&state, true);
    let main = open_window(&state, "main", false).await;
    let ws = state.mstore.get::<Workspace>(&main.workspaceid).unwrap().unwrap();
    let tab = ws.tabids[0].clone();
    if with_terminal {
        add_user_pane(&state, &main.workspaceid, "term").await;
    }
    let agent = seed_agent_block(&state, &tab, id).await;
    if !with_terminal {
        for block_id in block_ids(&state, &main.workspaceid).into_iter().filter(|b| *b != agent) {
            let cmd = agentmux_common::ipc::Command::DeleteBlock { tab_id: tab.clone(), block_id };
            crate::sagas::park_agents_tests::dispatch_apply(&state, cmd).await;
        }
    }
    register_stub(&agent, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, false);
    OneWindow { state, main, tab, agent }
}

/// A floating pane beside the windows: labelled and marked as the tear-off leaves it.
async fn floating_pane(state: &AppState) -> crate::backend::obj::Window {
    let pane = open_window(state, "floating-1", false).await;
    crate::server::service::pin::mark_floating_window(state, &pane.workspaceid).await;
    add_user_pane(state, &pane.workspaceid, "term").await;
    pane
}

fn parked(state: &AppState, block_id: &str) -> bool {
    let block = state.mstore.get::<Block>(block_id).unwrap().unwrap();
    crate::backend::obj::meta_get_bool(&block.meta, PARKED_META_KEY, false)
}

fn assert_back(t: &OneWindow, next: &crate::backend::obj::Window, in_tab_now: Option<String>) {
    assert_eq!(next.workspaceid, t.main.workspaceid, "the next window shows the one that closed");
    assert_eq!(in_tab_now.as_deref(), Some(t.tab.as_str()), "its agent is back in its tab");
    assert!(!parked(&t.state, &t.agent), "no longer parked");
    assert!(blockcontroller::get_controller(&t.agent).is_some(), "and still the same process");
}

#[tokio::test]
async fn a_host_that_stays_running_keeps_the_last_windows_agents_going() {
    for with_terminal in [true, false] {
        let t = last_window_with_an_agent(&format!("ag-stays-{with_terminal}"), with_terminal).await;
        let state = &t.state;

        host_close(state, &t.main.oid, true).await;

        assert!(parked(state, &t.agent), "parked ({with_terminal})");
        assert!(blockcontroller::get_controller(&t.agent).is_some(), "its process is not stopped ({with_terminal})");
        assert!(closed_ids(state).is_empty(), "the window is the session's, not a closed one ({with_terminal})");

        let workspaces = state.mstore.get_all::<Workspace>().unwrap().len();
        let next = open_tray_window(state, "window-tray", false).await;
        assert_back(&t, &next, in_tab(state, &t.agent).await);
        assert_eq!(state.mstore.get_all::<Workspace>().unwrap().len(), workspaces, "no rebuilt copy ({with_terminal})");
    }
}

/// The floating pane's row stays listed, which must not keep the next window from restoring.
#[tokio::test]
async fn with_a_floating_pane_open_the_next_window_still_puts_the_agents_back() {
    let t = last_window_with_an_agent("ag-float", true).await;
    let state = &t.state;
    floating_pane(state).await;

    host_close(state, &t.main.oid, true).await;
    assert!(parked(state, &t.agent));
    assert!(blockcontroller::get_controller(&t.agent).is_some());

    let next = open_tray_window(state, "window-tray", false).await;
    assert_back(&t, &next, in_tab(state, &t.agent).await);
}

/// What AgentMux does when it ends with its windows, or can't tell: the session's agents stop with it.
#[tokio::test]
async fn a_host_that_ends_with_its_windows_parks_nothing() {
    for says_so in [true, false] {
        for floats in [true, false] {
            let t = last_window_with_an_agent(&format!("ag-ends-{says_so}-{floats}"), true).await;
            let state = &t.state;
            if floats {
                floating_pane(state).await;
            }
            if says_so {
                host_close(state, &t.main.oid, false).await;
            } else {
                close(state, &t.main.oid).await;
            }
            assert_eq!(in_tab(state, &t.agent).await.as_deref(), Some(t.tab.as_str()), "({says_so}, {floats})");
            assert!(!parked(state, &t.agent), "({says_so}, {floats})");
        }
    }
}

#[tokio::test]
async fn with_always_available_off_a_host_that_stays_running_parks_nothing() {
    let t = last_window_with_an_agent("ag-stays-off", true).await;
    set_always_available(&t.state, false);

    host_close(&t.state, &t.main.oid, true).await;

    assert_eq!(in_tab(&t.state, &t.agent).await.as_deref(), Some(t.tab.as_str()));
    assert!(!parked(&t.state, &t.agent));
}

/// The pane floating on after the main window closed is closed last: AgentMux is still running, so it is a closed
/// window like any other and its agent goes on.
#[tokio::test]
async fn a_floating_pane_closed_last_while_agentmux_stays_running_keeps_its_agent_going() {
    let t = last_window_with_an_agent("ag-under", true).await;
    let state = &t.state;
    let pane = floating_pane(state).await;
    let pane_tab = state.mstore.get::<Workspace>(&pane.workspaceid).unwrap().unwrap().tabids[0].clone();
    let floated = seed_agent_block(state, &pane_tab, "ag-floated").await;
    register_stub(&floated, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, false);

    host_close(state, &t.main.oid, true).await;
    host_close(state, &pane.oid, true).await;

    assert_eq!(closed_ids(state), vec![pane.workspaceid.clone()]);
    assert!(parked(state, &floated));
    assert!(blockcontroller::get_controller(&floated).is_some());
    let next = open_tray_window(state, "window-tray", false).await;
    assert_back(&t, &next, in_tab(state, &t.agent).await);
}
