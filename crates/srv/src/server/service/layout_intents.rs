// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Apply a layout intent and store its result: the write path of every layout
//! edit a window makes (`layout.applyIntent`), and of srv's own placements
//! (`place_block`). SPEC_STRONG_REDUCER_AUTHORITY_LAYOUT_2026_06_30.md §4.

use agentmux_common::ipc::{Command, Event};
use agentmux_common::{FlexDirection, LayoutClientSlices, LayoutEdge, LayoutIntent, LayoutNode, LayoutNodeData, LayoutViewState, SplitPosition};

use crate::backend::obj::{LayoutActionData, LayoutState, Tab};

use super::super::AppState;

/// What became of an intent.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct IntentOutcome {
    /// False when the reducer refused it; `error` says why.
    pub applied: bool,
    pub error: Option<String>,
    /// The layout row's version afterwards.
    pub version: u64,
}

/// Dispatch `LayoutApplyIntent` and write its events to the layout row in one
/// hold of the reducer lock, so rows are written in the order intents are
/// applied. A failed write puts the tab back as the row has it. Publishes on
/// success.
pub(crate) async fn apply_layout_intent(
    state: &AppState,
    tab_id: &str,
    intent: LayoutIntent,
    action_id: &str,
    view: Option<LayoutViewState>,
) -> Result<IntentOutcome, String> {
    let store = &state.mstore;
    let layout_oid = store
        .must_get::<Tab>(tab_id)
        .map_err(|e| format!("layout intent: tab {tab_id}: {e}"))?
        .layoutstate;
    let row_version = || layout_row_version(store, tab_id);
    let cmd = Command::LayoutApplyIntent {
        tab_id: tab_id.to_string(),
        intent,
        action_id: action_id.to_string(),
        view,
    };
    let (events, outcome) = {
        let mut s = state.srv_state.lock().await;
        let old_row = store.get::<LayoutState>(&layout_oid).map_err(|e| format!("layout intent: {e}"))?;
        let ctx = crate::reducer::Ctx::new(None);
        let events = crate::reducer::update(&mut s, cmd, &ctx);
        if let Some(message) = events.iter().find_map(|e| match e {
            Event::Error { message, .. } => Some(message.clone()),
            _ => None,
        }) {
            tracing::info!(tab_id, action_id, "layout intent refused: {message}");
            let outcome = IntentOutcome { applied: false, error: Some(message), version: row_version() };
            (Vec::new(), outcome)
        } else if let Some(err) = events
            .iter()
            .find_map(|ev| crate::persist_subscriber::apply_event_to_mstore(ev, store).err())
        {
            roll_back(&mut s, store, tab_id, action_id, old_row);
            return Err(format!("layout intent: SQLite write failed: {err}"));
        } else {
            (events, IntentOutcome { applied: true, error: None, version: row_version() })
        }
    };
    super::publish_events(state, &events);
    Ok(outcome)
}

/// The version of `tab_id`'s layout row (0 when it has none).
pub(crate) fn layout_row_version(store: &crate::backend::storage::store::Store, tab_id: &str) -> u64 {
    store
        .get::<Tab>(tab_id)
        .ok()
        .flatten()
        .and_then(|tab| store.get::<LayoutState>(&tab.layoutstate).ok().flatten())
        .map_or(0, |row| row.version as u64)
}

/// Put the tab back as `old_row` stores it, and forget the action id so a
/// resend applies.
fn roll_back(
    s: &mut crate::state::State,
    store: &crate::backend::storage::store::Store,
    tab_id: &str,
    action_id: &str,
    old_row: Option<LayoutState>,
) {
    let Some(old) = old_row else { return };
    let rollback = Command::LayoutSetTree {
        tab_id: tab_id.to_string(),
        new_tree: old.rootnode.clone(),
        correlation_id: String::new(),
        slices: Some(LayoutClientSlices {
            focused_node_id: old.focusednodeid.clone(),
            magnified_node_id: old.magnifiednodeid.clone(),
            pending_backend_actions: old.pendingbackendactions.as_ref().and_then(|v| serde_json::to_value(v).ok()),
        }),
    };
    for ev in crate::reducer::update(s, rollback, &crate::reducer::Ctx::new(None)) {
        if let Err(e) = crate::persist_subscriber::apply_event_to_mstore(&ev, store) {
            tracing::warn!(error = %e, "layout intent: rollback SQLite mirror failed");
        }
    }
    if let Some(tab) = s.tabs.get_mut(tab_id) {
        tab.recent_intent_ids.retain(|id| id != action_id);
    }
}

