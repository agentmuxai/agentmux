// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Closed windows (SPEC_WORKSPACES_2026_10_23.md §2, §5): a window's close
//! keeps it in the workspace as closed, the record says which windows are
//! open and which closed, a cold start keeps the closed ones closed, and only
//! the panel's delete removes one.

use agentmux_common::ipc::{Command, Event};
use serde_json::json;

use super::*;
use crate::backend::obj::{Block, Tab};
use crate::server::service::reducer_helpers::dispatch_to_reducer;
use crate::server::service::session_restore::{handle_save_session_snapshot, load_last_session_snapshot};
use crate::server::service::session_windows::{set_client_meta, windows_of};
use crate::server::service::user_workspace;
use crate::server::service::window::handle_window_service;
use crate::server::tests::test_state;

fn call(method: &str, args: Vec<Value>) -> WebCallType {
    WebCallType { service: "window".into(), method: method.into(), uicontext: None, args }
}

pub(super) async fn rpc(state: &AppState, method: &str, args: Vec<Value>) -> WebReturnType {
    handle_window_service(state, &call(method, args)).await
}

/// A window as the frontend opens one: `CreateWindow`, seeded with the
/// default layout. `cold_start` is the launch's own call, which may restore.
pub(super) async fn open_window(state: &AppState, label: &str, cold_start: bool) -> Window {
    let ret = rpc(state, "CreateWindow", vec![Value::Null, json!(""), json!(label), json!(cold_start)]).await;
    assert!(ret.success, "CreateWindow failed: {:?}", ret.error);
    serde_json::from_value(ret.data.unwrap()).unwrap()
}

/// A window the tray opens: it asks to restore; `another_opening` when the
/// host has another window still opening beside it.
pub(super) async fn open_tray_window(state: &AppState, label: &str, another_opening: bool) -> Window {
    let args = vec![Value::Null, json!(""), json!(label), json!(true), Value::Null, Value::Null, Value::Null, json!(another_opening)];
    let ret = rpc(state, "CreateWindow", args).await;
    assert!(ret.success, "CreateWindow failed: {:?}", ret.error);
    serde_json::from_value(ret.data.unwrap()).unwrap()
}

/// A pane of the user's, so the window holds something to keep.
pub(super) async fn add_user_pane(state: &AppState, ws_id: &str, view: &str) -> String {
    let ws = state.mstore.get::<Workspace>(ws_id).unwrap().unwrap();
    let tab_id = ws.tabids.iter().chain(ws.pinnedtabids.iter()).next().unwrap().clone();
    let events = dispatch_to_reducer(state, Command::CreateBlock { tab_id, meta: json!({ "view": view }) }).await;
    for ev in &events {
        crate::persist_subscriber::apply_event_to_mstore(ev, &state.mstore).unwrap();
    }
    events
        .iter()
        .find_map(|e| match e {
            Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
            _ => None,
        })
        .unwrap()
}

pub(super) async fn close(state: &AppState, window_id: &str) {
    let ret = rpc(state, "CloseWindow", vec![json!(window_id)]).await;
    assert!(ret.success, "CloseWindow failed: {:?}", ret.error);
}

/// `test_state()` opens a bootstrap window: close it, and forget the record
/// that close saved, so the test's own windows are the session. Default
/// Workspace is open, as srv's start leaves it.
pub(super) async fn fresh_state() -> AppState {
    let state = test_state();
    let decided = user_workspace::prepare_at_startup(&state.mstore, None);
    user_workspace::adopt_current(&state.mstore, decided);
    let ids = client(&state.mstore).unwrap().windowids;
    for id in ids {
        close(&state, &id).await;
    }
    crate::server::service::session_restore::clear_last_session_snapshot(&state.mstore);
    state
}

pub(super) fn block_ids(state: &AppState, ws_id: &str) -> Vec<String> {
    let ws = state.mstore.get::<Workspace>(ws_id).unwrap().unwrap();
    ws.pinnedtabids
        .iter()
        .chain(ws.tabids.iter())
        .filter_map(|t| state.mstore.get::<Tab>(t).unwrap())
        .flat_map(|t| t.blockids)
        .collect()
}

