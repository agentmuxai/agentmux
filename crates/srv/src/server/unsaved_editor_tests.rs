// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent's close of a pane holding unsaved text, by each route that reaches srv. Its moves are in `pane_dock_tests.rs`.

use agentmux_common::api_types::{ClosePaneRequest, UiAutomationAuth, UiRunCommandRequest};
use agentmux_common::ipc::{Command, Event};
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use crate::backend::obj::Window;
use crate::sagas::pending_shutdown;
use crate::server::app_api::pane::handle_close_pane;
use crate::server::tests::{dispatch_apply, seed_tab, seed_workspace, test_state};
use crate::server::ui_shortcuts::handle_ui_run_command;
use crate::server::AppState;

struct Seeded {
    workspace: String,
    agent: String,
    editor: String,
}

async fn block(state: &AppState, tab_id: &str, meta: Value) -> String {
    let events = dispatch_apply(state, Command::CreateBlock { tab_id: tab_id.to_string(), meta }).await;
    events
        .iter()
        .find_map(|e| match e {
            Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
            _ => None,
        })
        .unwrap()
}

/// A tab holding the calling agent's pane and an Editor pane; with `in_a_window`, a window shows it.
async fn seed(state: &AppState, in_a_window: bool) -> Seeded {
    seed_view(state, in_a_window, "editor").await
}

/// [`seed`] with a pane of `view` in the Editor's place.
async fn seed_view(state: &AppState, in_a_window: bool, view: &str) -> Seeded {
    let workspace = seed_workspace(state, "w").await;
    if in_a_window {
        dispatch_apply(state, Command::CreateWindow { window_id: format!("win-{workspace}"), workspace_id: workspace.clone() }).await;
    }
    let tab = seed_tab(state, &workspace, "t").await;
    let own = block(state, &tab, Value::Null).await;
    let editor = block(state, &tab, json!({ "view": view })).await;
    let agent = format!("unsaved-{}", uuid::Uuid::new_v4());
    state.reactive_handler.register_agent(&agent, &own, Some(&tab)).unwrap();
    Seeded { workspace, agent, editor }
}

/// What the window showing `workspace` records of its Editor panes holding unsaved text.
fn says_unsaved(state: &AppState, workspace: &str, panes: &[&str]) {
    let mut row = state.mstore.get::<Window>(&format!("win-{workspace}")).unwrap().expect("the window's row");
    row.meta.insert("window:unsavedpanes".to_string(), json!(panes));
    state.mstore.update(&mut row).unwrap();
}

fn auth(state: &AppState, agent_id: &str) -> UiAutomationAuth {
    let key = state.mstore.agent_jekt_key_ensure(agent_id).unwrap();
    let ts_secs = agentmux_common::time::now_secs();
    let sig = agentmux_common::jekt_sign::sign_jekt(&key, "ui-automation-identity", agent_id, "__srv__", ts_secs, "");
    UiAutomationAuth { agent_id: agent_id.to_string(), ts_secs, sig }
}

