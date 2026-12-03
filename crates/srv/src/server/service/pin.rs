// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `workspace` service handlers for pinning a pane to its window: `PinBlockToWindow` and `UnpinBlockFromWindow`
//! (`docs/specs/SPEC_PIN_TRANSFORM_FACILITY_2026_12_02.md` §9). A pin is a flag: the pane stays in its tab and in that
//! tab's layout, and the page draws it over the other tabs at the place it has in its own. So a pin, and an unpin in
//! the pane's own tab, are one reducer command and change no layout. Unpinned in another tab, the pane moves into that
//! tab: onto the edge it was on, at its own thickness.

use agentmux_common::ipc::{Command, Event};

use crate::backend::layout::place::{edge_band_of, frac_rect_of};
use crate::backend::obj::*;
use crate::backend::service::{self, WebCallType, WebReturnType};

use super::super::AppState;
use super::layout_helpers::queue_source_layout_delete;
use super::layout_intents::Placement;
use super::reducer_helpers::{dispatch_to_reducer, publish_events};

/// Run a command through the reducer, store its events and publish them. Its refusal is the error.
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
/// window has one pane and no tabs to follow, so a pane of it is not pinnable.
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

/// The pin of the pane that holds `block_id` in workspace `workspace_id`: the pin of `block_id` itself, or of the tab
/// of its stack that has one (only one tab of a pinned pane does).
pub(crate) fn pin_holding(s: &crate::state::State, workspace_id: &str, block_id: &str) -> Option<agentmux_common::PinRecord> {
    let ws = s.workspaces.get(workspace_id)?;
    if let Some(p) = ws.pins.iter().find(|p| p.block_id == block_id) {
        return Some(p.clone());
    }
    let root = s.tabs.get(&s.blocks.get(block_id)?.tab_id)?.rootnode.as_ref()?;
    let members = crate::backend::layout::leaf_members(crate::backend::layout::find_leaf_containing_block(root, block_id)?.data.as_ref()?);
    ws.pins.iter().find(|p| members.contains(&p.block_id)).cloned()
}

/// Where the pane that holds `block_id` sits in its own tab, as fractions of the tab's area: the place a pinned pane
/// is drawn at in every tab. None when its tab's layout does not hold it.
pub(crate) fn pane_rect(s: &crate::state::State, block_id: &str) -> Option<crate::backend::layout::place::FracRect> {
    let root = s.tabs.get(&s.blocks.get(block_id)?.tab_id)?.rootnode.as_ref()?;
    frac_rect_of(root, &crate::backend::layout::find_leaf_containing_block(root, block_id)?.id)
}

