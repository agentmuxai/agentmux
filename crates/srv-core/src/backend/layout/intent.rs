// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Layout intents applied to a tree: a step-for-step port of the frontend's
//! tree actions (`frontend/layout/lib/layoutTree.ts`, with `addChildAt` and
//! `addIntermediateNode` from `layoutNode.ts`), followed by the same
//! `balance_node` the frontend runs after every action. The frontend applies
//! an action locally as a prediction and srv's result is the one that is
//! stored, so the two must agree: `intent_vectors` replays one shared set of
//! random sequences through both. Where the frontend would corrupt the tree
//! (a move into the moved node's own subtree, a swap of a node with its
//! ancestor) or apply half an action (an invalid resize), srv refuses instead.
//! SPEC_STRONG_REDUCER_AUTHORITY_LAYOUT_2026_06_30.md §4.

use agentmux_common::{FlexDirection, LayoutEdge, LayoutIntent, LayoutNode, LayoutNodeData, LayoutResizeOp, SplitPosition};

use super::{
    balance_node, collect_insert_candidates, find_node_by_id, find_node_by_id_mut, find_parent_id,
    is_effectively_minimized, LayoutError, DEFAULT_MAX_CHILDREN, DEFAULT_NODE_SIZE,
};

/// The id of the `n`th node (from 1) an intent creates: the action id with its
/// first eight hex digits replaced by `n`, or `<action id>-<n>` when the action
/// id isn't a UUID. The frontend derives the same ids (`deriveNodeId`,
/// `layoutNode.ts`), so the branches both sides create are named alike.
pub fn derive_node_id(action_id: &str, n: u32) -> String {
    if action_id.len() >= 9 && action_id.as_bytes()[8] == b'-' && action_id.is_char_boundary(8) {
        format!("{:08x}{}", n, &action_id[8..])
    } else {
        format!("{action_id}-{n}")
    }
}

/// Mints the ids for the nodes one intent creates, in creation order.
pub struct NodeIds {
    action_id: String,
    used: u32,
}

impl NodeIds {
    pub fn new(action_id: &str) -> Self {
        Self { action_id: action_id.to_string(), used: 0 }
    }

    fn next(&mut self) -> String {
        self.used += 1;
        derive_node_id(&self.action_id, self.used)
    }
}

/// What an intent does to focus and magnify, as the frontend's action
/// functions write them. Applied only when the sender didn't say which pane it
/// has focused (srv's own placements).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ViewEffect {
    pub focus: Option<String>,
    pub magnify: Option<String>,
    /// Clear focus if it is this node (a delete).
    pub unfocus: Option<String>,
    /// Clear magnify if it is this node (a minimize).
    pub unmagnify: Option<String>,
    /// Clear focus and magnify (a clear).
    pub clear: bool,
}

/// Apply `intent` to `root`, then normalize it (`balance_node`). On an error
/// `root` may be half-edited: callers apply to a copy.
pub fn apply_intent(
    root: &mut Option<LayoutNode>,
    intent: LayoutIntent,
    ids: &mut NodeIds,
) -> Result<ViewEffect, LayoutError> {
    let effect = apply_unbalanced(root, intent, ids)?;
    if let Some(tree) = root.as_mut() {
        balance_node(tree)?;
    }
    Ok(effect)
}