fn views(state: &AppState, ws_id: &str) -> Vec<String> {
    block_ids(state, ws_id)
        .iter()
        .filter_map(|b| state.mstore.get::<Block>(b).unwrap())
        .filter_map(|b| b.meta.get("view").and_then(|v| v.as_str()).map(str::to_string))
        .collect()
}

pub(super) fn closed_ids(state: &AppState) -> Vec<String> {
    entries(&state.mstore).iter().filter_map(|e| workspace_of(e).map(str::to_string)).collect()
}

fn exists(state: &AppState, ws_id: &str) -> bool {
    state.mstore.get::<Workspace>(ws_id).unwrap().is_some()
}

/// The open workspace's saved record.
fn saved_record(state: &AppState) -> Value {
    let id = user_workspace::current_id(&state.mstore).unwrap();
    let row = state.mstore.user_workspace_get(&id).unwrap().unwrap();
    serde_json::from_str(&row.record.expect("the workspace was saved")).unwrap()
}

/// `(workspaceid, state)` of each window in the saved record.
fn record_states(state: &AppState) -> Vec<(String, String)> {
    windows_of(&saved_record(state))
        .iter()
        .map(|w| (w["workspaceid"].as_str().unwrap_or("").to_string(), w["state"].as_str().unwrap_or("").to_string()))
        .collect()
}

#[tokio::test]
async fn closing_one_of_two_windows_keeps_it_as_a_closed_window() {
    let state = fresh_state().await;
    let main = open_window(&state, "main", false).await;
    let other = open_window(&state, "window-2", false).await;
    add_user_pane(&state, &other.workspaceid, "term").await;
    let mut row = state.mstore.get::<Window>(&other.oid).unwrap().unwrap();
    row.meta.insert("window:displayname".into(), json!("Ops"));
    state.mstore.update(&mut row).unwrap();
    let before = block_ids(&state, &other.workspaceid);

    close(&state, &other.oid).await;

    assert!(exists(&state, &other.workspaceid), "its contents are kept");
    assert_eq!(block_ids(&state, &other.workspaceid), before, "with every pane, under the same ids");
    assert_eq!(closed_ids(&state), vec![other.workspaceid.clone()]);
    assert!(load_last_session_snapshot(&state.mstore).is_none(), "the session hasn't ended");
    let listed = rpc(&state, "ListClosedWindows", vec![]).await.data.unwrap();
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["workspaceid"], json!(other.workspaceid));
    assert_eq!(listed[0]["name"], "Ops");
    assert!(listed[0]["closed_at_ms"].as_i64().unwrap() > 0);
    assert!(exists(&state, &main.workspaceid));
}

/// A quit saved the session (a main window and a second one), the main window's
/// close reached srv and the other windows' did not, one of them a subwindow of the main window. The
/// restart's first window must restore the session, not take the leftover subwindow as its own.
#[tokio::test]
async fn a_restart_after_a_quit_with_a_subwindow_restores_every_window() {
    let state = fresh_state().await;
    let main = open_window(&state, "main", false).await;
    add_user_pane(&state, &main.workspaceid, "term").await;
    let second = open_window(&state, "window-2", false).await;
    add_user_pane(&state, &second.workspaceid, "memory").await;
    let sub = open_window(&state, "window-3", false).await;
    add_user_pane(&state, &sub.workspaceid, "sysinfo").await;
    let mut row = state.mstore.get::<Window>(&sub.oid).unwrap().unwrap();
    row.kind = Some("subwindow".into());
    row.parent_window_id = Some(main.oid.clone());
    state.mstore.update(&mut row).unwrap();

    // The quit: the whole session first, then the main window's close; the rest never reach srv.
    assert!(rpc(&state, "SaveSessionSnapshot", vec![json!(true)]).await.success);
    close(&state, &main.oid).await;
    assert!(exists(&state, &main.workspaceid), "the quit keeps the main window's tabs");

    // The restart.
    assert_eq!(crate::server::service::forget_windows_left_by_quit(&state.mstore), 2);
    assert!(client(&state.mstore).unwrap().windowids.is_empty(), "nothing left stands in for the session");
    let first = open_window(&state, "main", true).await;
    assert_eq!(first.workspaceid, main.workspaceid, "the first window restores the main window's tabs");
    let take = rpc(&state, "TakeRestoredWindows", vec![]).await.data.unwrap();
    assert_eq!(take.as_array().unwrap().len(), 1);
    assert_eq!(take[0]["workspaceid"], json!(second.workspaceid));
}

