// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `workspace` service handlers for pinning a pane to its window: `PinBlockToWindow` and `UnpinBlockFromWindow`
//! (`docs/specs/SPEC_PIN_TRANSFORM_FACILITY_2026_12_02.md` §9). A pin is a flag: the pane stays in its tab and in that
//! tab's layout, and the page draws it over the other tabs at the place it has in its own. So a pin and an unpin are one
//! reducer command each and change no layout, whichever tab is showing: an unpinned pane is simply drawn in its own tab
//! only again, where its layout has it.

use agentmux_common::ipc::{Command, Event};

use crate::backend::layout::place::frac_rect_of;
use crate::backend::obj::*;
use crate::backend::service::{self, WebCallType, WebReturnType};

use super::super::AppState;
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

/// Unpin the pane that holds `block_id`: only the pin goes. The pane stays in its own tab, at the place and size its layout
/// has now, whichever tab is showing. Shown on another tab, it simply stops being drawn there, and its own tab shows it again.
pub(crate) async fn unpin_block(state: &AppState, workspace_id: &str, block_id: &str) -> Result<(), String> {
    let pin = {
        let s = state.srv_state.lock().await;
        pin_holding(&s, workspace_id, block_id).ok_or_else(|| format!("that pane is not pinned: {block_id}"))?
    };
    run_command(state, Command::UnpinBlock { workspace_id: workspace_id.into(), block_id: pin.block_id }).await?;
    Ok(())
}

/// The object update a pin change owes the renderers: the workspace, whose pins they read.
fn pin_updates(state: &AppState, workspace_id: &str) -> Vec<MuxObjUpdate> {
    let mut updates = Vec::new();
    if let Ok(ws) = state.mstore.must_get::<Workspace>(workspace_id) {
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
    WebReturnType::success_with_updates(pin_updates(state, &ws_id))
}

/// `UnpinBlockFromWindow(workspaceId, blockId)`: the pin goes, and nothing moves. (An older page also sends the tab that
/// is showing, a third argument; it is not read.)
pub(crate) async fn handle_unpin_block_from_window(state: &AppState, call: &WebCallType) -> WebReturnType {
    let args = &call.args;
    let parsed = (|| -> Result<(String, String), String> { Ok((service::get_arg(args, 0)?, service::get_arg(args, 1)?)) })();
    let (ws_id, block_id) = match parsed {
        Ok(v) => v,
        Err(e) => return WebReturnType::error(e),
    };
    tracing::info!(ws_id = %ws_id, block_id = %block_id, "[pin:svc] UnpinBlockFromWindow");
    if let Err(e) = unpin_block(state, &ws_id, &block_id).await {
        return WebReturnType::error(e);
    }
    WebReturnType::success_with_updates(pin_updates(state, &ws_id))
}

#[cfg(test)]
#[path = "pin_tests.rs"]
mod tests;
