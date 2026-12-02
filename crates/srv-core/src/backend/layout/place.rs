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

/// The rectangle of every node of `root`'s tab, parents before children (the root is the whole area). A node's share of
/// its parent's axis is its stored flex size over the sum of its siblings'; the stored tree is the only input, so a
/// maximized pane and a minimized chip (display modes drawn over a tile) leave every rectangle as it is. The page's twin
/// is `frontend/layout/lib/rectsOf.ts`; both are checked against `layout-rects-vectors.json`.
pub fn rects_of(root: &LayoutNode) -> Vec<(String, FracRect)> {
    fn walk(node: &LayoutNode, rect: FracRect, out: &mut Vec<(String, FracRect)>) {
        out.push((node.id.clone(), rect));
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
            walk(child, child_rect, out);
            before += share;
        }
    }
    let mut out = Vec::new();
    walk(root, FracRect::WHOLE, &mut out);
    out
}

/// The rectangle of node `node_id` in `root`'s tab; none when the tree does not hold it.
pub fn frac_rect_of(root: &LayoutNode, node_id: &str) -> Option<FracRect> {
    rects_of(root).into_iter().find(|(id, _)| id == node_id).map(|(_, rect)| rect)
}

/// One piece of the free space around a pane's rectangle: the subtree of the pane's own tab that fills it.
#[derive(Debug, Clone, PartialEq)]
pub struct Slot {
    /// The id of the subtree (a pane, a stack, or a split of them) that fills this slot in the pane's own tab.
    pub node_id: String,
    pub rect: FracRect,
}

/// A pane's rectangle `rect` in its tab, and the `slots` the rest of that tab's area is cut into.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub rect: FracRect,
    /// The sibling subtrees along the path from the root to the pane, outermost first and in their order in the tree. Each
    /// is the one the pane's own tab draws in that slot (the origin assignment), so the tab draws what it drew before the
    /// pane left. The slots and `rect` tile the whole area, with no gap and no overlap.
    pub slots: Vec<Slot>,
}