/// A workspace with tabs that no window shows and no list names is never left unreachable: it is listed
/// as a closed window, once, and one with nothing of the user's in it is not.
#[tokio::test]
async fn a_workspace_with_tabs_and_no_window_is_listed_as_a_closed_window() {
    let state = fresh_state().await;
    let main = open_window(&state, "main", false).await;
    add_user_pane(&state, &main.workspaceid, "term").await;
    let lost = open_window(&state, "window-2", false).await;
    add_user_pane(&state, &lost.workspaceid, "memory").await;
    let empty = open_window(&state, "window-3", false).await;
    let switched = open_window(&state, "window-4", false).await;
    add_user_pane(&state, &switched.workspaceid, "sysinfo").await;
    // Another saved user workspace's record names the contents a switch left behind.
    let other_record = json!({ "windows": [{ "workspaceid": switched.workspaceid, "state": "open" }] }).to_string();
    state
        .mstore
        .user_workspace_insert(&crate::backend::storage::user_workspaces::UserWorkspaceRow {
            id: "other-user-workspace".into(),
            name: "Other".into(),
            record: Some(other_record),
            ..Default::default()
        })
        .unwrap();
    // Their windows' rows are gone, as a quit that lost them leaves it.
    let mut client_row = client(&state.mstore).unwrap();
    client_row.windowids.retain(|id| *id == main.oid);
    state.mstore.update(&mut client_row).unwrap();
    state.mstore.delete::<Window>(&lost.oid).unwrap();
    state.mstore.delete::<Window>(&empty.oid).unwrap();
    state.mstore.delete::<Window>(&switched.oid).unwrap();

    assert_eq!(list_orphaned(&state.mstore, ""), 1);

    assert_eq!(
        closed_ids(&state),
        vec![lost.workspaceid.clone()],
        "the open window's, the untouched default layout's and another user workspace's are not listed"
    );
    let listed = rpc(&state, "ListClosedWindows", vec![]).await.data.unwrap();
    assert_eq!(listed[0]["workspaceid"], json!(lost.workspaceid));
    assert_eq!(list_orphaned(&state.mstore, ""), 0, "listed once");
    assert!(exists(&state, &lost.workspaceid));
    // A workspace the restore is about to show is not listed.
    forget(&state.mstore, &lost.workspaceid);
    assert_eq!(list_orphaned(&state.mstore, &lost.workspaceid), 0);
}

#[tokio::test]
async fn the_record_says_which_windows_are_open_and_which_closed() {
    let state = fresh_state().await;
    let main = open_window(&state, "main", false).await;
    let other = open_window(&state, "window-2", false).await;
    add_user_pane(&state, &other.workspaceid, "term").await;
    close(&state, &other.oid).await;

    assert_eq!(user_workspace::save_now(&state.mstore), user_workspace::Saved::Written);

    assert_eq!(
        record_states(&state),
        vec![(main.workspaceid.clone(), "open".to_string()), (other.workspaceid.clone(), "closed".to_string())]
    );
    let closed = windows_of(&saved_record(&state))[1].clone();
    assert!(closed["closed_at_ms"].as_i64().unwrap() > 0);
    assert!(closed["window"]["width"].is_number(), "where its window was");
    assert!(!closed["tabs"].as_array().unwrap().is_empty(), "and its contents");
    // The session record (which an older build reads) holds the open window only.
    let session = crate::server::service::session_windows::snapshot_session(&state.mstore, false).unwrap();
    assert_eq!(windows_of(&session).len(), 1);
}

#[tokio::test]
async fn with_closed_adds_nothing_twice() {
    let state = test_state();
    let record = json!({ "tabs": [], "windows": [
        { "workspaceid": "a", "tabs": [] },
        { "workspaceid": "b", "tabs": [], "state": "closed" },
    ]});
    let once = with_closed(&state.mstore, record);
    assert_eq!(once["windows"][0]["state"], "open");
    assert_eq!(once["windows"][1]["state"], "closed");
    assert_eq!(with_closed(&state.mstore, once.clone()), once);
}

