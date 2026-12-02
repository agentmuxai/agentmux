// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `workspace` service handlers for pinning a pane to its window: `PinBlockToWindow`, `UnpinBlockFromWindow` and
//! `SetPin` (`docs/specs/SPEC_PIN_PANE_TO_WINDOW_2026_11_23.md` §5.4). Each is the reducer command, the same event
//! to SQLite and the bus, then the layout steps: pinning takes the pane out of its tab's layout and puts it into the
//! shelf's (the pin band shows the shelf's layout), unpinning does the reverse. A layout step that fails puts the
//! pane back where it was.

use agentmux_common::ipc::{Command, Event};
use agentmux_common::{LayoutEdge, PinEdge};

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

/// The tabs of the pane that holds `block_id` in tab `tab_id`'s layout, in order, and the one showing. A pane with no
/// stack (or a block the tree does not hold) is just itself.
async fn stack_in(state: &AppState, tab_id: &str, block_id: &str) -> (Vec<String>, String) {
    let s = state.srv_state.lock().await;
    let leaf = s.tabs.get(tab_id).and_then(|t| t.rootnode.as_ref()).and_then(|root| crate::backend::layout::find_leaf_containing_block(root, block_id));
    match leaf.and_then(|n| n.data.as_ref()) {
        Some(data) => {
            let members = crate::backend::layout::leaf_members(data);
            let active = if data.active_block_id.is_empty() { data.block_id.clone() } else { data.active_block_id.clone() };
            (members, active)
        }
        None => (vec![block_id.to_string()], block_id.to_string()),
    }
}

/// The workspace meta key the tear-off saga sets on the workspace of a pane torn into a window of its own: a floating
/// window has no pin band, so a pane of it is not pinnable.
pub(crate) const FLOATING_WORKSPACE_META: &str = "pane:floating";

/// Mark `workspace_id`, the workspace of a window a pane was just torn into, as a floating window's. Not a step of the
/// tear-off saga: the saga's recovery has no inverse for a meta patch, and deleting the workspace removes the mark anyway.
pub(crate) async fn mark_floating_window(state: &AppState, workspace_id: &str) {
    let cmd = Command::UpdateWorkspaceMeta { workspace_id: workspace_id.into(), meta_patch: serde_json::json!({ FLOATING_WORKSPACE_META: true }) };
    if let Err(e) = run_command(state, cmd).await {
        tracing::warn!(workspace_id, "TearOffBlock: marking the floating window failed: {e}");
    }
}

/// Whether `block_id` is a pane of a floating window: the workspace of its tab carries the tear-off's mark.
pub(crate) async fn in_floating_window(state: &AppState, block_id: &str) -> bool {
    let ws = {
        let s = state.srv_state.lock().await;
        s.blocks.get(block_id).and_then(|b| s.tabs.get(&b.tab_id)).map(|t| t.workspace_id.clone())
    };
    ws.and_then(|ws| state.mstore.get::<Workspace>(&ws).ok().flatten())
        .is_some_and(|w| w.meta.get(FLOATING_WORKSPACE_META).and_then(|v| v.as_bool()) == Some(true))
}

/// The pin of the pane that holds `block_id` in workspace `workspace_id`'s shelf: the pin of `block_id` itself, or of
/// the tab of its stack that has one (only one tab of a pinned pane does).
pub(crate) fn pin_holding(s: &crate::state::State, workspace_id: &str, block_id: &str) -> Option<agentmux_common::PinRecord> {
    let ws = s.workspaces.get(workspace_id)?;
    if let Some(p) = ws.pins.iter().find(|p| p.block_id == block_id) {
        return Some(p.clone());
    }
    let root = s.tabs.get(ws.pin_shelf_tab_id.as_deref()?)?.rootnode.as_ref()?;
    let members = crate::backend::layout::leaf_members(crate::backend::layout::find_leaf_containing_block(root, block_id)?.data.as_ref()?);
    ws.pins.iter().find(|p| members.contains(&p.block_id)).cloned()
}