fn apply_unbalanced(
    root: &mut Option<LayoutNode>,
    intent: LayoutIntent,
    ids: &mut NodeIds,
) -> Result<ViewEffect, LayoutError> {
    let mut effect = ViewEffect::default();
    match intent {
        LayoutIntent::Insert { node, magnified, focused } => {
            let node_id = node.id.clone();
            let was_empty = root.is_none();
            insert_node(root, node, ids)?;
            set_insert_effect(&mut effect, node_id, was_empty, magnified, focused);
        }
        LayoutIntent::InsertAtIndex { node, index_arr, magnified, focused } => {
            let node_id = node.id.clone();
            let was_empty = root.is_none();
            insert_node_at_index(root, node, &index_arr, ids)?;
            set_insert_effect(&mut effect, node_id, was_empty, magnified, focused);
        }
        LayoutIntent::Delete { node_id } => {
            let before = root.as_ref().map(leaf_ids).unwrap_or_default();
            let removed = root.as_ref().and_then(|t| find_node_by_id(t, &node_id)).map(leaf_ids).unwrap_or_default();
            delete_node(root, &node_id)?;
            if let Some(tree) = root.as_mut() {
                restore_nearest_if_all_minimized(tree, &before, &removed);
            }
            effect.unfocus = Some(node_id);
        }
        LayoutIntent::Move { node_id, parent_id, index, insert_at_root } => {
            if insert_at_root {
                // Only a drop onto a single-pane root produces it, and then
                // nothing else is in the tree to move.
                return Err(LayoutError::Refused("move: insertAtRoot is not supported".into()));
            }
            let parent_id = parent_id.ok_or_else(|| LayoutError::Refused("move: no parentId".into()))?;
            move_node(tree_mut(root)?, &node_id, &parent_id, index, ids)?;
        }
        LayoutIntent::MoveToEdge { node_id, edge, size } => move_to_edge(root, &node_id, (edge, size), ids)?,
        LayoutIntent::Swap { node1_id, node2_id } => swap_nodes(tree_mut(root)?, &node1_id, &node2_id)?,
        LayoutIntent::Resize { resize_operations } => resize_nodes(tree_mut(root)?, &resize_operations)?,
        LayoutIntent::Replace { target_node_id, new_node, focused } => {
            let new_id = new_node.id.clone();
            replace_node(tree_mut(root)?, &target_node_id, new_node)?;
            if focused {
                effect.focus = Some(new_id);
            }
        }
        LayoutIntent::SplitHorizontal { target_node_id, new_node, position, size_fraction, focused } => {
            let new_id = new_node.id.clone();
            split(root, &target_node_id, new_node, position, size_fraction, FlexDirection::Row, ids)?;
            if focused {
                effect.focus = Some(new_id);
            }
        }
        LayoutIntent::SplitVertical { target_node_id, new_node, position, size_fraction, focused } => {
            let new_id = new_node.id.clone();
            split(root, &target_node_id, new_node, position, size_fraction, FlexDirection::Column, ids)?;
            if focused {
                effect.focus = Some(new_id);
            }
        }
        LayoutIntent::Minimize { node_id } => {
            set_minimized(tree_mut(root)?, &node_id, true)?;
            effect.unmagnify = Some(node_id);
        }
        LayoutIntent::Restore { node_id } => restore_node(root, &node_id, ids)?,
        LayoutIntent::Clear => {
            *root = None;
            effect.clear = true;
        }
        LayoutIntent::View => {}
    }
    Ok(effect)
}

/// `insertNode`'s focus/magnify writes: magnify only into a non-empty tree.
fn set_insert_effect(effect: &mut ViewEffect, node_id: String, was_empty: bool, magnified: bool, focused: bool) {
    if magnified && !was_empty {
        effect.magnify = Some(node_id.clone());
        effect.focus = Some(node_id.clone());
    }
    if focused {
        effect.focus = Some(node_id);
    }
}

fn tree_mut(root: &mut Option<LayoutNode>) -> Result<&mut LayoutNode, LayoutError> {
    root.as_mut().ok_or_else(|| LayoutError::Refused("the layout is empty".into()))
}

fn not_found(id: &str) -> LayoutError {
    LayoutError::NodeNotFound { id: id.to_string() }
}

fn reverse(dir: FlexDirection) -> FlexDirection {
    match dir {
        FlexDirection::Row => FlexDirection::Column,
        FlexDirection::Column => FlexDirection::Row,
    }
}

fn new_node(
    flex_direction: FlexDirection,
    size: f32,
    children: Vec<LayoutNode>,
    data: Option<LayoutNodeData>,
    ids: &mut NodeIds,
) -> LayoutNode {
    LayoutNode { id: ids.next(), flex_direction, size, children, data, ..Default::default() }
}

// ── layoutNode.ts primitives ────────────────────────────────────────────────

/// `addChildAt`: a child with the parent's direction gives up its own
/// children to the parent (a branch) or flips (a leaf).
fn add_child_at(node: &mut LayoutNode, idx: i64, mut child: LayoutNode, ids: &mut NodeIds) {
    if node.children.is_empty() {
        add_intermediate_node(node, ids);
    }
    let to_add = if child.flex_direction != node.flex_direction {
        vec![child]
    } else if !child.children.is_empty() {
        child.children
    } else {
        child.flex_direction = reverse(node.flex_direction);
        vec![child]
    };
    if node.children.len() as i64 <= idx {
        node.children.extend(to_add);
    } else if idx >= 0 {
        let at = idx as usize;
        node.children.splice(at..at, to_add);
    }
}

/// `addIntermediateNode`: push a node's data (or children) one level down.
/// The new child takes the node's id and the node a fresh one, so whatever
/// pointed at the node (focus) now points at its content.
fn add_intermediate_node(node: &mut LayoutNode, ids: &mut NodeIds) {
    let mut intermediate = if node.data.is_some() {
        let mut leaf = new_node(reverse(node.flex_direction), DEFAULT_NODE_SIZE, Vec::new(), node.data.take(), ids);
        // `minimized` belongs to the content, not the branch it becomes.
        leaf.minimized = std::mem::take(&mut node.minimized);
        leaf
    } else {
        let inner = new_node(node.flex_direction, DEFAULT_NODE_SIZE, std::mem::take(&mut node.children), None, ids);
        new_node(reverse(node.flex_direction), DEFAULT_NODE_SIZE, vec![inner], None, ids)
    };
    std::mem::swap(&mut intermediate.id, &mut node.id);
    node.children = vec![intermediate];
}