#[tokio::test]
async fn closing_the_last_window_leaves_it_open_for_the_next_launch() {
    let state = fresh_state().await;
    let win = open_window(&state, "main", false).await;
    add_user_pane(&state, &win.workspaceid, "term").await;
    let before = block_ids(&state, &win.workspaceid);

    close(&state, &win.oid).await;

    assert!(client(&state.mstore).unwrap().windowids.is_empty(), "the window is closed");
    assert!(exists(&state, &win.workspaceid), "its contents are kept");
    assert_eq!(block_ids(&state, &win.workspaceid), before);
    assert!(closed_ids(&state).is_empty(), "closing the last window quits: it isn't a closed window");
    assert_eq!(load_last_session_snapshot(&state.mstore).unwrap()["workspaceid"], json!(win.workspaceid));
    assert_eq!(record_states(&state), vec![(win.workspaceid.clone(), "open".to_string())]);

    let relaunched = open_window(&state, "main", true).await;
    assert_eq!(relaunched.workspaceid, win.workspaceid, "the same contents, not a rebuilt copy");
    assert_eq!(block_ids(&state, &relaunched.workspaceid), before);
    assert_eq!(state.mstore.get_all::<Workspace>().unwrap().len(), 1, "nothing left over");
}

/// "Keep running in the tray" (`app:runinbackground`): the last window closes
/// and srv keeps running with no window. A save meanwhile keeps that window
/// open in the record, and the window the tray opens next (a new window, not
/// "main", which asks to restore because none is open) shows the same
/// contents, not the default panes. A window closed before it stays closed.
#[tokio::test]
async fn the_window_the_tray_opens_after_the_last_close_is_that_window() {
    let state = fresh_state().await;
    let main = open_window(&state, "main", false).await;
    add_user_pane(&state, &main.workspaceid, "term").await;
    let other = open_window(&state, "window-2", false).await;
    add_user_pane(&state, &other.workspaceid, "term").await;
    let before = block_ids(&state, &main.workspaceid);
    close(&state, &other.oid).await;
    close(&state, &main.oid).await;

    assert_eq!(user_workspace::save_now(&state.mstore), user_workspace::Saved::NoWindow);
    assert_eq!(
        record_states(&state),
        vec![(main.workspaceid.clone(), "open".to_string()), (other.workspaceid.clone(), "closed".to_string())],
        "no window is open, and the record still says which is"
    );

    let reopened = open_window(&state, "window-3", true).await;

    assert_eq!(reopened.workspaceid, main.workspaceid, "the same contents, not the default panes");
    assert_eq!(block_ids(&state, &main.workspaceid), before);
    assert_eq!(closed_ids(&state), vec![other.workspaceid.clone()], "the closed one stays closed");
    let others = rpc(&state, "TakeRestoredWindows", vec![]).await.data.unwrap();
    assert!(others.as_array().unwrap().is_empty());
    assert_eq!(state.mstore.get_all::<Workspace>().unwrap().len(), 2, "nothing made beside them");
    user_workspace::save_now(&state.mstore);
    assert_eq!(
        record_states(&state),
        vec![(main.workspaceid.clone(), "open".to_string()), (other.workspaceid.clone(), "closed".to_string())]
    );
}

/// The tray's window can ask before the last window's close has reached srv
/// (the host sends it on its own thread): the restore waits for that close
/// and brings the window back, not the default panes (#5363).
#[tokio::test]
async fn the_tray_window_waits_for_a_close_still_on_its_way() {
    let state = fresh_state().await;
    let main = open_window(&state, "main", false).await;
    add_user_pane(&state, &main.workspaceid, "term").await;
    let before = block_ids(&state, &main.workspaceid);
    let st = state.clone();
    let closing = main.oid.clone();
    let late_close = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        close(&st, &closing).await;
    });

    let reopened = open_window(&state, "window-2", true).await;
    late_close.await.unwrap();

    assert_eq!(reopened.workspaceid, main.workspaceid, "the same contents, not the default panes");
    assert_eq!(block_ids(&state, &main.workspaceid), before);
    assert_eq!(state.mstore.get_all::<Workspace>().unwrap().len(), 1, "nothing made beside it");
}

