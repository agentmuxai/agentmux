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
