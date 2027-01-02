// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A floating pane's window row that outlives its pane, as a slow srv leaves one when a close doesn't finish: what
//! the close, the session record and the next start make of it.

use std::time::Duration;

use serde_json::{json, Value};

use super::session_closed::closed_entries;
use super::session_restore::handle_save_session_snapshot;
use super::session_windows::{settle_floating_windows, snapshot_session};
use super::user_workspace::{adopt_current, prepare_at_startup, save_now, Saved};
use super::window::handle_window_service;
use super::window_create::handle_create_window;
use crate::backend::obj::{Block, Client, Tab, Window, Workspace};
use crate::backend::service::WebCallType;
use crate::server::tests::test_state;
use crate::server::AppState;

fn call(method: &str, args: Vec<Value>) -> WebCallType {
    WebCallType { service: "window".to_string(), method: method.to_string(), uicontext: None, args }
}

async fn close(state: &AppState, window_id: &str) {
    let ret = handle_window_service(state, &call("CloseWindow", vec![json!(window_id)])).await;
    assert!(ret.success, "CloseWindow failed: {:?}", ret.error);
}

fn client(state: &AppState) -> Client {
    state.mstore.get_all::<Client>().unwrap().into_iter().next().unwrap()
}

fn list_windows(state: &AppState, ids: &[&str]) {
    let mut client = client(state);
    client.windowids = ids.iter().map(|id| id.to_string()).collect();
    state.mstore.update(&mut client).unwrap();
}

/// Takes every pane off every tab of `workspace_id`.
fn clear_panes(state: &AppState, workspace_id: &str) {
    let ws = state.mstore.get::<Workspace>(workspace_id).unwrap().unwrap();
    for tab_id in ws.pinnedtabids.iter().chain(ws.tabids.iter()) {
        let mut tab = state.mstore.get::<Tab>(tab_id).unwrap().unwrap();
        tab.blockids.clear();
        state.mstore.update(&mut tab).unwrap();
    }
}

/// Makes the pane of `workspace_id`'s first tab a `view`.
fn set_view(state: &AppState, workspace_id: &str, view: &str) {
    let ws = state.mstore.get::<Workspace>(workspace_id).unwrap().unwrap();
    let tab = state.mstore.get::<Tab>(&ws.tabids[0]).unwrap().unwrap();
    let mut block = state.mstore.get::<Block>(&tab.blockids[0]).unwrap().unwrap();
    block.meta.insert("view".to_string(), json!(view));
    state.mstore.update(&mut block).unwrap();
}

/// A window made through the service, with one pane in a tab called `name`.
async fn window(state: &AppState, name: &str) -> Window {
    labelled_window(state, name, name).await
}

/// The same, for a window the host labels `label`.
async fn labelled_window(state: &AppState, name: &str, label: &str) -> Window {
    let ret = handle_create_window(state, &call("CreateWindow", vec![Value::Null, json!(""), json!(label)])).await;
    assert!(ret.success, "CreateWindow failed: {:?}", ret.error);
    let win: Window = serde_json::from_value(ret.data.unwrap()).unwrap();
    let ws = state.mstore.get::<Workspace>(&win.workspaceid).unwrap().unwrap();
    let mut tab = state.mstore.get::<Tab>(&ws.tabids[0]).unwrap().unwrap();
    tab.name = name.to_string();
    tab.blockids.clear();
    state.mstore.update(&mut tab).unwrap();
    let meta = serde_json::from_value(json!({ "view": "term" })).unwrap();
    crate::backend::wcore::block::create_block(&state.mstore, &tab.oid, meta).unwrap();
    win
}

/// A floating pane's window as a pooled one ends up: labelled `floating-…`, its row saying a full window, and its
/// workspace marked by the tear-off.
async fn floating(state: &AppState, name: &str) -> Window {
    let win = labelled_window(state, name, &format!("floating-{name}")).await;
    super::pin::mark_floating_window(state, &win.workspaceid).await;
    let mut row = state.mstore.get::<Window>(&win.oid).unwrap().unwrap();
    row.kind = Some("full_instance".to_string());
    state.mstore.update(&mut row).unwrap();
    row
}

fn record_tab_name(state: &AppState) -> Option<String> {
    client(state).meta.get("session:last_topology")?["tabs"][0]["name"].as_str().map(str::to_string)
}