/// A pane that is about to float is never pinned (spec 6 h): when `block_id` is in its workspace's pin shelf, unpin it
/// into the tab that is showing, whole, and answer that tab: the float is torn off from there, as of any docked pane.
/// Any other block answers `source_tab_id`, the tab it was asked to float from. The flag says the pane was unpinned: the tab
/// it came into is not one the person closed, so the float must not close it when it empties.
pub(crate) async fn unpin_before_float(state: &AppState, workspace_id: &str, block_id: &str, source_tab_id: String) -> Result<(String, bool), String> {
    let showing = {
        let s = state.srv_state.lock().await;
        let Some(ws) = s.workspaces.get(workspace_id) else { return Ok((source_tab_id, false)) };
        let on_shelf = ws.pin_shelf_tab_id.as_deref().is_some_and(|shelf| s.blocks.get(block_id).is_some_and(|b| b.tab_id == shelf));
        if !on_shelf || pin_holding(&s, workspace_id, block_id).is_none() {
            return Ok((source_tab_id, false));
        }
        ws.active_tab_id.clone().unwrap_or_default()
    };
    if showing.is_empty() {
        return Err("Open a tab before floating a pinned pane.".into());
    }
    unpin_block(state, workspace_id, block_id, &showing).await?;
    Ok((showing, true))
}

/// The rest of a stack, in order, as tabs of the pane `stack[0]` that is already in `tab_id`'s layout; `active` shows.
async fn stack_into_tab(state: &AppState, tab_id: &str, stack: &[String], active: &str) -> Result<(), String> {
    let Some(first) = stack.first() else { return Ok(()) };
    for member in &stack[1..] {
        super::tear_off::redock_as_tab(state, tab_id, member, first, false).await?;
    }
    if active != first.as_str() && stack.iter().any(|m| m == active) {
        super::tear_off::redock_as_tab(state, tab_id, active, first, true).await?;
    }
    Ok(())
}

/// Pin `block_id` (a pane of `src_tab_id`) to the window of workspace `workspace_id`, with the rest of its stack of
/// pane tabs: they move together, in order, with the same tab showing.
pub(crate) async fn pin_block(
    state: &AppState,
    workspace_id: &str,
    block_id: &str,
    src_tab_id: &str,
    edge: PinEdge,
    size: f64,
) -> Result<(), String> {
    if in_floating_window(state, block_id).await {
        return Err("A floating pane is its own window and cannot be pinned: dock it into a tab first.".into());
    }
    let (stack, active) = stack_in(state, src_tab_id, block_id).await;
    let cmd = Command::PinBlock {
        workspace_id: workspace_id.into(),
        block_id: block_id.into(),
        src_tab_id: src_tab_id.into(),
        edge,
        size,
        members: stack.iter().filter(|m| m.as_str() != block_id).cloned().collect(),
    };
    let events = run_command(state, cmd).await?;
    let (shelf, pins) = events
        .iter()
        .find_map(|e| match e {
            Event::BlockPinned { shelf_tab_id, pins, .. } => Some((shelf_tab_id.clone(), pins.clone())),
            _ => None,
        })
        .ok_or("PinBlock: no BlockPinned event")?;
    // The tabs are in the shelf now. Take them out of the tab they left, so a failure below never leaves that tab
    // showing a block it no longer owns (the leaf goes with its last tab), then put the pane in the shelf's layout,
    // the pin band.
    let step = async {
        for member in &stack {
            queue_source_layout_delete(state, src_tab_id, member).await?;
        }
        place_in_shelf(state, &shelf, (&stack[0], block_id), &pins).await?;
        stack_into_tab(state, &shelf, &stack, &active).await
    }
    .await;
    if let Err(e) = step {
        tracing::error!(src_tab = %src_tab_id, "PinBlockToWindow: layout step failed; unpinning: {e}");
        put_back(state, workspace_id, block_id, &shelf, src_tab_id, (&stack, &active)).await;
        return Err(format!("pin layout failed: {e}"));
    }
    Ok(())
}