/// `removeChild`: the first child with this id at or after `starting`.
fn remove_child(parent: &mut LayoutNode, child_id: &str, starting: usize) {
    if let Some(i) = parent.children.iter().skip(starting).position(|c| c.id == child_id) {
        parent.children.remove(starting + i);
    }
}

// ── layoutTree.ts actions ───────────────────────────────────────────────────

fn insert_node(root: &mut Option<LayoutNode>, node: LayoutNode, ids: &mut NodeIds) -> Result<(), LayoutError> {
    let Some(tree) = root.as_mut() else {
        *root = Some(node);
        return Ok(());
    };
    // No slot is unlocked only when every pane is minimized. The new pane then goes in at the root, after the
    // chips, and shows: a tab always shows one pane (SPEC_DRAG_MINIMIZED_PANES_2026_10_20.md §3 C, item 8).
    // `insertNode` (layoutTree.ts) does the same.
    let (loc_id, index) = next_insert_location(tree).unwrap_or_else(|| (tree.id.clone(), tree.children.len().max(1)));
    let loc = find_node_by_id_mut(tree, &loc_id).ok_or_else(|| not_found(&loc_id))?;
    add_child_at(loc, index as i64, node, ids);
    Ok(())
}

/// `findNextInsertLocation`: the lowest-scoring slot, ties to the first found.
fn next_insert_location(tree: &LayoutNode) -> Option<(String, usize)> {
    let mut candidates = Vec::new();
    collect_insert_candidates(tree, DEFAULT_MAX_CHILDREN, 1, &mut candidates);
    let score = |depth: usize, index: usize| (depth as f64).powi((index + DEFAULT_MAX_CHILDREN) as i32);
    candidates
        .iter()
        .enumerate()
        .min_by(|(ia, a), (ib, b)| {
            score(a.depth, a.index)
                .partial_cmp(&score(b.depth, b.index))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(ia.cmp(ib))
        })
        .map(|(_, c)| (c.node.id.clone(), c.index))
}

fn insert_node_at_index(
    root: &mut Option<LayoutNode>,
    node: LayoutNode,
    index_arr: &[i64],
    ids: &mut NodeIds,
) -> Result<(), LayoutError> {
    let Some(tree) = root.as_mut() else {
        *root = Some(node);
        return Ok(());
    };
    let (loc_id, index) = insert_location_from_index_arr(tree, index_arr).ok_or(LayoutError::InvalidIndexPath)?;
    let loc = find_node_by_id_mut(tree, &loc_id).ok_or_else(|| not_found(&loc_id))?;
    if is_effectively_minimized(loc) {
        return Err(LayoutError::NodeLocked { id: loc_id });
    }
    add_child_at(loc, index + 1, node, ids);
    Ok(())
}

/// `findInsertLocationFromIndexArr`, including its arithmetic for negative
/// indices. A path that leaves the tree is refused.
fn insert_location_from_index_arr(node: &LayoutNode, index_arr: &[i64]) -> Option<(String, i64)> {
    let (&first, rest) = index_arr.split_first()?;
    let len = node.children.len().max(1) as i64;
    let next = if first < 0 { len - first.max(-len) } else { first.min(len - 1) };
    if rest.is_empty() || node.children.is_empty() {
        return Some((node.id.clone(), next));
    }
    let child = node.children.get(usize::try_from(next).ok()?)?;
    insert_location_from_index_arr(child, rest)
}

/// `deleteNode`: unlink the node. The parent it leaves is tidied by the
/// balance pass that follows, not here.
fn delete_node(root: &mut Option<LayoutNode>, node_id: &str) -> Result<(), LayoutError> {
    let tree = root.as_mut().ok_or_else(|| not_found(node_id))?;
    if tree.id == node_id {
        *root = None;
        return Ok(());
    }
    let parent_id = find_parent_id(tree, node_id).ok_or_else(|| not_found(node_id))?;
    let parent = find_node_by_id_mut(tree, &parent_id).ok_or_else(|| not_found(&parent_id))?;
    remove_child(parent, node_id, 0);
    Ok(())
}

/// The `delete` intent on a tree whose root stays: unlink the node, then
/// balance (what the frontend does when a move empties a pane).
pub fn delete_and_balance(root: &mut LayoutNode, node_id: &str) -> Result<(), LayoutError> {
    if root.id == node_id {
        return Err(LayoutError::RootCannotBeTarget);
    }
    let before = leaf_ids(root);
    let removed = find_node_by_id(root, node_id).map(leaf_ids).unwrap_or_default();
    let parent_id = find_parent_id(root, node_id).ok_or_else(|| not_found(node_id))?;
    let parent = find_node_by_id_mut(root, &parent_id).ok_or_else(|| not_found(&parent_id))?;
    remove_child(parent, node_id, 0);
    restore_nearest_if_all_minimized(root, &before, &removed);
    balance_node(root)
}