/// Where `place_block` puts a block.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Placement {
    /// The first free slot (`insert`).
    Append { focused: bool },
    /// Beside the pane holding `target_block_id`, carving `size_fraction` of
    /// it (`None`: the new pane's default size). Falls back to `Append` when
    /// that pane is gone or minimized.
    Split {
        target_block_id: String,
        horizontal: bool,
        position: SplitPosition,
        size_fraction: Option<f64>,
        focused: bool,
    },
}

/// Place `block_id` in its tab's layout: srv applies the placement to its own
/// tree, then queues the matching action for the window showing the tab,
/// under the same action id and with the leaf's node id, so the window's
/// mirror builds the tree srv stored.
///
/// A block the tab's tree already draws gets no second leaf (the leaf kept for a parked agent, a placement asked
/// twice): one block, one pane.
pub(crate) async fn place_block(state: &AppState, tab_id: &str, block_id: &str, placement: Placement) -> Result<(), String> {
    let drawn = {
        let s = state.srv_state.lock().await;
        let root = s.tabs.get(tab_id).and_then(|t| t.rootnode.as_ref());
        root.is_some_and(|root| crate::backend::layout::find_leaf_containing_block(root, block_id).is_some())
    };
    if drawn {
        tracing::warn!(tab_id, block_id, "layout: a block the tab already draws was not placed again");
        return Ok(());
    }
    let node_id = uuid::Uuid::new_v4().to_string();
    let action_id = uuid::Uuid::new_v4().to_string();
    let leaf = LayoutNode {
        id: node_id.clone(),
        flex_direction: FlexDirection::Row,
        size: crate::backend::layout::DEFAULT_NODE_SIZE,
        data: Some(LayoutNodeData { block_id: block_id.to_string(), ..Default::default() }),
        ..Default::default()
    };
    let mut placement = placement;
    if let Placement::Split { target_block_id, horizontal, position, size_fraction, focused } = &placement {
        let target_node_id = state.srv_state.lock().await.tabs.get(tab_id).and_then(|t| t.rootnode.as_ref()).and_then(|root| {
            crate::backend::layout::find_leaf_containing_block(root, target_block_id).map(|n| n.id.clone())
        });
        if let Some(target_node_id) = target_node_id {
            let new_node = leaf.clone();
            let (position, size_fraction, focused) = (*position, *size_fraction, *focused);
            let intent = if *horizontal {
                LayoutIntent::SplitHorizontal { target_node_id, new_node, position, size_fraction, focused }
            } else {
                LayoutIntent::SplitVertical { target_node_id, new_node, position, size_fraction, focused }
            };
            if apply_layout_intent(state, tab_id, intent, &action_id, None).await?.applied {
                let action = LayoutActionData {
                    actiontype: if *horizontal { "splithorizontal" } else { "splitvertical" }.to_string(),
                    actionid: action_id,
                    blockid: block_id.to_string(),
                    nodesizefraction: size_fraction,
                    focused,
                    targetblockid: target_block_id.clone(),
                    position: match position {
                        SplitPosition::Before => "before",
                        SplitPosition::After => "after",
                    }
                    .to_string(),
                    nodeid: Some(node_id),
                    ..Default::default()
                };
                return super::reducer_helpers::queue_layout_actions_via_reducer(state, tab_id, vec![action]).await;
            }
        }
        placement = Placement::Append { focused: *focused };
    }
    let Placement::Append { focused } = placement else { unreachable!("a split fell back above") };
    let outcome =
        apply_layout_intent(state, tab_id, LayoutIntent::Insert { node: leaf, magnified: false, focused }, &action_id, None)
            .await?;
    if !outcome.applied {
        return Err(format!("placing block {block_id}: {}", outcome.error.unwrap_or_default()));
    }
    let action = LayoutActionData {
        actiontype: "insert".to_string(),
        actionid: action_id,
        blockid: block_id.to_string(),
        focused,
        nodeid: Some(node_id),
        ..Default::default()
    };
    super::reducer_helpers::queue_layout_actions_via_reducer(state, tab_id, vec![action]).await
}

