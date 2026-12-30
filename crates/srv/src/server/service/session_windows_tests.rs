// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use agentmux_common::ipc::Command;
use serde_json::json;

use super::*;
use crate::backend::obj::{Block, Point, Tab, WinSize};
use crate::server::service::session_restore::{
    handle_save_session_snapshot, load_last_session_snapshot, restore_last_session, save_last_session_snapshot,
};
use crate::server::tests::{dispatch_apply, test_state};

/// Only the windows a test adds count: the bootstrapped one is dropped.
fn no_windows(state: &AppState) {
    let mut client = state.mstore.get_all::<Client>().unwrap().into_iter().next().unwrap();
    client.windowids.clear();
    state.mstore.update(&mut client).unwrap();
}

/// A window labelled `label` at `(x, y)`, its workspace holding one tab with
/// one `view` pane. Returns the window's and the workspace's ids.
async fn window(state: &AppState, label: &str, view: &str, x: i64, y: i64) -> (String, String) {
    let ws_id = dispatch_apply(state, Command::CreateWorkspace { name: String::new() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_id = dispatch_apply(state, Command::CreateTab { workspace_id: ws_id.clone(), name: format!("{view} tab") })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    dispatch_apply(state, Command::CreateBlock { tab_id, meta: json!({ "view": view }) }).await;
    let mut w = Window {
        oid: format!("win-{label}"),
        workspaceid: ws_id.clone(),
        pos: Point { x, y },
        winsize: WinSize { width: 800, height: 600 },
        ..Default::default()
    };
    w.meta.insert("host:label".into(), json!(label));
    state.mstore.insert(&mut w).unwrap();
    let mut client = state.mstore.get_all::<Client>().unwrap().into_iter().next().unwrap();
    client.windowids.push(w.oid.clone());
    state.mstore.update(&mut client).unwrap();
    (w.oid, ws_id)
}

/// The views of the panes in `ws_id`'s tabs, in order.
fn views(state: &AppState, ws_id: &str) -> Vec<String> {
    let ws = state.mstore.get::<Workspace>(ws_id).unwrap().unwrap();
    ws.pinnedtabids
        .iter()
        .chain(ws.tabids.iter())
        .filter_map(|t| state.mstore.get::<Tab>(t).unwrap())
        .flat_map(|t| t.blockids)
        .filter_map(|b| state.mstore.get::<Block>(&b).unwrap())
        .filter_map(|b| b.meta.get("view").and_then(|v| v.as_str()).map(str::to_string))
        .collect()
}

fn entry_views(entry: &Value) -> Vec<String> {
    entry["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|t| t["blocks"].as_array().unwrap().clone())
        .map(|b| b["meta"]["view"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn a_quit_saves_every_window_the_main_one_first() {
    let state = test_state();
    no_windows(&state);
    window(&state, "window-2", "sysinfo", 10, 20).await;
    window(&state, "main", "agent", 0, 0).await;

    let record = snapshot_session(&state.mstore, true).unwrap();
    let windows = windows_of(&record);
    assert_eq!(windows.len(), 2);
    assert_eq!(entry_views(&windows[0]), ["agent"], "the main window first");
    assert_eq!(entry_views(&windows[1]), ["sysinfo"]);
    assert_eq!(windows[1]["window"], json!({ "x": 10, "y": 20, "width": 800, "height": 600 }));
    // The main window's tabs stay at the top level, where an older AgentMux reads them.
    assert_eq!(entry_views(&record), ["agent"]);
    assert!(record.get("window").is_none());
    assert_eq!(record["saved_for"], "quit");
}

#[tokio::test]
async fn subwindows_and_windows_sharing_a_workspace_are_not_saved_twice() {
    let state = test_state();
    no_windows(&state);
    let (_, ws) = window(&state, "main", "agent", 0, 0).await;
    let (sub_id, _) = window(&state, "sub", "term", 0, 0).await;
    let mut sub = state.mstore.get::<Window>(&sub_id).unwrap().unwrap();
    sub.kind = Some("subwindow".into());
    state.mstore.update(&mut sub).unwrap();
    // A second window onto the main window's workspace.
    let mut twin = Window { oid: "win-twin".into(), workspaceid: ws, ..Default::default() };
    state.mstore.insert(&mut twin).unwrap();
    let mut client = state.mstore.get_all::<Client>().unwrap().into_iter().next().unwrap();
    client.windowids.push(twin.oid.clone());
    client.windowids.push("no-such-window".into());
    state.mstore.update(&mut client).unwrap();

    let record = snapshot_session(&state.mstore, false).unwrap();
    assert_eq!(windows_of(&record).len(), 1);
    assert!(record.get("saved_for").is_none(), "only a quit's record is marked");
}

#[tokio::test]
async fn a_record_from_before_reads_as_one_window() {
    let old = json!({ "tabs": [{ "name": "t", "blocks": [] }], "active_tab_index": 0 });
    assert_eq!(windows_of(&old), vec![old.clone()]);
}

#[tokio::test]
async fn the_last_close_of_a_quit_keeps_the_quits_record() {
    let state = test_state();
    no_windows(&state);
    window(&state, "main", "agent", 0, 0).await;
    let (_, last_ws) = window(&state, "window-2", "sysinfo", 10, 20).await;
    save_last_session_snapshot(&state.mstore, snapshot_session(&state.mstore, true).unwrap());

    save_on_last_close(&state.mstore, &last_ws, None, &Default::default(), &[]);
    let kept = load_last_session_snapshot(&state.mstore).unwrap();
    assert_eq!(windows_of(&kept).len(), 2, "the quit's record, not the last window alone");

    // A quit that stalled for minutes was abandoned: the close saves as usual.
    let mut stale = kept;
    stale["saved_at_ms"] = json!(agentmux_common::time::now_ms() - QUIT_RECORD_KEPT_FOR_MS - 1);
    save_last_session_snapshot(&state.mstore, stale);
    save_on_last_close(&state.mstore, &last_ws, None, &Default::default(), &[]);
    let replaced = load_last_session_snapshot(&state.mstore).unwrap();
    assert_eq!(entry_views(&replaced), ["sysinfo"]);
    assert!(replaced.get("windows").is_none());

    // Nor does a record that wasn't a quit's hold the close back.
    save_last_session_snapshot(&state.mstore, snapshot_session(&state.mstore, false).unwrap());
    save_on_last_close(&state.mstore, &last_ws, None, &Default::default(), &[]);
    assert!(load_last_session_snapshot(&state.mstore).unwrap().get("windows").is_none());
}

#[tokio::test]
async fn the_quit_flush_marks_its_record() {
    let state = test_state();
    no_windows(&state);
    window(&state, "main", "agent", 0, 0).await;
    let call = |args| WebCallType { service: "window".into(), method: "SaveSessionSnapshot".into(), args, uicontext: None };

    assert!(handle_save_session_snapshot(&state, &call(vec![])).await.error.is_none());
    assert!(load_last_session_snapshot(&state.mstore).unwrap().get("saved_for").is_none());
    assert!(handle_save_session_snapshot(&state, &call(vec![json!(true)])).await.error.is_none());
    assert_eq!(load_last_session_snapshot(&state.mstore).unwrap()["saved_for"], "quit");
}

#[tokio::test]
async fn restore_brings_back_every_window_and_hands_out_the_others_once() {
    let state = test_state();
    no_windows(&state);
    window(&state, "main", "agent", 0, 0).await;
    window(&state, "window-2", "sysinfo", 10, 20).await;
    save_last_session_snapshot(&state.mstore, snapshot_session(&state.mstore, true).unwrap());
    no_windows(&state);

    let (main_ws, _) = restore_last_session(&state).await.unwrap().unwrap();
    assert_eq!(views(&state, &main_ws), ["agent"]);

    let take = WebCallType { service: "window".into(), method: "TakeRestoredWindows".into(), args: vec![], uicontext: None };
    let others = handle_take_restored_windows(&state, &take).data.unwrap();
    let others = others.as_array().unwrap();
    assert_eq!(others.len(), 1);
    let ws = others[0]["workspaceid"].as_str().unwrap();
    assert_ne!(ws, main_ws);
    assert_eq!(views(&state, ws), ["sysinfo"]);
    assert_eq!((others[0]["x"].as_i64(), others[0]["width"].as_i64()), (Some(10), Some(800)));

    let again = handle_take_restored_windows(&state, &take).data.unwrap();
    assert_eq!(again, json!([]), "each window is handed out once");
}

#[tokio::test]
async fn a_restored_window_whose_workspace_is_gone_is_not_handed_out() {
    let state = test_state();
    no_windows(&state);
    window(&state, "main", "agent", 0, 0).await;
    window(&state, "window-2", "sysinfo", 10, 20).await;
    save_last_session_snapshot(&state.mstore, snapshot_session(&state.mstore, true).unwrap());
    no_windows(&state);
    restore_last_session(&state).await.unwrap().unwrap();
    let mut client = state.mstore.get_all::<Client>().unwrap().into_iter().next().unwrap();
    let waiting = client.meta[WAITING_META_KEY].clone();
    let gone = waiting[0]["workspaceid"].as_str().unwrap().to_string();
    state.mstore.delete::<Workspace>(&gone).unwrap();
    client = state.mstore.get_all::<Client>().unwrap().into_iter().next().unwrap();
    assert!(client.meta.contains_key(WAITING_META_KEY));

    let take = WebCallType { service: "window".into(), method: "TakeRestoredWindows".into(), args: vec![], uicontext: None };
    assert_eq!(handle_take_restored_windows(&state, &take).data.unwrap(), json!([]));
}

#[tokio::test]
async fn a_restored_window_whose_workspace_an_open_window_shows_is_not_handed_out() {
    let state = test_state();
    no_windows(&state);
    window(&state, "main", "agent", 0, 0).await;
    window(&state, "window-2", "sysinfo", 10, 20).await;
    save_last_session_snapshot(&state.mstore, snapshot_session(&state.mstore, true).unwrap());
    no_windows(&state);
    restore_last_session(&state).await.unwrap().unwrap();
    let client = state.mstore.get_all::<Client>().unwrap().into_iter().next().unwrap();
    let shown = client.meta[WAITING_META_KEY][0]["workspaceid"].as_str().unwrap().to_string();
    // Something else (a window the host recreated from srv's rows) already shows it.
    open_onto(&state, &shown).await;

    let take = WebCallType { service: "window".into(), method: "TakeRestoredWindows".into(), args: vec![], uicontext: None };
    assert_eq!(handle_take_restored_windows(&state, &take).data.unwrap(), json!([]));
    let client = state.mstore.get_all::<Client>().unwrap().into_iter().next().unwrap();
    assert!(!client.meta.contains_key(OPENING_META_KEY), "it is not left as a window still opening");
}

#[test]
fn only_a_workspace_no_open_window_shows_is_opened() {
    let entry = |ws: &str| json!({ "workspaceid": ws, "x": 1 });
    let shown: std::collections::HashSet<String> = ["a".to_string()].into();
    let (open, already) = split_shown(vec![entry("a"), entry("b"), entry("gone")], &shown, |id| id != "gone");
    assert_eq!(open, vec![entry("b")]);
    assert_eq!(already, vec!["a".to_string()]);
}

#[tokio::test]
async fn a_window_a_quit_left_behind_is_forgotten_at_startup_and_restored() {
    let state = test_state();
    no_windows(&state);
    window(&state, "main", "agent", 0, 0).await;
    let (left_id, left_ws) = window(&state, "window-2", "memory", 10, 20).await;
    save_last_session_snapshot(&state.mstore, snapshot_session(&state.mstore, true).unwrap());
    // The quit closed the main window; the second one's close never arrived.
    let mut client = state.mstore.get_all::<Client>().unwrap().into_iter().next().unwrap();
    client.windowids.retain(|id| *id == left_id);
    state.mstore.update(&mut client).unwrap();

    assert_eq!(forget_windows_left_by_quit(&state.mstore), 1);
    let client = state.mstore.get_all::<Client>().unwrap().into_iter().next().unwrap();
    assert!(client.windowids.is_empty());
    assert!(state.mstore.get::<Window>(&left_id).unwrap().is_none());
    assert!(state.mstore.get::<Workspace>(&left_ws).unwrap().is_some(), "its workspace stays: the record names it");
    // Both windows come back from the record, the left one onto its own workspace.
    let (main_ws, _) = restore_last_session(&state).await.unwrap().unwrap();
    assert_eq!(views(&state, &main_ws), ["agent"]);
    let take = WebCallType { service: "window".into(), method: "TakeRestoredWindows".into(), args: vec![], uicontext: None };
    let others = handle_take_restored_windows(&state, &take).data.unwrap();
    assert_eq!(others[0]["workspaceid"], json!(left_ws));
    assert_eq!(views(&state, &left_ws), ["memory"]);
}

/// An upgrade's quit saved the main window and a second one (a subwindow is never in the record), and
/// closed the main window; the second window and the main window's subwindow stayed in `Client.windowids`.
/// The subwindow used to be taken by the first window as its own, so the session never restored and
/// the main window's tabs came back in no window.
#[tokio::test]
async fn a_subwindow_a_quit_left_behind_does_not_stop_the_session_restoring() {
    let state = test_state();
    no_windows(&state);
    let (main_id, _) = window(&state, "main", "agent", 0, 0).await;
    let (second_id, second_ws) = window(&state, "window-2", "memory", 10, 20).await;
    let (sub_id, sub_ws) = window(&state, "window-3", "sysinfo", 30, 40).await;
    let mut sub = state.mstore.get::<Window>(&sub_id).unwrap().unwrap();
    sub.kind = Some("subwindow".into());
    sub.parent_window_id = Some(main_id.clone());
    state.mstore.update(&mut sub).unwrap();
    let record = snapshot_session(&state.mstore, true).unwrap();
    assert_eq!(record["windows"].as_array().unwrap().len(), 2, "a subwindow is not listed in the record");
    save_last_session_snapshot(&state.mstore, record);
    // The quit closed the main window; the other two closes never reached srv.
    state.mstore.delete::<Window>(&main_id).unwrap();
    let mut client = state.mstore.get_all::<Client>().unwrap().into_iter().next().unwrap();
    client.windowids.retain(|id| *id != main_id);
    state.mstore.update(&mut client).unwrap();

    assert_eq!(forget_windows_left_by_quit(&state.mstore), 2);
    let client = state.mstore.get_all::<Client>().unwrap().into_iter().next().unwrap();
    assert!(client.windowids.is_empty(), "no window is left to take the place of the restored ones");
    assert!(state.mstore.get::<Window>(&second_id).unwrap().is_none());
    assert!(state.mstore.get::<Window>(&sub_id).unwrap().is_none());
    assert!(state.mstore.get::<Workspace>(&sub_ws).unwrap().is_some(), "a subwindow's tabs are never deleted");
    // Both windows of the record come back.
    let (restored_ws, _) = restore_last_session(&state).await.unwrap().unwrap();
    assert_eq!(views(&state, &restored_ws), ["agent"]);
    let take = WebCallType { service: "window".into(), method: "TakeRestoredWindows".into(), args: vec![], uicontext: None };
    let others = handle_take_restored_windows(&state, &take).data.unwrap();
    assert_eq!(others[0]["workspaceid"], json!(second_ws));
}

/// After an upgrade, windows that were gone came back: srv's list held a row for a floating pane's window and for others
/// the host did not have open, the quit saved all of them, and the restore reopened each as a window of its own at the
/// default place (#50374). A window the host does not list is left out of the record, and its row goes at the next start
/// with the rest of what the quit knew; its tabs stay.
#[tokio::test]
async fn a_row_the_host_does_not_have_open_is_not_saved_and_is_forgotten_at_startup() {
    let state = test_state();
    no_windows(&state);
    let (main_id, _) = window(&state, "main", "agent", 0, 0).await;
    let (second_id, second_ws) = window(&state, "window-2", "sysinfo", 10, 20).await;
    let (float_id, float_ws) = window(&state, "floating-3", "browser", 30, 40).await;
    let (gone_id, gone_ws) = window(&state, "window-4", "memory", 50, 60).await;
    let open: std::collections::HashSet<String> = [main_id.clone(), second_id.clone()].into();

    let record = snapshot_session_of(&state.mstore, true, Some(&open)).unwrap();
    let windows = windows_of(&record);
    assert_eq!(windows.len(), 2, "only the windows the host has open are saved");
    assert_eq!(entry_views(&windows[0]), ["agent"]);
    assert_eq!(entry_views(&windows[1]), ["sysinfo"]);
    assert_eq!(record["left_out_window_ids"], json!([float_id, gone_id]));
    let known: Vec<String> = record["window_ids"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    for id in [&main_id, &second_id, &float_id, &gone_id] {
        assert!(known.contains(id), "the quit knew every row, so startup may forget each: {known:?}");
    }

    // The next start: the quit's record is the last one, and the rows are all still listed.
    save_last_session_snapshot(&state.mstore, record);
    assert_eq!(forget_windows_left_by_quit(&state.mstore), 4);
    let client = state.mstore.get_all::<Client>().unwrap().into_iter().next().unwrap();
    assert!(client.windowids.is_empty());
    assert!(state.mstore.get::<Window>(&float_id).unwrap().is_none() && state.mstore.get::<Window>(&gone_id).unwrap().is_none());
    assert!(state.mstore.get::<Workspace>(&float_ws).unwrap().is_some(), "the tabs of a window left out stay: the host's list is a hint");
    assert!(state.mstore.get::<Workspace>(&gone_ws).unwrap().is_some());
    assert!(state.mstore.get::<Workspace>(&second_ws).unwrap().is_some(), "a saved window's workspace stays: the record names it");

    // Only the two saved windows come back.
    let (main_ws, _) = restore_last_session(&state).await.unwrap().unwrap();
    assert_eq!(views(&state, &main_ws), ["agent"]);
    let take = WebCallType { service: "window".into(), method: "TakeRestoredWindows".into(), args: vec![], uicontext: None };
    let others = handle_take_restored_windows(&state, &take).data.unwrap();
    assert_eq!(others.as_array().unwrap().len(), 1);
    assert_eq!(others[0]["workspaceid"], json!(second_ws));
}

/// A host that cannot say what is open must never cost the session its windows.
#[tokio::test]
async fn no_list_from_the_host_saves_every_row_and_a_list_that_matches_none_does_too() {
    let state = test_state();
    no_windows(&state);
    window(&state, "main", "agent", 0, 0).await;
    window(&state, "window-2", "sysinfo", 10, 20).await;

    assert_eq!(windows_of(&snapshot_session_of(&state.mstore, true, None).unwrap()).len(), 2);
    let stale: std::collections::HashSet<String> = ["not-a-window".to_string()].into();
    assert_eq!(windows_of(&snapshot_session_of(&state.mstore, true, Some(&stale)).unwrap()).len(), 2);
    let none = std::collections::HashSet::new();
    assert_eq!(windows_of(&snapshot_session_of(&state.mstore, true, Some(&none)).unwrap()).len(), 2);
}

/// The host's third argument reaches the snapshot: the flush leaves out a row it does not list.
#[tokio::test]
async fn the_quit_flush_takes_the_hosts_list_of_open_windows() {
    let state = test_state();
    no_windows(&state);
    let (main_id, _) = window(&state, "main", "agent", 0, 0).await;
    window(&state, "floating-2", "browser", 10, 20).await;
    let call = |args| WebCallType { service: "window".into(), method: "SaveSessionSnapshot".into(), args, uicontext: None };

    assert!(handle_save_session_snapshot(&state, &call(vec![json!(true), json!(false), json!([main_id])])).await.error.is_none());
    assert_eq!(load_last_session_snapshot(&state.mstore).unwrap()["windows"].as_array().unwrap().len(), 1);
    // Null in the same place is "the host did not say".
    assert!(handle_save_session_snapshot(&state, &call(vec![json!(true), json!(false), json!(null)])).await.error.is_none());
    assert_eq!(load_last_session_snapshot(&state.mstore).unwrap()["windows"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn windows_are_kept_at_startup_unless_a_quit_saved_them() {
    let state = test_state();
    no_windows(&state);
    let (id, _) = window(&state, "main", "agent", 0, 0).await;
    // No record (a crash): the windows are what the crash recovery reopens.
    assert_eq!(forget_windows_left_by_quit(&state.mstore), 0);
    // A record the last close saved (not a quit's) doesn't count either.
    save_last_session_snapshot(&state.mstore, snapshot_session(&state.mstore, false).unwrap());
    assert_eq!(forget_windows_left_by_quit(&state.mstore), 0);
    let client = state.mstore.get_all::<Client>().unwrap().into_iter().next().unwrap();
    assert_eq!(client.windowids, vec![id]);
}

#[tokio::test]
async fn an_older_quits_record_never_costs_a_later_run_its_windows() {
    let state = test_state();
    no_windows(&state);
    window(&state, "main", "agent", 0, 0).await;
    save_last_session_snapshot(&state.mstore, snapshot_session(&state.mstore, true).unwrap());
    // The next run's restore never finished, so the record stayed; that run
    // has its own windows when it crashes.
    no_windows(&state);
    let (later, later_ws) = window(&state, "main-2", "memory", 0, 0).await;
    assert_eq!(forget_windows_left_by_quit(&state.mstore), 0);
    let client = state.mstore.get_all::<Client>().unwrap().into_iter().next().unwrap();
    assert_eq!(client.windowids, vec![later]);
    assert!(state.mstore.get::<Workspace>(&later_ws).unwrap().is_some());
}

/// Name `ws_id`'s workspace and window `win_id` as the user would have.
async fn name(state: &AppState, win_id: &str, ws_id: &str, window_name: &str, workspace_name: &str) {
    dispatch_apply(state, Command::RenameWorkspace { workspace_id: ws_id.into(), name: workspace_name.into() }).await;
    let mut w = state.mstore.get::<Window>(win_id).unwrap().unwrap();
    w.meta.insert("window:displayname".into(), json!(window_name));
    state.mstore.update(&mut w).unwrap();
}

#[tokio::test]
async fn windows_and_their_workspaces_come_back_with_their_names() {
    let state = test_state();
    no_windows(&state);
    let (main_id, main_ws) = window(&state, "main", "agent", 0, 0).await;
    let (other_id, other_ws) = window(&state, "window-2", "sysinfo", 10, 20).await;
    name(&state, &main_id, &main_ws, "Release work", "Upgrades").await;
    name(&state, &other_id, &other_ws, "Monitoring", "Ops").await;
    let record = snapshot_session(&state.mstore, true).unwrap();
    assert_eq!(record["windows"][0]["window"]["name"], "Release work");
    assert_eq!(record["windows"][1]["name"], "Ops");
    save_last_session_snapshot(&state.mstore, record);
    no_windows(&state);

    let (restored_main, _) = restore_last_session(&state).await.unwrap().unwrap();
    let take = WebCallType { service: "window".into(), method: "TakeRestoredWindows".into(), args: vec![], uicontext: None };
    let others = handle_take_restored_windows(&state, &take).data.unwrap();
    let restored_other = others[0]["workspaceid"].as_str().unwrap().to_string();
    let ws_name = |ws: &str| state.mstore.get::<Workspace>(ws).unwrap().unwrap().name;
    assert_eq!((ws_name(&restored_main), ws_name(&restored_other)), ("Upgrades".into(), "Ops".into()));

    // The window that opens onto each restored workspace takes its name, once.
    let create = |ws: &str| WebCallType {
        service: "window".into(),
        method: "CreateWindow".into(),
        args: vec![Value::Null, json!(ws), json!("window-x")],
        uicontext: None,
    };
    for (ws, expected) in [(&restored_other, "Monitoring"), (&restored_main, "Release work")] {
        let ret = crate::server::service::window::handle_window_service(&state, &create(ws)).await;
        assert!(ret.error.is_none(), "{:?}", ret.error);
        let win_id = ret.data.unwrap()["oid"].as_str().unwrap().to_string();
        let win = state.mstore.get::<Window>(&win_id).unwrap().unwrap();
        assert_eq!(win.meta.get("window:displayname"), Some(&json!(expected)));
    }
    assert_eq!(restored_window_name(&state.mstore, &restored_main), None, "handed out once");
    let client = state.mstore.get_all::<Client>().unwrap().into_iter().next().unwrap();
    assert!(!client.meta.contains_key(NAMES_META_KEY), "nothing left waiting");
}

#[tokio::test]
async fn an_unnamed_window_and_an_older_record_restore_without_names() {
    let state = test_state();
    no_windows(&state);
    window(&state, "main", "agent", 0, 0).await;
    let record = snapshot_session(&state.mstore, true).unwrap();
    assert!(record["windows"][0]["window"].get("name").is_none());
    assert!(record["windows"][0].get("name").is_none());
    save_last_session_snapshot(&state.mstore, record);
    no_windows(&state);
    let (ws, _) = restore_last_session(&state).await.unwrap().unwrap();
    assert_eq!(state.mstore.get::<Workspace>(&ws).unwrap().unwrap().name, "");
    assert_eq!(restored_window_name(&state.mstore, &ws), None);
}

#[tokio::test]
async fn closing_the_last_window_keeps_its_name_for_the_next_start() {
    let state = test_state();
    no_windows(&state);
    let (win_id, ws) = window(&state, "main", "agent", 0, 0).await;
    name(&state, &win_id, &ws, "Release work", "Upgrades").await;
    // CloseWindow reads the name before it prunes the row.
    let closing = window_name(&state.mstore.get::<Window>(&win_id).unwrap().unwrap());
    no_windows(&state);
    save_on_last_close(&state.mstore, &ws, closing.as_deref(), &Default::default(), &[]);
    let record = load_last_session_snapshot(&state.mstore).unwrap();
    assert_eq!((record["window"]["name"].as_str(), record["name"].as_str()), (Some("Release work"), Some("Upgrades")));

    let (restored, _) = restore_last_session(&state).await.unwrap().unwrap();
    assert_eq!(state.mstore.get::<Workspace>(&restored).unwrap().unwrap().name, "Upgrades");
    assert_eq!(restored_window_name(&state.mstore, &restored).as_deref(), Some("Release work"));
    // Kept until the window has it: reading it again finds it again.
    assert_eq!(restored_window_name(&state.mstore, &restored).as_deref(), Some("Release work"));
    let taken = forget_restored_window_meta(&state.mstore, &restored).unwrap();
    assert_eq!(taken.get("window:displayname"), Some(&json!("Release work")));
    assert_eq!(restored_window_name(&state.mstore, &restored), None);
    assert_eq!(forget_restored_window_meta(&state.mstore, &restored), None);
}

#[tokio::test]
async fn a_name_whose_write_failed_is_kept_by_the_next_save() {
    let state = test_state();
    no_windows(&state);
    let (win_id, ws) = window(&state, "main", "agent", 0, 0).await;
    // A restore left this window's name waiting; writing it to the window failed.
    let mut client = state.mstore.get_all::<Client>().unwrap().into_iter().next().unwrap();
    client.meta.insert(NAMES_META_KEY.into(), json!({ ws.clone(): "Release work" }));
    state.mstore.update(&mut client).unwrap();
    let win = state.mstore.get::<Window>(&win_id).unwrap().unwrap();
    assert_eq!(window_name(&win), None);
    assert_eq!(saved_name(&state.mstore, &win).as_deref(), Some("Release work"));
    let record = snapshot_session(&state.mstore, true).unwrap();
    assert_eq!(record["windows"][0]["window"]["name"], "Release work");
}


/// Give window `win_id` the appearance the user chose.
fn style(state: &AppState, win_id: &str, meta: Value) {
    let mut w = state.mstore.get::<Window>(win_id).unwrap().unwrap();
    for (k, v) in meta.as_object().unwrap() {
        w.meta.insert(k.clone(), v.clone());
    }
    state.mstore.update(&mut w).unwrap();
}

fn create_window_call(ws: &str) -> WebCallType {
    WebCallType {
        service: "window".into(),
        method: "CreateWindow".into(),
        args: vec![Value::Null, json!(ws), json!("window-x")],
        uicontext: None,
    }
}

/// The window `CreateWindow` makes onto `ws`.
async fn open_onto(state: &AppState, ws: &str) -> Window {
    let ret = crate::server::service::window::handle_window_service(state, &create_window_call(ws)).await;
    assert!(ret.error.is_none(), "{:?}", ret.error);
    let id = ret.data.unwrap()["oid"].as_str().unwrap().to_string();
    state.mstore.get::<Window>(&id).unwrap().unwrap()
}

#[tokio::test]
async fn a_quit_and_a_restore_keep_each_windows_name_theme_and_opacity() {
    let state = test_state();
    no_windows(&state);
    let (main_id, main_ws) = window(&state, "main", "agent", 0, 0).await;
    let (other_id, other_ws) = window(&state, "window-2", "sysinfo", 10, 20).await;
    let (plain_id, plain_ws) = window(&state, "window-3", "term", 30, 40).await;
    name(&state, &main_id, &main_ws, "59.30", "Upgrades").await;
    style(&state, &main_id, json!({ "window:theme": "midnight", "window:opacity": 0.95 }));
    style(&state, &other_id, json!({ "window:theme": "nord" }));
    let _ = (&plain_id, &plain_ws);

    // The quit saves it.
    let record = snapshot_session(&state.mstore, true).unwrap();
    assert_eq!(record["windows"][0]["window"]["meta"], json!({ "window:theme": "midnight", "window:opacity": 0.95 }));
    assert_eq!(record["windows"][1]["window"]["meta"], json!({ "window:theme": "nord" }));
    assert!(record["windows"][2]["window"].get("meta").is_none(), "a window with no appearance saves none");
    save_last_session_snapshot(&state.mstore, record);

    // The rows are gone, as after a quit; the next start restores them.
    no_windows(&state);
    let (restored_main, _) = restore_last_session(&state).await.unwrap().unwrap();
    let take = WebCallType { service: "window".into(), method: "TakeRestoredWindows".into(), args: vec![], uicontext: None };
    let others = handle_take_restored_windows(&state, &take).data.unwrap();
    let ws_of = |i: usize| others[i]["workspaceid"].as_str().unwrap().to_string();

    let main = open_onto(&state, &restored_main).await;
    assert_eq!(main.meta.get("window:displayname"), Some(&json!("59.30")));
    assert_eq!(main.meta.get("window:theme"), Some(&json!("midnight")));
    assert_eq!(main.meta.get("window:opacity"), Some(&json!(0.95)));
    let other = open_onto(&state, &ws_of(0)).await;
    assert_eq!(other.meta.get("window:theme"), Some(&json!("nord")));
    assert_eq!(other.meta.get("window:opacity"), None);
    let plain = open_onto(&state, &ws_of(1)).await;
    assert_eq!((plain.meta.get("window:theme"), plain.meta.get("window:opacity")), (None, None));

    let client = state.mstore.get_all::<Client>().unwrap().into_iter().next().unwrap();
    assert!(!client.meta.contains_key(NAMES_META_KEY), "nothing left waiting");
}

#[tokio::test]
async fn closing_the_last_window_keeps_its_theme_and_opacity_for_the_next_start() {
    let state = test_state();
    no_windows(&state);
    let (win_id, ws) = window(&state, "main", "agent", 0, 0).await;
    style(&state, &win_id, json!({ "window:theme": "dracula", "window:opacity": 0.7 }));
    // CloseWindow reads them before it prunes the row.
    let closing = saved_appearance(&state.mstore, &state.mstore.get::<Window>(&win_id).unwrap().unwrap());
    no_windows(&state);
    save_on_last_close(&state.mstore, &ws, None, &closing, &[]);
    let record = load_last_session_snapshot(&state.mstore).unwrap();
    assert_eq!(record["window"]["meta"], json!({ "window:theme": "dracula", "window:opacity": 0.7 }));

    let (restored, _) = restore_last_session(&state).await.unwrap().unwrap();
    let win = open_onto(&state, &restored).await;
    assert_eq!(win.meta.get("window:theme"), Some(&json!("dracula")));
    assert_eq!(win.meta.get("window:opacity"), Some(&json!(0.7)));
}

#[tokio::test]
async fn an_appearance_whose_write_failed_is_kept_by_the_next_save() {
    let state = test_state();
    no_windows(&state);
    let (win_id, ws) = window(&state, "main", "agent", 0, 0).await;
    // A restore left this window's theme waiting; writing it to the window failed.
    let mut client = state.mstore.get_all::<Client>().unwrap().into_iter().next().unwrap();
    client.meta.insert(NAMES_META_KEY.into(), json!({ ws.clone(): { "window:displayname": "59.30", "window:theme": "midnight" } }));
    state.mstore.update(&mut client).unwrap();
    // The user already picked an opacity on the row; the waiting theme fills in what it lacks.
    style(&state, &win_id, json!({ "window:opacity": 0.9 }));
    let record = snapshot_session(&state.mstore, true).unwrap();
    assert_eq!(record["windows"][0]["window"]["name"], "59.30");
    assert_eq!(record["windows"][0]["window"]["meta"], json!({ "window:theme": "midnight", "window:opacity": 0.9 }));
}

#[tokio::test]
async fn a_record_can_only_set_a_theme_and_an_opacity_on_a_restored_window() {
    let state = test_state();
    no_windows(&state);
    let (_, ws) = window(&state, "main", "agent", 0, 0).await;
    let mut record = snapshot_session(&state.mstore, true).unwrap();
    record["windows"][0]["window"] = json!({
        "meta": { "window:theme": 7, "window:opacity": "see-through", "host:label": "evil", "window:displayname": "x" }
    });
    save_last_session_snapshot(&state.mstore, record);
    no_windows(&state);
    let (restored, _) = restore_last_session(&state).await.unwrap().unwrap();
    assert!(restored_window_meta(&state.mstore, &restored).is_empty(), "wrong types and other keys are dropped");
    let _ = ws;

    // And an older version's bare name still reads.
    let mut client = state.mstore.get_all::<Client>().unwrap().into_iter().next().unwrap();
    client.meta.insert(NAMES_META_KEY.into(), json!({ restored.clone(): "Release work" }));
    state.mstore.update(&mut client).unwrap();
    assert_eq!(restored_window_name(&state.mstore, &restored).as_deref(), Some("Release work"));
}

/// Closes every pane of the workspace `ws`: its tabs stay, holding nothing.
fn close_all_panes(state: &AppState, ws: &str) {
    let workspace = state.mstore.get::<Workspace>(ws).unwrap().unwrap();
    for tab_id in workspace.pinnedtabids.iter().chain(workspace.tabids.iter()) {
        let mut tab = state.mstore.get::<Tab>(tab_id).unwrap().unwrap();
        for block_id in tab.blockids.drain(..) {
            state.mstore.delete::<Block>(&block_id).unwrap();
        }
        state.mstore.update(&mut tab).unwrap();
    }
}

/// The tab names and pane counts of the only workspace a restore of the stored record makes.
async fn restored_shape(state: &AppState) -> Vec<(String, usize)> {
    no_windows(state);
    let (ws, _) = restore_last_session(state)
        .await
        .unwrap()
        .expect("the empty window comes back");
    let workspace = state.mstore.get::<Workspace>(&ws).unwrap().unwrap();
    workspace
        .tabids
        .iter()
        .map(|id| state.mstore.get::<Tab>(id).unwrap().unwrap())
        .map(|tab| (tab.name, tab.blockids.len()))
        .collect()
}

#[tokio::test]
async fn closed_panes_stay_closed_when_the_window_was_empty_at_the_save() {
    let state = test_state();
    no_windows(&state);
    let (_, ws) = window(&state, "main", "agent", 0, 0).await;
    save_last_session_snapshot(&state.mstore, snapshot_session(&state.mstore, false).unwrap());
    close_all_panes(&state, &ws);

    let record = snapshot_session(&state.mstore, true).expect("an open window with no panes is still a window");
    assert!(entry_views(&record).is_empty());
    save_last_session_snapshot(&state.mstore, record);
    assert_eq!(restored_shape(&state).await, [("agent tab".to_string(), 0)]);
}

#[tokio::test]
async fn closed_panes_stay_closed_when_the_empty_window_is_the_last_one_closed() {
    let state = test_state();
    no_windows(&state);
    let (_, ws) = window(&state, "main", "agent", 0, 0).await;
    save_last_session_snapshot(&state.mstore, snapshot_session(&state.mstore, false).unwrap());
    close_all_panes(&state, &ws);

    save_on_last_close(&state.mstore, &ws, None, &Default::default(), &[]);
    assert!(entry_views(&load_last_session_snapshot(&state.mstore).unwrap()).is_empty());
    assert_eq!(restored_shape(&state).await, [("agent tab".to_string(), 0)]);
}

#[tokio::test]
async fn an_empty_window_beside_one_with_panes_is_left_out() {
    let state = test_state();
    no_windows(&state);
    window(&state, "main", "agent", 0, 0).await;
    let (_, emptied) = window(&state, "window-2", "sysinfo", 10, 20).await;
    close_all_panes(&state, &emptied);

    let record = snapshot_session(&state.mstore, true).unwrap();
    assert_eq!(windows_of(&record).len(), 1);
    assert_eq!(entry_views(&record), ["agent"]);
}

/// A pane floated out of the only window: the host lists no window for the floating one, so the quit would leave its
/// row out while the main window holds nothing. Recording that window as empty would bring the pane back nowhere.
#[tokio::test]
async fn a_pane_floated_out_of_the_only_window_comes_back_after_a_quit() {
    let state = test_state();
    no_windows(&state);
    let (main_id, main_ws) = window(&state, "main", "sysinfo", 0, 0).await;
    window(&state, "floating-1", "agent", 30, 40).await;
    close_all_panes(&state, &main_ws);
    let open: std::collections::HashSet<String> = [main_id.clone()].into();

    if let Some(record) = snapshot_session_of(&state.mstore, true, Some(&open)) {
        save_last_session_snapshot(&state.mstore, record);
    }
    // The quit closes the main window; the floating window's close never reaches srv.
    state.mstore.delete::<Window>(&main_id).unwrap();
    let mut client = state.mstore.get_all::<Client>().unwrap().into_iter().next().unwrap();
    client.windowids.retain(|id| *id != main_id);
    state.mstore.update(&mut client).unwrap();

    // The next start: the first window takes a listed row, else restores the record.
    forget_windows_left_by_quit(&state.mstore);
    let client = state.mstore.get_all::<Client>().unwrap().into_iter().next().unwrap();
    let shown = match client.windowids.first() {
        Some(id) => state.mstore.get::<Window>(id).unwrap().unwrap().workspaceid,
        None => restore_last_session(&state).await.unwrap().expect("a window comes back").0,
    };
    assert_eq!(views(&state, &shown), ["agent"], "the floating pane is in the window that opens");
}

#[tokio::test]
async fn no_empty_record_is_made_while_a_subwindow_holds_a_pane() {
    let state = test_state();
    no_windows(&state);
    let (_, main_ws) = window(&state, "main", "sysinfo", 0, 0).await;
    let (sub_id, _) = window(&state, "sub", "agent", 30, 40).await;
    let mut sub = state.mstore.get::<Window>(&sub_id).unwrap().unwrap();
    sub.kind = Some("subwindow".into());
    state.mstore.update(&mut sub).unwrap();
    close_all_panes(&state, &main_ws);

    assert!(snapshot_session(&state.mstore, true).is_none());
}