/// The panes in reading order (depth first), to find "the nearest pane".
pub(crate) fn leaf_ids(node: &LayoutNode) -> Vec<String> {
    fn walk(node: &LayoutNode, out: &mut Vec<String>) {
        if node.children.is_empty() {
            if node.data.is_some() {
                out.push(node.id.clone());
            }
        } else {
            node.children.iter().for_each(|c| walk(c, out));
        }
    }
    let mut out = Vec::new();
    walk(node, &mut out);
    out
}

/// After a pane or a container left the tree (`removed`: its panes, in reading order): if every
/// pane left is minimized, restore the nearest one, the pane that followed it in reading order or
/// else the one before it, so a tab always shows one. `before` is the reading order with the
/// removed panes still in it. `deleteNode` (layoutTree.ts) does the same.
pub(crate) fn restore_nearest_if_all_minimized(tree: &mut LayoutNode, before: &[String], removed: &[String]) {
    if expanded_leaves(tree) > 0 {
        return;
    }
    let at = removed.first().and_then(|first| before.iter().position(|id| id == first)).unwrap_or(0);
    let (prior, rest) = before.split_at(at);
    let after = rest.iter().filter(|id| !removed.contains(id));
    for id in after.chain(prior.iter().rev()) {
        if let Some(node) = find_node_by_id_mut(tree, id) {
            if node.children.is_empty() && node.data.is_some() {
                node.minimized = false;
                return;
            }
        }
    }
}

/// `moveNode`: insert the node at its new place, then remove it from the old
/// one, which leaves a same-parent move one slot earlier when it moves right.
fn move_node(tree: &mut LayoutNode, node_id: &str, parent_id: &str, index: i64, ids: &mut NodeIds) -> Result<(), LayoutError> {
    if tree.id == node_id {
        return Err(LayoutError::RootCannotBeTarget);
    }
    let mut node = find_node_by_id(tree, node_id).ok_or_else(|| not_found(node_id))?.clone();
    let parent = find_node_by_id(tree, parent_id).ok_or_else(|| not_found(parent_id))?;
    // A chip moves like any pane and stays a chip; a strip of chips does not move; only a chip
    // may go into a chip or a strip of them (`moveIsLockedByMinimize`, layoutTree.ts).
    if !node.children.is_empty() && is_effectively_minimized(&node) {
        return Err(LayoutError::NodeLocked { id: node_id.to_string() });
    }
    if is_effectively_minimized(parent) && !super::is_node_locked(&node) {
        return Err(LayoutError::NodeLocked { id: parent_id.to_string() });
    }
    if find_node_by_id(&node, parent_id).is_some() {
        return Err(LayoutError::Refused(format!("move: {parent_id} is inside the moved node {node_id}")));
    }
    if index < 0 {
        return Err(LayoutError::Refused(format!("move: negative index {index}")));
    }
    let old_parent_id = find_parent_id(tree, node_id).ok_or_else(|| not_found(node_id))?;
    let mut starting = 0;
    if old_parent_id == parent_id {
        let current = parent.children.iter().position(|c| c.id == node_id).unwrap_or(0) as i64;
        if current >= index {
            starting = index as usize + 1;
        }
    } else {
        node.size = DEFAULT_NODE_SIZE;
    }
    let parent = find_node_by_id_mut(tree, parent_id).ok_or_else(|| not_found(parent_id))?;
    add_child_at(parent, index, node, ids);
    let old_parent = find_node_by_id_mut(tree, &old_parent_id).ok_or_else(|| not_found(&old_parent_id))?;
    remove_child(old_parent, node_id, starting);
    Ok(())
}

/// The flex size of a band that takes `size` (a fraction, between a tenth and a half) of the layout beside the children of
/// `rest`; the default third without one. Rounded to hundredths: the page computes the same (`bandBeside`, layoutTree.ts).
fn band_beside(rest: &LayoutNode, size: Option<f64>) -> f32 {
    let Some(share) = size.map(|f| f.clamp(0.1, 0.5)) else { return BAND_SIZE };
    let others: f64 = rest.children.iter().map(|c| f64::from(c.size)).sum();
    round_hundredths(others * share / (1.0 - share))
}

/// The flex sizes of a band and of the rest wrapped beside it, the band taking `size` of the two.
fn band_and_rest(size: Option<f64>) -> (f32, f32) {
    let Some(share) = size.map(|f| f.clamp(0.1, 0.5)) else { return (BAND_SIZE, BESIDE_BAND_SIZE) };
    let whole = 3.0 * f64::from(DEFAULT_NODE_SIZE);
    (round_hundredths(whole * share), round_hundredths(whole * (1.0 - share)))
}

fn round_hundredths(x: f64) -> f32 {
    ((x * 100.0).round() / 100.0) as f32
}

