// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A floating pane's window row that outlives its pane, as a slow srv leaves one when a close doesn't finish: what
//! the close, the session record and the next start make of it.

use std::time::Duration;

use serde_json::{json, Value};

use super::session_windows::settle_floating_windows;
use super::window::handle_window_service;
use super::window_create::handle_create_window;
use crate::backend::obj::{Client, Tab, Window, Workspace};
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

/// A window made through the service, with one pane in a tab called `name`.
async fn window(state: &AppState, name: &str) -> Window {
    let ret = handle_create_window(state, &call("CreateWindow", vec![Value::Null, json!("")])).await;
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

/// The same, marked as the tear-off marks a floating pane's window.
async fn floating(state: &AppState, name: &str) -> Window {
    let win = window(state, name).await;
    super::pin::mark_floating_window(state, &win.workspaceid).await;
    win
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

#[tokio::test]
async fn a_cold_start_never_gives_a_floating_row_the_first_window() {
    let state = test_state();
    let main = window(&state, "real").await;
    let pane = floating(&state, "floating").await;

    // Beside a main window it goes after it, and stays: it may have been open when AgentMux stopped.
    list_windows(&state, &[&pane.oid, &main.oid]);
    settle_floating_windows(&state.mstore);
    assert_eq!(client(&state).windowids, vec![main.oid.clone(), pane.oid.clone()]);

    // Alone, with the real window to bring back, it is forgotten and its pane is kept.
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