/// Two windows the tray opens together (a double click) both ask to
/// restore: exactly one gets the closed window back, the other the default
/// panes, without waiting for a close that isn't coming (#5363).
#[tokio::test]
async fn of_two_tray_windows_exactly_one_restores() {
    let state = fresh_state().await;
    let main = open_window(&state, "main", false).await;
    add_user_pane(&state, &main.workspaceid, "term").await;
    close(&state, &main.oid).await;

    let started = std::time::Instant::now();
    let (a, b) = tokio::join!(open_tray_window(&state, "window-2", true), open_tray_window(&state, "window-3", true));
    let restored: Vec<&Window> = [&a, &b].into_iter().filter(|w| w.workspaceid == main.workspaceid).collect();
    assert_eq!(restored.len(), 1, "exactly one brings it back");
    assert_eq!(state.mstore.get_all::<Workspace>().unwrap().len(), 2, "the other got the default panes");
    assert!(started.elapsed() < std::time::Duration::from_secs(2), "without waiting: {:?}", started.elapsed());
}

/// A restored window closed again at once, and the tray clicked before that
/// close reaches srv: with no other window opening, the restore waits for
/// the close, as for any close, and brings the window back (#5363).
#[tokio::test]
async fn a_restored_window_closed_again_at_once_comes_back() {
    let state = fresh_state().await;
    let main = open_window(&state, "main", false).await;
    add_user_pane(&state, &main.workspaceid, "term").await;
    close(&state, &main.oid).await;
    let restored = open_tray_window(&state, "window-2", false).await;
    assert_eq!(restored.workspaceid, main.workspaceid);

    let st = state.clone();
    let closing = restored.oid.clone();
    let late_close = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        close(&st, &closing).await;
    });
    let again = open_tray_window(&state, "window-3", false).await;
    late_close.await.unwrap();

    assert_eq!(again.workspaceid, main.workspaceid, "the same contents, not the default panes");
    assert_eq!(state.mstore.get_all::<Workspace>().unwrap().len(), 1, "nothing made beside it");
}

#[tokio::test]
async fn quit_and_relaunch_reopens_every_window_and_lists_none_closed() {
    let state = fresh_state().await;
    let main = open_window(&state, "main", false).await;
    add_user_pane(&state, &main.workspaceid, "term").await;
    let second = open_window(&state, "window-2", false).await;
    add_user_pane(&state, &second.workspaceid, "sysinfo").await;
    add_user_pane(&state, &second.workspaceid, "term").await;
    let second_blocks = block_ids(&state, &second.workspaceid);

    // The host's quit: save every window, then close them one by one.
    let ret = handle_save_session_snapshot(&state, &call("SaveSessionSnapshot", vec![json!(true)])).await;
    assert!(ret.success, "{:?}", ret.error);
    close(&state, &second.oid).await;
    close(&state, &main.oid).await;
    assert!(exists(&state, &main.workspaceid) && exists(&state, &second.workspaceid));
    assert!(closed_ids(&state).is_empty(), "a quit's closes don't close windows in the workspace");

    let relaunched = open_window(&state, "main", true).await;
    assert_eq!(relaunched.workspaceid, main.workspaceid);
    let others = rpc(&state, "TakeRestoredWindows", vec![]).await.data.unwrap();
    assert_eq!(others.as_array().unwrap().len(), 1);
    assert_eq!(others[0]["workspaceid"], json!(second.workspaceid));
    assert_eq!(block_ids(&state, &second.workspaceid), second_blocks);
    assert_eq!(state.mstore.get_all::<Workspace>().unwrap().len(), 2, "no rebuilt copies");
}