/// Put the pane (`first`, a tab of the pin `pin_block_id`) into the shelf's layout: the first pin is the tree's one leaf;
/// a pane pinned after it goes beside the first one, stacked down a left or right band and side by side along a top or
/// bottom band.
async fn place_in_shelf(state: &AppState, shelf: &str, (first, pin_block_id): (&str, &str), pins: &[agentmux_common::PinRecord]) -> Result<(), String> {
    let placement = match pins.iter().find(|p| p.block_id != pin_block_id) {
        None => Placement::Append { focused: false },
        Some(other) => Placement::Split {
            target_block_id: other.block_id.clone(),
            horizontal: !other.edge.is_horizontal_axis(),
            position: SplitPosition::After,
            size_fraction: None,
            focused: false,
        },
    };
    super::layout_intents::place_block(state, shelf, first, placement).await
}

/// Undo a pin whose layout step failed: the pane goes back to `tab_id` and into its layout. Best effort; the caller is
/// already returning the original error.
async fn put_back(state: &AppState, workspace_id: &str, block_id: &str, shelf: &str, tab_id: &str, (stack, active): (&[String], &str)) {
    let members = stack.iter().filter(|m| m.as_str() != block_id).cloned().collect();
    let back = Command::UnpinBlock { workspace_id: workspace_id.into(), block_id: block_id.into(), dst_tab_id: tab_id.into(), dst_index: u32::MAX, members };
    if let Err(e) = run_command(state, back).await {
        tracing::error!(block = %block_id, "pin: putting the block back failed: {e}");
        return;
    }
    for member in stack {
        if let Err(e) = super::layout_intents::remove_block_from_layout(state, shelf, member).await {
            tracing::error!(block = %member, "pin: taking the block out of the shelf layout failed: {e}");
        }
    }
    let first = stack.first().map_or(block_id, String::as_str);
    let placed = state
        .srv_state
        .lock()
        .await
        .tabs
        .get(tab_id)
        .and_then(|t| t.rootnode.as_ref())
        .is_some_and(|root| crate::backend::layout::find_leaf_containing_block(root, first).is_some());
    if !placed {
        if let Err(e) = super::layout_helpers::queue_target_layout_insert(state, tab_id, first).await {
            tracing::error!(block = %first, "pin: putting the block back in its layout failed: {e}");
            return;
        }
    }
    if let Err(e) = stack_into_tab(state, tab_id, stack, active).await {
        tracing::error!(block = %block_id, "pin: putting its tabs back failed: {e}");
    }
}

