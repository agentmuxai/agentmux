// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// An agent's pin and unpin of a pane (docs/specs/SPEC_PIN_PANE_TO_WINDOW_2026_11_23.md §7).

use super::*;
use crate::server::pane_openers;
use crate::server::tests::test_state;
use agentmux_common::ipc::{Command, Event};
use agentmux_common::place_args::PlaceArgs;

async fn said(resp: Response) -> (StatusCode, serde_json::Value) {
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

async fn dispatch_apply(state: &AppState, cmd: Command) -> Vec<Event> {
    let evs = crate::server::service::dispatch_to_reducer(state, cmd).await;
    for ev in &evs {
        crate::persist_subscriber::apply_event_to_mstore(ev, &state.mstore).unwrap();
    }
    evs
}

/// A workspace of two tabs, each with one pane placed in its layout; tab 2 is showing. `(workspace, tabs, blocks)`.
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
        let block = dispatch_apply(state, Command::CreateBlock { tab_id: tab.clone(), meta: json!({ "view": "term" }) })
            .await
            .iter()
            .find_map(|e| match e {
                Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
                _ => None,
            })
            .unwrap();
        crate::server::service::setup_torn_off_block_layout(state, &tab, &block).await.unwrap();
        tabs.push(tab);
        blocks.push(block);
    }
    state.srv_state.lock().await.workspaces.get_mut(&ws).unwrap().active_tab_id = Some(tabs[1].clone());
    (ws, tabs, blocks)
}

fn request(op: &str, target: &str, edge: Option<&str>, size: Option<f64>) -> PanePlaceRequest {
    PanePlaceRequest {
        op: op.to_string(),
        target_id: target.to_string(),
        place: PlaceArgs::default(),
        split: None,
        block_id: None,
        edge: edge.map(str::to_string),
        size,
    }
}

fn an_agent() -> String {
    format!("uid-{}", uuid::Uuid::new_v4())
}

#[tokio::test]
async fn a_pane_the_caller_did_not_open_is_refused() {
    let state = test_state();
    let (_ws, _tabs, blocks) = two_tabs(&state).await;
    let (status, body) = said(pin(&state, &an_agent(), &request("pin", &blocks[0], None, None)).await).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(body["error"].as_str().unwrap().starts_with("NOT_YOURS"), "{body}");
    let (status, _) = said(unpin(&state, &an_agent(), &request("unpin", &blocks[0], None, None)).await).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_floating_pane_is_not_pinnable() {
    let state = test_state();
    let (_ws, _tabs, blocks) = two_tabs(&state).await;
    let agent = an_agent();
    pane_openers::record(&blocks[0], &agent, true);
    let (status, body) = said(pin(&state, &agent, &request("pin", &blocks[0], None, None)).await).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body["error"].as_str().unwrap().starts_with("FLOATING"), "{body}");
}

#[tokio::test]
async fn a_bad_edge_is_refused_and_pins_nothing() {
    let state = test_state();
    let (ws, _tabs, blocks) = two_tabs(&state).await;
    let agent = an_agent();
    pane_openers::record(&blocks[0], &agent, false);
    let (status, _) = said(pin(&state, &agent, &request("pin", &blocks[0], Some("middle"), None)).await).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(state.srv_state.lock().await.workspaces[&ws].pins.is_empty());
}

#[tokio::test]
async fn pin_puts_the_pane_in_the_band_and_unpin_puts_it_in_the_tab_that_is_showing() {
    let state = test_state();
    let (ws, tabs, blocks) = two_tabs(&state).await;
    let agent = an_agent();
    pane_openers::record(&blocks[0], &agent, false);
    let (status, body) = said(pin(&state, &agent, &request("pin", &blocks[0], Some("top"), Some(0.2))).await).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!((body["pinned"].clone(), body["edge"].clone(), body["size"].clone()), (json!(true), json!("top"), json!(0.2)));
    {
        let s = state.srv_state.lock().await;
        let shelf = s.workspaces[&ws].pin_shelf_tab_id.clone().expect("the first pin makes the shelf");
        assert_eq!(s.blocks[&blocks[0]].tab_id, shelf);
    }
    // Pinning it again changes nothing and says where it is.
    let (status, again) = said(pin(&state, &agent, &request("pin", &blocks[0], Some("left"), None)).await).await;
    assert_eq!((status, again["edge"].clone()), (StatusCode::OK, json!("top")));

    let (status, body) = said(unpin(&state, &agent, &request("unpin", &blocks[0], None, None)).await).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["tab_id"], json!(tabs[1]), "the tab that is showing");
    let s = state.srv_state.lock().await;
    assert_eq!(s.blocks[&blocks[0]].tab_id, tabs[1]);
    assert!(s.workspaces[&ws].pins.is_empty());
}

#[tokio::test]
async fn a_second_pin_joins_the_band_and_an_unpinned_pane_cannot_be_unpinned() {
    let state = test_state();
    let (_ws, _tabs, blocks) = two_tabs(&state).await;
    let agent = an_agent();
    for b in &blocks {
        pane_openers::record(b, &agent, false);
    }
    let (_, first) = said(pin(&state, &agent, &request("pin", &blocks[0], Some("right"), Some(0.25))).await).await;
    let (status, second) = said(pin(&state, &agent, &request("pin", &blocks[1], Some("bottom"), Some(0.4))).await).await;
    assert_eq!(status, StatusCode::OK, "{second}");
    assert_eq!(second["edge"], first["edge"], "later pins join the band, which keeps its edge");
    assert_eq!(second["order"], json!(1));
    let (status, body) = said(unpin(&state, &agent, &request("unpin", &blocks[1], None, None)).await).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = said(unpin(&state, &agent, &request("unpin", &blocks[1], None, None)).await).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body["error"].as_str().unwrap().starts_with("NOT_PINNED"), "{body}");
}