#[tokio::test]
async fn a_save_marked_as_a_quit_without_its_background_work_keeps_every_window_through_the_closes() {
    let state = fresh_state().await;
    let main = open_window(&state, "main", false).await;
    add_user_pane(&state, &main.workspaceid, "term").await;
    let second = open_window(&state, "window-2", false).await;
    add_user_pane(&state, &second.workspaceid, "term").await;

    // A Store update's save: a quit's record (arg 0) that skips the quit's background-work record (arg 1).
    let ret = handle_save_session_snapshot(&state, &call("SaveSessionSnapshot", vec![json!(true), json!(false)])).await;
    assert!(ret.success, "{:?}", ret.error);
    close(&state, &second.oid).await;
    close(&state, &main.oid).await;
    assert!(exists(&state, &main.workspaceid) && exists(&state, &second.workspaceid));

    let relaunched = open_window(&state, "main", true).await;
    assert_eq!(relaunched.workspaceid, main.workspaceid);
    let others = rpc(&state, "TakeRestoredWindows", vec![]).await.data.unwrap();
    assert_eq!(others.as_array().unwrap().len(), 1, "the other window comes back too, not only the last one closed");
    assert_eq!(others[0]["workspaceid"], json!(second.workspaceid));
}

#[tokio::test]
async fn a_cold_start_keeps_closed_windows_closed() {
    let state = fresh_state().await;
    let main = open_window(&state, "main", false).await;
    add_user_pane(&state, &main.workspaceid, "term").await;
    let other = open_window(&state, "window-2", false).await;
    add_user_pane(&state, &other.workspaceid, "term").await;
    let other_blocks = block_ids(&state, &other.workspaceid);
    close(&state, &other.oid).await;
    close(&state, &main.oid).await;

    let relaunched = open_window(&state, "main", true).await;

    assert_eq!(relaunched.workspaceid, main.workspaceid);
    let others = rpc(&state, "TakeRestoredWindows", vec![]).await.data.unwrap();
    assert!(others.as_array().unwrap().is_empty(), "no window opens for a closed one");
    assert_eq!(closed_ids(&state), vec![other.workspaceid.clone()], "still listed");
    assert_eq!(block_ids(&state, &other.workspaceid), other_blocks, "as it was");
    assert_eq!(state.mstore.get_all::<Workspace>().unwrap().len(), 2, "no rebuilt copies");
    // The clean load's backup holds the closed window too, though the record
    // that won was the last close's, which holds the open ones only (#5359).
    let id = user_workspace::current_id(&state.mstore).unwrap();
    let previous: Value = serde_json::from_str(&state.mstore.user_workspace_get(&id).unwrap().unwrap().previous.unwrap()).unwrap();
    assert!(
        windows_of(&previous).iter().any(|w| w["workspaceid"] == json!(other.workspaceid) && w["state"] == json!("closed")),
        "{previous}"
    );
}

#[tokio::test]
async fn a_cold_start_rebuilds_a_closed_window_whose_contents_are_gone() {
    let state = fresh_state().await;
    let main = open_window(&state, "main", false).await;
    add_user_pane(&state, &main.workspaceid, "term").await;
    let other = open_window(&state, "window-2", false).await;
    add_user_pane(&state, &other.workspaceid, "term").await;
    close(&state, &other.oid).await;
    close(&state, &main.oid).await;
    // As in a new version's first start, which copied only the record.
    crate::backend::wcore::delete_workspace(&state.mstore, &other.workspaceid).unwrap();
    state.srv_state.lock().await.workspaces.remove(&other.workspaceid);
    set_client_meta(&state.mstore, CLOSED_META_KEY, None);
    crate::server::service::session_restore::clear_last_session_snapshot(&state.mstore);

    let relaunched = open_window(&state, "main", true).await;

    assert_eq!(relaunched.workspaceid, main.workspaceid);
    let others = rpc(&state, "TakeRestoredWindows", vec![]).await.data.unwrap();
    assert!(others.as_array().unwrap().is_empty());
    let closed = closed_ids(&state);
    assert_eq!(closed.len(), 1, "listed as closed again");
    assert_ne!(closed[0], other.workspaceid, "rebuilt, with new ids");
    assert!(views(&state, &closed[0]).contains(&"term".to_string()));
}

