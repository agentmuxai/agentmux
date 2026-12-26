// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `workspace` service handlers — floating-pane / torn-off tab flows
//! (`TearOffBlock`, `RedockFloatingPane`, `TearOffTab`). Split out of
//! `workspace.rs`; see that file's dispatcher for the full method list.

use crate::backend::obj::*;
use crate::backend::service::{self, WebCallType, WebReturnType};

use super::super::AppState;
use super::layout_helpers::{
    queue_source_layout_delete, queue_target_layout_insert, queue_target_layout_split,
    queue_target_stack_push, setup_torn_off_stack_layout,
};
use super::redock_origin::{self, Resolution};
use super::reducer_helpers::{dispatch_to_reducer, publish_events};

/// The arguments of `TearOffBlock`, in the order the renderer sends them.
struct TearOffArgs {
    block_id: String,
    source_tab_id: String,
    source_ws_id: String,
    auto_close: bool,
    /// Optional: the pane's whole tab stack, in order, `block_id` being its
    /// visible tab. Absent (a single block, or one pane tab's pill) → just
    /// `block_id`. Dragging a pane by its header sends it, so no tab is left
    /// behind (RCA_WHOLE_PANE_TEAROFF_MOVES_ONLY_THE_VISIBLE_TAB_2026_10_19.md).
    members: Vec<String>,
}

fn tear_off_args(args: &[serde_json::Value]) -> Result<TearOffArgs, String> {
    Ok(TearOffArgs {
        block_id: service::get_arg(args, 0)?,
        source_tab_id: service::get_arg(args, 1)?,
        source_ws_id: service::get_arg(args, 2)?,
        auto_close: service::get_arg(args, 3).unwrap_or(true),
        members: service::get_optional_arg(args, 4).unwrap_or(None).unwrap_or_default(),
    })
}

/// Auto-close an empty source tab. Route through the reducer
/// (DeleteTab cascade is built in; the tab has no blocks
/// at this point — we just moved the only one out). Skip
/// when source workspace would become empty.
async fn close_source_tab_if_empty(state: &AppState, source_tab_id: &str, source_ws_id: &str) {
    let store = &state.mstore;
    let should_close = match store.must_get::<Tab>(source_tab_id) {
        Ok(t) => t.blockids.is_empty(),
        Err(_) => false,
    };
    if !should_close {
        return;
    }
    let total_tabs = match store.must_get::<Workspace>(source_ws_id) {
        Ok(ws) => ws.tabids.len() + ws.pinnedtabids.len(),
        Err(_) => 0,
    };
    if total_tabs > 1 {
        tracing::info!(source_tab = %source_tab_id, "[dnd:svc] auto-closing empty source tab after TearOffBlock");
        let close_events = dispatch_to_reducer(
            state,
            agentmux_common::ipc::Command::DeleteTab {
                workspace_id: source_ws_id.to_string(),
                tab_id: source_tab_id.to_string(),
                // Auto-close already gated on
                // total_tabs > 1.
                force: false,
            },
        )
        .await;
        for ev in &close_events {
            let _ = crate::persist_subscriber::apply_event_to_mstore(ev, store);
        }
        publish_events(state, &close_events);
    }
}

// Phase E.5.5 — TearOffBlock migrated to saga (reducer-state
// portion: CreateWorkspace + CreateTab + MoveBlock). Layout
// tree setup on the new tab + queueing the source tab's
// layout-delete action stay wcore-direct here — layout state
// is E.4 work, separately scoped. The saga's atomicity is
// limited to the reducer-state portion; layout writes are
// best-effort and can leave a torn-off block with a malformed
// layout if the post-saga step fails. Acceptable trade-off
// for the smoke regression fix; full atomicity is a Phase F+
// gap (see saga-coordinator-location-analysis-2026-04-30.md
// §4.2).
pub(crate) async fn handle_tear_off_block(state: &AppState, call: &WebCallType) -> WebReturnType {
    let TearOffArgs { block_id, source_tab_id, source_ws_id, auto_close, members } = match tear_off_args(&call.args) {
        Ok(a) => a,
        Err(e) => return WebReturnType::error(e),
    };
    let order = crate::sagas::tear_off_block::tear_off_order(&block_id, &members);
    tracing::info!(block_id = %block_id, members = order.len(), source_tab = %source_tab_id, source_ws = %source_ws_id, "[dnd:svc] TearOffBlock via saga");
    // Read before the leaf leaves the tree: where a redock by the button puts the pane back.
    let origin = redock_origin::record_for(state, &source_tab_id, &source_ws_id, &order).await;
    let saga_result = crate::sagas::tear_off_block::run_stack(
        state,
        block_id.clone(),
        members.clone(),
        source_tab_id.clone(),
        source_ws_id.clone(),
    )
    .await;
    let (new_ws_oid, new_tab_oid) = match saga_result {
        Ok(value) => {
            let id_of = |key: &str| value.get(key).and_then(|v| v.as_str()).unwrap_or_default().to_string();
            (id_of("new_workspace_id"), id_of("new_tab_id"))
        }
        Err(reason) => return WebReturnType::error(reason),
    };
    redock_origin::remember(state, &order, origin.as_ref()).await;
    super::pin::mark_floating_window(state, &new_ws_oid).await;

    // Layout setup for the new tab — make the moved block its
    // single root node so the frontend renders it. Best-effort;
    // reducer-routed (SPEC_864 Phase 3 seed / Phase 4 queue).
    if let Err(e) = setup_torn_off_stack_layout(state, &new_tab_oid, &block_id, &members).await {
        tracing::warn!(new_tab = %new_tab_oid, "TearOffBlock: layout setup failed: {} (block in tab but layout malformed)", e);
    }
    // Source tab: out of srv's tree, then the queued `delete` for the source
    // window (`queue_source_layout_delete`). Stack-safe: one tab of a
    // multi-tab pane leaves only that member, and the pane goes with its last
    // one, so a whole-pane tear-off removes each member in turn
    // (SPEC_PANE_TAB_DRAG_AND_DROP_2026_09_19.md §3.5, design 4). Best-effort:
    // the blocks have already moved.
    for member in &order {
        if let Err(e) = queue_source_layout_delete(state, &source_tab_id, member).await {
            tracing::warn!(source_tab = %source_tab_id, block = %member, "TearOffBlock: source layout delete-action enqueue failed: {}", e);
        }
    }
    if auto_close {
        close_source_tab_if_empty(state, &source_tab_id, &source_ws_id).await;
    }

    let updates = torn_off_updates(state, &source_tab_id, &source_ws_id, &new_ws_oid);
    WebReturnType::success_data_updates(
        serde_json::to_value(&new_ws_oid).unwrap_or_default(),
        updates,
    )
}

/// The object updates a tear-off owes the renderers: the source tab, the source workspace and the new one.
fn torn_off_updates(state: &AppState, source_tab_id: &str, source_ws_id: &str, new_ws_id: &str) -> Vec<MuxObjUpdate> {
    let store = &state.mstore;
    let mut updates = Vec::new();
    if let Ok(tab) = store.must_get::<Tab>(source_tab_id) {
        updates.push(MuxObjUpdate {
            updatetype: "update".into(),
            otype: OTYPE_TAB.to_string(),
            oid: source_tab_id.to_string(),
            obj: Some(mux_obj_to_value(&tab)),
        });
    }
    for ws_id in [source_ws_id, new_ws_id] {
        if let Ok(ws) = store.must_get::<Workspace>(ws_id) {
            updates.push(MuxObjUpdate {
                updatetype: "update".into(),
                otype: OTYPE_WORKSPACE.to_string(),
                oid: ws_id.to_string(),
                obj: Some(mux_obj_to_value(&ws)),
            });
        }
    }
    updates
}

