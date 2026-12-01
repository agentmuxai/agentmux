// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `workspace` service handlers for pinning a pane to its window: `PinBlockToWindow`, `UnpinBlockFromWindow` and
//! `SetPin` (`docs/specs/SPEC_PIN_PANE_TO_WINDOW_2026_11_23.md` §5.4). Each is the reducer command, the same event
//! to SQLite and the bus, then the layout steps: pinning takes the pane out of its tab's layout and puts it into the
//! shelf's (the pin band shows the shelf's layout), unpinning does the reverse. A layout step that fails puts the
//! pane back where it was.

use agentmux_common::ipc::{Command, Event};
use agentmux_common::PinEdge;

use crate::backend::obj::*;
use crate::backend::service::{self, WebCallType, WebReturnType};

use super::super::AppState;
use super::layout_helpers::queue_source_layout_delete;
use super::layout_intents::Placement;
use agentmux_common::SplitPosition;
use super::reducer_helpers::{dispatch_to_reducer, publish_events};

/// Run a pin command through the reducer, store its events and publish them. Its refusal is the error.
async fn run_command(state: &AppState, cmd: Command) -> Result<Vec<Event>, String> {
    let events = dispatch_to_reducer(state, cmd).await;
    if let Some(message) = events.iter().find_map(|e| match e {
        Event::Error { message, .. } => Some(message.clone()),
        _ => None,
    }) {
        return Err(message);
    }
    for ev in &events {
        crate::persist_subscriber::apply_event_to_mstore(ev, &state.mstore).map_err(|e| format!("pin: SQLite write failed: {e}"))?;
    }
    publish_events(state, &events);
    Ok(events)
}

/// Pin `block_id` (a pane of `src_tab_id`) to the window of workspace `workspace_id`.
pub(crate) async fn pin_block(
    state: &AppState,
    workspace_id: &str,
    block_id: &str,
    src_tab_id: &str,
    edge: PinEdge,
    size: f64,
) -> Result<(), String> {
    let cmd = Command::PinBlock {
        workspace_id: workspace_id.into(),
        block_id: block_id.into(),
        src_tab_id: src_tab_id.into(),
        edge,
        size,
    };
    let events = run_command(state, cmd).await?;
    let (shelf, pins) = events
        .iter()
        .find_map(|e| match e {
            Event::BlockPinned { shelf_tab_id, pins, .. } => Some((shelf_tab_id.clone(), pins.clone())),
            _ => None,
        })
        .ok_or("PinBlock: no BlockPinned event")?;
    // The block is in the shelf now. Take its leaf out of the tab it left: a failure below must never leave that tab
    // showing a block it no longer owns. Then put it in the shelf's layout, the pin band.
    let step = match queue_source_layout_delete(state, src_tab_id, block_id).await {
        Ok(()) => place_in_shelf(state, &shelf, block_id, &pins).await,
        Err(e) => Err(e),
    };
    if let Err(e) = step {
        tracing::error!(src_tab = %src_tab_id, "PinBlockToWindow: layout step failed; unpinning: {e}");
        put_back(state, workspace_id, block_id, &shelf, src_tab_id).await;
        return Err(format!("pin layout failed: {e}"));
    }
    Ok(())
}

/// Put `block_id` into the shelf's layout: the first pin is the tree's one leaf; a pane pinned after it goes beside the
/// first one, stacked down a left or right band and side by side along a top or bottom band.
async fn place_in_shelf(state: &AppState, shelf: &str, block_id: &str, pins: &[agentmux_common::PinRecord]) -> Result<(), String> {
    let placement = match pins.iter().find(|p| p.block_id != block_id) {
        None => Placement::Append { focused: false },
        Some(first) => Placement::Split {
            target_block_id: first.block_id.clone(),
            horizontal: !first.edge.is_horizontal_axis(),
            position: SplitPosition::After,
            size_fraction: None,
            focused: false,
        },
    };
    super::layout_intents::place_block(state, shelf, block_id, placement).await
}

/// Undo a pin whose layout step failed: the block goes back to `tab_id` and into its layout. Best effort; the caller is
/// already returning the original error.
async fn put_back(state: &AppState, workspace_id: &str, block_id: &str, shelf: &str, tab_id: &str) {
    let back = Command::UnpinBlock { workspace_id: workspace_id.into(), block_id: block_id.into(), dst_tab_id: tab_id.into(), dst_index: u32::MAX };
    if let Err(e) = run_command(state, back).await {
        tracing::error!(block = %block_id, "pin: putting the block back failed: {e}");
        return;
    }
    if let Err(e) = super::layout_intents::remove_block_from_layout(state, shelf, block_id).await {
        tracing::error!(block = %block_id, "pin: taking the block out of the shelf layout failed: {e}");
    }
    let placed = state
        .srv_state
        .lock()
        .await
        .tabs
        .get(tab_id)
        .and_then(|t| t.rootnode.as_ref())
        .is_some_and(|root| crate::backend::layout::find_leaf_containing_block(root, block_id).is_some());
    if !placed {
        if let Err(e) = super::layout_helpers::queue_target_layout_insert(state, tab_id, block_id).await {
            tracing::error!(block = %block_id, "pin: putting the block back in its layout failed: {e}");
        }
    }
}

