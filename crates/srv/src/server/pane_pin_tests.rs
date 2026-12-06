// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// An agent's pin and unpin of a pane (docs/specs/SPEC_PIN_TRANSFORM_FACILITY_2026_12_02.md §9).

use super::*;
use crate::server::pane_openers;
use crate::server::service::layout_intents::{place_block, Placement};
use crate::server::tests::{dispatch_apply, test_state};
use agentmux_common::ipc::{Command, Event};
use agentmux_common::place_args::PlaceArgs;
use agentmux_common::SplitPosition;

async fn said(resp: Response) -> (StatusCode, serde_json::Value) {
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

async fn new_block(state: &AppState, tab: &str) -> String {
    dispatch_apply(state, Command::CreateBlock { tab_id: tab.into(), meta: json!({ "view": "term" }) })
        .await
        .iter()
        .find_map(|e| match e {
            Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
            _ => None,
        })
        .unwrap()
}

/// A workspace of two tabs; tab 1 holds two panes side by side, tab 2 one; tab 2 is showing.
/// `(workspace, tabs, [tab 1's left pane, tab 1's right pane, tab 2's pane])`.
async fn two_tabs(state: &AppState) -> (String, Vec<String>, Vec<String>) {
    let ws = dispatch_apply(state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let (mut tabs, mut blocks) = (Vec::new(), Vec::new());
    for n in 1..=2 {
        let tab = dispatch_apply(state, Command::CreateTab { workspace_id: ws.clone(), name: format!("Tab {n}") })
            .await
            .iter()
            .find_map(|e| match e {
                Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
                _ => None,
            })
            .unwrap();
        let block = new_block(state, &tab).await;
        crate::server::service::setup_torn_off_block_layout(state, &tab, &block).await.unwrap();
        blocks.push(block.clone());
        if n == 1 {
            let right = new_block(state, &tab).await;
            let beside = Placement::Split { target_block_id: block, horizontal: true, position: SplitPosition::After, size_fraction: None, focused: false };
            place_block(state, &tab, &right, beside).await.unwrap();
            blocks.push(right);
        }
        tabs.push(tab);
    }
    state.srv_state.lock().await.workspaces.get_mut(&ws).unwrap().active_tab_id = Some(tabs[1].clone());
    (ws, tabs, blocks)
}

fn request(op: &str, target: &str) -> PanePlaceRequest {
    PanePlaceRequest { op: op.to_string(), target_id: target.to_string(), place: PlaceArgs::default(), split: None, block_id: None }
}

fn an_agent() -> String {
    format!("uid-{}", uuid::Uuid::new_v4())
}

#[tokio::test]
async fn a_pane_the_caller_did_not_open_is_refused() {
    let state = test_state();
    let (_ws, _tabs, blocks) = two_tabs(&state).await;
    let (status, body) = said(pin(&state, &an_agent(), &request("pin", &blocks[0])).await).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(body["error"].as_str().unwrap().starts_with("NOT_YOURS"), "{body}");
    let (status, _) = said(unpin(&state, &an_agent(), &request("unpin", &blocks[0])).await).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_floating_pane_is_not_pinnable() {
    let state = test_state();
    let (_ws, _tabs, blocks) = two_tabs(&state).await;
    let agent = an_agent();
    pane_openers::record(&blocks[0], &agent, true);
    let (status, body) = said(pin(&state, &agent, &request("pin", &blocks[0])).await).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body["error"].as_str().unwrap().starts_with("FLOATING"), "{body}");
}

#[tokio::test]
async fn pin_leaves_the_pane_in_its_tab_and_unpin_on_another_tab_leaves_it_there_too() {
    let state = test_state();
    let (ws, tabs, blocks) = two_tabs(&state).await;
    let agent = an_agent();
    pane_openers::record(&blocks[0], &agent, false);
    let (status, body) = said(pin(&state, &agent, &request("pin", &blocks[0])).await).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!((body["pinned"].clone(), body["tab_id"].clone()), (json!(true), json!(tabs[0])), "pinned, and still a pane of its own tab");
    assert_eq!((body["rect"]["left"].clone(), body["rect"]["height"].clone()), (json!(0.0), json!(1.0)), "the left column: {body}");
    assert_eq!(state.srv_state.lock().await.blocks[&blocks[0]].tab_id, tabs[0]);

    // Pinning it again changes nothing and says where it is.
    let (status, again) = said(pin(&state, &agent, &request("pin", &blocks[0])).await).await;
    assert_eq!((status, again), (StatusCode::OK, body));

    let (status, body) = said(unpin(&state, &agent, &request("unpin", &blocks[0])).await).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["tab_id"], json!(tabs[0]), "its own tab, not the tab that is showing (Tab 2)");
    let s = state.srv_state.lock().await;
    assert_eq!(s.workspaces[&ws].active_tab_id.as_deref(), Some(tabs[1].as_str()), "Tab 2 is the one showing");
    assert_eq!(s.blocks[&blocks[0]].tab_id, tabs[0], "the pane did not move into it");
    assert!(s.workspaces[&ws].pins.is_empty());
}

#[tokio::test]
async fn a_second_pin_and_a_lone_pane_are_refused_and_an_unpinned_pane_cannot_be_unpinned() {
    let state = test_state();
    let (ws, _tabs, blocks) = two_tabs(&state).await;
    let agent = an_agent();
    for b in &blocks {
        pane_openers::record(b, &agent, false);
    }
    let (status, lone) = said(pin(&state, &agent, &request("pin", &blocks[2])).await).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(lone["error"].as_str().unwrap().starts_with("NOT_PINNED: The only pane"), "{lone}");

    let (status, _) = said(pin(&state, &agent, &request("pin", &blocks[0])).await).await;
    assert_eq!(status, StatusCode::OK);
    let (status, second) = said(pin(&state, &agent, &request("pin", &blocks[1])).await).await;
    assert_eq!(status, StatusCode::CONFLICT, "{second}");
    assert!(second["error"].as_str().unwrap().contains(agentmux_common::pin::REFUSE_FULL), "{second}");
    assert_eq!(state.srv_state.lock().await.workspaces[&ws].pins.len(), 1);

    let (status, body) = said(unpin(&state, &agent, &request("unpin", &blocks[1])).await).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body["error"].as_str().unwrap().starts_with("NOT_PINNED"), "{body}");
}
