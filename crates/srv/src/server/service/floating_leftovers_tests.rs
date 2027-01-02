// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Floating panes left with no window by a quit, and what the next start makes of them.

use serde_json::{json, Value};

use super::{note_floater, settle};
use crate::backend::obj::{Tab, Window, Workspace};
use crate::backend::service::WebCallType;
use crate::backend::storage::user_workspaces::UserWorkspaceRow;
use crate::server::service::layout_helpers::setup_torn_off_stack_layout;
use crate::server::service::session_closed::{closed_entries, list_orphaned};
use crate::server::service::window_create::handle_create_window;
use crate::server::pane_openers::record_floating;
use crate::server::tests::test_state;
use crate::server::AppState;

/// The first window's workspace and its tab.
async fn main_window(state: &AppState, label: &str) -> (String, String) {
    let args = vec![Value::Null, json!(""), json!(label)];
    let call = WebCallType { service: "window".to_string(), method: "CreateWindow".to_string(), uicontext: None, args };
    let ret = handle_create_window(state, &call).await;
    let win: Window = serde_json::from_value(ret.data.expect("CreateWindow")).unwrap();
    let ws = state.mstore.get::<Workspace>(&win.workspaceid).unwrap().unwrap();
    (ws.oid, ws.tabids[0].clone())
}

/// A pane floated from `tab` as an agent's open floats one, with no window for it: what a quit leaves.
async fn floated(state: &AppState, ws: &str, tab: &str, meta: Value) -> (String, String) {
    let block = crate::server::service::create_block_in_tab(state, tab, meta, "test").await.unwrap();
    let saga = crate::sagas::tear_off_block::run(state, block.clone(), tab.to_string(), ws.to_string()).await.unwrap();
    let new_ws = saga["new_workspace_id"].as_str().unwrap().to_string();
    let new_tab = saga["new_tab_id"].as_str().unwrap();
    crate::server::service::setup_torn_off_block_layout(state, new_tab, &block).await.unwrap();
    note_floater(state, &block, tab, ws, &new_ws).await;
    (block, new_ws)
}

fn in_tab(state: &AppState, tab: &str, block: &str) -> bool {
    state.mstore.get::<Tab>(tab).unwrap().unwrap().blockids.iter().any(|b| b == block)
}

fn listed(state: &AppState, ws: &str) -> bool {
    closed_entries(&state.mstore).iter().any(|e| e["workspaceid"] == ws)
}

#[tokio::test]
async fn a_floating_pane_a_quit_left_goes_back_to_its_tab_and_is_no_closed_window() {
    let state = test_state();
    let (ws, tab) = main_window(&state, "main").await;
    let (block, floating) = floated(&state, &ws, &tab, json!({ "view": "browser", "pane:openedbyagent": "a" })).await;

    settle(&state, &ws).await;
    list_orphaned(&state.mstore, &ws);

    assert!(in_tab(&state, &tab, &block), "on screen at the quit: it comes back, in its tab");
    assert!(state.mstore.get::<Workspace>(&floating).unwrap().is_none());
    assert!(!listed(&state, &floating));
}

#[tokio::test]
async fn a_docked_back_stack_keeps_its_order_and_the_tab_on_show() {
    let state = test_state();
    let (ws, tab) = main_window(&state, "main").await;
    let (first, floating) = floated(&state, &ws, &tab, json!({ "view": "editor" })).await;
    let floating_tab = state.mstore.get::<Workspace>(&floating).unwrap().unwrap().tabids[0].clone();
    let meta = json!({ "view": "term" });
    let second = crate::server::service::create_block_in_tab(&state, &floating_tab, meta, "test").await.unwrap();
    // The later tab moved to the front of the pane, the earlier one on show.
    let members = [second.clone(), first.clone()];
    setup_torn_off_stack_layout(&state, &floating_tab, &first, &members).await.unwrap();

    settle(&state, &ws).await;

    let srv = state.srv_state.lock().await;
    let root = srv.tabs[&tab].rootnode.as_ref().expect("target tree");
    let leaf = crate::backend::layout::find_leaf_containing_block(root, &first);
    let pane = leaf.and_then(|n| n.data.as_ref()).expect("docked pane");
    assert_eq!(pane.block_stack, members);
    assert_eq!(pane.block_id, first);
}

#[tokio::test]
async fn an_old_leftover_goes_only_when_nothing_in_it_is_the_persons() {
    let state = test_state();
    let (ws, tab) = main_window(&state, "main").await;
    let (browser, page_ws) = floated(&state, &ws, &tab, json!({ "view": "browser", "pane:openedbyagent": "a" })).await;
    record_floating(&browser, "a", false, None);
    // Taken over: the key stays on the block, the record that the agent holds it does not.
    let (taken, _) = floated(&state, &ws, &tab, json!({ "view": "browser", "pane:openedbyagent": "a" })).await;
    let (agent, agent_ws) = floated(&state, &ws, &tab, json!({ "view": "agent", "agentId": "uid-1" })).await;
    let (editor, editor_ws) = floated(&state, &ws, &tab, json!({ "view": "editor" })).await;
    list_orphaned(&state.mstore, &ws);
    assert!(listed(&state, &page_ws) && listed(&state, &agent_ws), "as an older build listed them");

    settle(&state, &ws).await;

    assert!(!in_tab(&state, &tab, &browser), "an agent's old page goes");
    assert!(in_tab(&state, &tab, &taken), "a page the person took over stays");
    assert!(in_tab(&state, &tab, &agent), "an agent stays reachable");
    assert!(in_tab(&state, &tab, &editor), "what may hold unsaved text stays");
    assert!(!listed(&state, &page_ws) && !listed(&state, &agent_ws) && !listed(&state, &editor_ws));
}