/// Whether `block_id`'s pane in `tab_id` is minimized (a chip). False when it is in no pane.
pub(crate) async fn block_is_minimized(state: &AppState, tab_id: &str, block_id: &str) -> bool {
    let s = state.srv_state.lock().await;
    s.tabs
        .get(tab_id)
        .and_then(|t| t.rootnode.as_ref())
        .and_then(|root| crate::backend::layout::find_leaf_containing_block(root, block_id))
        .is_some_and(|leaf| leaf.minimized)
}

/// Show `block_id`'s pane in `tab_id` as a chip, in srv's tree and the window's mirror (the
/// `minimize` action). Not applied, and `Ok(false)`, when it is the only pane there showing content:
/// a tab always shows one. SPEC_DRAG_MINIMIZED_PANES_2026_10_20.md §3 C.
pub(crate) async fn minimize_block_in_layout(state: &AppState, tab_id: &str, block_id: &str) -> Result<bool, String> {
    let node_id = {
        let s = state.srv_state.lock().await;
        s.tabs
            .get(tab_id)
            .and_then(|t| t.rootnode.as_ref())
            .and_then(|root| crate::backend::layout::find_leaf_containing_block(root, block_id))
            .map(|leaf| leaf.id.clone())
    };
    let Some(node_id) = node_id else { return Ok(false) };
    let action_id = uuid::Uuid::new_v4().to_string();
    if !apply_layout_intent(state, tab_id, LayoutIntent::Minimize { node_id }, &action_id, None).await?.applied {
        return Ok(false);
    }
    let action = LayoutActionData {
        actiontype: "minimize".to_string(),
        actionid: action_id,
        blockid: block_id.to_string(),
        ..Default::default()
    };
    super::reducer_helpers::queue_layout_actions_via_reducer(state, tab_id, vec![action]).await?;
    Ok(true)
}

/// Move `block_id`'s pane in `tab_id` to be a band down or across the layout's `edge`, in srv's tree and the window's
/// mirror (the `movetoedge` action; the edge rides in the action's `position`). Not applied, and `Ok(false)`, when the
/// block is in no pane there or the layout refuses (the root, a chip strip, no middle).
pub(crate) async fn move_block_to_edge(state: &AppState, tab_id: &str, block_id: &str, (edge, size): (LayoutEdge, Option<f64>)) -> Result<bool, String> {
    let node_id = {
        let s = state.srv_state.lock().await;
        s.tabs
            .get(tab_id)
            .and_then(|t| t.rootnode.as_ref())
            .and_then(|root| crate::backend::layout::find_leaf_containing_block(root, block_id))
            .map(|leaf| leaf.id.clone())
    };
    let Some(node_id) = node_id else { return Ok(false) };
    let action_id = uuid::Uuid::new_v4().to_string();
    if !apply_layout_intent(state, tab_id, LayoutIntent::MoveToEdge { node_id, edge, size }, &action_id, None).await?.applied {
        return Ok(false);
    }
    let position = serde_json::to_value(edge).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    let action = LayoutActionData { actiontype: "movetoedge".to_string(), actionid: action_id, blockid: block_id.to_string(), position, nodesizefraction: size, ..Default::default() };
    super::reducer_helpers::queue_layout_actions_via_reducer(state, tab_id, vec![action]).await?;
    Ok(true)
}

/// Take `block_id` out of its tab's layout in srv (one member of a stack, or
/// its pane): `LayoutDeleteNodeByBlock`, stored and published. A block in no
/// pane is a no-op.
pub(crate) async fn remove_block_from_layout(state: &AppState, tab_id: &str, block_id: &str) -> Result<(), String> {
    let cmd = Command::LayoutDeleteNodeByBlock {
        tab_id: tab_id.to_string(),
        block_id: block_id.to_string(),
        correlation_id: String::new(),
    };
    let events = {
        let mut s = state.srv_state.lock().await;
        let events = crate::reducer::update(&mut s, cmd, &crate::reducer::Ctx::new(None));
        if let Some(message) = events.iter().find_map(|e| match e {
            Event::Error { message, .. } => Some(message.clone()),
            _ => None,
        }) {
            return Err(message);
        }
        for ev in &events {
            crate::persist_subscriber::apply_event_to_mstore(ev, &state.mstore).map_err(|e| e.to_string())?;
        }
        events
    };
    super::publish_events(state, &events);
    Ok(())
}