/// Unpin `block_id`: it becomes a pane of `dst_tab_id`, the tab that is showing.
pub(crate) async fn unpin_block(state: &AppState, workspace_id: &str, block_id: &str, dst_tab_id: &str) -> Result<(), String> {
    if dst_tab_id.is_empty() {
        return Err("Open a tab to unpin into.".into());
    }
    let pin = state
        .srv_state
        .lock()
        .await
        .workspaces
        .get(workspace_id)
        .and_then(|w| w.pins.iter().find(|p| p.block_id == block_id).cloned());
    let cmd = Command::UnpinBlock {
        workspace_id: workspace_id.into(),
        block_id: block_id.into(),
        dst_tab_id: dst_tab_id.into(),
        dst_index: u32::MAX,
    };
    let events = run_command(state, cmd).await?;
    let shelf = events.iter().find_map(|e| match e {
        Event::BlockUnpinned { shelf_tab_id, .. } => Some(shelf_tab_id.clone()),
        _ => None,
    });
    // Out of the shelf's layout, into the tab's.
    let step = match &shelf {
        Some(shelf) => queue_source_layout_delete(state, shelf, block_id).await,
        None => Ok(()),
    };
    let step = match step {
        Ok(()) => super::layout_intents::place_block(state, dst_tab_id, block_id, Placement::Append { focused: true }).await,
        Err(e) => Err(e),
    };
    if let Err(e) = step {
        tracing::error!(dst_tab = %dst_tab_id, "UnpinBlockFromWindow: layout step failed; pinning again: {e}");
        if let Some(pin) = pin {
            if let Err(e) = pin_block(state, workspace_id, block_id, dst_tab_id, pin.edge, pin.size).await {
                tracing::error!(block = %block_id, "UnpinBlockFromWindow: pinning it again failed: {e}");
            }
        }
        return Err(format!("unpin layout failed: {e}"));
    }
    Ok(())
}

/// The object updates a pin change owes the renderers: the workspace, the tabs and their layouts (layouts first, as
/// `tear_off::redock_updates` explains).
fn pin_updates(state: &AppState, workspace_id: &str, tab_ids: &[&str]) -> Vec<MuxObjUpdate> {
    let store = &state.mstore;
    let mut updates = Vec::new();
    for tab_id in tab_ids {
        let Ok(tab) = store.must_get::<Tab>(tab_id) else { continue };
        if let Ok(layout) = store.must_get::<LayoutState>(&tab.layoutstate) {
            updates.push(MuxObjUpdate {
                updatetype: "update".into(),
                otype: OTYPE_LAYOUT.to_string(),
                oid: tab.layoutstate.clone(),
                obj: Some(mux_obj_to_value(&layout)),
            });
        }
        updates.push(MuxObjUpdate { updatetype: "update".into(), otype: OTYPE_TAB.to_string(), oid: tab_id.to_string(), obj: Some(mux_obj_to_value(&tab)) });
    }
    if let Ok(ws) = store.must_get::<Workspace>(workspace_id) {
        updates.push(MuxObjUpdate { updatetype: "update".into(), otype: OTYPE_WORKSPACE.to_string(), oid: workspace_id.to_string(), obj: Some(mux_obj_to_value(&ws)) });
    }
    state.event_bus.broadcast_mux_obj_updates(&updates);
    updates
}

async fn shelf_of(state: &AppState, workspace_id: &str) -> String {
    state.srv_state.lock().await.workspaces.get(workspace_id).and_then(|w| w.pin_shelf_tab_id.clone()).unwrap_or_default()
}

fn edge_arg(args: &[serde_json::Value], at: usize) -> Result<PinEdge, String> {
    let s: String = service::get_arg(args, at)?;
    PinEdge::parse(&s).ok_or_else(|| format!("pin edge must be left, right, top or bottom, not {s:?}"))
}