async fn said(response: Response) -> (u16, Value) {
    let status = response.status().as_u16();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

async fn stop_pane(state: &AppState, s: &Seeded) -> (u16, Value) {
    let request = ClosePaneRequest { auth: auth(state, &s.agent), block_id: Some(s.editor.clone()), reason: None };
    said(handle_close_pane(State(state.clone()), None, Json(request)).await.into_response()).await
}

async fn still_there(state: &AppState, block_id: &str) -> bool {
    state.srv_state.lock().await.blocks.contains_key(block_id)
}

#[tokio::test]
async fn stop_pane_leaves_an_editor_that_holds_unsaved_text() {
    let state = test_state();
    let s = seed(&state, true).await;

    // The window has not said, then says this pane holds unsaved text: nothing is asked of the person, and it stays.
    let (status, body) = stop_pane(&state, &s).await;
    assert_eq!(status, 409, "{body}");
    assert!(body["error"].as_str().unwrap().starts_with("UNSAVED_UNKNOWN:"), "{body}");
    says_unsaved(&state, &s.workspace, &[s.editor.as_str()]);
    let (status, body) = stop_pane(&state, &s).await;
    assert_eq!(status, 409, "{body}");
    assert!(body["error"].as_str().unwrap().starts_with("UNSAVED:"), "{body}");
    assert!(still_there(&state, &s.editor).await);

    // Saved: the close waits for its user, as any other.
    says_unsaved(&state, &s.workspace, &[]);
    let (status, body) = stop_pane(&state, &s).await;
    assert_eq!(status, 202, "{body}");
    pending_shutdown::keep(&state, &s.editor, body["request_id"].as_str().unwrap());
}

#[tokio::test]
async fn the_close_command_leaves_an_editor_that_holds_unsaved_text() {
    let state = test_state();
    let s = seed(&state, true).await;
    says_unsaved(&state, &s.workspace, &[s.editor.as_str()]);

    let request = UiRunCommandRequest { auth: auth(&state, &s.agent), command: "pane:close".into(), target: Some(s.editor.clone()) };
    let (status, body) = said(handle_ui_run_command(State(state.clone()), None, Json(request)).await.into_response()).await;
    assert_eq!(status, 409, "{body}");
    assert!(body.to_string().contains("UNSAVED:"), "{body}");
    assert!(still_there(&state, &s.editor).await);
}

#[tokio::test]
async fn text_typed_while_the_close_waits_keeps_the_pane() {
    let state = test_state();
    let s = seed(&state, true).await;
    says_unsaved(&state, &s.workspace, &[]);
    let (status, body) = stop_pane(&state, &s).await;
    assert_eq!(status, 202, "{body}");
    let request_id = body["request_id"].as_str().unwrap().to_string();

    says_unsaved(&state, &s.workspace, &[s.editor.as_str()]);
    pending_shutdown::expire_now(&request_id);
    let ended = pending_shutdown::settled(&request_id).await;
    assert_eq!(ended.status, "failed");
    assert!(ended.error.as_deref().is_some_and(|e| e.starts_with("UNSAVED:")), "{:?}", ended.error);
    assert!(still_there(&state, &s.editor).await);
    // The pane is told it did not close, after the banner went for a close that was starting.
    let told = state.broker.read_event_history(pending_shutdown::EVENT_SHUTDOWN_PENDING_CLEARED, &format!("block:{}", s.editor), 8);
    let last = told.into_iter().filter_map(|e| e.data).last().expect("a cleared event");
    assert_eq!(last["outcome"], "failed", "{last}");
}

#[tokio::test]
async fn an_editor_no_window_shows_closes_as_any_pane() {
    let state = test_state();
    let s = seed(&state, false).await;
    let (status, body) = stop_pane(&state, &s).await;
    assert_eq!(status, 202, "{body}");
    let request_id = body["request_id"].as_str().unwrap().to_string();
    pending_shutdown::expire_now(&request_id);
    assert_eq!(pending_shutdown::settled(&request_id).await.status, "shut_down");
}

#[tokio::test]
async fn stop_pane_leaves_a_pane_of_another_kind_that_holds_typed_text() {
    for view in ["atlas", "drone", "kanban", "memory", "swarm"] {
        let state = test_state();
        let s = seed_view(&state, true, view).await;
        let (status, body) = stop_pane(&state, &s).await;
        assert_eq!(status, 409, "{view}: {body}");
        assert!(body["error"].as_str().unwrap().starts_with("UNSAVED_UNKNOWN:"), "{view}: {body}");

        says_unsaved(&state, &s.workspace, &[s.editor.as_str()]);
        let (status, body) = stop_pane(&state, &s).await;
        assert_eq!(status, 409, "{view}: {body}");
        assert!(body["error"].as_str().unwrap().starts_with("UNSAVED:"), "{view}: {body}");
        assert!(still_there(&state, &s.editor).await, "{view}");
    }
}

#[tokio::test]
async fn a_pane_nothing_is_typed_in_closes_where_its_window_has_not_said() {
    let state = test_state();
    let s = seed_view(&state, true, "help").await;
    let (status, body) = stop_pane(&state, &s).await;
    assert_eq!(status, 202, "{body}");
    pending_shutdown::keep(&state, &s.editor, body["request_id"].as_str().unwrap());
}
