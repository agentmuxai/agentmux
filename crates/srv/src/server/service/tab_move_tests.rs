// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `MoveBlockToTab` and `PromoteBlockToTab`: what each answers, which tabs it leaves, and when it closes
//! the tab it emptied.

use agentmux_common::ipc::{Command, Event};
use serde_json::json;

use super::tab_move::{handle_move_block_to_tab, handle_move_tab_to_workspace, handle_promote_block_to_tab};
use crate::backend::obj::{Tab, Workspace, OTYPE_TAB, OTYPE_WORKSPACE};
use crate::backend::service::{WebCallType, WebReturnType};
use crate::server::tests::{dispatch_apply, test_state};
use crate::server::AppState;

async fn new_workspace(state: &AppState) -> String {
    let ws = dispatch_apply(state, Command::CreateWorkspace { name: "w".into() }).await;
    let Some(Event::WorkspaceCreated { workspace_id, .. }) = ws.first() else { panic!("{ws:?}") };
    workspace_id.clone()
}

async fn new_tab(state: &AppState, ws_id: &str) -> String {
    let events = dispatch_apply(state, Command::CreateTab { workspace_id: ws_id.to_string(), name: "t".into() }).await;
    events
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .expect("TabCreated")
}

async fn new_block(state: &AppState, tab_id: &str) -> String {
    let events =
        dispatch_apply(state, Command::CreateBlock { tab_id: tab_id.to_string(), meta: serde_json::Value::Null }).await;
    events
        .iter()
        .find_map(|e| match e {
            Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
            _ => None,
        })
        .expect("BlockCreated")
}

fn call(method: &str, args: Vec<serde_json::Value>) -> WebCallType {
    WebCallType { service: "workspace".into(), method: method.into(), uicontext: None, args }
}

async fn promote(state: &AppState, args: Vec<serde_json::Value>) -> WebReturnType {
    handle_promote_block_to_tab(state, &call("PromoteBlockToTab", args)).await
}

async fn move_block(state: &AppState, args: Vec<serde_json::Value>) -> WebReturnType {
    handle_move_block_to_tab(state, &call("MoveBlockToTab", args)).await
}

fn tab(state: &AppState, tab_id: &str) -> Option<Tab> {
    state.mstore.get::<Tab>(tab_id).unwrap()
}

fn workspace(state: &AppState, ws_id: &str) -> Workspace {
    state.mstore.must_get::<Workspace>(ws_id).unwrap()
}

/// A workspace with a source tab holding two blocks, and a second, empty tab.
async fn two_tabs(state: &AppState) -> (String, String, String, Vec<String>) {
    let ws_id = new_workspace(state).await;
    let source = new_tab(state, &ws_id).await;
    let other = new_tab(state, &ws_id).await;
    let a = new_block(state, &source).await;
    let b = new_block(state, &source).await;
    (ws_id, source, other, vec![a, b])
}

#[tokio::test]
async fn promote_without_its_arguments_is_refused() {
    let state = test_state();
    assert!(!promote(&state, vec![]).await.success);
    assert!(!promote(&state, vec![json!("ws")]).await.success);
    assert!(!promote(&state, vec![json!("ws"), json!("blk")]).await.success);
}

#[tokio::test]
async fn promote_of_an_unknown_block_is_refused() {
    let state = test_state();
    let (ws_id, source, _, _) = two_tabs(&state).await;
    let answer = promote(&state, vec![json!(ws_id), json!("no-such-block"), json!(source)]).await;
    assert!(!answer.success);
    assert!(answer.error.unwrap().contains("not found"));
}

#[tokio::test]
async fn promote_moves_the_block_to_a_new_active_tab() {
    let state = test_state();
    let (ws_id, source, _, blocks) = two_tabs(&state).await;
    let answer = promote(&state, vec![json!(ws_id), json!(blocks[0]), json!(source)]).await;
    assert!(answer.success, "{:?}", answer.error);
    let new_tab_id = answer.data.as_ref().and_then(|d| d.as_str()).expect("the new tab's id").to_string();

    assert_eq!(tab(&state, &new_tab_id).unwrap().blockids, vec![blocks[0].clone()]);
    assert_eq!(tab(&state, &source).unwrap().blockids, vec![blocks[1].clone()]);
    let ws = workspace(&state, &ws_id);
    assert_eq!(ws.activetabid, new_tab_id);
    assert!(ws.tabids.contains(&source), "a source tab that still has a block stays");

    let updates = answer.updates.expect("updates");
    let kinds: Vec<(&str, &str)> = updates.iter().map(|u| (u.otype.as_str(), u.oid.as_str())).collect();
    assert_eq!(
        kinds,
        vec![(OTYPE_TAB, new_tab_id.as_str()), (OTYPE_TAB, source.as_str()), (OTYPE_WORKSPACE, ws_id.as_str())]
    );
}

#[tokio::test]
async fn promote_of_the_last_block_closes_the_emptied_source_tab() {
    let state = test_state();
    let ws_id = new_workspace(&state).await;
    let source = new_tab(&state, &ws_id).await;
    let block = new_block(&state, &source).await;
    let answer = promote(&state, vec![json!(ws_id), json!(block), json!(source)]).await;
    assert!(answer.success, "{:?}", answer.error);
    assert!(tab(&state, &source).is_none(), "the emptied source tab is deleted");
    assert!(!workspace(&state, &ws_id).tabids.contains(&source));
}