/// The host waits 2 s for `CloseWindow`; its hanging up drops the request's future.
#[tokio::test]
async fn a_close_finishes_after_the_caller_has_hung_up() {
    let state = test_state();
    let win = window(&state, "going").await;
    let busy = state.srv_state.lock().await;
    let request = call("CloseWindow", vec![json!(win.oid)]);
    let reply = tokio::time::timeout(Duration::from_millis(50), handle_window_service(&state, &request)).await;
    assert!(reply.is_err(), "precondition: the caller gave up before srv could answer");
    drop(busy);
    for _ in 0..200 {
        if state.mstore.get::<Window>(&win.oid).unwrap().is_none() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the window's row is still there: the close was dropped with the request");
}

/// The main window closes while a floating pane's row is still listed, and then that row's close arrives.
#[tokio::test]
async fn a_floating_panes_close_never_becomes_the_session() {
    let state = test_state();
    let bootstrap = client(&state).windowids[0].clone();
    close(&state, &bootstrap).await;
    let main = window(&state, "real").await;
    let pane = floating(&state, "floating").await;

    close(&state, &main.oid).await;
    assert_eq!(record_tab_name(&state).as_deref(), Some("real"), "the last main window is the session");
    close(&state, &pane.oid).await;
    assert_eq!(record_tab_name(&state).as_deref(), Some("real"), "a floating pane does not replace it");
}

/// No slow machine needed: a pane floats, the person closes the main window with its X, and AgentMux ends. The next
/// start shows the main window's panes, whether or not the floating window's close reached srv.
#[tokio::test]
async fn closing_the_main_window_while_a_pane_floats_keeps_the_main_windows_panes() {
    for floating_close_arrives in [true, false] {
        let state = test_state();
        let bootstrap = client(&state).windowids[0].clone();
        close(&state, &bootstrap).await;
        let main = labelled_window(&state, "real", "main").await;
        // The default panes with no agent chosen: nothing `keep_workspace` keeps, so only the record brings them back.
        set_view(&state, &main.workspaceid, "sysinfo");
        let pane = floating(&state, "floated").await;

        close(&state, &main.oid).await;
        if floating_close_arrives {
            close(&state, &pane.oid).await;
        }

        settle_floating_windows(&state.mstore);
        assert!(client(&state).windowids.is_empty(), "the next start restores the session ({floating_close_arrives})");
        assert_eq!(record_tab_name(&state).as_deref(), Some("real"), "which is the main window ({floating_close_arrives})");
    }
}

/// The close that saves the session treats the window as the session's: it is not listed as a closed window too.
#[tokio::test]
async fn the_last_main_window_is_not_also_a_closed_window_while_a_pane_floats() {
    let state = test_state();
    let bootstrap = client(&state).windowids[0].clone();
    close(&state, &bootstrap).await;
    let first = window(&state, "first").await;
    let second = window(&state, "second").await;
    floating(&state, "floating").await;
    let listed = |ws: &str| closed_entries(&state.mstore).iter().any(|e| e["workspaceid"] == json!(ws));

    // With another main window still open, this one is worth keeping and is listed as closed.
    close(&state, &first.oid).await;
    assert!(listed(&first.workspaceid), "precondition: these contents are worth keeping");

    close(&state, &second.oid).await;
    assert_eq!(record_tab_name(&state).as_deref(), Some("second"), "the last main window is the session");
    assert!(!listed(&second.workspaceid), "and not a closed window as well");
}

/// A floating pane left as the very last window: its close lists nothing, though it saves no session either.
#[tokio::test]
async fn a_floating_pane_closed_last_is_not_listed_as_a_closed_window() {
    let state = test_state();
    let bootstrap = client(&state).windowids[0].clone();
    close(&state, &bootstrap).await;
    let pane = floating(&state, "floating").await;

    close(&state, &pane.oid).await;
    assert!(!closed_entries(&state.mstore).iter().any(|e| e["workspaceid"] == json!(pane.workspaceid)));
}

#[tokio::test]
async fn a_cold_start_never_gives_a_floating_row_the_first_window() {
    let state = test_state();
    let main = window(&state, "real").await;
    let pane = floating(&state, "floating").await;

    // Beside a main window it goes after it, and stays: it may have been open when AgentMux stopped.
    list_windows(&state, &[&pane.oid, &main.oid]);
    settle_floating_windows(&state.mstore);
    assert_eq!(client(&state).windowids, vec![main.oid.clone(), pane.oid.clone()]);

    // Alone, with something to bring back, it is forgotten and its pane is kept.
    list_windows(&state, &[&pane.oid]);
    settle_floating_windows(&state.mstore);
    assert!(client(&state).windowids.is_empty(), "the first window restores the session");
    assert!(state.mstore.get::<Window>(&pane.oid).unwrap().is_none());
    assert!(state.mstore.get::<Workspace>(&pane.workspaceid).unwrap().is_some());
}

#[tokio::test]
async fn a_cold_start_forgets_an_empty_floating_row() {
    let state = test_state();
    let main = window(&state, "real").await;
    let pane = floating(&state, "floating").await;
    clear_panes(&state, &pane.workspaceid);
    // A row that lost its label and kind is still known by the tear-off's mark.
    let mut row = state.mstore.get::<Window>(&pane.oid).unwrap().unwrap();
    row.meta.remove("host:label");
    row.kind = None;
    state.mstore.update(&mut row).unwrap();
    list_windows(&state, &[&main.oid, &pane.oid]);

    settle_floating_windows(&state.mstore);
    assert_eq!(client(&state).windowids, vec![main.oid.clone()]);
    assert!(state.mstore.get::<Workspace>(&pane.workspaceid).unwrap().is_none());
}

#[tokio::test]
async fn a_cold_start_keeps_a_floating_row_when_there_is_nothing_else_to_show() {
    let state = test_state();
    let pane = floating(&state, "floating").await;
    for ws in state.mstore.get_all::<Workspace>().unwrap() {
        if ws.oid != pane.workspaceid {
            clear_panes(&state, &ws.oid);
        }
    }
    list_windows(&state, &[&pane.oid]);

    settle_floating_windows(&state.mstore);
    assert_eq!(client(&state).windowids, vec![pane.oid.clone()]);
}

/// The panes of `workspace_id`, by view.
fn views_of(state: &AppState, workspace_id: &str) -> Vec<String> {
    let ws = state.mstore.get::<Workspace>(workspace_id).unwrap().unwrap();
    ws.pinnedtabids
        .iter()
        .chain(ws.tabids.iter())
        .filter_map(|id| state.mstore.get::<Tab>(id).unwrap())
        .flat_map(|tab| tab.blockids)
        .filter_map(|id| state.mstore.get::<Block>(&id).unwrap())
        .filter_map(|block| block.meta.get("view").and_then(|v| v.as_str()).map(str::to_string))
        .collect()
}

/// srv can outlive the main window's close by some seconds while a pane floats, and the workspace saver is due a second
/// after that close; an OS shutdown flushes too. Neither makes the floating pane the session: the next start brings the
/// main window's panes back, whether they were the default ones (deleted at the close) or not (kept).
#[tokio::test]
async fn a_save_with_only_a_floating_pane_left_keeps_the_main_windows_panes() {
    for (view, by_flush) in [("sysinfo", false), ("files", false), ("sysinfo", true), ("files", true)] {
        let state = test_state();
        let decided = prepare_at_startup(&state.mstore, None);
        adopt_current(&state.mstore, decided);
        let bootstrap = client(&state).windowids[0].clone();
        close(&state, &bootstrap).await;
        let main = labelled_window(&state, "real", "main").await;
        set_view(&state, &main.workspaceid, view);
        floating(&state, "floated").await;

        close(&state, &main.oid).await;
        // A later record has a later time, which a start prefers.
        tokio::time::sleep(Duration::from_millis(5)).await;
        if by_flush {
            let flushed = handle_save_session_snapshot(&state, &call("SaveSessionSnapshot", vec![])).await;
            assert!(flushed.success, "nothing to save is not a failure: {:?}", flushed.error);
        } else {
            assert_eq!(save_now(&state.mstore), Saved::NoWindow, "done, not retried ({view})");
        }

        settle_floating_windows(&state.mstore);
        let cold_start = call("CreateWindow", vec![Value::Null, json!(""), json!("main"), json!(true)]);
        let ret = handle_create_window(&state, &cold_start).await;
        let back: Window = serde_json::from_value(ret.data.unwrap()).unwrap();
        assert_eq!(views_of(&state, &back.workspaceid), [view], "flush: {by_flush}");
    }
}

#[tokio::test]
async fn a_floating_pane_beside_a_main_window_is_saved_as_before() {
    let state = test_state();
    let bootstrap = client(&state).windowids[0].clone();
    close(&state, &bootstrap).await;
    window(&state, "real").await;
    floating(&state, "floated").await;

    let record = snapshot_session(&state.mstore, false).expect("a main window is a session");
    assert_eq!(record["windows"].as_array().unwrap().len(), 2);
}

/// Closing keeps the pane; it must not go on counting against the floating panes of the agent that opened it.
#[tokio::test]
async fn a_closed_floating_pane_no_longer_counts_as_a_floater() {
    let state = test_state();
    window(&state, "real").await;
    let pane = floating(&state, "floated").await;
    set_view(&state, &pane.workspaceid, "editor");
    let block = super::window_close::store_block_ids(&state.mstore, &pane.workspaceid).remove(0);
    let agent = format!("uid-{}", uuid::Uuid::new_v4());
    crate::server::pane_openers::record_floating(&block, &agent, false, None);
    assert_eq!(crate::server::pane_openers::floaters_of(&agent), vec![block.clone()], "precondition");

    close(&state, &pane.oid).await;

    assert!(state.mstore.get::<Block>(&block).unwrap().is_some(), "precondition: the pane is kept");
    assert!(crate::server::pane_openers::floaters_of(&agent).is_empty());
    assert!(crate::server::pane_openers::opened_by(&block, &agent), "still the agent's pane");
    crate::server::pane_openers::forget(&block);
}

/// A floating pane open when AgentMux stopped, its window still listed beside the main one: the next start leaves it
/// counted as floating. One whose window the start forgot, for the main window to restore the session, is not.
#[tokio::test]
async fn a_floating_pane_open_at_quit_is_still_floating_after_the_restart() {
    for main_window_listed in [true, false] {
        let state = test_state();
        let bootstrap = client(&state).windowids[0].clone();
        close(&state, &bootstrap).await;
        let main = window(&state, "real").await;
        let pane = floating(&state, "floated").await;
        let block = super::window_close::store_block_ids(&state.mstore, &pane.workspaceid).remove(0);
        if !main_window_listed {
            list_windows(&state, &[&pane.oid]);
            state.mstore.delete::<Window>(&main.oid).unwrap();
        }
        let agent = format!("uid-{}", uuid::Uuid::new_v4());
        let file = json!({ "panes": { block.clone(): { "agent": agent.clone(), "floating": true } } });

        settle_floating_windows(&state.mstore);
        crate::server::pane_openers::restore_from(&state, file.to_string().as_bytes());

        let counted = crate::server::pane_openers::floaters_of(&agent).contains(&block);
        assert_eq!(counted, main_window_listed, "main window listed: {main_window_listed}");
        crate::server::pane_openers::forget(&block);
    }
}

/// After a crash a floating pane comes back as an ordinary window on the same contents, and the old floating row is
/// closed once that window is up. The pane floats no more. A floating window that replaces one still does.
#[tokio::test]
async fn a_floating_pane_back_as_an_ordinary_window_after_a_crash_no_longer_counts() {
    for (label, still_counts) in [("window-back", false), ("floating-back", true)] {
        let state = test_state();
        window(&state, "real").await;
        let pane = floating(&state, "floated").await;
        let block = super::window_close::store_block_ids(&state.mstore, &pane.workspaceid).remove(0);
        let agent = format!("uid-{}", uuid::Uuid::new_v4());
        crate::server::pane_openers::record_floating(&block, &agent, false, None);
        let request = call("CreateWindow", vec![Value::Null, json!(pane.workspaceid), json!(label)]);
        let ret = handle_create_window(&state, &request).await;
        let back: Window = serde_json::from_value(ret.data.unwrap()).unwrap();
        assert_eq!(back.workspaceid, pane.workspaceid, "precondition: the same contents ({label})");

        close(&state, &pane.oid).await;

        let counted = crate::server::pane_openers::floaters_of(&agent).contains(&block);
        assert_eq!(counted, still_counts, "{label}");
        crate::server::pane_openers::forget(&block);
    }
}

/// A workspace switch closes the other windows its own way (`detach_window`), a floating pane's among them.
#[tokio::test]
async fn a_floating_pane_closed_by_a_workspace_switch_no_longer_counts() {
    let state = test_state();
    window(&state, "real").await;
    let pane = floating(&state, "floated").await;
    let block = super::window_close::store_block_ids(&state.mstore, &pane.workspaceid).remove(0);
    let agent = format!("uid-{}", uuid::Uuid::new_v4());
    crate::server::pane_openers::record_floating(&block, &agent, false, None);
    assert_eq!(crate::server::pane_openers::floaters_of(&agent), vec![block.clone()], "precondition");

    let left = super::window_close::detach_window(&state, &pane.oid).await.expect("the switch closes it");

    assert_eq!(left, Some(pane.workspaceid.clone()), "precondition: its contents are left to keep");
    assert!(crate::server::pane_openers::floaters_of(&agent).is_empty());
    assert!(crate::server::pane_openers::opened_by(&block, &agent), "still the agent's pane");
    crate::server::pane_openers::forget(&block);
}