/// The frame of node `node_id` in `root`'s tab (SPEC_PIN_TRANSFORM_FACILITY_2026_12_02.md §3): its rectangle, and the free
/// space around it cut into rectangles by the splits on the path from the root to it. In `[a | [b / c]]` the frame of `c`
/// is the bottom right corner and two slots, `a`'s column and `b`'s cell; the frame of `a` is its column and one slot, the
/// rest (a strip). A stack is one node, so it is framed whole. None when the tree does not hold the node, or the node is
/// the root (a tab with nothing around it to frame).
pub fn frame_for(root: &LayoutNode, node_id: &str) -> Option<Frame> {
    fn path<'a>(node: &'a LayoutNode, id: &str, out: &mut Vec<&'a LayoutNode>) -> bool {
        out.push(node);
        if node.id == id || node.children.iter().any(|c| path(c, id, out)) {
            return true;
        }
        out.pop();
        false
    }
    let mut nodes = Vec::new();
    if !path(root, node_id, &mut nodes) || nodes.len() < 2 {
        return None;
    }
    let rects = rects_of(root);
    let rect_of = |id: &str| rects.iter().find(|(r, _)| r == id).map(|(_, rect)| *rect);
    let mut slots = Vec::new();
    for pair in nodes.windows(2) {
        let (parent, on_path) = (pair[0], pair[1]);
        for sibling in parent.children.iter().filter(|c| c.id != on_path.id) {
            slots.push(Slot { node_id: sibling.id.clone(), rect: rect_of(&sibling.id)? });
        }
    }
    Some(Frame { rect: rect_of(node_id)?, slots })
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

    // ── Frames ──────────────────────────────────────────────────────────────────

    fn slot_ids(frame: &Frame) -> Vec<&str> {
        frame.slots.iter().map(|s| s.node_id.as_str()).collect()
    }

    fn area(r: FracRect) -> f64 {
        r.width * r.height
    }

    fn overlap(a: FracRect, b: FracRect) -> f64 {
        let w = (a.left + a.width).min(b.left + b.width) - a.left.max(b.left);
        let h = (a.top + a.height).min(b.top + b.height) - a.top.max(b.top);
        if w > 1e-9 && h > 1e-9 { w * h } else { 0.0 }
    }

    /// The frame and its slots tile the whole area: their areas add up to 1 and no two share any.
    fn assert_tiles(frame: &Frame) {
        let all: Vec<FracRect> = std::iter::once(frame.rect).chain(frame.slots.iter().map(|s| s.rect)).collect();
        assert!(close(all.iter().map(|r| area(*r)).sum::<f64>(), 1.0), "{all:?}");
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert!(overlap(*a, *b) == 0.0, "{a:?} overlaps {b:?}");
            }
        }
    }

    #[test]
    fn a_pane_that_runs_an_edge_has_one_slot_the_strip_beside_it() {
        let frame = frame_for(&three(), "a").unwrap();
        assert!(close(frame.rect.width, 1.0 / 3.0) && close(frame.rect.height, 1.0), "{:?}", frame.rect);
        assert_eq!(slot_ids(&frame), ["right"]);
        let strip = frame.slots[0].rect;
        assert!(close(strip.left, 1.0 / 3.0) && close(strip.width, 2.0 / 3.0) && close(strip.height, 1.0), "{strip:?}");
        assert_tiles(&frame);
    }

    #[test]
    fn a_corner_pane_has_a_slot_for_each_split_on_its_path() {
        // c is the bottom right corner: a's column and b's cell are what is left.
        let frame = frame_for(&three(), "c").unwrap();
        assert_eq!(slot_ids(&frame), ["a", "b"]);
        let [a, b] = [frame.slots[0].rect, frame.slots[1].rect];
        assert!(close(a.width, 1.0 / 3.0) && close(a.height, 1.0), "{a:?}");
        assert!(close(b.left, 1.0 / 3.0) && close(b.top, 0.0) && close(b.width, 2.0 / 3.0) && close(b.height, 0.4), "{b:?}");
        assert_tiles(&frame);
    }

    #[test]
    fn a_middle_pane_has_a_slot_on_each_side_and_the_first_and_last_have_one_side() {
        let row = branch("r", FlexDirection::Row, 10.0, vec![leaf("x", 5.0), leaf("m", 10.0), leaf("y", 5.0)]);
        let middle = frame_for(&row, "m").unwrap();
        assert_eq!(slot_ids(&middle), ["x", "y"]);
        assert!(close(middle.rect.left, 0.25) && close(middle.rect.width, 0.5), "{:?}", middle.rect);
        assert_tiles(&middle);
        let first = frame_for(&row, "x").unwrap();
        assert_eq!(slot_ids(&first), ["m", "y"]);
        assert_tiles(&first);
        let last = frame_for(&row, "y").unwrap();
        assert_eq!(slot_ids(&last), ["x", "m"]);
        assert_tiles(&last);
    }

    #[test]
    fn a_stack_is_framed_whole_like_any_pane() {
        let mut stack = leaf("s", 10.0);
        stack.data = Some(LayoutNodeData { block_id: "b2".into(), block_stack: vec!["b1".into(), "b2".into()], active_block_id: "b2".into(), ..Default::default() });
        let tree = branch("r", FlexDirection::Row, 10.0, vec![leaf("a", 10.0), stack]);
        let frame = frame_for(&tree, "s").unwrap();
        assert_eq!(slot_ids(&frame), ["a"]);
        assert!(close(frame.rect.left, 0.5) && close(frame.rect.width, 0.5), "{:?}", frame.rect);
        assert_tiles(&frame);
    }

    #[test]
    fn a_slot_is_the_whole_subtree_beside_the_pane_not_its_panes() {
        // Pinning a leaves one slot that holds the split [b / c] as one: the origin tab draws it as it drew it.
        let frame = frame_for(&three(), "a").unwrap();
        assert_eq!(frame.slots, vec![Slot { node_id: "right".into(), rect: frac_rect_of(&three(), "right").unwrap() }]);
        // A split is framed like a pane: pinning [b / c] as a whole leaves a's column.
        assert_eq!(frame_for(&three(), "right").map(|f| f.slots.len()), Some(1));
    }

    #[test]
    fn every_pane_of_every_case_tile_has_a_frame_that_tiles_the_area() {
        for (name, tree) in rects_cases() {
            for (id, _) in rects_of(&tree) {
                match frame_for(&tree, &id) {
                    Some(frame) => assert_tiles(&frame),
                    None => assert_eq!(id, tree.id, "{name}: only the root has no frame"),
                }
            }
        }
    }

    #[test]
    fn no_frame_for_the_root_a_lone_pane_or_a_node_the_tree_does_not_hold() {
        assert_eq!(frame_for(&three(), "root"), None);
        assert_eq!(frame_for(&leaf("a", 10.0), "a"), None);
        assert_eq!(frame_for(&three(), "gone"), None);
    }

    // ── Vectors shared with the frontend (`layoutRectsVectors.test.ts`) ──────────

    const RECTS_VECTORS: &str = "../../frontend/layout/tests/fixtures/layout-rects-vectors.json";

    fn sized(mut node: LayoutNode, size: f32) -> LayoutNode {
        node.size = size;
        node
    }

    fn minimized(mut node: LayoutNode) -> LayoutNode {
        node.minimized = true;
        node
    }

    fn rects_cases() -> Vec<(&'static str, LayoutNode)> {
        let row = |id: &str, size: f32, kids: Vec<LayoutNode>| branch(id, FlexDirection::Row, size, kids);
        let col = |id: &str, size: f32, kids: Vec<LayoutNode>| branch(id, FlexDirection::Column, size, kids);
        vec![
            ("a lone pane", leaf("a", 10.0)),
            ("two side by side, even", row("r", 10.0, vec![leaf("a", 10.0), leaf("b", 10.0)])),
            ("three in a row, uneven", row("r", 10.0, vec![leaf("a", 5.0), leaf("b", 10.0), leaf("c", 20.0)])),
            ("a column of three", col("r", 10.0, vec![leaf("a", 10.0), leaf("b", 10.0), leaf("c", 10.0)])),
            ("a, then b over c", three()),
            (
                "three levels deep",
                row("r", 10.0, vec![leaf("a", 10.0), col("s", 10.0, vec![leaf("b", 10.0), row("t", 20.0, vec![leaf("c", 3.0), leaf("d", 7.0)])]), leaf("e", 10.0)]),
            ),
            (
                "a minimized pane keeps its stored tile",
                row("r", 10.0, vec![leaf("a", 10.0), col("s", 10.0, vec![minimized(leaf("b", 4.0)), leaf("c", 6.0)])]),
            ),
            // Sizes exact in f32, so the JSON the page reads is the number srv used.
            ("sizes that are not whole", row("r", 10.0, vec![leaf("a", 0.75), leaf("b", 2.25), leaf("c", 1.0)])),
            ("a zero size counts as no share", row("r", 10.0, vec![leaf("a", 0.0), leaf("b", 10.0)])),
            ("all sizes zero share evenly", row("r", 10.0, vec![leaf("a", 0.0), leaf("b", 0.0), leaf("c", 0.0), leaf("d", 0.0)])),
        ]
    }

    fn rects_vectors_json() -> serde_json::Value {
        let cases: Vec<serde_json::Value> = rects_cases()
            .into_iter()
            .map(|(name, tree)| {
                let rects: Vec<serde_json::Value> = rects_of(&tree)
                    .into_iter()
                    .map(|(id, r)| serde_json::json!({"id": id, "left": r.left, "top": r.top, "width": r.width, "height": r.height}))
                    .collect();
                serde_json::json!({"name": name, "tree": tree, "rects": rects})
            })
            .collect();
        serde_json::json!({
            "about": "Generated by crates/srv-core/src/backend/layout/place.rs (srv's rectangles for each tree). Regenerate with UPDATE_LAYOUT_RECTS_VECTORS=1 cargo test -p agentmux-srv-core rects_vectors.",
            "cases": cases,
        })
    }

    #[test]
    fn rects_vectors_match_the_committed_file() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(RECTS_VECTORS);
        let generated = rects_vectors_json();
        // One case per line: a reviewable diff. Compared as text: serde_json's parser, without its float_roundtrip
        // feature, can read a printed f64 one step off, so a parsed comparison would call the file stale.
        let lines: Vec<String> = generated["cases"].as_array().unwrap().iter().map(|v| v.to_string()).collect();
        let text = format!("{{\"about\":{},
\"cases\":[
{}
]}}
", generated["about"], lines.join(",
"));
        if std::env::var_os("UPDATE_LAYOUT_RECTS_VECTORS").is_some() {
            std::fs::write(&path, &text).unwrap();
        }
        let committed = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{}: {e}; generate it with UPDATE_LAYOUT_RECTS_VECTORS=1", path.display()))
            .replace("
", "
");
        assert!(
            committed == text,
            "{} is stale: regenerate it with UPDATE_LAYOUT_RECTS_VECTORS=1 cargo test -p agentmux-srv-core rects_vectors",
            path.display()
        );
    }

    #[test]
    fn every_node_has_a_rectangle_parents_first_and_the_root_is_the_whole_area() {
        let all = rects_of(&three());
        assert_eq!(all.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["root", "a", "right", "b", "c"]);
        assert_eq!(all[0].1, FracRect::WHOLE);
    }
}
