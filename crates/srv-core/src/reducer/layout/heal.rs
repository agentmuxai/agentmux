// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Heal a layout tree loaded from disk. A row written by an earlier build
//! can hold a leaf for a block the tab no longer owns (moved to another tab,
//! or deleted); the window used to prune those itself after loading. Now
//! srv does, once, at bootstrap. SPEC_STRONG_REDUCER_AUTHORITY_LAYOUT_2026_06_30.md §7, Phase 6.

use agentmux_common::ipc::Event;
use agentmux_common::{LayoutIntent, LayoutNode, LayoutNodeData};

use super::{clear_dangling_focus_magnify, report_layout_violations};
use crate::backend::layout::intent::{apply_intent, migrate_legacy_minimize, NodeIds};
use crate::backend::layout::{find_leaf_containing_block, DEFAULT_NODE_SIZE};
use crate::state::State;

/// Migrate the pre-display-mode minimize fields of `tab_id`'s tree, remove
/// the leaves whose block the tab doesn't own, then normalize the tree as a
/// delete intent leaves it (balanced) and clear a focus/magnify id left
/// pointing at nothing. A tree with nothing to migrate or remove is left
/// exactly as loaded. The window no longer migrates a tree itself: every tree
/// it is given has been through here or through an intent.
///
/// `prune` is false when the tab's block ids could not be trusted (the blocks
/// could not be read): the minimize fields are still migrated, no leaf is removed.
///
/// `parked_here` are the blocks parked from this tab (`agent:parkedFromTab`): out of `block_ids` by design, and
/// their leaf is kept, because a reopening window attaches them back to it (`reattach_window_agents`). Pruning
/// them here left the tab with the agent but no node for it once it was attached back.
///
/// Returns the events that persist the change (empty when nothing changed),
/// with versions taken the way an intent's are.
pub(crate) fn heal_loaded_layout(state: &mut State, tab_id: &str, prune: bool, parked_here: &std::collections::HashSet<String>) -> Vec<Event> {
    let Some(tab) = state.tabs.get_mut(tab_id) else { return Vec::new() };
    let owned: std::collections::HashSet<String> = tab.block_ids.iter().chain(parked_here).cloned().collect();
    let migrated = tab.rootnode.as_mut().map_or(0, migrate_legacy_minimize);
    let pruned = if prune { crate::backend::layout::prune_dangling_block_refs(&mut tab.rootnode, &owned) } else { 0 };
    if migrated == 0 && pruned == 0 {
        return Vec::new();
    }
    if let Some(root) = tab.rootnode.as_mut() {
        if let Err(e) = crate::backend::layout::balance_node(root) {
            tracing::warn!(tab_id, error = %e, "layout heal: balance failed; keeping the healed tree");
        }
    }
    let (was_focused, was_magnified) = clear_dangling_focus_magnify(tab);
    tracing::warn!(tab_id, migrated, pruned, "layout heal: migrated legacy minimize fields, removed leaves for blocks the tab doesn't own");
    report_layout_violations(tab_id, "bootstrap heal", &tab.rootnode);
    let new_tree = tab.rootnode.clone();

    let mut events = Vec::new();
    let v = state.bump_version();
    events.push(Event::LayoutTreeReplaced {
        tab_id: tab_id.to_string(),
        new_tree,
        correlation_id: String::new(),
        slices: None,
        version: v,
    });
    if was_focused {
        let v = state.bump_version();
        events.push(Event::FocusedNodeChanged { tab_id: tab_id.to_string(), node_id: String::new(), version: v });
    }
    if was_magnified {
        let v = state.bump_version();
        events.push(Event::MagnifiedNodeChanged { tab_id: tab_id.to_string(), node_id: String::new(), version: v });
    }
    events
}

/// Give a leaf to each block of `may_place` that `tab_id` owns and no leaf shows, in the tab's block order. Such a
/// block is on no screen for good: nothing else puts it back. `may_place` is the caller's judgement of which blocks
/// are really missing one (`persist/unplaced.rs`). Returns the event that stores the tree.
pub(crate) fn place_unplaced_blocks(state: &mut State, tab_id: &str, may_place: &std::collections::HashSet<String>) -> Vec<Event> {
    let Some(tab) = state.tabs.get_mut(tab_id) else { return Vec::new() };
    let mut placed = Vec::new();
    for block_id in &tab.block_ids {
        let shown = tab.rootnode.as_ref().is_some_and(|root| find_leaf_containing_block(root, block_id).is_some());
        if shown || !may_place.contains(block_id) {
            continue;
        }
        let node = LayoutNode {
            id: uuid::Uuid::new_v4().to_string(),
            size: DEFAULT_NODE_SIZE,
            data: Some(LayoutNodeData { block_id: block_id.clone(), ..Default::default() }),
            ..Default::default()
        };
        let mut ids = NodeIds::new(&uuid::Uuid::new_v4().to_string());
        let mut tree = tab.rootnode.clone();
        match apply_intent(&mut tree, LayoutIntent::Insert { node, magnified: false, focused: false }, &mut ids) {
            Ok(_) => {
                tab.rootnode = tree;
                placed.push(block_id.clone());
            }
            Err(e) => tracing::warn!(tab_id, block_id = %block_id, error = %e, "layout heal: no place for a block with no leaf"),
        }
    }
    if placed.is_empty() {
        return Vec::new();
    }
    tracing::warn!(tab_id, blocks = ?placed, "layout heal: gave a pane back to blocks that had none");
    report_layout_violations(tab_id, "bootstrap heal", &tab.rootnode);
    let new_tree = tab.rootnode.clone();
    let version = state.bump_version();
    vec![Event::LayoutTreeReplaced { tab_id: tab_id.to_string(), new_tree, correlation_id: String::new(), slices: None, version }]
}
