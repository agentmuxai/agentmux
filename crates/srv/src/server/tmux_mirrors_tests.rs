// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the person chooses for a mirrored window reaches its mirror, or says it could not.

use super::tmux_mirrors::window;
use crate::backend::rpc_types::TmuxWindowReq;

fn req(window: &str, action: &str) -> TmuxWindowReq {
    TmuxWindowReq {
        connection: "local".into(),
        session: "no-such-session".into(),
        window: window.into(),
        action: action.into(),
        cols: None,
        rows: None,
    }
}

#[test]
fn a_choice_for_a_session_that_is_not_mirrored_is_not_sent() {
    assert!(!window(req("@2", "hide")).unwrap().sent);
    assert!(!window(req("@2", "kill")).unwrap().sent);
}

#[test]
fn a_window_that_is_not_an_id_and_an_action_that_is_not_a_choice_are_refused() {
    assert!(window(req("work", "hide")).unwrap_err().contains("not a tmux window id"));
    assert!(window(req("@2", "close")).unwrap_err().contains("hide, kill or resize"));
}

#[test]
fn a_resize_needs_a_size_in_cells_and_is_not_sent_to_a_session_that_is_not_mirrored() {
    assert!(window(req("@2", "resize")).unwrap_err().contains("needs cols and rows"));
    let sized = |cols, rows| TmuxWindowReq { cols, rows, ..req("@2", "resize") };
    assert!(window(sized(Some(0), Some(30))).is_err());
    assert!(window(sized(Some(100), Some(5000))).is_err());
    assert!(!window(sized(Some(100), Some(30))).unwrap().sent);
}

#[tokio::test]
async fn after_a_restart_the_tabs_of_mirrors_that_are_gone_are_removed_and_the_others_stay() {
    use super::tmux_host::TmuxHost;
    use super::tmux_mirrors::sweep_stale_tabs;
    use crate::backend::obj::Tab;
    use crate::backend::tmux_control::{Meta, MirrorHost};
    use crate::server::tests::test_state;
    use agentmux_common::ipc::{Command, Event};

    let state = test_state();
    let events = crate::server::service::dispatch_to_reducer(&state, Command::CreateWorkspace { name: "w".into() }).await;
    for event in &events {
        crate::persist_subscriber::apply_event_to_mstore(event, &state.mstore).unwrap();
    }
    let workspace_id = events
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .expect("a workspace");
    let host = TmuxHost::new(state.clone(), workspace_id);
    let mut mirrored = Meta::new();
    mirrored.insert("tmux:session".into(), serde_json::json!("work"));
    let plain = host.create_tab("plain".into(), Meta::new()).await.unwrap();
    let stale = host.create_tab("stale".into(), mirrored).await.unwrap();

    assert_eq!(sweep_stale_tabs(&state).await, 1);

    assert!(state.mstore.get::<Tab>(&stale).unwrap().is_none(), "the tab of the mirror that is gone is removed");
    assert!(state.mstore.get::<Tab>(&plain).unwrap().is_some(), "an ordinary tab stays");
}