#[tokio::test]
async fn reopening_a_closed_window_brings_back_the_same_panes() {
    let state = fresh_state().await;
    let _main = open_window(&state, "main", false).await;
    let other = open_window(&state, "window-2", false).await;
    add_user_pane(&state, &other.workspaceid, "term").await;
    let mut row = state.mstore.get::<Window>(&other.oid).unwrap().unwrap();
    row.meta.insert("window:displayname".into(), json!("Ops"));
    state.mstore.update(&mut row).unwrap();
    let before = block_ids(&state, &other.workspaceid);
    close(&state, &other.oid).await;

    let taken = rpc(&state, "TakeClosedWindow", vec![json!(other.workspaceid)]).await;
    assert!(taken.success, "{:?}", taken.error);
    assert_eq!(taken.data.unwrap()["workspaceid"], json!(other.workspaceid));
    // Listed, and saved, until its window registers: one that fails to open
    // can be taken again (#5359).
    assert_eq!(closed_ids(&state), [other.workspaceid.clone()]);
    user_workspace::save_now(&state.mstore);
    assert!(record_states(&state).contains(&(other.workspaceid.clone(), "closed".to_string())));
    // A second take while that window opens would put two windows on one workspace.
    let twice = rpc(&state, "TakeClosedWindow", vec![json!(other.workspaceid)]).await;
    assert!(!twice.success, "it is opening already");
    assert!(rpc(&state, "ReleaseClosedWindow", vec![json!(other.workspaceid)]).await.success);
    let again = rpc(&state, "TakeClosedWindow", vec![json!(other.workspaceid)]).await;
    assert!(again.success, "the host's open failed: {:?}", again.error);

    // Its window reopens onto its contents and gets its name back.
    let ret = rpc(&state, "CreateWindow", vec![Value::Null, json!(other.workspaceid)]).await;
    let reopened: Window = serde_json::from_value(ret.data.unwrap()).unwrap();
    assert_eq!(reopened.meta.get("window:displayname"), Some(&json!("Ops")));
    assert_eq!(block_ids(&state, &other.workspaceid), before);
    assert!(closed_ids(&state).is_empty(), "open now");
    let late = rpc(&state, "TakeClosedWindow", vec![json!(other.workspaceid)]).await;
    assert!(!late.success, "not closed any more");
}

#[tokio::test]
async fn a_window_closed_again_can_be_reopened_at_once() {
    let state = fresh_state().await;
    let _main = open_window(&state, "main", false).await;
    let other = open_window(&state, "window-2", false).await;
    add_user_pane(&state, &other.workspaceid, "term").await;
    close(&state, &other.oid).await;
    assert!(rpc(&state, "TakeClosedWindow", vec![json!(other.workspaceid)]).await.success);
    let ret = rpc(&state, "CreateWindow", vec![Value::Null, json!(other.workspaceid)]).await;
    let reopened: Window = serde_json::from_value(ret.data.unwrap()).unwrap();

    close(&state, &reopened.oid).await;

    let taken = rpc(&state, "TakeClosedWindow", vec![json!(other.workspaceid)]).await;
    assert!(taken.success, "{:?}", taken.error);
}

#[tokio::test]
async fn deleting_an_open_window_deletes_its_contents() {
    let state = fresh_state().await;
    let main = open_window(&state, "main", false).await;
    let other = open_window(&state, "window-2", false).await;
    add_user_pane(&state, &other.workspaceid, "term").await;

    let ret = rpc(&state, "DiscardWorkspaceOnClose", vec![json!(other.oid)]).await;
    assert!(ret.success, "{:?}", ret.error);
    close(&state, &other.oid).await;

    assert!(!exists(&state, &other.workspaceid), "removed from the workspace");
    assert!(closed_ids(&state).is_empty(), "and not kept as closed");
    assert!(exists(&state, &main.workspaceid));
}

