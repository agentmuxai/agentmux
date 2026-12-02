// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where a pane sits in its tab, read from the tab's layout tree: its rectangle as fractions of the tab's area, and
//! the edge it is on. The tree is the one place a pane's size is kept, so this is the answer for anything that needs
//! a pane's place without a screen (a pinned pane unpinned into another tab, an agent asking where a pane is). It is
//! the share each pane's flex size gives it; the gap between panes and a minimized pane's chip are the page's to draw.

use agentmux_common::{FlexDirection, LayoutEdge, LayoutNode};

/// A rectangle as fractions (0 to 1) of the tab's area.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FracRect {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

impl FracRect {
    const WHOLE: Self = Self { left: 0.0, top: 0.0, width: 1.0, height: 1.0 };
}

/// How near 1 a share must be to count as the whole of an axis: flex sizes are stored to two decimals.
const SPANS: f64 = 0.999;

/// The rectangle of node `node_id` in `root`'s tab; none when the tree does not hold it.
pub fn frac_rect_of(root: &LayoutNode, node_id: &str) -> Option<FracRect> {
    fn walk(node: &LayoutNode, rect: FracRect, node_id: &str) -> Option<FracRect> {
        if node.id == node_id {
            return Some(rect);
        }
        let total: f64 = node.children.iter().map(|c| f64::from(c.size.max(0.0))).sum();
        let row = node.flex_direction == FlexDirection::Row;
        let mut before = 0.0;
        for child in &node.children {
            let share = if total > 0.0 { f64::from(child.size.max(0.0)) / total } else { 1.0 / node.children.len() as f64 };
            let child_rect = if row {
                FracRect { left: rect.left + before * rect.width, width: share * rect.width, ..rect }
            } else {
                FracRect { top: rect.top + before * rect.height, height: share * rect.height, ..rect }
            };
            if let Some(found) = walk(child, child_rect, node_id) {
                return Some(found);
            }
            before += share;
        }
        None
    }
    walk(root, FracRect::WHOLE, node_id)
}

/// The edge of the tab's area a pane at `rect` belongs to, and how thick a band across that edge it makes (a fraction
/// of the area). A pane that runs the whole length of an edge (a full-height column, a full-width row) is on one of
/// those edges, the nearer; any other pane on its nearest edge. On a tie: left, top, right, bottom.
pub fn edge_band_of(rect: FracRect) -> (LayoutEdge, f64) {
    let full_height = rect.height >= SPANS;
    let full_width = rect.width >= SPANS;
    let gaps = [
        (LayoutEdge::Left, rect.left, full_height, rect.width),
        (LayoutEdge::Top, rect.top, full_width, rect.height),
        (LayoutEdge::Right, 1.0 - (rect.left + rect.width), full_height, rect.width),
        (LayoutEdge::Bottom, 1.0 - (rect.top + rect.height), full_width, rect.height),
    ];
    let spanning = gaps.iter().any(|g| g.2);
    let mut best = None::<(LayoutEdge, f64, f64)>;
    for (edge, gap, spans, thick) in gaps {
        if spanning && !spans {
            continue;
        }
        if best.is_none_or(|b| gap < b.1 - 1e-9) {
            best = Some((edge, gap, thick));
        }
    }
    let (edge, _, thick) = best.expect("four edges were offered");
    (edge, thick)
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentmux_common::LayoutNodeData;

    fn leaf(id: &str, size: f32) -> LayoutNode {
        LayoutNode { id: id.into(), size, data: Some(LayoutNodeData { block_id: id.into(), ..Default::default() }), ..Default::default() }
    }

    fn branch(id: &str, dir: FlexDirection, size: f32, children: Vec<LayoutNode>) -> LayoutNode {
        LayoutNode { id: id.into(), flex_direction: dir, size, children, ..Default::default() }
    }

    /// `[a | [b / c]]`: a is a third of the width, b is the top 40% of the rest.
    fn three() -> LayoutNode {
        branch("root", FlexDirection::Row, 10.0, vec![leaf("a", 10.0), branch("right", FlexDirection::Column, 20.0, vec![leaf("b", 4.0), leaf("c", 6.0)])])
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn rects_follow_the_flex_sizes() {
        let tree = three();
        let a = frac_rect_of(&tree, "a").unwrap();
        assert!(close(a.left, 0.0) && close(a.top, 0.0) && close(a.width, 1.0 / 3.0) && close(a.height, 1.0), "{a:?}");
        let c = frac_rect_of(&tree, "c").unwrap();
        assert!(close(c.left, 1.0 / 3.0) && close(c.top, 0.4) && close(c.width, 2.0 / 3.0) && close(c.height, 0.6), "{c:?}");
        assert_eq!(frac_rect_of(&tree, "root"), Some(FracRect::WHOLE));
        assert_eq!(frac_rect_of(&tree, "gone"), None);
    }

    #[test]
    fn a_lone_pane_is_the_whole_area() {
        assert_eq!(frac_rect_of(&leaf("a", 10.0), "a"), Some(FracRect::WHOLE));
    }

    #[test]
    fn a_pane_that_runs_an_edge_is_a_band_on_it_at_its_own_thickness() {
        let tree = three();
        let (edge, thick) = edge_band_of(frac_rect_of(&tree, "a").unwrap());
        assert!(edge == LayoutEdge::Left && close(thick, 1.0 / 3.0), "{edge:?} {thick}");
        let right = FracRect { left: 0.75, top: 0.0, width: 0.25, height: 1.0 };
        assert_eq!(edge_band_of(right), (LayoutEdge::Right, 0.25));
        let bottom = FracRect { left: 0.0, top: 0.8, width: 1.0, height: 0.2 };
        let (edge, thick) = edge_band_of(bottom);
        assert!(edge == LayoutEdge::Bottom && close(thick, 0.2), "{edge:?} {thick}");
    }

    #[test]
    fn a_pane_in_a_split_goes_to_its_nearest_edge() {
        let tree = three();
        // b: right two thirds, top 40%. It touches the top and the right; the top wins the tie.
        let (edge, thick) = edge_band_of(frac_rect_of(&tree, "b").unwrap());
        assert!(edge == LayoutEdge::Top && close(thick, 0.4), "{edge:?} {thick}");
        let (edge, thick) = edge_band_of(frac_rect_of(&tree, "c").unwrap());
        assert!(edge == LayoutEdge::Right && close(thick, 2.0 / 3.0), "{edge:?} {thick}");
        let middle = FracRect { left: 0.1, top: 0.3, width: 0.3, height: 0.3 };
        assert_eq!(edge_band_of(middle).0, LayoutEdge::Left);
    }

    #[test]
    fn a_full_height_pane_is_not_put_on_the_top_though_it_touches_it() {
        // A middle column: it touches the top and the bottom, and runs the left and right edges' length.
        let column = FracRect { left: 0.5, top: 0.0, width: 0.2, height: 1.0 };
        assert_eq!(edge_band_of(column).0, LayoutEdge::Right);
    }
}