#[tokio::test]
async fn a_background_session_is_never_brought_onto_the_screen() {
    let state = test_state();
    let (ws, tab) = main_window(&state, "main").await;
    let (page, _) = floated(&state, &ws, &tab, json!({ "view": "browser", "pane:openedbyagent": "a" })).await;
    record_floating(&page, "a", true, None);

    settle(&state, &ws).await;

    assert!(!in_tab(&state, &tab, &page));
}

#[tokio::test]
async fn a_lost_window_with_a_docked_agent_page_is_not_deleted() {
    let state = test_state();
    let (ws, _) = main_window(&state, "main").await;
    let (other, other_tab) = main_window(&state, "window-2").await;
    let mut emptied = state.mstore.get::<Tab>(&other_tab).unwrap().unwrap();
    emptied.blockids.clear();
    state.mstore.update(&mut emptied).unwrap();
    let meta = json!({ "view": "browser", "pane:openedbyagent": "a" });
    let page = crate::server::service::create_block_in_tab(&state, &other_tab, meta, "test").await.unwrap();
    crate::server::pane_openers::record(&page, "a", false);
    let mut client = state.mstore.get_all::<crate::backend::obj::Client>().unwrap().remove(0);
    client.windowids.retain(|id| state.mstore.get::<Window>(id).unwrap().is_some_and(|w| w.workspaceid != other));
    state.mstore.update(&mut client).unwrap();
    list_orphaned(&state.mstore, &ws);

    settle(&state, &ws).await;

    assert!(in_tab(&state, &other_tab, &page) && listed(&state, &other));
}

#[tokio::test]
async fn an_ordinary_closed_window_stays_listed() {
    let state = test_state();
    let (ws, _) = main_window(&state, "main").await;
    let (other, other_tab) = main_window(&state, "window-2").await;
    crate::server::service::create_block_in_tab(&state, &other_tab, json!({ "view": "editor" }), "test").await.unwrap();
    // Its window is gone; the first window's is not.
    let mut client = state.mstore.get_all::<crate::backend::obj::Client>().unwrap().remove(0);
    client.windowids.retain(|id| state.mstore.get::<Window>(id).unwrap().is_some_and(|w| w.workspaceid != other));
    state.mstore.update(&mut client).unwrap();
    list_orphaned(&state.mstore, &ws);

    settle(&state, &ws).await;

    assert!(listed(&state, &other));
}

#[tokio::test]
async fn a_floating_pane_the_person_closed_stays_a_closed_window() {
    let state = test_state();
    let (ws, tab) = main_window(&state, "main").await;
    let (block, floating) = floated(&state, &ws, &tab, json!({ "view": "editor" })).await;
    let call = |method: &str, args: Vec<Value>| WebCallType { service: "window".to_string(), method: method.to_string(), uicontext: None, args };
    let open = call("CreateWindow", vec![Value::Null, json!(floating), json!("floating-1")]);
    let win: Window = serde_json::from_value(handle_create_window(&state, &open).await.data.expect("CreateWindow")).unwrap();
    assert_eq!(win.workspaceid, floating);
    let close = call("CloseWindow", vec![json!(win.oid)]);
    assert!(crate::server::service::window::handle_window_service(&state, &close).await.success);
    assert!(listed(&state, &floating));

    settle(&state, &ws).await;

    assert!(!in_tab(&state, &tab, &block), "what the person closed is back on screen");
    assert!(listed(&state, &floating));
}

#[tokio::test]
async fn a_pane_floated_in_another_user_workspace_goes_back_there() {
    let state = test_state();
    let (home_ws, home_tab) = main_window(&state, "main").await;
    let (block, _) = floated(&state, &home_ws, &home_tab, json!({ "view": "editor" })).await;
    let (open_ws, open_tab) = main_window(&state, "window-2").await;
    // The user workspace that was switched away from names its window; a floating pane is in no record.
    let record = json!({ "windows": [{ "workspaceid": home_ws, "state": "open", "tabs": [] }] }).to_string();
    let left = UserWorkspaceRow { id: "left".into(), name: "Left".into(), record: Some(record), ..Default::default() };
    state.mstore.user_workspace_insert(&left).unwrap();
    let mut client = state.mstore.get_all::<crate::backend::obj::Client>().unwrap().remove(0);
    client.windowids.retain(|id| state.mstore.get::<Window>(id).unwrap().is_some_and(|w| w.workspaceid == open_ws));
    state.mstore.update(&mut client).unwrap();

    settle(&state, &open_ws).await;

    assert!(!in_tab(&state, &open_tab, &block), "moved into the open workspace");
    assert!(in_tab(&state, &home_tab, &block));
}