/// An upgrade is a quit and a start: what the quit saves is what comes back. A window the person deleted is in no
/// later quit's record, so the upgrade cannot reopen it (#50374).
#[tokio::test]
async fn a_deleted_window_is_in_no_later_quit_record() {
    let state = fresh_state().await;
    let main = open_window(&state, "main", false).await;
    let kept = open_window(&state, "window-2", false).await;
    let gone = open_window(&state, "window-3", false).await;
    add_user_pane(&state, &gone.workspaceid, "term").await;
    assert!(rpc(&state, "DiscardWorkspaceOnClose", vec![json!(gone.oid)]).await.success);
    close(&state, &gone.oid).await;

    // The host's quit: the record of every window it has open, before any close.
    let open = json!([main.oid, kept.oid]);
    let ret = rpc(&state, "SaveSessionSnapshot", vec![json!(true), json!(false), open]).await;
    assert!(ret.success, "{:?}", ret.error);
    let record = load_last_session_snapshot(&state.mstore).unwrap();
    let saved: Vec<String> = windows_of(&record).iter().filter_map(|w| w["workspaceid"].as_str().map(str::to_string)).collect();
    assert_eq!(saved, [main.workspaceid.clone(), kept.workspaceid.clone()]);
    assert!(!saved.contains(&gone.workspaceid));
    let known: Vec<&str> = record["window_ids"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
    assert!(!known.contains(&gone.oid.as_str()), "its row is gone, so the quit does not even know it");
}

#[tokio::test]
async fn the_only_open_window_cant_be_deleted() {
    let state = fresh_state().await;
    let main = open_window(&state, "main", false).await;
    let ret = rpc(&state, "DiscardWorkspaceOnClose", vec![json!(main.oid)]).await;
    assert!(!ret.success, "the last window stays");
    assert!(!take_discard(&main.oid), "and its close isn't marked");
}

#[tokio::test]
async fn deleting_a_closed_window_deletes_its_contents() {
    let state = fresh_state().await;
    let _main = open_window(&state, "main", false).await;
    let other = open_window(&state, "window-2", false).await;
    add_user_pane(&state, &other.workspaceid, "term").await;
    close(&state, &other.oid).await;

    let ret = rpc(&state, "DeleteClosedWindow", vec![json!(other.workspaceid)]).await;
    assert!(ret.success, "{:?}", ret.error);

    assert!(!exists(&state, &other.workspaceid));
    assert!(closed_ids(&state).is_empty());
    let again = rpc(&state, "DeleteClosedWindow", vec![json!(other.workspaceid)]).await;
    assert!(!again.success, "already gone");
}

#[tokio::test]
async fn an_open_window_isnt_deleted_as_a_closed_one() {
    let state = fresh_state().await;
    let main = open_window(&state, "main", false).await;
    let ret = rpc(&state, "DeleteClosedWindow", vec![json!(main.workspaceid)]).await;
    assert!(!ret.success);
    assert!(exists(&state, &main.workspaceid));
}

#[tokio::test]
async fn closed_windows_stay_until_deleted() {
    let state = fresh_state().await;
    let _main = open_window(&state, "main", false).await;
    let mut closed = Vec::new();
    for i in 0..12 {
        let w = open_window(&state, &format!("window-{i}"), false).await;
        add_user_pane(&state, &w.workspaceid, "term").await;
        close(&state, &w.oid).await;
        closed.push(w.workspaceid);
    }
    assert!(closed.iter().all(|ws| exists(&state, ws)), "no cap: none is deleted");
    closed.reverse();
    assert_eq!(closed_ids(&state), closed, "newest first");
}

#[tokio::test]
async fn a_discard_mark_is_used_once() {
    mark_discard("win-once");
    assert!(take_discard("win-once"));
    assert!(!take_discard("win-once"));
    assert!(!take_discard("win-never-marked"));
}

#[tokio::test]
async fn a_window_with_nothing_of_the_users_is_deleted_at_close() {
    let state = fresh_state().await;
    let _main = open_window(&state, "main", false).await;
    let fresh = open_window(&state, "window-2", false).await;

    close(&state, &fresh.oid).await;

    assert!(!exists(&state, &fresh.workspaceid), "the untouched default layout isn't kept");
    assert!(closed_ids(&state).is_empty());
}

#[tokio::test]
async fn window_agents_lists_none_without_running_agents() {
    let state = test_state();
    let win_id = client(&state.mstore).unwrap().windowids[0].clone();
    let ret = rpc(&state, "WindowAgents", vec![json!(win_id)]).await;
    assert_eq!(ret.data.unwrap(), json!([]));
}