#[tokio::test]
async fn promote_of_the_last_block_keeps_the_source_tab_when_auto_close_is_off() {
    let state = test_state();
    let ws_id = new_workspace(&state).await;
    let source = new_tab(&state, &ws_id).await;
    let block = new_block(&state, &source).await;
    let answer = promote(&state, vec![json!(ws_id), json!(block), json!(source), json!(false)]).await;
    assert!(answer.success, "{:?}", answer.error);
    assert!(tab(&state, &source).unwrap().blockids.is_empty());
    assert!(workspace(&state, &ws_id).tabids.contains(&source));
}

#[tokio::test]
async fn move_without_its_arguments_is_refused() {
    let state = test_state();
    assert!(!move_block(&state, vec![]).await.success);
    assert!(!move_block(&state, vec![json!("ws"), json!("blk"), json!("src")]).await.success);
}

#[tokio::test]
async fn move_to_the_same_tab_changes_nothing() {
    let state = test_state();
    let (ws_id, source, _, blocks) = two_tabs(&state).await;
    let answer = move_block(&state, vec![json!(ws_id), json!(blocks[0]), json!(source), json!(source)]).await;
    assert!(answer.success, "{:?}", answer.error);
    assert!(answer.updates.is_none());
    assert_eq!(tab(&state, &source).unwrap().blockids, blocks);
}

#[tokio::test]
async fn move_appends_the_block_to_the_destination_and_answers_with_both_tabs() {
    let state = test_state();
    let (ws_id, source, other, blocks) = two_tabs(&state).await;
    let answer = move_block(&state, vec![json!(ws_id), json!(blocks[0]), json!(source), json!(other)]).await;
    assert!(answer.success, "{:?}", answer.error);
    assert_eq!(tab(&state, &other).unwrap().blockids, vec![blocks[0].clone()]);
    assert_eq!(tab(&state, &source).unwrap().blockids, vec![blocks[1].clone()]);
    let updates = answer.updates.expect("updates");
    let kinds: Vec<(&str, &str)> = updates.iter().map(|u| (u.otype.as_str(), u.oid.as_str())).collect();
    assert_eq!(kinds, vec![(OTYPE_TAB, source.as_str()), (OTYPE_TAB, other.as_str()), (OTYPE_WORKSPACE, ws_id.as_str())]);
}

#[tokio::test]
async fn move_of_the_last_block_closes_the_emptied_source_tab() {
    let state = test_state();
    let ws_id = new_workspace(&state).await;
    let source = new_tab(&state, &ws_id).await;
    let other = new_tab(&state, &ws_id).await;
    let block = new_block(&state, &source).await;
    let answer = move_block(&state, vec![json!(ws_id), json!(block), json!(source), json!(other)]).await;
    assert!(answer.success, "{:?}", answer.error);
    assert!(tab(&state, &source).is_none());
    assert_eq!(tab(&state, &other).unwrap().blockids, vec![block]);
}

#[tokio::test]
async fn move_of_the_last_block_keeps_the_source_tab_when_auto_close_is_off() {
    let state = test_state();
    let ws_id = new_workspace(&state).await;
    let source = new_tab(&state, &ws_id).await;
    let other = new_tab(&state, &ws_id).await;
    let block = new_block(&state, &source).await;
    let answer = move_block(&state, vec![json!(ws_id), json!(block), json!(source), json!(other), json!(false)]).await;
    assert!(answer.success, "{:?}", answer.error);
    assert!(tab(&state, &source).unwrap().blockids.is_empty());
}

/// A tab close holds its window's lock from the last-tab check to the delete, seconds when an agent is slow to stop. A tab
/// dragged out meanwhile would leave the closing one as the last: refused, with its agents stopped already.
#[tokio::test]
async fn a_tab_is_not_dragged_out_of_a_window_while_another_of_its_tabs_closes() {
    let state = test_state();
    let (from, to) = (new_workspace(&state).await, new_workspace(&state).await);
    let (_closing, dragged) = (new_tab(&state, &from).await, new_tab(&state, &from).await);
    let call = call("MoveTabToWorkspace", vec![json!(dragged), json!(from), json!(to)]);
    let closing = crate::sagas::close_pane::workspace_close_lock(&from).await;
    let early = tokio::time::timeout(std::time::Duration::from_millis(200), handle_move_tab_to_workspace(&state, &call)).await;
    assert!(early.is_err(), "it waits for the close: {early:?}");
    assert!(state.srv_state.lock().await.workspaces[&from].tab_ids.contains(&dragged));
    drop(closing);
    let moved = handle_move_tab_to_workspace(&state, &call).await;
    assert!(moved.success, "{:?}", moved.error);
    assert!(state.srv_state.lock().await.workspaces[&to].tab_ids.contains(&dragged));
}

/// With a tab to spare the close can't be left with the last one: the drag goes through at once.
#[tokio::test]
async fn a_tab_dragged_out_of_a_window_of_three_does_not_wait_for_a_close() {
    let state = test_state();
    let (from, to) = (new_workspace(&state).await, new_workspace(&state).await);
    let (_closing, dragged, _left) = (new_tab(&state, &from).await, new_tab(&state, &from).await, new_tab(&state, &from).await);
    let call = call("MoveTabToWorkspace", vec![json!(dragged), json!(from), json!(to)]);
    let _close = crate::sagas::close_pane::workspace_close_lock(&from).await;
    let moved = tokio::time::timeout(std::time::Duration::from_secs(5), handle_move_tab_to_workspace(&state, &call)).await.expect("it doesn't wait");
    assert!(moved.success, "{:?}", moved.error);
    assert!(state.srv_state.lock().await.workspaces[&to].tab_ids.contains(&dragged));
}