/// Flex size of a band, and of the rest of the layout beside a band that wraps it (a third of the layout).
const BAND_SIZE: f32 = DEFAULT_NODE_SIZE;
const BESIDE_BAND_SIZE: f32 = 2.0 * DEFAULT_NODE_SIZE;
/// Flex size of each half of the rest of the layout, above and below a band across the middle.
const HALF_SIZE: f32 = 1.5 * DEFAULT_NODE_SIZE;

/// `moveToEdge` (layoutTree.ts): take the pane out of the layout, then put it back as a band across the whole of it.
/// The rest is balanced first, and what the band goes into depends on how it is arranged:
/// - a column of rows: the band is one more row, first, last, or in the middle;
/// - one row of columns, or one pane: the band is above (or below) the rest, which becomes the rest of a new column;
/// - across the middle of a row of columns: its first half above the band, the others below it.
/// A column down the left or right side is the same turned: one more column of a row of columns, first or last; else the
/// rest (a column of rows, or one pane) is wrapped in a new row beside it.
/// Nothing changes where the rest is one pane and the band is asked for the middle. The pane's own place closes.
/// The middle of a column is after half of its rows, rounded up.
fn move_to_edge(root: &mut Option<LayoutNode>, node_id: &str, (edge, size): (LayoutEdge, Option<f64>), ids: &mut NodeIds) -> Result<(), LayoutError> {
    let tree = tree_mut(root)?;
    if tree.id == node_id {
        return Err(LayoutError::RootCannotBeTarget);
    }
    let node = find_node_by_id(tree, node_id).ok_or_else(|| not_found(node_id))?;
    if !node.children.is_empty() && is_effectively_minimized(node) {
        return Err(LayoutError::NodeLocked { id: node_id.to_string() });
    }
    // Worked on a copy: a refusal below leaves the layout as it was.
    let mut node = node.clone();
    let mut rest = tree.clone();
    delete_and_balance(&mut rest, node_id)?;
    // A row or column left holding one branch is that branch (the pane that left was its other child).
    while rest.children.len() == 1 && !rest.children[0].children.is_empty() {
        let only = rest.children.remove(0);
        rest = only;
    }
    node.size = BAND_SIZE;
    let in_column = rest.flex_direction == FlexDirection::Column && !rest.children.is_empty();
    let in_row = rest.flex_direction == FlexDirection::Row && !rest.children.is_empty();
    let placed = match edge {
        LayoutEdge::Top | LayoutEdge::Bottom if in_column => {
            let at = if edge == LayoutEdge::Top { 0 } else { rest.children.len() as i64 };
            node.size = band_beside(&rest, size);
            add_child_at(&mut rest, at, node, ids);
            rest
        }
        LayoutEdge::Middle if in_column => {
            let at = rest.children.len().div_ceil(2) as i64;
            add_child_at(&mut rest, at, node, ids);
            rest
        }
        LayoutEdge::Left | LayoutEdge::Right if in_row => {
            let at = if edge == LayoutEdge::Left { 0 } else { rest.children.len() as i64 };
            node.size = band_beside(&rest, size);
            add_child_at(&mut rest, at, node, ids);
            rest
        }
        LayoutEdge::Left | LayoutEdge::Right => {
            (node.size, rest.size) = band_and_rest(size);
            let children = if edge == LayoutEdge::Left { vec![node, rest] } else { vec![rest, node] };
            new_node(FlexDirection::Row, DEFAULT_NODE_SIZE, children, None, ids)
        }
        LayoutEdge::Top | LayoutEdge::Bottom => {
            (node.size, rest.size) = band_and_rest(size);
            let children = if edge == LayoutEdge::Top { vec![node, rest] } else { vec![rest, node] };
            new_node(FlexDirection::Column, DEFAULT_NODE_SIZE, children, None, ids)
        }
        LayoutEdge::Middle if rest.children.len() >= 2 => {
            let mut above = std::mem::take(&mut rest.children);
            let below = above.split_off(above.len().div_ceil(2));
            let above = new_node(FlexDirection::Row, HALF_SIZE, above, None, ids);
            let below = new_node(FlexDirection::Row, HALF_SIZE, below, None, ids);
            new_node(FlexDirection::Column, DEFAULT_NODE_SIZE, vec![above, node, below], None, ids)
        }
        LayoutEdge::Middle => return Err(LayoutError::Refused("movetoedge: one pane has no middle to put a band across".into())),
    };
    *tree = placed;
    Ok(())
}