/// The arguments of `RedockFloatingPane`, in the order the renderer sends them. The first five are required.
struct RedockArgs {
    block_id: String,
    source_tab_id: String,
    source_ws_id: String,
    target_tab_id: String,
    target_ws_id: String,
    /// Phase 4b: the optional direction hint from the ghost overlay. Both it and `direction` must be present
    /// for a split; if either is absent the block is inserted.
    target_block_id: Option<String>,
    direction: Option<u8>,
    /// Land the block as a TAB of `target_block_id`'s pane (its stack, activated) instead of as a split/insert.
    /// Used to roll a failed pane-tab tear-off back into the pane it came from
    /// (SPEC_PANE_TAB_DRAG_AND_DROP_2026_09_19.md §3.5, design 6).
    as_tab: bool,
    /// The floater's whole tab stack, in order (`block_id` is its first member, the one that lands as the pane).
    /// The rest land as tabs of that pane, so a torn-off pane goes back as it left. Absent → just `block_id`.
    members: Vec<String>,
    /// Which of the members is visible.
    active_block_id: String,
    /// The Redock button and `pane:redock`: back where the pane was torn from, when that place can still be
    /// found; the target above is then only the fallback. A drag redock names its own target and leaves this off.
    /// SPEC_FLOATING_PANE_REDOCK_TO_ORIGIN_2026_11_03.md.
    to_origin: bool,
    /// An agent's own move (its `dock`, a Stop's docking): the pane lands without taking the layout's focus from
    /// where the person is, and goes back to a pane it was a tab of without covering the tab shown there.
    quiet: bool,
}

impl RedockArgs {
    fn parse(args: &[serde_json::Value]) -> Result<Self, String> {
        let block_id: String = service::get_arg(args, 0)?;
        Ok(Self {
            source_tab_id: service::get_arg(args, 1)?,
            source_ws_id: service::get_arg(args, 2)?,
            target_tab_id: service::get_arg(args, 3)?,
            target_ws_id: service::get_arg(args, 4)?,
            target_block_id: service::get_optional_arg(args, 5).unwrap_or(None),
            direction: service::get_optional_arg(args, 6).unwrap_or(None),
            as_tab: service::get_optional_arg(args, 7).unwrap_or(None).unwrap_or(false),
            members: service::get_optional_arg(args, 8).unwrap_or(None).unwrap_or_default(),
            active_block_id: service::get_optional_arg(args, 9).unwrap_or(None).unwrap_or_else(|| block_id.clone()),
            to_origin: service::get_optional_arg(args, 10).unwrap_or(None).unwrap_or(false),
            quiet: service::get_optional_arg(args, 11).unwrap_or(None).unwrap_or(false),
            block_id,
        })
    }
}

// Floating-pane Phase 4a — re-dock a floater's block back into
// an existing tab in another workspace. Same shape as
// TearOffBlock's RPC handler: saga handles the reducer-state
// move (MoveBlock); layout writes are wcore-direct (the
// target's layout grows a leaf; the source's layout enqueues
// a delete action). Source floater closes via PR #1089's
// empty-tab watcher once its tab.blockids is empty.
// Spec: docs/specs/SPEC_FLOATING_PANE_REDOCK_2026-05-27.md
pub(crate) async fn handle_redock_floating_pane(state: &AppState, call: &WebCallType) -> WebReturnType {
    let mut a = match RedockArgs::parse(&call.args) {
        Ok(a) => a,
        Err(e) => return WebReturnType::error(e),
    };
    let origin = if a.to_origin {
        let (tab, ws, origin) = redock_origin::target_for(state, &a.block_id, a.target_tab_id.clone(), a.target_ws_id.clone()).await;
        a.target_tab_id = tab;
        a.target_ws_id = ws;
        origin
    } else {
        Resolution::Fallback
    };
    tracing::info!(
        block_id = %a.block_id,
        source_tab = %a.source_tab_id,
        source_ws = %a.source_ws_id,
        target_tab = %a.target_tab_id,
        target_ws = %a.target_ws_id,
        target_block_id = ?a.target_block_id,
        direction = ?a.direction,
        "[dnd:svc] RedockFloatingPane via saga"
    );
    // Every tab of the pane is asked about, not only the first: the rest follow it into the target tab.
    let mut moving = std::iter::once(&a.block_id).chain(&a.members);
    if let Some(e) = moving.find_map(|block| crate::server::tmux_mirrors::refuse_moved_pane(state, &a.target_tab_id, block).err()) {
        return WebReturnType::error(e);
    }
    let saga_result = crate::sagas::redock_floating_pane::run(
        state,
        a.block_id.clone(),
        a.source_tab_id.clone(),
        a.source_ws_id.clone(),
        a.target_tab_id.clone(),
        a.target_ws_id.clone(),
        None,
    )
    .await;
    if let Err(reason) = saga_result {
        return WebReturnType::error(reason);
    }

    // A chip dragged to another tab stays a chip there, unless it would be the only pane showing
    // content (SPEC_DRAG_MINIMIZED_PANES_2026_10_20.md §3 C). Read before its leaf leaves the source.
    let was_minimized = super::layout_intents::block_is_minimized(state, &a.source_tab_id, &a.block_id).await;

    // The block now belongs to the target tab. Take its leaf out of the
    // source tree first: a failure below must never leave the source showing
    // a block it no longer owns (the window would mirror that stale tree).
    if let Err(e) = leave_source(state, &a.source_tab_id, &a.block_id).await {
        tracing::error!(
            source_tab = %a.source_tab_id,
            "RedockFloatingPane: source layout delete failed — moving the block back: {}",
            e
        );
        put_redocked_block_back(state, &a.block_id, &a.target_tab_id, &a.source_tab_id).await;
        return WebReturnType::error(format!("redock layout delete failed: {e}"));
    }
    if let Err(e) = place_in_target(state, &a, &origin).await {
        // The block is in neither tree now: give it back to the source tab,
        // in its tree, rather than leave it running with no pane.
        tracing::error!(
            target_tab = %a.target_tab_id,
            "RedockFloatingPane: target layout action failed — moving the block back: {}",
            e
        );
        put_redocked_block_back(state, &a.block_id, &a.target_tab_id, &a.source_tab_id).await;
        return WebReturnType::error(format!("redock layout action failed: {e}"));
    }
    // Joining another pane as one of its tabs, that pane's own state applies, not the chip's.
    if was_minimized && !a.as_tab {
        if let Err(e) = super::layout_intents::minimize_block_in_layout(state, &a.target_tab_id, &a.block_id).await {
            tracing::warn!(target_tab = %a.target_tab_id, "RedockFloatingPane: keeping the moved chip minimized failed: {}", e);
        }
    }

    let stack_failure = dock_stack_members(state, &a).await;

    // The docked pane is home: the origin has done its job, on every tab of the pane.
    redock_origin::clear(state, &[vec![a.block_id.clone()], a.members.clone()].concat()).await;
    let updates = publish_redock_updates(state, &a.source_tab_id, &a.target_tab_id);

    if let Some(reason) = stack_failure {
        return WebReturnType::error(reason);
    }
    WebReturnType::success_data_updates(
        serde_json::json!({
            "redocked": true,
            "block_id": a.block_id,
            "target_tab_id": a.target_tab_id,
            "target_workspace_id": a.target_ws_id,
            "placed": origin.label(),
        }),
        updates,
    )
}

/// Target layout: enqueue the appropriate action on its `pendingbackendactions`. Phase 4b: when a direction hint is
/// present, queue SplitHorizontal/SplitVertical so the block lands in the exact slot the ghost previewed. Otherwise
/// fall back to the generic InsertNode (Phase 4a behavior).
async fn place_in_target(state: &AppState, a: &RedockArgs, origin: &Resolution) -> Result<(), String> {
    let (tab, block, focus) = (&a.target_tab_id, &a.block_id, !a.quiet);
    match (origin, a.target_block_id.as_deref(), a.direction) {
        (Resolution::StackMate(mate), _, _) => redock_as_tab(state, tab, block, mate, focus).await,
        (Resolution::Split(anchor), _, _) => redock_origin::place_at_anchor(state, tab, block, anchor, focus).await,
        (_, Some(target), _) if a.as_tab => redock_as_tab(state, tab, block, target, focus).await,
        (_, Some(target), Some(dir)) => queue_target_layout_split(state, tab, block, target, dir, focus).await,
        _ => queue_target_layout_insert(state, tab, block, focus).await,
    }
}

/// The rest of the stack, in order, as tabs of the pane that just landed. A failure part-way leaves the members
/// already docked docked, and this one and any after it in the floater (which stays open while it holds them);
/// the layout updates for the docked ones are still published, then the failure is reported.
async fn dock_stack_members(state: &AppState, a: &RedockArgs) -> Option<String> {
    for member in a.members.iter().filter(|m| **m != a.block_id) {
        if let Err(reason) = redock_stack_member(
            state,
            member,
            &a.block_id,
            &a.source_tab_id,
            &a.source_ws_id,
            &a.target_tab_id,
            &a.target_ws_id,
            *member == a.active_block_id,
        )
        .await
        {
            return Some(reason);
        }
    }
    None
}

