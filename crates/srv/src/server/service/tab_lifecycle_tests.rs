// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `CreateTab` through the reducer: what it answers, what it leaves in the store, and when it makes the new tab active.

use agentmux_common::ipc::{Command, Event};
use serde_json::json;

use super::handle_create_tab;
use crate::backend::obj::{Tab, Workspace, OTYPE_TAB, OTYPE_WORKSPACE};
use crate::backend::service::{WebCallType, WebReturnType};
use crate::server::tests::{dispatch_apply, test_state};
use crate::server::AppState;

async fn new_workspace(state: &AppState) -> String {
    let ws = dispatch_apply(state, Command::CreateWorkspace { name: "w".into() }).await;
    let Some(Event::WorkspaceCreated { workspace_id, .. }) = ws.first() else { panic!("{ws:?}") };
    workspace_id.clone()
}

async fn create(state: &AppState, args: Vec<serde_json::Value>) -> WebReturnType {
    let call = WebCallType { service: "workspace".into(), method: "CreateTab".into(), uicontext: None, args };
    handle_create_tab(state, &call).await
}

fn tab_id_of(answer: &WebReturnType) -> String {
    answer.data.as_ref().and_then(|d| d.as_str()).expect("the new tab's id").to_string()
}

fn workspace(state: &AppState, ws_id: &str) -> Workspace {
    state.mstore.must_get::<Workspace>(ws_id).unwrap()
}

#[tokio::test]
async fn a_call_without_a_workspace_id_is_refused() {
    let state = test_state();
    let answer = create(&state, vec![]).await;
    assert!(!answer.success);
    assert!(answer.error.is_some());
}

#[tokio::test]
async fn an_unknown_workspace_is_refused_with_the_reducers_reason_not_the_generic_one() {
    let state = test_state();
    let answer = create(&state, vec![json!("no-such-workspace"), json!("t")]).await;
    assert!(!answer.success);
    let error = answer.error.unwrap();
    assert!(!error.contains("did not emit TabCreated"), "{error}");
}

#[tokio::test]
async fn a_new_tab_is_answered_by_its_id_with_the_tab_and_workspace_updates() {
    let state = test_state();
    let ws_id = new_workspace(&state).await;
    let answer = create(&state, vec![json!(ws_id), json!("first")]).await;
    assert!(answer.success, "{:?}", answer.error);
    let tab_id = tab_id_of(&answer);
    let updates = answer.updates.expect("updates");
    let kinds: Vec<(&str, &str)> = updates.iter().map(|u| (u.otype.as_str(), u.oid.as_str())).collect();
    assert_eq!(kinds, vec![(OTYPE_TAB, tab_id.as_str()), (OTYPE_WORKSPACE, ws_id.as_str())]);
    assert!(updates.iter().all(|u| u.updatetype == "update" && u.obj.is_some()));
}

#[tokio::test]
async fn the_new_tab_is_stored_named_and_listed_in_its_workspace() {
    let state = test_state();
    let ws_id = new_workspace(&state).await;
    let tab_id = tab_id_of(&create(&state, vec![json!(ws_id), json!("first")]).await);
    assert_eq!(state.mstore.must_get::<Tab>(&tab_id).unwrap().name, "first");
    assert!(workspace(&state, &ws_id).tabids.contains(&tab_id));
}

#[tokio::test]
async fn the_first_tab_is_active_without_being_asked() {
    let state = test_state();
    let ws_id = new_workspace(&state).await;
    let tab_id = tab_id_of(&create(&state, vec![json!(ws_id), json!("first"), json!(false)]).await);
    assert_eq!(workspace(&state, &ws_id).activetabid, tab_id);
}

#[tokio::test]
async fn a_later_tab_becomes_active_by_default_and_when_asked() {
    let state = test_state();
    let ws_id = new_workspace(&state).await;
    create(&state, vec![json!(ws_id), json!("first")]).await;
    let by_default = tab_id_of(&create(&state, vec![json!(ws_id), json!("second")]).await);
    assert_eq!(workspace(&state, &ws_id).activetabid, by_default);
    let asked = tab_id_of(&create(&state, vec![json!(ws_id), json!("third"), json!(true)]).await);
    assert_eq!(workspace(&state, &ws_id).activetabid, asked);
}

#[tokio::test]
async fn a_later_tab_stays_inactive_when_activation_is_declined() {
    let state = test_state();
    let ws_id = new_workspace(&state).await;
    let first = tab_id_of(&create(&state, vec![json!(ws_id), json!("first")]).await);
    let second = tab_id_of(&create(&state, vec![json!(ws_id), json!("second"), json!(false)]).await);
    let ws = workspace(&state, &ws_id);
    assert_eq!(ws.activetabid, first);
    assert_eq!(ws.tabids, vec![first, second]);
}

#[tokio::test]
async fn an_empty_name_gets_the_next_free_tab_number_and_a_taken_name_is_suffixed() {
    let state = test_state();
    let ws_id = new_workspace(&state).await;
    let unnamed = tab_id_of(&create(&state, vec![json!(ws_id), json!("")]).await);
    assert!(state.mstore.must_get::<Tab>(&unnamed).unwrap().name.starts_with("Tab "));
    let one = tab_id_of(&create(&state, vec![json!(ws_id), json!("dup")]).await);
    let two = tab_id_of(&create(&state, vec![json!(ws_id), json!("dup")]).await);
    assert_eq!(state.mstore.must_get::<Tab>(&one).unwrap().name, "dup");
    assert_ne!(state.mstore.must_get::<Tab>(&two).unwrap().name, "dup");
}