/// `swapNode`: exchange two nodes; each slot keeps its size.
fn swap_nodes(tree: &mut LayoutNode, node1_id: &str, node2_id: &str) -> Result<(), LayoutError> {
    if node1_id == tree.id || node2_id == tree.id {
        return Err(LayoutError::RootCannotBeTarget);
    }
    if node1_id == node2_id {
        return Err(LayoutError::SelfSwap);
    }
    let node1 = find_node_by_id(tree, node1_id).ok_or_else(|| not_found(node1_id))?.clone();
    let node2 = find_node_by_id(tree, node2_id).ok_or_else(|| not_found(node2_id))?.clone();
    // A chip swaps like any pane and keeps its state; a strip of chips does not swap.
    for (id, node) in [(node1_id, &node1), (node2_id, &node2)] {
        if !node.children.is_empty() && is_effectively_minimized(node) {
            return Err(LayoutError::NodeLocked { id: id.to_string() });
        }
    }
    if find_node_by_id(&node1, node2_id).is_some() || find_node_by_id(&node2, node1_id).is_some() {
        return Err(LayoutError::Refused("swap: one node contains the other".into()));
    }
    let slot1 = slot_of(tree, node1_id)?;
    let slot2 = slot_of(tree, node2_id)?;
    let (size1, size2) = (node1.size, node2.size);
    let (mut into_slot1, mut into_slot2) = (node2, node1);
    into_slot1.size = size1;
    into_slot2.size = size2;
    // By index, found before either write: with one parent, the first write
    // leaves two children with node2's id.
    place(tree, &slot1, into_slot1)?;
    place(tree, &slot2, into_slot2)
}

/// A node's parent id and its index there.
fn slot_of(tree: &LayoutNode, node_id: &str) -> Result<(String, usize), LayoutError> {
    let parent_id = find_parent_id(tree, node_id).ok_or_else(|| not_found(node_id))?;
    let parent = find_node_by_id(tree, &parent_id).ok_or_else(|| not_found(&parent_id))?;
    let index = parent.children.iter().position(|c| c.id == node_id).ok_or_else(|| not_found(node_id))?;
    Ok((parent_id, index))
}

fn place(tree: &mut LayoutNode, (parent_id, index): &(String, usize), node: LayoutNode) -> Result<(), LayoutError> {
    let parent = find_node_by_id_mut(tree, parent_id).ok_or_else(|| not_found(parent_id))?;
    let slot = parent.children.get_mut(*index).ok_or_else(|| not_found(parent_id))?;
    *slot = node;
    Ok(())
}

/// `resizeNode`, all or nothing: every op is checked before any applies.
fn resize_nodes(tree: &mut LayoutNode, ops: &[LayoutResizeOp]) -> Result<(), LayoutError> {
    for op in ops {
        let node = find_node_by_id(tree, &op.node_id).ok_or_else(|| not_found(&op.node_id))?;
        if is_effectively_minimized(node) {
            return Err(LayoutError::NodeLocked { id: op.node_id.clone() });
        }
        if op.node_id.is_empty() || !(0.0..=100.0).contains(&op.size) {
            return Err(LayoutError::InvalidSize { node_id: op.node_id.clone(), size: op.size as f32 });
        }
    }
    for op in ops {
        if let Some(node) = find_node_by_id_mut(tree, &op.node_id) {
            node.size = op.size as f32;
        }
    }
    Ok(())
}

/// `replaceNode`: the new node takes the target's slot and size.
fn replace_node(tree: &mut LayoutNode, target_id: &str, mut new_node: LayoutNode) -> Result<(), LayoutError> {
    if tree.id == target_id {
        new_node.size = tree.size;
        *tree = new_node;
        return Ok(());
    }
    let parent_id = find_parent_id(tree, target_id).ok_or_else(|| not_found(target_id))?;
    let parent = find_node_by_id_mut(tree, &parent_id).ok_or_else(|| not_found(&parent_id))?;
    let slot = parent.children.iter_mut().find(|c| c.id == target_id).ok_or_else(|| not_found(target_id))?;
    new_node.size = slot.size;
    *slot = new_node;
    Ok(())
}