/// The redock's object updates, also broadcast on the event bus.
fn publish_redock_updates(state: &AppState, source_tab_id: &str, target_tab_id: &str) -> Vec<MuxObjUpdate> {
    let updates = redock_updates(state, source_tab_id, target_tab_id);
    // CRITICAL: MuxObjUpdates in the response only reach the
    // CALLING renderer (the floater that's about to close). The
    // TARGET window's renderer is a different process and won't
    // see the layout change unless we explicitly broadcast on
    // the event bus. Mirrors the pattern in `app_api/agent_open.rs`.
    // Without this the target tab.blockids includes the new
    // block but its layout.rootnode doesn't → block invisible.
    // One batched frame so the renderer applies all of them in a single
    // reactive flush — see EventBus::broadcast_mux_obj_updates.
    state.event_bus.broadcast_mux_obj_updates(&updates);
    updates
}

/// The object updates a redock owes the renderers: the source and target tabs and their layouts. Layout updates
/// MUST come first: the queue helpers persist via the reducer route (SPEC_864 Phase 4), whose SQLite write is NOT
/// auto-broadcast (only the row gets a new version). Without them the target window never sees the new leaf and
/// renders nothing, and the source's pending delete action never gets pulled. Both layouts are read AFTER the
/// helpers return: they persist synchronously inside the reducer lock, so the re-read sees the appended actions.
fn redock_updates(state: &AppState, source_tab_id: &str, target_tab_id: &str) -> Vec<MuxObjUpdate> {
    let store = &state.mstore;
    let mut updates = Vec::new();
    for tab_id in [source_tab_id, target_tab_id] {
        let Ok(tab) = store.must_get::<Tab>(tab_id) else { continue };
        if let Ok(layout) = store.must_get::<LayoutState>(&tab.layoutstate) {
            updates.push(MuxObjUpdate {
                updatetype: "update".into(),
                otype: OTYPE_LAYOUT.to_string(),
                oid: tab.layoutstate.clone(),
                obj: Some(mux_obj_to_value(&layout)),
            });
        }
        updates.push(MuxObjUpdate {
            updatetype: "update".into(),
            otype: OTYPE_TAB.to_string(),
            oid: tab_id.to_string(),
            obj: Some(mux_obj_to_value(&tab)),
        });
    }
    updates
}

#[cfg(test)]
tokio::task_local! {
    /// Set by a test: the floating window closes itself once the move has emptied its tab, before the layout is edited,
    /// as it can in the app.
    pub(crate) static SOURCE_WINDOW_CLOSES: ();
}

/// What a test's `SOURCE_WINDOW_CLOSES` does: the close the app's window would do, only once its tab is empty.
#[cfg(test)]
async fn close_source_window_if_a_test_asks(state: &AppState, source_tab_id: &str) {
    if SOURCE_WINDOW_CLOSES.try_with(|_| ()).is_err() {
        return;
    }
    let emptied = state.srv_state.lock().await.tabs.get(source_tab_id).filter(|t| t.block_ids.is_empty()).map(|t| t.workspace_id.clone());
    if let Some(workspace_id) = emptied {
        crate::server::app_api::pane::delete_floater_workspace(state, &workspace_id).await;
    }
}

/// Take a moved block's leaf out of the source tree. A floating window closes itself as soon as its tab is empty, which
/// can be before this runs, and takes the tab with it. With no tab there is no leaf to take out, so that is no failure:
/// the move goes on and the block gets its place in the target.
async fn leave_source(state: &AppState, source_tab_id: &str, block_id: &str) -> Result<(), String> {
    #[cfg(test)]
    close_source_window_if_a_test_asks(state, source_tab_id).await;
    let Err(e) = queue_source_layout_delete(state, source_tab_id, block_id).await else { return Ok(()) };
    if state.srv_state.lock().await.tabs.contains_key(source_tab_id) {
        return Err(e);
    }
    tracing::info!(source_tab = %source_tab_id, block_id = %block_id, "RedockFloatingPane: the floating window closed before its layout was edited: {e}");
    Ok(())
}

/// Undo a redock whose layout step failed after the `MoveBlock` saga moved
/// `block_id` to `target_tab_id`: move it back to `source_tab_id` and, if the
/// source tree no longer holds it, append it there. Best effort; the caller
/// is already returning the original error.
async fn put_redocked_block_back(state: &AppState, block_id: &str, target_tab_id: &str, source_tab_id: &str) {
    // With the floating window closed there is nowhere to go back to: the block stays where it was moved, with a place.
    if !state.srv_state.lock().await.tabs.contains_key(source_tab_id) {
        if let Err(e) = queue_target_layout_insert(state, target_tab_id, block_id, true).await {
            tracing::error!(target_tab = %target_tab_id, "RedockFloatingPane: placing the block whose source tab is gone failed: {}", e);
        }
        return;
    }
    super::reducer_helpers::compensate_via_reducer(
        state,
        agentmux_common::ipc::Command::MoveBlock {
            block_id: block_id.to_string(),
            src_tab_id: target_tab_id.to_string(),
            dst_tab_id: source_tab_id.to_string(),
            dst_index: u32::MAX,
        },
        &state.mstore,
    )
    .await;
    let placed = state
        .srv_state
        .lock()
        .await
        .tabs
        .get(source_tab_id)
        .and_then(|t| t.rootnode.as_ref())
        .is_some_and(|root| crate::backend::layout::find_leaf_containing_block(root, block_id).is_some());
    if !placed {
        if let Err(e) = queue_target_layout_insert(state, source_tab_id, block_id, true).await {
            tracing::error!(source_tab = %source_tab_id, "RedockFloatingPane: putting the block back in the source layout failed: {}", e);
        }
    }
}

/// Move one more member of a floater's stack into the target tab and place it
/// as a tab of the pane `pane_block_id` (already docked there). Visible there
/// only when `activate`. On a failed layout step the block goes back to the
/// floater, as for the first member.
#[allow(clippy::too_many_arguments)]
async fn redock_stack_member(
    state: &AppState,
    block_id: &str,
    pane_block_id: &str,
    source_tab_id: &str,
    source_ws_id: &str,
    target_tab_id: &str,
    target_ws_id: &str,
    activate: bool,
) -> Result<(), String> {
    crate::sagas::redock_floating_pane::run(
        state,
        block_id.to_string(),
        source_tab_id.to_string(),
        source_ws_id.to_string(),
        target_tab_id.to_string(),
        target_ws_id.to_string(),
        None,
    )
    .await?;
    if let Err(e) = leave_source(state, source_tab_id, block_id).await {
        put_redocked_block_back(state, block_id, target_tab_id, source_tab_id).await;
        return Err(format!("redock layout delete failed: {e}"));
    }
    if let Err(e) = redock_as_tab(state, target_tab_id, block_id, pane_block_id, activate).await {
        put_redocked_block_back(state, block_id, target_tab_id, source_tab_id).await;
        return Err(format!("redock layout action failed: {e}"));
    }
    Ok(())
}

/// Place a just-redocked block as a TAB of the pane holding
/// `target_block_id`, active when `activate`: the reducer's own tree first
/// (`LayoutStackPush`, which also checks the block now lives in this tab),
/// then a queued `stackpush` so the window showing that tab adds the pill.
/// Same backend-then-frontend shape as `pane.moveTab`.
pub(super) async fn redock_as_tab(
    state: &AppState,
    target_tab_id: &str,
    block_id: &str,
    target_block_id: &str,
    activate: bool,
) -> Result<(), String> {
    let events = dispatch_to_reducer(
        state,
        agentmux_common::ipc::Command::LayoutStackPush {
            tab_id: target_tab_id.to_string(),
            target_block_id: target_block_id.to_string(),
            block_id: block_id.to_string(),
            activate,
            correlation_id: String::new(),
        },
    )
    .await;
    if let Some(msg) = events.iter().find_map(|e| match e {
        agentmux_common::ipc::Event::Error { message, .. } => Some(message.clone()),
        _ => None,
    }) {
        return Err(msg);
    }
    for ev in &events {
        let _ = crate::persist_subscriber::apply_event_to_mstore(ev, &state.mstore);
    }
    publish_events(state, &events);
    queue_target_stack_push(state, target_tab_id, block_id, target_block_id, activate).await
}