/// Pin the pane that holds `block_id` to the window of workspace `workspace_id`. Nothing moves. Refused for a floating
/// pane, and by the reducer's rules.
pub(crate) async fn pin_block(state: &AppState, workspace_id: &str, block_id: &str) -> Result<(), String> {
    if in_floating_window(state, block_id).await {
        return Err("A floating pane is its own window and cannot be pinned: dock it into a tab first.".into());
    }
    if pin_holding(&*state.srv_state.lock().await, workspace_id, block_id).is_some() {
        return Err("that pane is already pinned".into());
    }
    // The reducer owns the rules (one pin a window, not the only pane of its tab, not a maximized pane): its refusal is
    // said as it is, without the command's name.
    let cmd = Command::PinBlock { workspace_id: workspace_id.into(), block_id: block_id.into() };
    run_command(state, cmd).await.map_err(|e| e.strip_prefix("PinBlock: ").unwrap_or(&e).to_string())?;
    Ok(())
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

/// What a failed `move_pane` puts back: where each block sat in its tab's list, and each tab's layout row.
struct Undo {
    /// The blocks a move was tried on, with the place each had in the source tab's block list. A block is listed before its
    /// move runs: a move the reducer applied but the store refused is moved back too, and one the reducer refused is not
    /// in the other tab, so its move back is a refusal that changes nothing.
    moved: Vec<(String, u32)>,
    layouts: Vec<(String, LayoutState)>,
    /// Every block has moved, so the layouts may have changed too.
    layouts_touched: bool,
    /// The window's pins as they were: placing a pane alone in an empty tab settles its pin away, and a failed move
    /// brings the pane back to its own tab, where it stays pinned.
    pins: Option<(String, Vec<agentmux_common::PinRecord>)>,
}

/// A tab's layout row as it is now (none when the tab has none).
fn layout_row(state: &AppState, tab_id: &str) -> Option<(String, LayoutState)> {
    let tab = state.mstore.get::<Tab>(tab_id).ok().flatten()?;
    let row = state.mstore.get::<LayoutState>(&tab.layoutstate).ok().flatten()?;
    Some((tab_id.to_string(), row))
}

/// Move the pane `stack` (its tabs, in order; `active` shows) from tab `src` into tab `dst`, as a band on `band`'s
/// edge at its thickness: the blocks first, then out of the one layout and into the other. All or nothing: a step
/// that fails puts back the blocks already moved, at their places in the source tab, and both tabs' layouts.
async fn move_pane(state: &AppState, (src, dst): (&str, &str), (stack, active): (&[String], &str), band: Option<(agentmux_common::LayoutEdge, f64)>) -> Result<(), String> {
    let places: Vec<u32> = {
        let s = state.srv_state.lock().await;
        let listed = s.tabs.get(src).map(|t| t.block_ids.clone()).unwrap_or_default();
        stack.iter().map(|m| listed.iter().position(|b| b == m).unwrap_or(listed.len()) as u32).collect()
    };
    let pins = {
        let s = state.srv_state.lock().await;
        s.tabs.get(src).and_then(|t| s.workspaces.get(&t.workspace_id).map(|w| (t.workspace_id.clone(), w.pins.clone())))
    };
    let mut undo = Undo { moved: Vec::new(), layouts: [src, dst].iter().filter_map(|t| layout_row(state, t)).collect(), layouts_touched: false, pins };
    let result = move_pane_steps(state, (src, dst), (stack, active), band, (&places, &mut undo)).await;
    if result.is_err() {
        put_pane_back(state, (src, dst), undo).await;
    }
    result
}

async fn move_pane_steps(
    state: &AppState,
    (src, dst): (&str, &str),
    (stack, active): (&[String], &str),
    band: Option<(agentmux_common::LayoutEdge, f64)>,
    (places, undo): (&[u32], &mut Undo),
) -> Result<(), String> {
    for (member, place) in stack.iter().zip(places) {
        undo.moved.push((member.clone(), *place));
        run_command(state, Command::MoveBlock { block_id: member.clone(), src_tab_id: src.into(), dst_tab_id: dst.into(), dst_index: u32::MAX }).await?;
    }
    undo.layouts_touched = true;
    for member in stack {
        queue_source_layout_delete(state, src, member).await?;
    }
    super::layout_intents::place_block(state, dst, &stack[0], Placement::Append { focused: true }).await?;
    stack_into_tab(state, dst, stack, active).await?;
    // A tab with no other pane refuses the edge (the pane is the whole tab), which is already where it should be.
    if let Some((edge, size)) = band {
        super::layout_intents::move_block_to_edge(state, dst, &stack[0], (edge, Some(size))).await?;
    }
    Ok(())
}

/// Undo a `move_pane` that failed: each moved block goes back to its place in `src` (the earliest place first, so each
/// lands where it was), then, when the layouts were reached, both layouts are set back as they were. Best effort: the
/// caller is already returning the error that started it, and tells the windows what is left (`pin_updates`).
async fn put_pane_back(state: &AppState, (src, dst): (&str, &str), undo: Undo) {
    let mut moved = undo.moved;
    moved.sort_by_key(|(_, place)| *place);
    for (block_id, place) in moved {
        let back = Command::MoveBlock { block_id, src_tab_id: dst.into(), dst_tab_id: src.into(), dst_index: place };
        super::reducer_helpers::compensate_via_reducer(state, back, &state.mstore).await;
    }
    if !undo.layouts_touched {
        return;
    }
    for (tab_id, old) in undo.layouts {
        let slices = agentmux_common::LayoutClientSlices {
            focused_node_id: old.focusednodeid.clone(),
            magnified_node_id: old.magnifiednodeid.clone(),
            pending_backend_actions: old.pendingbackendactions.as_ref().and_then(|v| serde_json::to_value(v).ok()),
        };
        let set = Command::LayoutSetTree { tab_id, new_tree: old.rootnode.clone(), correlation_id: String::new(), slices: Some(slices) };
        super::reducer_helpers::compensate_via_reducer(state, set, &state.mstore).await;
    }
    put_pins_back(state, undo.pins).await;
}

/// Pin again each pane that was pinned and no longer is: the reducer unpinned it when it was placed alone in an empty tab.
/// Run once the pane is back in its own tab (the reducer refuses a pin on the only pane of a tab, so before that it would be refused).
async fn put_pins_back(state: &AppState, pins: Option<(String, Vec<agentmux_common::PinRecord>)>) {
    let Some((workspace_id, before)) = pins else { return };
    let now = state.srv_state.lock().await.workspaces.get(&workspace_id).map(|w| w.pins.clone()).unwrap_or_default();
    for pin in before.iter().filter(|p| !now.iter().any(|n| n.block_id == p.block_id)) {
        let again = Command::PinBlock { workspace_id: workspace_id.clone(), block_id: pin.block_id.clone() };
        super::reducer_helpers::compensate_via_reducer(state, again, &state.mstore).await;
    }
}

/// Unpin the pane that holds `block_id`. In its own tab (or with no `dst_tab_id`) only the pin goes. In another tab,
/// the tab that is showing, the pane and all of its stack of pane tabs become a pane of that tab first, on the edge it
/// was on; its own tab keeps its other panes.
pub(crate) async fn unpin_block(state: &AppState, workspace_id: &str, block_id: &str, dst_tab_id: &str) -> Result<(), String> {
    let (pin, home, band) = {
        let s = state.srv_state.lock().await;
        let pin = pin_holding(&s, workspace_id, block_id).ok_or_else(|| format!("that pane is not pinned: {block_id}"))?;
        let home = s.blocks.get(&pin.block_id).map(|b| b.tab_id.clone()).unwrap_or_default();
        if !dst_tab_id.is_empty() && dst_tab_id != home && !s.workspaces.get(workspace_id).is_some_and(|w| w.tab_ids.iter().any(|t| t == dst_tab_id)) {
            return Err(format!("tab {dst_tab_id} is not a tab of this window"));
        }
        (pin.clone(), home, pane_rect(&s, &pin.block_id).map(edge_band_of))
    };
    if !dst_tab_id.is_empty() && dst_tab_id != home {
        let (stack, active) = stack_in(state, &home, &pin.block_id).await;
        if let Err(e) = move_pane(state, (&home, dst_tab_id), (&stack, &active), band).await {
            tracing::error!(dst_tab = %dst_tab_id, "UnpinBlockFromWindow: moving the pane failed; it stays pinned: {e}");
            // The windows saw the steps that did succeed: tell them the tabs and layouts as they are put back.
            pin_updates(state, workspace_id, &[&home, dst_tab_id]);
            return Err(format!("unpin failed: {e}"));
        }
    }
    // A pane that came into an empty tab is alone there, and the reducer has unpinned it already.
    let still = state.srv_state.lock().await.workspaces.get(workspace_id).is_some_and(|w| w.pins.iter().any(|p| p.block_id == pin.block_id));
    if still {
        run_command(state, Command::UnpinBlock { workspace_id: workspace_id.into(), block_id: pin.block_id }).await?;
    }
    Ok(())
}

/// The object updates a pin change owes the renderers: the tabs and their layouts (layouts first, as
/// `tear_off::redock_updates` explains), then the workspace.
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

/// `PinBlockToWindow(workspaceId, blockId)`.
pub(crate) async fn handle_pin_block_to_window(state: &AppState, call: &WebCallType) -> WebReturnType {
    let args = &call.args;
    let parsed = (|| -> Result<(String, String), String> { Ok((service::get_arg(args, 0)?, service::get_arg(args, 1)?)) })();
    let (ws_id, block_id) = match parsed {
        Ok(v) => v,
        Err(e) => return WebReturnType::error(e),
    };
    tracing::info!(ws_id = %ws_id, block_id = %block_id, "[pin:svc] PinBlockToWindow");
    if let Err(e) = pin_block(state, &ws_id, &block_id).await {
        return WebReturnType::error(e);
    }
    WebReturnType::success_with_updates(pin_updates(state, &ws_id, &[]))
}

/// `UnpinBlockFromWindow(workspaceId, blockId, showingTabId)`: the tab that is showing takes the pane when it is not
/// the pane's own.
pub(crate) async fn handle_unpin_block_from_window(state: &AppState, call: &WebCallType) -> WebReturnType {
    let args = &call.args;
    let parsed = (|| -> Result<(String, String, String), String> { Ok((service::get_arg(args, 0)?, service::get_arg(args, 1)?, service::get_arg(args, 2)?)) })();
    let (ws_id, block_id, dst_tab_id) = match parsed {
        Ok(v) => v,
        Err(e) => return WebReturnType::error(e),
    };
    tracing::info!(ws_id = %ws_id, block_id = %block_id, dst_tab = %dst_tab_id, "[pin:svc] UnpinBlockFromWindow");
    let home = state.srv_state.lock().await.blocks.get(&block_id).map(|b| b.tab_id.clone()).unwrap_or_default();
    if let Err(e) = unpin_block(state, &ws_id, &block_id, &dst_tab_id).await {
        return WebReturnType::error(e);
    }
    let touched: Vec<&str> = if dst_tab_id.is_empty() || dst_tab_id == home { Vec::new() } else { vec![home.as_str(), dst_tab_id.as_str()] };
    WebReturnType::success_with_updates(pin_updates(state, &ws_id, &touched))
}

#[cfg(test)]
#[path = "pin_tests.rs"]
mod tests;