/// `splitHorizontal` / `splitVertical`: splice next to the target in a parent
/// already running in `direction`, else wrap the target and the new node in a
/// new `direction` branch that takes the target's old footprint.
fn split(
    root: &mut Option<LayoutNode>,
    target_id: &str,
    mut new_node: LayoutNode,
    position: SplitPosition,
    size_fraction: Option<f64>,
    direction: FlexDirection,
    ids: &mut NodeIds,
) -> Result<(), LayoutError> {
    let tree = tree_mut(root)?;
    let target = find_node_by_id_mut(tree, target_id).ok_or_else(|| not_found(target_id))?;
    if is_effectively_minimized(target) {
        return Err(LayoutError::NodeLocked { id: target_id.to_string() });
    }
    let original_size = target.size;
    if let Some(fraction) = size_fraction {
        // `applySizeFraction`: carve the new node out of the target.
        let fraction = fraction.clamp(0.05, 0.95);
        new_node.size = (fraction * f64::from(original_size)) as f32;
        target.size = ((1.0 - fraction) * f64::from(original_size)) as f32;
    } else {
        // No fraction: the new pane weighs what the target does, so the two share the slot equally. A fixed default
        // against a target whose weight has drifted from it left the target a sliver under its floor (the same rule
        // as `applySizeFraction`, layoutTree.ts, which the window's mirror runs).
        new_node.size = original_size;
    }
    let ordered = |target: LayoutNode, new_node: LayoutNode| match position {
        SplitPosition::Before => vec![new_node, target],
        SplitPosition::After => vec![target, new_node],
    };
    let Some(parent_id) = find_parent_id(tree, target_id) else {
        let target = root.take().expect("checked above");
        *root = Some(new_node_group(direction, original_size, ordered(target, new_node), ids));
        return Ok(());
    };
    let parent = find_node_by_id_mut(tree, &parent_id).ok_or_else(|| not_found(&parent_id))?;
    let index = parent.children.iter().position(|c| c.id == target_id).ok_or_else(|| not_found(target_id))?;
    if parent.flex_direction == direction {
        let at = match position {
            SplitPosition::Before => index,
            SplitPosition::After => index + 1,
        };
        parent.children.insert(at, new_node);
    } else {
        let target = parent.children.remove(index);
        let group = new_node_group(direction, original_size, ordered(target, new_node), ids);
        parent.children.insert(index, group);
    }
    Ok(())
}

fn new_node_group(direction: FlexDirection, size: f32, children: Vec<LayoutNode>, ids: &mut NodeIds) -> LayoutNode {
    new_node(direction, size, children, None, ids)
}

/// `minimizeNode` / `restoreNode`: set a leaf's display-mode flag. Minimizing
/// the last pane still showing content is refused: the window always keeps
/// one (`countExpandedLeaves`, layoutMinimize.ts).
fn set_minimized(tree: &mut LayoutNode, node_id: &str, minimized: bool) -> Result<(), LayoutError> {
    let expanded = expanded_leaves(tree);
    let node = find_node_by_id_mut(tree, node_id).ok_or_else(|| not_found(node_id))?;
    if !node.children.is_empty() {
        return Err(LayoutError::Refused(format!("{node_id} is not a pane (minimize is leaf-only)")));
    }
    if minimized && !node.minimized && expanded <= 1 {
        return Err(LayoutError::Refused(format!("{node_id} is the last pane showing content")));
    }
    node.minimized = minimized;
    Ok(())
}

/// `restoreNode`: show a minimized leaf again. A chip docked onto a pane of its Row (it has no
/// column of its own: `resolveRowSlipTargets`, layoutSlip.ts) grows in that pane's column rather
/// than in the column it was minimized from: the chips docked onto the same pane move into the
/// pane's column in the order they were stacked, where chips render in place, and the restored one
/// grows vertically in its own spot (`moveStackIntoDockColumn`, layoutRestore.ts).
fn restore_node(root: &mut Option<LayoutNode>, node_id: &str, ids: &mut NodeIds) -> Result<(), LayoutError> {
    let tree = tree_mut(root)?;
    let stack = docked_stack_of(tree, node_id);
    set_minimized(tree, node_id, false)?;
    if let Some((row_id, dock_id, item_ids)) = stack {
        move_stack_into_dock_column(tree, &row_id, &dock_id, &item_ids, ids)?;
    }
    Ok(())
}

/// The index of the sibling a child of a Row docks onto: the nearest expanded one, right-preferred,
/// else left (`resolveRowSlipTargets`). None for an expanded child, or when every sibling is a chip.
fn slip_dock_index(children: &[LayoutNode], i: usize) -> Option<usize> {
    if !is_effectively_minimized(&children[i]) {
        return None;
    }
    let expanded = |j: &usize| !is_effectively_minimized(&children[*j]);
    ((i + 1)..children.len()).find(expanded).or_else(|| (0..i).rev().find(expanded))
}

/// The Row, the pane and the chips (in stacking order) a restore of `node_id` involves, when that
/// pane is a chip docked onto a sibling in its Row (`dockedStackOf`, layoutRestore.ts).
fn docked_stack_of(tree: &LayoutNode, node_id: &str) -> Option<(String, String, Vec<String>)> {
    let node = find_node_by_id(tree, node_id)?;
    if !node.children.is_empty() || !node.minimized {
        return None;
    }
    let mut top = node_id.to_string();
    let mut parent = find_node_by_id(tree, &find_parent_id(tree, &top)?)?;
    while is_effectively_minimized(parent) {
        top = parent.id.clone();
        parent = find_node_by_id(tree, &find_parent_id(tree, &top)?)?;
    }
    if parent.flex_direction != FlexDirection::Row {
        return None;
    }
    let at = parent.children.iter().position(|c| c.id == top)?;
    let dock = &parent.children[slip_dock_index(&parent.children, at)?];
    let items = (0..parent.children.len())
        .filter(|i| slip_dock_index(&parent.children, *i).is_some_and(|j| parent.children[j].id == dock.id))
        .map(|i| parent.children[i].id.clone())
        .collect();
    Some((parent.id.clone(), dock.id.clone(), items))
}