// Phase E.5.5 — TearOffTab migrated to saga. Closes the
// smoke regression where wcore::tear_off_tab created the new
// workspace bypassing the reducer, leaving the new window's
// CreateTab/etc. calls failing on "workspace not found"
// checks against the reducer's stale view.
pub(crate) async fn handle_tear_off_tab(state: &AppState, call: &WebCallType) -> WebReturnType {
    let store = &state.mstore;
    let args = &call.args;
    let tab_id: String = match service::get_arg(args, 0) {
        Ok(v) => v,
        Err(e) => return WebReturnType::error(e),
    };
    let source_ws_id: String = match service::get_arg(args, 1) {
        Ok(v) => v,
        Err(e) => return WebReturnType::error(e),
    };
    tracing::info!(tab_id = %tab_id, source_ws = %source_ws_id, "[dnd:svc] TearOffTab via saga");
    match crate::sagas::tear_off_tab::run(state, tab_id, source_ws_id.clone()).await {
        Ok(saga_result) => {
            let new_ws_oid = saga_result
                .get("new_workspace_id")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let mut updates = Vec::new();
            if let Ok(src_ws) = store.must_get::<Workspace>(&source_ws_id) {
                updates.push(MuxObjUpdate {
                    updatetype: "update".into(),
                    otype: OTYPE_WORKSPACE.to_string(),
                    oid: source_ws_id.clone(),
                    obj: Some(mux_obj_to_value(&src_ws)),
                });
            }
            if let Ok(new_ws) = store.must_get::<Workspace>(&new_ws_oid) {
                updates.push(MuxObjUpdate {
                    updatetype: "update".into(),
                    otype: OTYPE_WORKSPACE.to_string(),
                    oid: new_ws_oid.clone(),
                    obj: Some(mux_obj_to_value(&new_ws)),
                });
            }
            WebReturnType::success_data_updates(
                serde_json::to_value(&new_ws_oid).unwrap_or_default(),
                updates,
            )
        }
        Err(reason) => WebReturnType::error(reason),
    }
}

#[cfg(test)]
mod tests {
    //! Tearing ONE tab out of a multi-tab pane, and putting it back as a tab.
    //! SPEC_PANE_TAB_DRAG_AND_DROP_2026_09_19.md §3.5 (designs 4 and 6).
    use super::*;
    use crate::server::tests::{dispatch_apply, test_state};
    use agentmux_common::ipc::{Command, Event};

    fn call(method: &str, args: Vec<serde_json::Value>) -> WebCallType {
        WebCallType { service: "workspace".into(), method: method.into(), uicontext: None, args }
    }