/// `PinBlockToWindow(workspaceId, blockId, sourceTabId, edge, size)`.
pub(crate) async fn handle_pin_block_to_window(state: &AppState, call: &WebCallType) -> WebReturnType {
    let args = &call.args;
    let parsed = (|| -> Result<(String, String, String, PinEdge, f64), String> {
        Ok((service::get_arg(args, 0)?, service::get_arg(args, 1)?, service::get_arg(args, 2)?, edge_arg(args, 3)?, service::get_arg(args, 4)?))
    })();
    let (ws_id, block_id, src_tab_id, edge, size) = match parsed {
        Ok(v) => v,
        Err(e) => return WebReturnType::error(e),
    };
    tracing::info!(ws_id = %ws_id, block_id = %block_id, src_tab = %src_tab_id, ?edge, "[pin:svc] PinBlockToWindow");
    if let Err(e) = pin_block(state, &ws_id, &block_id, &src_tab_id, edge, size).await {
        return WebReturnType::error(e);
    }
    let shelf = shelf_of(state, &ws_id).await;
    WebReturnType::success_with_updates(pin_updates(state, &ws_id, &[&src_tab_id, &shelf]))
}

/// `UnpinBlockFromWindow(workspaceId, blockId, destinationTabId)`: the destination is the tab that is showing.
pub(crate) async fn handle_unpin_block_from_window(state: &AppState, call: &WebCallType) -> WebReturnType {
    let args = &call.args;
    let parsed = (|| -> Result<(String, String, String), String> { Ok((service::get_arg(args, 0)?, service::get_arg(args, 1)?, service::get_arg(args, 2)?)) })();
    let (ws_id, block_id, dst_tab_id) = match parsed {
        Ok(v) => v,
        Err(e) => return WebReturnType::error(e),
    };
    tracing::info!(ws_id = %ws_id, block_id = %block_id, dst_tab = %dst_tab_id, "[pin:svc] UnpinBlockFromWindow");
    if let Err(e) = unpin_block(state, &ws_id, &block_id, &dst_tab_id).await {
        return WebReturnType::error(e);
    }
    let shelf = shelf_of(state, &ws_id).await;
    WebReturnType::success_with_updates(pin_updates(state, &ws_id, &[&dst_tab_id, &shelf]))
}

