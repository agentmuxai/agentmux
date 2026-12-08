//! A tmux layout turned into the tab's layout tree.
//!
//! tmux owns the structure of a mirrored window: its `%layout-change` string says which panes there
//! are and how big each is in cells. This is the pure conversion from that string's tree
//! ([`Layout`]) to the tab's [`LayoutNode`] tree, which the mirror then writes through the reducer
//! (`LayoutSetTree`). It holds no I/O and makes no ids of its own: the caller says which block shows
//! each pane and where the node ids come from.
//!
//! - A `{ ... }` group (children side by side) is a `row`, a `[ ... ]` group (children stacked) a
//!   `column`.
//! - A child's `size` weight is its width (in a row) or height (in a column) in cells. tmux counts a
//!   one-cell border between neighbours in a parent's size; the weights leave it out, so the weights
//!   of a group's children sum to the parent's size less its borders.
//! - A pane is a leaf holding its block.

use std::collections::HashMap;

use agentmux_common::layout_types::{FlexDirection, LayoutNode, LayoutNodeData};

use super::ids::PaneId;
use super::layout::{CellContent, Layout, LayoutCell};

/// A layout the tab cannot show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConvertError {
    /// The layout has a pane no block was made for.
    NoBlock(PaneId),
    /// The same pane is in the layout twice.
    DuplicatePane(PaneId),
    /// A split with no children.
    EmptySplit,
}

impl std::fmt::Display for ConvertError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoBlock(pane) => write!(f, "pane {pane} has no block"),
            Self::DuplicatePane(pane) => write!(f, "pane {pane} is in the layout twice"),
            Self::EmptySplit => f.write_str("a split of the layout has no children"),
        }
    }
}

impl std::error::Error for ConvertError {}

/// The tab's tree for `layout`. `blocks` says which block shows each pane; `new_id` gives a fresh
/// node id for every node it makes.
pub fn to_layout_node(
    layout: &Layout,
    blocks: &HashMap<PaneId, String>,
    new_id: &mut dyn FnMut() -> String,
) -> Result<LayoutNode, ConvertError> {
    let mut seen = Vec::new();
    // The root has no siblings, so its weight is the usual one.
    node(&layout.root, 1.0, blocks, new_id, &mut seen)
}

fn node(
    cell: &LayoutCell,
    size: f32,
    blocks: &HashMap<PaneId, String>,
    new_id: &mut dyn FnMut() -> String,
    seen: &mut Vec<PaneId>,
) -> Result<LayoutNode, ConvertError> {
    match &cell.content {
        CellContent::Pane(pane) => {
            if seen.contains(pane) {
                return Err(ConvertError::DuplicatePane(*pane));
            }
            seen.push(*pane);
            let block = blocks.get(pane).ok_or(ConvertError::NoBlock(*pane))?;
            Ok(LayoutNode {
                id: new_id(),
                flex_direction: FlexDirection::Row,
                size,
                data: Some(LayoutNodeData {
                    block_id: block.clone(),
                    ..Default::default()
                }),
                ..Default::default()
            })
        }
        CellContent::LeftRight(children) => group(
            FlexDirection::Row,
            children,
            size,
            |c| c.width,
            blocks,
            new_id,
            seen,
        ),
        CellContent::TopBottom(children) => group(
            FlexDirection::Column,
            children,
            size,
            |c| c.height,
            blocks,
            new_id,
            seen,
        ),
    }
}

fn group(
    direction: FlexDirection,
    children: &[LayoutCell],
    size: f32,
    along: fn(&LayoutCell) -> u32,
    blocks: &HashMap<PaneId, String>,
    new_id: &mut dyn FnMut() -> String,
    seen: &mut Vec<PaneId>,
) -> Result<LayoutNode, ConvertError> {
    if children.is_empty() {
        return Err(ConvertError::EmptySplit);
    }
    let mut made = Vec::with_capacity(children.len());
    for child in children {
        // A pane one cell wide still gets a share; a weight of 0 would hide it.
        let weight = along(child).max(1) as f32;
        made.push(node(child, weight, blocks, new_id, seen)?);
    }
    // tmux never sends a split of one child; if one came, it is its child alone.
    if made.len() == 1 {
        let mut only = made.remove(0);
        only.size = size;
        return Ok(only);
    }
    Ok(LayoutNode {
        id: new_id(),
        flex_direction: direction,
        size,
        children: made,
        ..Default::default()
    })
}