/// Unpin the pane that holds `block_id`: it, and all of its stack of pane tabs, become a pane of `dst_tab_id`, the tab
/// that is showing.
pub(crate) async fn unpin_block(state: &AppState, workspace_id: &str, block_id: &str, dst_tab_id: &str) -> Result<(), String> {
    if dst_tab_id.is_empty() {
        return Err("Open a tab to unpin into.".into());
    }
    let (pin, shelf) = {
        let s = state.srv_state.lock().await;
        (pin_holding(&s, workspace_id, block_id), s.workspaces.get(workspace_id).and_then(|w| w.pin_shelf_tab_id.clone()).unwrap_or_default())
    };
    // The pin belongs to one tab of the pane: the command names it, and the rest of the stack goes with it.
    let head = pin.as_ref().map_or(block_id, |p| p.block_id.as_str()).to_string();
    let (stack, active) = stack_in(state, &shelf, &head).await;
    let cmd = Command::UnpinBlock {
        workspace_id: workspace_id.into(),
        block_id: head.clone(),
        dst_tab_id: dst_tab_id.into(),
        dst_index: u32::MAX,
        members: stack.iter().filter(|m| **m != head).cloned().collect(),
    };
    let events = run_command(state, cmd).await?;
    let shelf = events.iter().find_map(|e| match e {
        Event::BlockUnpinned { shelf_tab_id, .. } => Some(shelf_tab_id.clone()),
        _ => None,
    });
    // Out of the shelf's layout, into the tab's.
    let step = async {
        if let Some(shelf) = &shelf {
            for member in &stack {
                queue_source_layout_delete(state, shelf, member).await?;
            }
        }
        super::layout_intents::place_block(state, dst_tab_id, &stack[0], Placement::Append { focused: true }).await?;
        stack_into_tab(state, dst_tab_id, &stack, &active).await?;
        // Back on the edge it was pinned to, as a band the length of that edge (spec 5.4). A tab with no other pane
        // refuses (the pane is the whole tab), which is already where it should be.
        if let Some(pin) = &pin {
            let edge = match pin.edge {
                PinEdge::Left => LayoutEdge::Left,
                PinEdge::Right => LayoutEdge::Right,
                PinEdge::Top => LayoutEdge::Top,
                PinEdge::Bottom => LayoutEdge::Bottom,
            };
            super::layout_intents::move_block_to_edge(state, dst_tab_id, &stack[0], (edge, Some(pin.size))).await?;
        }
        Ok::<(), String>(())
    }
    .await;
    if let Err(e) = step {
        tracing::error!(dst_tab = %dst_tab_id, "UnpinBlockFromWindow: layout step failed; pinning again: {e}");
        if let Some(pin) = pin {
            if let Err(e) = pin_block(state, workspace_id, &head, dst_tab_id, pin.edge, pin.size).await {
                tracing::error!(block = %head, "UnpinBlockFromWindow: pinning it again failed: {e}");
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
    // The pin is one tab of the pane's stack: any tab of a pinned pane names it.
    let block_id = pin_holding(&*state.srv_state.lock().await, &ws_id, &block_id).map_or(block_id, |p| p.block_id);
    let cmd = Command::SetPin { workspace_id: ws_id.clone(), block_id, edge, size };
    if let Err(e) = run_command(state, cmd).await {
        return WebReturnType::error(e);
    }
    WebReturnType::success_with_updates(pin_updates(state, &ws_id, &[]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::tests::{dispatch_apply, test_state};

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

    /// A pane with a second pane tab: it is pinned whole, shows the same tab, and unpins whole.
    #[tokio::test]
    async fn a_pane_with_several_tabs_pins_and_unpins_whole() {
        let state = test_state();
        let (ws, tabs, blocks) = seeded(&state).await;
        let second = dispatch_apply(&state, Command::CreateBlock { tab_id: tabs[0].clone(), meta: serde_json::Value::Null })
            .await
            .iter()
            .find_map(|e| match e {
                Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
                _ => None,
            })
            .unwrap();
        super::super::tear_off::redock_as_tab(&state, &tabs[0], &second, &blocks[0], true).await.unwrap();
        let (before, active) = stack_in(&state, &tabs[0], &blocks[0]).await;
        assert_eq!((before.len(), active.as_str()), (2, second.as_str()), "the pane has two tabs and the second shows");

        // Named by the tab that shows: the pin is of that block, and the other tab goes with it.
        pin_block(&state, &ws, &second, &tabs[0], PinEdge::Left, 0.3).await.unwrap();
        assert!(stack_in(&state, &tabs[0], &blocks[0]).await.0.len() <= 1 && leaf_blocks(&state, &tabs[0]).await.is_empty(), "no tab of it is left behind");
        let shelf = shelf_of(&state, &ws).await;
        let (on_shelf, shown) = stack_in(&state, &shelf, &second).await;
        assert_eq!((on_shelf.len(), shown.as_str()), (2, second.as_str()), "both tabs are one pane in the shelf, the same one showing");
        {
            let s = state.srv_state.lock().await;
            assert_eq!(s.workspaces[&ws].pins.len(), 1, "one pin for the pane");
            assert_eq!(pin_holding(&s, &ws, &blocks[0]).map(|p| p.block_id), Some(second.clone()), "the other tab finds the pane's pin");
            assert!(on_shelf.iter().all(|b| s.blocks[b].tab_id == shelf));
        }

        // Unpinning by the tab that has no pin of its own still unpins the pane, whole.
        unpin_block(&state, &ws, &blocks[0], &tabs[3]).await.unwrap();
        let (back, shown) = stack_in(&state, &tabs[3], &second).await;
        assert_eq!((back.len(), shown.as_str()), (2, second.as_str()));
        assert!(leaf_blocks(&state, &shelf).await.is_empty());
        let s = state.srv_state.lock().await;
        assert!(s.workspaces[&ws].pins.is_empty());
        assert!(back.iter().all(|b| s.blocks[b].tab_id == tabs[3]));
    }

    /// Unpinned, a pane goes back to the edge it was pinned to, not to the first free slot.
    #[tokio::test]
    async fn an_unpinned_pane_returns_to_the_edge_it_was_pinned_to() {
        let state = test_state();
        let (ws, tabs, blocks) = seeded(&state).await;
        pin_block(&state, &ws, &blocks[0], &tabs[0], PinEdge::Left, 0.3).await.unwrap();
        unpin_block(&state, &ws, &blocks[0], &tabs[1]).await.unwrap();
        assert_eq!(leaf_blocks(&state, &tabs[1]).await, vec![blocks[0].clone(), blocks[1].clone()], "on the left, before the pane that was there");

        pin_block(&state, &ws, &blocks[0], &tabs[1], PinEdge::Right, 0.3).await.unwrap();
        unpin_block(&state, &ws, &blocks[0], &tabs[1]).await.unwrap();
        assert_eq!(leaf_blocks(&state, &tabs[1]).await, vec![blocks[1].clone(), blocks[0].clone()], "on the right, after it");
    }

    /// A pinned pane that floats is unpinned first, into the tab that is showing; any other pane is left alone.
    #[tokio::test]
    async fn a_pinned_pane_is_unpinned_into_the_showing_tab_before_it_floats() {
        let state = test_state();
        let (ws, tabs, blocks) = seeded(&state).await;
        assert_eq!(unpin_before_float(&state, &ws, &blocks[1], tabs[1].clone()).await.unwrap(), (tabs[1].clone(), false), "a docked pane is not touched");

        pin_block(&state, &ws, &blocks[0], &tabs[0], PinEdge::Left, 0.3).await.unwrap();
        let showing = state.srv_state.lock().await.workspaces[&ws].active_tab_id.clone().expect("a tab is showing");
        let came_to = unpin_before_float(&state, &ws, &blocks[0], "the shelf".into()).await.unwrap();
        assert_eq!(came_to, (showing.clone(), true), "it came into the showing tab, unpinned only to float");
        assert!(leaf_blocks(&state, &showing).await.contains(&blocks[0]), "it is a pane of the showing tab");
        let s = state.srv_state.lock().await;
        assert!(s.workspaces[&ws].pins.is_empty(), "the pin is gone");
        assert_eq!(s.blocks[&blocks[0]].tab_id, showing);
    }

    /// A pane torn into a window of its own is not pinnable, whoever opened it.
    #[tokio::test]
    async fn a_pane_in_a_floating_window_is_not_pinned() {
        let state = test_state();
        let (ws, tabs, blocks) = seeded(&state).await;
        assert!(!in_floating_window(&state, &blocks[0]).await);
        mark_floating_window(&state, &ws).await;
        assert!(in_floating_window(&state, &blocks[0]).await, "the tab's workspace is marked");
        let err = pin_block(&state, &ws, &blocks[0], &tabs[0], PinEdge::Left, 0.3).await.unwrap_err();
        assert!(err.contains("floating"), "{err}");
        assert!(state.srv_state.lock().await.workspaces[&ws].pins.is_empty());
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