    /// A workspace with one tab laid out as `[pane-src: stack a,b (active
    /// a)] | [pane-other: c]`. Returns (ws_id, tab_id, a, b, c).
    async fn two_tab_pane_and_a_neighbour(state: &AppState) -> (String, String, String, String, String) {
        let ws_id = dispatch_apply(state, Command::CreateWorkspace { name: "w".into() })
            .await
            .iter()
            .find_map(|e| match e {
                Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
                _ => None,
            })
            .unwrap();
        let tab_id = dispatch_apply(state, Command::CreateTab { workspace_id: ws_id.clone(), name: "t".into() })
            .await
            .iter()
            .find_map(|e| match e {
                Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
                _ => None,
            })
            .unwrap();
        let mut ids = Vec::new();
        for _ in 0..3 {
            let id = dispatch_apply(state, Command::CreateBlock { tab_id: tab_id.clone(), meta: serde_json::Value::Null })
                .await
                .iter()
                .find_map(|e| match e {
                    Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
                    _ => None,
                })
                .unwrap();
            ids.push(id);
        }
        let (a, b, c) = (ids[0].clone(), ids[1].clone(), ids[2].clone());
        dispatch_apply(
            state,
            Command::LayoutSetTree {
                tab_id: tab_id.clone(),
                new_tree: Some(agentmux_common::LayoutNode {
                    id: "root".into(),
                    children: vec![
                        agentmux_common::LayoutNode {
                            id: "pane-src".into(),
                            data: Some(agentmux_common::LayoutNodeData {
                                block_id: a.clone(),
                                block_stack: vec![a.clone(), b.clone()],
                                active_block_id: a.clone(),
                                ..Default::default()
                            }),
                            ..Default::default()
                        },
                        agentmux_common::LayoutNode {
                            id: "pane-other".into(),
                            data: Some(agentmux_common::LayoutNodeData { block_id: c.clone(), ..Default::default() }),
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                }),
                correlation_id: String::new(),
                slices: None,
            },
        )
        .await;
        (ws_id, tab_id, a, b, c)
    }

    async fn tear_off(state: &AppState, block: &str, tab_id: &str, ws_id: &str) -> String {
        let ret = handle_tear_off_block(
            state,
            &call("TearOffBlock", vec![block.into(), tab_id.into(), ws_id.into(), true.into()]),
        )
        .await;
        assert!(ret.error.is_none(), "TearOffBlock failed: {:?}", ret.error);
        ret.data.as_ref().and_then(|v| v.as_str()).expect("new workspace id").to_string()
    }

    async fn src_pane_members(state: &AppState, tab_id: &str) -> (Vec<String>, String, Vec<String>) {
        let srv = state.srv_state.lock().await;
        let tab = &srv.tabs[tab_id];
        let root = tab.rootnode.as_ref().expect("source tree");
        let src = crate::backend::layout::find_node_by_id(root, "pane-src").expect("source pane survives");
        let data = src.data.as_ref().unwrap();
        (crate::backend::layout::leaf_members(data), data.block_id.clone(), tab.block_ids.clone())
    }

    #[tokio::test]
    async fn tearing_off_a_background_tab_keeps_its_pane_and_siblings_in_the_backend_tree() {
        let state = test_state();
        let (ws_id, tab_id, a, b, c) = two_tab_pane_and_a_neighbour(&state).await;

        tear_off(&state, &b, &tab_id, &ws_id).await;

        let (members, visible, blocks) = src_pane_members(&state, &tab_id).await;
        assert_eq!(members, vec![a.clone()], "only the torn-off tab left the pane");
        assert_eq!(visible, a);
        assert!(blocks.contains(&a) && blocks.contains(&c) && !blocks.contains(&b));
        // The source window is still told to prune its own copy.
        let tab = state.mstore.must_get::<Tab>(&tab_id).unwrap();
        let layout = state.mstore.must_get::<LayoutState>(&tab.layoutstate).unwrap();
        assert!(
            layout.pendingbackendactions.unwrap_or_default().iter().any(|x| x.actiontype == "delete" && x.blockid == b),
            "queued frontend delete"
        );
    }

    #[tokio::test]
    async fn tearing_off_the_visible_tab_makes_its_neighbour_visible() {
        let state = test_state();
        let (ws_id, tab_id, a, b, _c) = two_tab_pane_and_a_neighbour(&state).await;

        tear_off(&state, &a, &tab_id, &ws_id).await;

        let (members, visible, _) = src_pane_members(&state, &tab_id).await;
        assert_eq!(members, vec![b.clone()]);
        assert_eq!(visible, b, "the right-hand neighbour becomes visible");
    }

    #[tokio::test]
    async fn a_redock_whose_layout_step_fails_puts_the_block_back_where_it_was() {
        let state = test_state();
        let (ws_id, tab_id, _a, b, _c) = two_tab_pane_and_a_neighbour(&state).await;
        let new_ws = tear_off(&state, &b, &tab_id, &ws_id).await;
        let floater_tab = state.srv_state.lock().await.workspaces[&new_ws].tab_ids[0].clone();

        // As a tab of a pane that doesn't exist: the ownership move succeeds,
        // then the layout step fails.
        let ret = handle_redock_floating_pane(
            &state,
            &call(
                "RedockFloatingPane",
                vec![
                    b.clone().into(),
                    floater_tab.clone().into(),
                    new_ws.into(),
                    tab_id.clone().into(),
                    ws_id.into(),
                    "no-such-block".into(),
                    serde_json::Value::Null,
                    true.into(),
                ],
            ),
        )
        .await;
        assert!(ret.error.is_some(), "the redock reports the failure");

        let s = state.srv_state.lock().await;
        let holds = |tab: &str| {
            s.tabs[tab].rootnode.as_ref().is_some_and(|r| crate::backend::layout::find_leaf_containing_block(r, &b).is_some())
        };
        assert_eq!(s.blocks[&b].tab_id, floater_tab, "the block is back in its own tab");
        assert!(s.tabs[&floater_tab].block_ids.contains(&b));
        assert!(holds(&floater_tab), "and in that tab's layout");
        assert!(!s.tabs[&tab_id].block_ids.contains(&b), "the target tab doesn't own it");
        assert!(!holds(&tab_id), "and doesn't show it");
    }

    #[tokio::test]
    async fn an_agent_pane_is_not_redocked_into_a_mirrored_tab() {
        let state = test_state();
        let (ws_id, tab_id, _a, b, _c) = two_tab_pane_and_a_neighbour(&state).await;
        let new_ws = tear_off(&state, &b, &tab_id, &ws_id).await;
        let floater_tab = state.srv_state.lock().await.workspaces[&new_ws].tab_ids[0].clone();
        let mut block = state.mstore.must_get::<Block>(&b).unwrap();
        block.meta.insert("view".to_string(), "agent".into());
        state.mstore.update(&mut block).unwrap();
        let mut tab = state.mstore.must_get::<Tab>(&tab_id).unwrap();
        tab.meta.insert("tmux:session".to_string(), "main".into());
        state.mstore.update(&mut tab).unwrap();

        let ret = handle_redock_floating_pane(
            &state,
            &call(
                "RedockFloatingPane",
                vec![
                    b.clone().into(),
                    floater_tab.clone().into(),
                    new_ws.into(),
                    tab_id.clone().into(),
                    ws_id.into(),
                    serde_json::Value::Null,
                    serde_json::Value::Null,
                    true.into(),
                ],
            ),
        )
        .await;
        assert!(ret.error.is_some_and(|e| e.contains("tmux session")), "refused, with the reason");

        let s = state.srv_state.lock().await;
        assert_eq!(s.blocks[&b].tab_id, floater_tab, "the pane stays where it was");
        assert!(!s.tabs[&tab_id].block_ids.contains(&b));
    }

    #[tokio::test]
    async fn an_agent_tab_behind_a_terminal_is_not_redocked_into_a_mirrored_tab() {
        let state = test_state();
        let (ws_id, tab_id, a, b, _c) = two_tab_pane_and_a_neighbour(&state).await;
        let new_ws = tear_off_pane(&state, &b, &[a.clone(), b.clone()], &tab_id, &ws_id).await;
        let floater_tab = state.srv_state.lock().await.workspaces[&new_ws].tab_ids[0].clone();
        let mut block = state.mstore.must_get::<Block>(&b).unwrap();
        block.meta.insert("view".to_string(), "agent".into());
        state.mstore.update(&mut block).unwrap();
        let mut tab = state.mstore.must_get::<Tab>(&tab_id).unwrap();
        tab.meta.insert("tmux:session".to_string(), "main".into());
        state.mstore.update(&mut tab).unwrap();

        // The floating pane's stack goes back: its first tab is not an agent, its second is.
        let ret = handle_redock_floating_pane(
            &state,
            &call(
                "RedockFloatingPane",
                vec![
                    a.clone().into(),
                    floater_tab.clone().into(),
                    new_ws.into(),
                    tab_id.clone().into(),
                    ws_id.into(),
                    serde_json::Value::Null,
                    serde_json::Value::Null,
                    false.into(),
                    serde_json::json!([a.clone(), b.clone()]),
                    b.clone().into(),
                ],
            ),
        )
        .await;
        assert!(ret.error.is_some_and(|e| e.contains("tmux session")), "refused, with the reason");

        let s = state.srv_state.lock().await;
        for block in [&a, &b] {
            assert_eq!(s.blocks[block].tab_id, floater_tab, "the whole pane stays where it was");
            assert!(!s.tabs[&tab_id].block_ids.contains(block));
        }
    }

    #[tokio::test]
    async fn redock_as_tab_puts_a_torn_off_tab_back_into_its_pane() {
        let state = test_state();
        let (ws_id, tab_id, a, b, _c) = two_tab_pane_and_a_neighbour(&state).await;
        let new_ws = tear_off(&state, &b, &tab_id, &ws_id).await;
        let floater_tab = state.srv_state.lock().await.workspaces[&new_ws].tab_ids[0].clone();

        // The rollback path: back as a TAB of the pane it came from.
        let ret = handle_redock_floating_pane(
            &state,
            &call(
                "RedockFloatingPane",
                vec![
                    b.clone().into(),
                    floater_tab.into(),
                    new_ws.into(),
                    tab_id.clone().into(),
                    ws_id.into(),
                    a.clone().into(),
                    serde_json::Value::Null,
                    true.into(),
                ],
            ),
        )
        .await;
        assert!(ret.error.is_none(), "redock failed: {:?}", ret.error);

        let (members, visible, blocks) = src_pane_members(&state, &tab_id).await;
        assert_eq!(members, vec![a, b.clone()], "back in its pane's stack, not a split");
        assert_eq!(visible, b, "and visible");
        assert!(blocks.contains(&b), "and back in the tab");
        let tab = state.mstore.must_get::<Tab>(&tab_id).unwrap();
        let layout = state.mstore.must_get::<LayoutState>(&tab.layoutstate).unwrap();
        assert!(
            layout.pendingbackendactions.unwrap_or_default().iter().any(|x| x.actiontype == "stackpush" && x.blockid == b),
            "the window showing the pane is told to add the pill"
        );
    }

    /// `TearOffBlock` for a whole pane: `block` visible, `members` its stack.
    async fn tear_off_pane(state: &AppState, block: &str, members: &[String], tab_id: &str, ws_id: &str) -> String {
        let ret = handle_tear_off_block(
            state,
            &call(
                "TearOffBlock",
                vec![block.into(), tab_id.into(), ws_id.into(), true.into(), serde_json::json!(members)],
            ),
        )
        .await;
        assert!(ret.error.is_none(), "TearOffBlock failed: {:?}", ret.error);
        ret.data.as_ref().and_then(|v| v.as_str()).expect("new workspace id").to_string()
    }

    async fn floater_pane(state: &AppState, new_ws: &str) -> (String, Vec<String>, String, Vec<String>) {
        let srv = state.srv_state.lock().await;
        let tab_id = srv.workspaces[new_ws].tab_ids[0].clone();
        let tab = &srv.tabs[&tab_id];
        let root = tab.rootnode.as_ref().expect("floater tree");
        let data = root.data.as_ref().expect("one leaf");
        (tab_id, crate::backend::layout::leaf_members(data), data.active_block_id.clone(), tab.block_ids.clone())
    }

    #[tokio::test]
    async fn tearing_off_a_whole_pane_moves_every_tab_and_the_pane_with_them() {
        let state = test_state();
        let (ws_id, tab_id, a, b, c) = two_tab_pane_and_a_neighbour(&state).await;

        // b is the visible tab when the pane is dragged out by its header.
        let new_ws = tear_off_pane(&state, &b, &[a.clone(), b.clone()], &tab_id, &ws_id).await;

        let (_, members, active, floater_blocks) = floater_pane(&state, &new_ws).await;
        assert_eq!(members, vec![a.clone(), b.clone()], "the pane keeps its tab order");
        assert_eq!(active, b, "and its visible tab");
        assert_eq!(floater_blocks.first(), Some(&b), "the visible block is the floater tab's first");
        assert_eq!(floater_blocks.len(), 2);

        // The source lost the whole pane and kept its neighbour.
        let srv = state.srv_state.lock().await;
        let src = &srv.tabs[&tab_id];
        assert_eq!(src.block_ids, vec![c.clone()]);
        let root = src.rootnode.as_ref().unwrap();
        assert!(crate::backend::layout::find_node_by_id(root, "pane-src").is_none(), "the pane left");
        assert!(crate::backend::layout::find_leaf_containing_block(root, &c).is_some());
        drop(srv);
        let tab = state.mstore.must_get::<Tab>(&tab_id).unwrap();
        let layout = state.mstore.must_get::<LayoutState>(&tab.layoutstate).unwrap();
        let deletes: Vec<_> = layout
            .pendingbackendactions
            .unwrap_or_default()
            .into_iter()
            .filter(|x| x.actiontype == "delete")
            .map(|x| x.blockid)
            .collect();
        assert!(deletes.contains(&a) && deletes.contains(&b), "the source window is told to drop both: {deletes:?}");
    }

    #[tokio::test]
    async fn a_whole_pane_tear_off_with_a_member_from_another_tab_moves_nothing() {
        let state = test_state();
        let (ws_id, tab_id, a, b, _c) = two_tab_pane_and_a_neighbour(&state).await;
        let ret = handle_tear_off_block(
            &state,
            &call(
                "TearOffBlock",
                vec![
                    b.clone().into(),
                    tab_id.clone().into(),
                    ws_id.into(),
                    true.into(),
                    serde_json::json!([a.clone(), b.clone(), "ghost-block"]),
                ],
            ),
        )
        .await;
        assert!(ret.error.is_some(), "an unknown member is rejected up front");
        let srv = state.srv_state.lock().await;
        assert!(srv.tabs[&tab_id].block_ids.contains(&a) && srv.tabs[&tab_id].block_ids.contains(&b));
        assert_eq!(srv.workspaces.len(), 1, "no workspace was left behind");
    }

    #[tokio::test]
    async fn redocking_a_torn_off_pane_puts_every_tab_back_in_order_with_the_same_visible_one() {
        let state = test_state();
        let (ws_id, tab_id, a, b, c) = two_tab_pane_and_a_neighbour(&state).await;
        let new_ws = tear_off_pane(&state, &b, &[a.clone(), b.clone()], &tab_id, &ws_id).await;
        let (floater_tab, ..) = floater_pane(&state, &new_ws).await;

        // Dock it back beside the neighbour, as the ghost overlay would.
        let ret = handle_redock_floating_pane(
            &state,
            &call(
                "RedockFloatingPane",
                vec![
                    a.clone().into(),
                    floater_tab.clone().into(),
                    new_ws.clone().into(),
                    tab_id.clone().into(),
                    ws_id.into(),
                    c.clone().into(),
                    1.into(),
                    serde_json::Value::Null,
                    serde_json::json!([a.clone(), b.clone()]),
                    b.clone().into(),
                ],
            ),
        )
        .await;
        assert!(ret.error.is_none(), "redock failed: {:?}", ret.error);

        let srv = state.srv_state.lock().await;
        let root = srv.tabs[&tab_id].rootnode.as_ref().unwrap();
        let pane = crate::backend::layout::find_leaf_containing_block(root, &a).expect("the pane is back");
        let data = pane.data.as_ref().unwrap();
        assert_eq!(crate::backend::layout::leaf_members(data), vec![a.clone(), b.clone()], "same tab order");
        assert_eq!(data.block_id, b, "same visible tab");
        assert!(srv.tabs[&floater_tab].block_ids.is_empty(), "nothing is left in the floater");
        assert!(srv.tabs[&tab_id].block_ids.contains(&a) && srv.tabs[&tab_id].block_ids.contains(&b));
    }

    // ---- Redock to the origin (SPEC_FLOATING_PANE_REDOCK_TO_ORIGIN_2026_11_03.md) ----

    /// A window that shows `ws_id`: the origin is only used while its workspace is open in one.
    async fn open_window_on(state: &AppState, ws_id: &str) {
        state.srv_state.lock().await.windows.insert(
            "w1".into(),
            crate::state::WindowRecord { window_id: "w1".into(), workspace_id: ws_id.into() },
        );
    }

    async fn new_tab(state: &AppState, ws_id: &str) -> String {
        dispatch_apply(state, Command::CreateTab { workspace_id: ws_id.into(), name: "fallback".into() })
            .await
            .iter()
            .find_map(|e| match e {
                Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
                _ => None,
            })
            .unwrap()
    }

    /// The Redock button's call: the floater's one block, `fallback` as the target it names, `toOrigin` on.
    async fn redock_by_button(state: &AppState, block: &str, floater_tab: &str, floater_ws: &str, fallback_tab: &str, fallback_ws: &str) -> WebReturnType {
        handle_redock_floating_pane(
            state,
            &call(
                "RedockFloatingPane",
                vec![
                    block.into(),
                    floater_tab.into(),
                    floater_ws.into(),
                    fallback_tab.into(),
                    fallback_ws.into(),
                    serde_json::Value::Null,
                    serde_json::Value::Null,
                    false.into(),
                    serde_json::json!([block]),
                    block.into(),
                    true.into(),
                ],
            ),
        )
        .await
    }

    async fn leaf_blocks(state: &AppState, tab_id: &str) -> Vec<String> {
        fn walk(n: &agentmux_common::LayoutNode, out: &mut Vec<String>) {
            if let Some(d) = n.data.as_ref() {
                out.push(d.block_id.clone());
            }
            n.children.iter().for_each(|c| walk(c, out));
        }
        let srv = state.srv_state.lock().await;
        let mut out = Vec::new();
        if let Some(root) = srv.tabs[tab_id].rootnode.as_ref() {
            walk(root, &mut out);
        }
        out
    }

    #[tokio::test]
    async fn the_button_puts_a_torn_off_pane_back_beside_its_neighbour_not_in_the_fallback_tab() {
        let state = test_state();
        let (ws_id, tab_id, a, _b, c) = two_tab_pane_and_a_neighbour(&state).await;
        open_window_on(&state, &ws_id).await;
        let fallback_tab = new_tab(&state, &ws_id).await;
        let new_ws = tear_off(&state, &c, &tab_id, &ws_id).await;
        let floater_tab = state.srv_state.lock().await.workspaces[&new_ws].tab_ids[0].clone();
        let recorded = state.mstore.must_get::<Block>(&c).unwrap().meta.contains_key(redock_origin::META_KEY);
        assert!(recorded, "the tear-off recorded where the pane was");

        let ret = redock_by_button(&state, &c, &floater_tab, &new_ws, &fallback_tab, &ws_id).await;
        assert!(ret.error.is_none(), "redock failed: {:?}", ret.error);

        let data = ret.data.unwrap();
        assert_eq!(data["placed"], "neighbour");
        assert_eq!(data["target_tab_id"], tab_id.as_str());
        assert_eq!(leaf_blocks(&state, &tab_id).await, vec![a, c.clone()], "after its old neighbour, as it was");
        assert!(leaf_blocks(&state, &fallback_tab).await.is_empty(), "nothing went to the fallback tab");
        let cleared = !state.mstore.must_get::<Block>(&c).unwrap().meta.contains_key(redock_origin::META_KEY);
        assert!(cleared, "a docked pane keeps no origin");
    }

    #[tokio::test]
    async fn the_button_falls_back_to_the_named_tab_when_the_origin_window_is_gone() {
        let state = test_state();
        let (ws_id, tab_id, _a, _b, c) = two_tab_pane_and_a_neighbour(&state).await;
        // No window shows the origin workspace: the pane would land where nobody sees it.
        let fallback_tab = new_tab(&state, &ws_id).await;
        let new_ws = tear_off(&state, &c, &tab_id, &ws_id).await;
        let floater_tab = state.srv_state.lock().await.workspaces[&new_ws].tab_ids[0].clone();

        let ret = redock_by_button(&state, &c, &floater_tab, &new_ws, &fallback_tab, &ws_id).await;
        assert!(ret.error.is_none(), "redock failed: {:?}", ret.error);

        let data = ret.data.unwrap();
        assert_eq!(data["placed"], "fallback");
        assert_eq!(data["target_tab_id"], fallback_tab.as_str());
        assert_eq!(leaf_blocks(&state, &fallback_tab).await, vec![c]);
    }

    #[tokio::test]
    async fn a_redock_that_names_its_own_target_ignores_the_origin() {
        let state = test_state();
        let (ws_id, tab_id, _a, _b, c) = two_tab_pane_and_a_neighbour(&state).await;
        open_window_on(&state, &ws_id).await;
        let other_tab = new_tab(&state, &ws_id).await;
        let new_ws = tear_off(&state, &c, &tab_id, &ws_id).await;
        let floater_tab = state.srv_state.lock().await.workspaces[&new_ws].tab_ids[0].clone();

        // The drag redock passes no `toOrigin`.
        let ret = handle_redock_floating_pane(
            &state,
            &call(
                "RedockFloatingPane",
                vec![c.clone().into(), floater_tab.into(), new_ws.into(), other_tab.clone().into(), ws_id.into()],
            ),
        )
        .await;
        assert!(ret.error.is_none(), "redock failed: {:?}", ret.error);
        assert_eq!(ret.data.unwrap()["placed"], "fallback");
        assert_eq!(leaf_blocks(&state, &other_tab).await, vec![c], "it went where it was dropped");
    }

    // A pane dragged to another tab keeps its display state: a chip stays a chip, unless it would be
    // the only pane showing content there. SPEC_DRAG_MINIMIZED_PANES_2026_10_20.md §3 C. These run the
    // whole redock (the saga, the source delete, the target placement, the minimize) on one AppState.

    /// One workspace with two tabs. Each tab's layout is a row of single-block panes, one per entry of
    /// `src` / `dst` (`true`: that pane is minimized, a chip; no entries: an empty tab). Returns (ws_id, src_tab, src_blocks,
    /// dst_tab, dst_blocks).
    async fn two_tabs(state: &AppState, src: &[bool], dst: &[bool]) -> (String, String, Vec<String>, String, Vec<String>) {
        let ws_id = dispatch_apply(state, Command::CreateWorkspace { name: "w".into() })
            .await
            .iter()
            .find_map(|e| match e {
                Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
                _ => None,
            })
            .unwrap();
        let mut tabs = Vec::new();
        for (name, panes) in [("src", src), ("dst", dst)] {
            let tab_id = new_tab(state, &ws_id).await;
            let mut blocks = Vec::new();
            for _ in panes {
                let ev = dispatch_apply(state, Command::CreateBlock { tab_id: tab_id.clone(), meta: serde_json::Value::Null }).await;
                blocks.push(
                    ev.iter()
                        .find_map(|e| match e {
                            Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
                            _ => None,
                        })
                        .unwrap(),
                );
            }
            let pane = |i: usize| agentmux_common::LayoutNode {
                id: format!("{name}-{i}"),
                data: Some(agentmux_common::LayoutNodeData { block_id: blocks[i].clone(), ..Default::default() }),
                minimized: panes[i],
                ..Default::default()
            };
            let tree = match panes.len() {
                0 => None,
                1 => Some(pane(0)),
                n => Some(agentmux_common::LayoutNode { id: format!("{name}-root"), children: (0..n).map(pane).collect(), ..Default::default() }),
            };
            dispatch_apply(
                state,
                Command::LayoutSetTree { tab_id: tab_id.clone(), new_tree: tree, correlation_id: String::new(), slices: None },
            )
            .await;
            tabs.push((tab_id, blocks));
        }
        let (dst_tab, dst_blocks) = tabs.pop().unwrap();
        let (src_tab, src_blocks) = tabs.pop().unwrap();
        (ws_id, src_tab, src_blocks, dst_tab, dst_blocks)
    }

    /// The tab-to-tab redock the drag makes, with the optional drop-onto-a-pane hint: `onto` is the
    /// pane's block, and the block lands as a tab of that pane.
    async fn redock_dragged(state: &AppState, block: &str, src_tab: &str, dst_tab: &str, ws_id: &str, onto: Option<&str>) -> WebReturnType {
        let mut args: Vec<serde_json::Value> =
            vec![block.into(), src_tab.into(), ws_id.into(), dst_tab.into(), ws_id.into()];
        if let Some(target) = onto {
            args.extend([target.into(), serde_json::Value::Null, true.into()]);
        }
        handle_redock_floating_pane(state, &call("RedockFloatingPane", args)).await
    }

    /// Whether `block`'s pane in `tab_id` is a chip in srv's tree, and None when it is in no pane there.
    async fn is_chip(state: &AppState, tab_id: &str, block: &str) -> Option<bool> {
        let srv = state.srv_state.lock().await;
        let root = srv.tabs[tab_id].rootnode.as_ref()?;
        crate::backend::layout::find_leaf_containing_block(root, block).map(|leaf| leaf.minimized)
    }

    /// The `minimize` actions queued for the window showing `tab_id`, as the blocks they name.
    fn queued_minimize_actions(state: &AppState, tab_id: &str) -> Vec<String> {
        let tab = state.mstore.must_get::<Tab>(tab_id).unwrap();
        let layout = state.mstore.must_get::<LayoutState>(&tab.layoutstate).unwrap();
        layout
            .pendingbackendactions
            .unwrap_or_default()
            .iter()
            .filter(|a| a.actiontype == "minimize")
            .map(|a| a.blockid.clone())
            .collect()
    }

    #[tokio::test]
    async fn a_chip_redocked_into_a_tab_with_an_expanded_pane_stays_a_chip() {
        let state = test_state();
        let (ws_id, src_tab, src, dst_tab, dst) = two_tabs(&state, &[true, false], &[false]).await;
        let chip = src[0].clone();
        assert_eq!(is_chip(&state, &src_tab, &chip).await, Some(true));

        let ret = redock_dragged(&state, &chip, &src_tab, &dst_tab, &ws_id, None).await;
        assert!(ret.error.is_none(), "redock failed: {:?}", ret.error);

        assert_eq!(is_chip(&state, &dst_tab, &chip).await, Some(true), "it arrives as a chip");
        assert_eq!(is_chip(&state, &dst_tab, &dst[0]).await, Some(false), "the pane already there still shows");
        assert_eq!(is_chip(&state, &src_tab, &chip).await, None, "the source tab no longer shows it");
        assert_eq!(state.srv_state.lock().await.blocks[&chip].tab_id, dst_tab, "and the target tab owns it");
        assert_eq!(queued_minimize_actions(&state, &dst_tab), vec![chip], "the window showing the target is told too");
    }

    #[tokio::test]
    async fn a_chip_redocked_into_an_empty_tab_arrives_expanded() {
        let state = test_state();
        let (ws_id, src_tab, src, dst_tab, _dst) = two_tabs(&state, &[true, false], &[]).await;
        let chip = src[0].clone();

        let ret = redock_dragged(&state, &chip, &src_tab, &dst_tab, &ws_id, None).await;
        assert!(ret.error.is_none(), "redock failed: {:?}", ret.error);

        // A tab always shows one pane with content: the moved pane is the only one there, so the
        // minimize is refused and it stays restored.
        assert_eq!(is_chip(&state, &dst_tab, &chip).await, Some(false), "it arrives expanded");
        assert!(queued_minimize_actions(&state, &dst_tab).is_empty(), "nothing tells the window to minimize it");
        assert_eq!(is_chip(&state, &src_tab, &chip).await, None, "the source tab no longer shows it");
    }

    #[tokio::test]
    async fn a_chip_redocked_into_a_tab_of_nothing_but_chips_arrives_expanded() {
        // No chip is a place to insert at, so the pane goes in at the root of the target tree; it is
        // then the only pane showing content there, so the minimize is refused and it stays restored.
        let state = test_state();
        let (ws_id, src_tab, src, dst_tab, dst) = two_tabs(&state, &[true, false], &[true, true]).await;
        let chip = src[0].clone();

        let ret = redock_dragged(&state, &chip, &src_tab, &dst_tab, &ws_id, None).await;
        assert!(ret.error.is_none(), "redock failed: {:?}", ret.error);

        assert_eq!(is_chip(&state, &dst_tab, &chip).await, Some(false), "it arrives expanded");
        assert_eq!(is_chip(&state, &dst_tab, &dst[0]).await, Some(true), "the chips there are untouched");
        assert_eq!(is_chip(&state, &dst_tab, &dst[1]).await, Some(true));
        assert!(queued_minimize_actions(&state, &dst_tab).is_empty(), "nothing tells the window to minimize it");
        assert_eq!(is_chip(&state, &src_tab, &chip).await, None, "the source tab no longer shows it");
        assert_eq!(state.srv_state.lock().await.blocks[&chip].tab_id, dst_tab, "and the target tab owns it");
    }

    #[tokio::test]
    async fn an_expanded_pane_redocked_into_a_tab_of_nothing_but_chips_stays_expanded() {
        let state = test_state();
        let (ws_id, src_tab, src, dst_tab, dst) = two_tabs(&state, &[false, false], &[true]).await;
        let pane = src[0].clone();

        let ret = redock_dragged(&state, &pane, &src_tab, &dst_tab, &ws_id, None).await;
        assert!(ret.error.is_none(), "redock failed: {:?}", ret.error);

        assert_eq!(is_chip(&state, &dst_tab, &pane).await, Some(false));
        assert_eq!(is_chip(&state, &dst_tab, &dst[0]).await, Some(true), "the chip there is still a chip");
    }

    #[tokio::test]
    async fn an_expanded_pane_redocked_to_another_tab_stays_expanded() {
        let state = test_state();
        let (ws_id, src_tab, src, dst_tab, dst) = two_tabs(&state, &[false, false], &[false]).await;
        let pane = src[0].clone();

        let ret = redock_dragged(&state, &pane, &src_tab, &dst_tab, &ws_id, None).await;
        assert!(ret.error.is_none(), "redock failed: {:?}", ret.error);

        assert_eq!(is_chip(&state, &dst_tab, &pane).await, Some(false));
        assert_eq!(is_chip(&state, &dst_tab, &dst[0]).await, Some(false));
        assert!(queued_minimize_actions(&state, &dst_tab).is_empty());
    }

    #[tokio::test]
    async fn a_chip_dropped_as_a_tab_of_an_expanded_pane_takes_that_panes_state() {
        let state = test_state();
        let (ws_id, src_tab, src, dst_tab, dst) = two_tabs(&state, &[true, false], &[false, true]).await;
        let chip = src[0].clone();

        let ret = redock_dragged(&state, &chip, &src_tab, &dst_tab, &ws_id, Some(&dst[0])).await;
        assert!(ret.error.is_none(), "redock failed: {:?}", ret.error);

        // It joined the expanded pane's stack, so it shows with that pane. The chip beside it is untouched.
        assert_eq!(is_chip(&state, &dst_tab, &chip).await, Some(false), "shown with the pane it joined");
        assert_eq!(is_chip(&state, &dst_tab, &dst[0]).await, Some(false), "that pane is still expanded");
        assert_eq!(is_chip(&state, &dst_tab, &dst[1]).await, Some(true), "the other chip is still a chip");
        assert!(queued_minimize_actions(&state, &dst_tab).is_empty());
    }

    #[tokio::test]
    async fn a_pane_dropped_as_a_tab_of_a_chip_takes_the_chips_state() {
        let state = test_state();
        let (ws_id, src_tab, src, dst_tab, dst) = two_tabs(&state, &[false, false], &[true, false]).await;
        let pane = src[0].clone();

        let ret = redock_dragged(&state, &pane, &src_tab, &dst_tab, &ws_id, Some(&dst[0])).await;
        assert!(ret.error.is_none(), "redock failed: {:?}", ret.error);

        assert_eq!(is_chip(&state, &dst_tab, &pane).await, Some(true), "it is a tab of the chip, so it is shown as one");
        assert_eq!(is_chip(&state, &dst_tab, &dst[0]).await, Some(true), "the chip is still a chip");
        assert_eq!(is_chip(&state, &dst_tab, &dst[1]).await, Some(false));
        assert!(queued_minimize_actions(&state, &dst_tab).is_empty(), "no minimize of its own was sent");
    }

    /// The raw call the renderer makes: the five required arguments, then whatever optional ones follow.
    async fn redock_with(state: &AppState, args: Vec<serde_json::Value>) -> WebReturnType {
        handle_redock_floating_pane(state, &call("RedockFloatingPane", args)).await
    }

    #[tokio::test]
    async fn a_redock_missing_an_argument_is_refused_and_moves_nothing() {
        let state = test_state();
        let (ws_id, src_tab, src, dst_tab, _dst) = two_tabs(&state, &[false, false], &[false]).await;
        let pane = src[0].clone();

        let ret = redock_with(&state, vec![pane.clone().into(), src_tab.clone().into(), ws_id.clone().into(), dst_tab.clone().into()]).await;

        assert!(!ret.success);
        assert_eq!(ret.error.as_deref(), Some("missing argument at index 4"));
        assert_eq!(state.srv_state.lock().await.blocks[&pane].tab_id, src_tab, "the block is still in its tab");
        assert_eq!(is_chip(&state, &src_tab, &pane).await, Some(false), "and still in its tree");
    }

    #[tokio::test]
    async fn a_redock_of_a_block_that_does_not_exist_is_an_error_and_leaves_the_tabs_alone() {
        let state = test_state();
        let (ws_id, src_tab, src, dst_tab, dst) = two_tabs(&state, &[false], &[false]).await;

        let ret = redock_dragged(&state, "no-such-block", &src_tab, &dst_tab, &ws_id, None).await;

        assert!(!ret.success);
        assert!(ret.error.is_some());
        assert_eq!(is_chip(&state, &src_tab, &src[0]).await, Some(false), "the source pane is untouched");
        assert_eq!(is_chip(&state, &dst_tab, &dst[0]).await, Some(false), "the target pane is untouched");
    }

    #[tokio::test]
    async fn a_drop_with_a_pane_and_a_direction_splits_beside_that_pane() {
        let state = test_state();
        let (ws_id, src_tab, src, dst_tab, dst) = two_tabs(&state, &[false, false], &[false]).await;
        let pane = src[0].clone();

        let ret = redock_with(
            &state,
            vec![pane.clone().into(), src_tab.clone().into(), ws_id.clone().into(), dst_tab.clone().into(), ws_id.clone().into(), dst[0].clone().into(), 1.into()],
        )
        .await;
        assert!(ret.error.is_none(), "redock failed: {:?}", ret.error);

        // Direction 1 is to the right: the two panes now sit side by side in one row.
        assert_eq!(leaf_blocks(&state, &dst_tab).await, vec![dst[0].clone(), pane.clone()]);
        assert_eq!(is_chip(&state, &src_tab, &pane).await, None);
        assert_eq!(state.srv_state.lock().await.blocks[&pane].tab_id, dst_tab);
    }

    #[tokio::test]
    async fn a_direction_that_is_not_a_number_is_ignored_and_the_block_is_inserted() {
        let state = test_state();
        let (ws_id, src_tab, src, dst_tab, dst) = two_tabs(&state, &[false, false], &[false]).await;
        let pane = src[0].clone();

        let ret = redock_with(
            &state,
            vec![pane.clone().into(), src_tab.clone().into(), ws_id.clone().into(), dst_tab.clone().into(), ws_id.clone().into(), dst[0].clone().into(), "left".into()],
        )
        .await;
        assert!(ret.error.is_none(), "redock failed: {:?}", ret.error);

        let mut docked = leaf_blocks(&state, &dst_tab).await;
        docked.sort();
        let mut expected = vec![dst[0].clone(), pane.clone()];
        expected.sort();
        assert_eq!(docked, expected, "both panes show in the target tab");
    }

    #[tokio::test]
    async fn a_successful_redock_answers_with_where_the_block_went_and_updates_for_both_tabs() {
        let state = test_state();
        let (ws_id, src_tab, src, dst_tab, _dst) = two_tabs(&state, &[false, false], &[false]).await;
        let pane = src[0].clone();

        let ret = redock_dragged(&state, &pane, &src_tab, &dst_tab, &ws_id, None).await;

        assert!(ret.success);
        let data = ret.data.expect("the answer carries data");
        assert_eq!(data["redocked"], true);
        assert_eq!(data["block_id"], pane.as_str());
        assert_eq!(data["target_tab_id"], dst_tab.as_str());
        assert_eq!(data["target_workspace_id"], ws_id.as_str());
        assert_eq!(data["placed"], "fallback");
        let updates = ret.updates.expect("the answer carries updates");
        for tab in [&src_tab, &dst_tab] {
            assert!(updates.iter().any(|u| u.otype == OTYPE_TAB && &u.oid == tab), "a tab update for {tab}");
            assert!(updates.iter().any(|u| u.otype == OTYPE_LAYOUT), "layout updates come with them");
        }
    }

    /// A tab with one block, in workspace `ws_id`.
    async fn lone_block_tab(state: &AppState, ws_id: &str) -> (String, String) {
        let tab = new_tab(state, ws_id).await;
        let block = dispatch_apply(state, Command::CreateBlock { tab_id: tab.clone(), meta: serde_json::Value::Null })
            .await
            .iter()
            .find_map(|e| match e {
                Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
                _ => None,
            })
            .unwrap();
        (tab, block)
    }

    // Tearing off the only block of a tab closes that tab when its workspace keeps another one, and leaves it when
    // it would be the workspace's last.
    #[tokio::test]
    async fn tearing_off_the_only_block_of_a_tab_closes_that_tab_unless_it_is_the_last() {
        let state = test_state();
        let (ws_id, kept_tab, ..) = two_tab_pane_and_a_neighbour(&state).await;
        let (lone_tab, lone_block) = lone_block_tab(&state, &ws_id).await;
        tear_off(&state, &lone_block, &lone_tab, &ws_id).await;
        let tabs = state.srv_state.lock().await.workspaces[&ws_id].tab_ids.clone();
        assert!(tabs.contains(&kept_tab) && !tabs.contains(&lone_tab), "the emptied tab was closed: {tabs:?}");

        let only_ws = dispatch_apply(&state, Command::CreateWorkspace { name: "only".into() })
            .await
            .iter()
            .find_map(|e| match e {
                Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
                _ => None,
            })
            .unwrap();
        let (last_tab, last_block) = lone_block_tab(&state, &only_ws).await;
        tear_off(&state, &last_block, &last_tab, &only_ws).await;
        let tabs = state.srv_state.lock().await.workspaces[&only_ws].tab_ids.clone();
        assert!(tabs.contains(&last_tab), "the workspace's last tab stays: {tabs:?}");
    }
}