/// `SetPin(workspaceId, blockId, edge, size)`: move a pin to another edge or change its thickness.
pub(crate) async fn handle_set_pin(state: &AppState, call: &WebCallType) -> WebReturnType {
    let args = &call.args;
    let parsed = (|| -> Result<(String, String, PinEdge, f64), String> {
        Ok((service::get_arg(args, 0)?, service::get_arg(args, 1)?, edge_arg(args, 2)?, service::get_arg(args, 3)?))
    })();
    let (ws_id, block_id, edge, size) = match parsed {
        Ok(v) => v,
        Err(e) => return WebReturnType::error(e),
    };
    let cmd = Command::SetPin { workspace_id: ws_id.clone(), block_id, edge, size };
    if let Err(e) = run_command(state, cmd).await {
        return WebReturnType::error(e);
    }
    WebReturnType::success_with_updates(pin_updates(state, &ws_id, &[]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::tests::test_state;

    async fn dispatch_apply(state: &AppState, cmd: Command) -> Vec<Event> {
        let events = dispatch_to_reducer(state, cmd).await;
        for ev in &events {
            crate::persist_subscriber::apply_event_to_mstore(ev, &state.mstore).unwrap();
        }
        events
    }

    /// A workspace with tabs 1 to 4, each with one pane placed in its layout. Returns (workspace, tabs, blocks).
    async fn seeded(state: &AppState) -> (String, Vec<String>, Vec<String>) {
        let ws = dispatch_apply(state, Command::CreateWorkspace { name: "w".into() })
            .await
            .iter()
            .find_map(|e| match e {
                Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
                _ => None,
            })
            .unwrap();
        let (mut tabs, mut blocks) = (Vec::new(), Vec::new());
        for n in 1..=4 {
            let tab = dispatch_apply(state, Command::CreateTab { workspace_id: ws.clone(), name: format!("Tab {n}") })
                .await
                .iter()
                .find_map(|e| match e {
                    Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
                    _ => None,
                })
                .unwrap();
            let block = dispatch_apply(state, Command::CreateBlock { tab_id: tab.clone(), meta: serde_json::Value::Null })
                .await
                .iter()
                .find_map(|e| match e {
                    Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
                    _ => None,
                })
                .unwrap();
            super::super::layout_helpers::setup_torn_off_block_layout(state, &tab, &block).await.unwrap();
            tabs.push(tab);
            blocks.push(block);
        }
        (ws, tabs, blocks)
    }

    async fn leaf_blocks(state: &AppState, tab: &str) -> Vec<String> {
        let s = state.srv_state.lock().await;
        let mut out = Vec::new();
        if let Some(root) = s.tabs[tab].rootnode.as_ref() {
            collect(root, &mut out);
        }
        out
    }

    fn collect(node: &agentmux_common::LayoutNode, out: &mut Vec<String>) {
        if let Some(d) = &node.data {
            out.push(d.block_id.clone());
        }
        node.children.iter().for_each(|c| collect(c, out));
    }

    /// The example: pin on Tab 1, unpin on Tab 4. The pane is in Tab 4's tree and in no other tab, and Tab 1 stays.
    #[tokio::test]
    async fn pin_on_tab_one_and_unpin_on_tab_four_moves_the_pane() {
        let state = test_state();
        let (ws, tabs, blocks) = seeded(&state).await;
        pin_block(&state, &ws, &blocks[0], &tabs[0], PinEdge::Left, 0.3).await.unwrap();
        assert!(leaf_blocks(&state, &tabs[0]).await.is_empty(), "the pane left Tab 1's layout");
        assert_eq!(state.mstore.get::<Workspace>(&ws).unwrap().unwrap().tabids.len(), 4, "Tab 1 is not closed");
        let shelf = shelf_of(&state, &ws).await;
        assert!(!shelf.is_empty());
        assert!(!state.mstore.get::<Workspace>(&ws).unwrap().unwrap().tabids.contains(&shelf));
        assert_eq!(leaf_blocks(&state, &shelf).await, vec![blocks[0].clone()], "the pin band shows it from the shelf's layout");

        unpin_block(&state, &ws, &blocks[0], &tabs[3]).await.unwrap();
        assert_eq!(leaf_blocks(&state, &tabs[3]).await.len(), 2, "Tab 4 holds its own pane and the unpinned one");
        assert!(leaf_blocks(&state, &tabs[3]).await.contains(&blocks[0]));
        for tab in &tabs[..3] {
            assert!(!leaf_blocks(&state, tab).await.contains(&blocks[0]));
        }
        assert!(leaf_blocks(&state, &shelf).await.is_empty(), "and it left the shelf's layout");
        let s = state.srv_state.lock().await;
        assert_eq!(s.blocks[&blocks[0]].tab_id, tabs[3]);
        assert!(s.workspaces[&ws].pins.is_empty());
    }

    #[tokio::test]
    async fn a_second_pin_joins_the_band_beside_the_first() {
        let state = test_state();
        let (ws, tabs, blocks) = seeded(&state).await;
        pin_block(&state, &ws, &blocks[0], &tabs[0], PinEdge::Left, 0.3).await.unwrap();
        pin_block(&state, &ws, &blocks[1], &tabs[1], PinEdge::Top, 0.2).await.unwrap();
        let shelf = shelf_of(&state, &ws).await;
        let mut shown = leaf_blocks(&state, &shelf).await;
        shown.sort();
        let mut both = vec![blocks[0].clone(), blocks[1].clone()];
        both.sort();
        assert_eq!(shown, both);
        let s = state.srv_state.lock().await;
        assert!(s.workspaces[&ws].pins.iter().all(|p| p.edge == PinEdge::Left), "the band keeps the first pin's edge");
        let root = s.tabs[&shelf].rootnode.as_ref().unwrap();
        assert_eq!(root.flex_direction, agentmux_common::FlexDirection::Column, "stacked down a left band");
    }

    #[tokio::test]
    async fn a_refused_pin_changes_nothing() {
        let state = test_state();
        let (ws, tabs, blocks) = seeded(&state).await;
        let err = pin_block(&state, &ws, &blocks[0], &tabs[1], PinEdge::Left, 0.3).await.unwrap_err();
        assert!(err.contains("moved"), "got {err}");
        assert_eq!(leaf_blocks(&state, &tabs[0]).await, vec![blocks[0].clone()]);
        assert!(shelf_of(&state, &ws).await.is_empty());
    }

    #[tokio::test]
    async fn unpinning_into_no_tab_is_refused() {
        let state = test_state();
        let (ws, tabs, blocks) = seeded(&state).await;
        pin_block(&state, &ws, &blocks[0], &tabs[0], PinEdge::Top, 0.3).await.unwrap();
        assert_eq!(unpin_block(&state, &ws, &blocks[0], "").await.unwrap_err(), "Open a tab to unpin into.");
    }

    #[tokio::test]
    async fn pinning_a_tabs_only_pane_leaves_the_tab_in_the_strip() {
        let state = test_state();
        let (ws, tabs, blocks) = seeded(&state).await;
        pin_block(&state, &ws, &blocks[1], &tabs[1], PinEdge::Right, 0.2).await.unwrap();
        let stored = state.mstore.get::<Workspace>(&ws).unwrap().unwrap();
        assert_eq!(stored.tabids, tabs, "no tab was closed");
        assert!(state.mstore.get::<Tab>(&tabs[1]).unwrap().unwrap().blockids.is_empty());
    }
}