/// `moveStackIntoDockColumn` (layoutRestore.ts): the chips docked onto `dock_id` go into its column,
/// in front of its panes. A pane that is not a column yet becomes one, with the chips above it.
fn move_stack_into_dock_column(
    tree: &mut LayoutNode,
    row_id: &str,
    dock_id: &str,
    item_ids: &[String],
    ids: &mut NodeIds,
) -> Result<(), LayoutError> {
    let row = find_node_by_id_mut(tree, row_id).ok_or_else(|| not_found(row_id))?;
    let dock_index = row.children.iter().position(|c| c.id == dock_id).ok_or_else(|| not_found(dock_id))?;
    let dock = &row.children[dock_index];
    let column = !dock.children.is_empty() && dock.flex_direction == FlexDirection::Column;
    // Each moved pane gets a share the column's own panes have, in the column's units.
    let share = if column {
        let sizes: Vec<f64> = dock.children.iter().map(|c| f64::from(c.size)).filter(|s| *s > 0.0).collect();
        if sizes.is_empty() { DEFAULT_NODE_SIZE } else { (sizes.iter().sum::<f64>() / sizes.len() as f64) as f32 }
    } else {
        dock.size
    };
    let (items, rest): (Vec<LayoutNode>, Vec<LayoutNode>) =
        std::mem::take(&mut row.children).into_iter().partition(|c| item_ids.contains(&c.id));
    row.children = rest;
    // A stack of chips that is itself a column gives its panes to the column.
    let mut moved: Vec<LayoutNode> = items
        .into_iter()
        .flat_map(|item| {
            if !item.children.is_empty() && item.flex_direction == FlexDirection::Column {
                item.children
            } else {
                vec![item]
            }
        })
        .collect();
    for leaf in moved.iter_mut().filter(|n| n.children.is_empty()) {
        leaf.size = share;
    }
    let dock_index = row.children.iter().position(|c| c.id == dock_id).ok_or_else(|| not_found(dock_id))?;
    if column {
        let dock = &mut row.children[dock_index];
        moved.append(&mut dock.children);
        dock.children = moved;
    } else {
        let dock = row.children.remove(dock_index);
        let size = dock.size;
        moved.push(dock);
        row.children.insert(dock_index, new_node_group(FlexDirection::Column, size, moved, ids));
    }
    Ok(())
}

/// Leaves still showing content.
fn expanded_leaves(node: &LayoutNode) -> usize {
    if node.children.is_empty() {
        return usize::from(node.data.is_some() && !super::is_node_locked(node));
    }
    node.children.iter().map(expanded_leaves).sum()
}

// ── Legacy minimize fields ───────────────────────────────────────────────────

/// Migrate the pre-display-mode minimize fields to the `minimized` flag. This is
/// the only place it happens: srv runs it on every tree it loads at bootstrap
/// (`heal_loaded_layout`) and before every intent, so the window is never given
/// a tree that carries them. Returns how many fields it migrated (0 for a
/// current tree).
pub fn migrate_legacy_minimize(root: &mut LayoutNode) -> usize {
    migrate_node(root, DEFAULT_NODE_SIZE)
}

fn migrate_node(node: &mut LayoutNode, sane_share: f32) -> usize {
    let mut migrated = 0;
    let is_leaf = node.children.is_empty();
    if let Some(original) = node.extra.remove("minimizedSize") {
        if is_leaf {
            if let Some(size) = original.as_f64() {
                node.size = size as f32;
            }
            node.minimized = true;
        }
        migrated += 1;
    }
    if node.extra.remove("slipMinimize").is_some() {
        node.size = sane_share;
        if is_leaf {
            node.minimized = true;
        }
        migrated += 1;
    }
    if node.extra.remove("columnDissolve").is_some() {
        node.size = sane_share;
        migrated += 1;
    }
    for key in ["minimizedLockedSize", "_slipAnchor"] {
        if node.extra.remove(key).is_some() {
            migrated += 1;
        }
    }
    for i in 0..node.children.len() {
        let share = mean_sibling_size(&node.children, i);
        migrated += migrate_node(&mut node.children[i], share);
    }
    migrated
}

/// The mean size of child `i`'s positive-sized siblings, else the default.
fn mean_sibling_size(children: &[LayoutNode], i: usize) -> f32 {
    let sizes: Vec<f32> = children
        .iter()
        .enumerate()
        .filter(|(j, c)| *j != i && c.size > 0.0)
        .map(|(_, c)| c.size)
        .collect();
    if sizes.is_empty() {
        DEFAULT_NODE_SIZE
    } else {
        sizes.iter().sum::<f32>() / sizes.len() as f32
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod edge_tests;
