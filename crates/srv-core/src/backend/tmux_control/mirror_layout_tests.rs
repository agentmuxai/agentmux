use std::collections::HashMap;

use agentmux_common::layout_types::{FlexDirection, LayoutNode};

use super::ids::PaneId;
use super::layout::{checksum, Layout};
use super::mirror_layout::{to_layout_node, ConvertError};

/// A layout string with the right checksum for `cells`.
fn string(cells: &str) -> String {
    format!("{:04x},{cells}", checksum(cells))
}

fn blocks(panes: &[u32]) -> HashMap<PaneId, String> {
    panes
        .iter()
        .map(|p| (PaneId(*p), format!("b{p}")))
        .collect()
}

fn convert(cells: &str, panes: &[u32]) -> Result<LayoutNode, ConvertError> {
    let layout = Layout::parse(&string(cells)).expect("a valid layout");
    let mut n = 0;
    to_layout_node(&layout, &blocks(panes), &mut || {
        n += 1;
        format!("n{n}")
    })
}

fn block(node: &LayoutNode) -> &str {
    &node.data.as_ref().expect("a leaf").block_id
}

#[test]
fn one_pane_is_one_leaf() {
    let root = convert("80x24,0,0,0", &[0]).unwrap();
    assert!(root.children.is_empty());
    assert_eq!(block(&root), "b0");
    assert_eq!(root.size, 1.0);
}

#[test]
fn panes_side_by_side_are_a_row_and_the_border_is_not_in_the_weights() {
    // 40 + border + 39 = 80
    let root = convert("80x24,0,0{40x24,0,0,1,39x24,41,0,2}", &[1, 2]).unwrap();
    assert_eq!(root.flex_direction, FlexDirection::Row);
    let sizes: Vec<f32> = root.children.iter().map(|c| c.size).collect();
    assert_eq!(sizes, vec![40.0, 39.0]);
    assert_eq!(block(&root.children[0]), "b1");
    assert_eq!(block(&root.children[1]), "b2");
}

#[test]
fn panes_stacked_are_a_column_weighed_by_height() {
    let root = convert("80x24,0,0[80x12,0,0,3,80x11,0,13,4]", &[3, 4]).unwrap();
    assert_eq!(root.flex_direction, FlexDirection::Column);
    let sizes: Vec<f32> = root.children.iter().map(|c| c.size).collect();
    assert_eq!(sizes, vec![12.0, 11.0]);
}

#[test]
fn a_nested_split_weighs_by_the_axis_of_the_group_that_holds_it() {
    // left pane 40 wide; right half 39 wide, split top 12 / bottom 11
    let root = convert(
        "80x24,0,0{40x24,0,0,1,39x24,41,0[39x12,41,0,2,39x11,41,13,3]}",
        &[1, 2, 3],
    )
    .unwrap();
    assert_eq!(root.children[1].flex_direction, FlexDirection::Column);
    assert_eq!(root.children[1].size, 39.0, "its width, in the row");
    let inner: Vec<f32> = root.children[1].children.iter().map(|c| c.size).collect();
    assert_eq!(inner, vec![12.0, 11.0], "their heights, in the column");
}

#[test]
fn a_pane_one_cell_wide_keeps_a_share() {
    let root = convert("80x24,0,0{1x24,0,0,1,78x24,2,0,2}", &[1, 2]).unwrap();
    assert_eq!(root.children[0].size, 1.0);
}

#[test]
fn a_pane_of_no_size_still_has_a_share() {
    let root = convert("80x24,0,0{0x24,0,0,1,79x24,1,0,2}", &[1, 2]).unwrap();
    assert_eq!(root.children[0].size, 1.0, "never 0, which would hide it");
}

#[test]
fn a_pane_with_no_block_is_refused() {
    assert_eq!(
        convert("80x24,0,0{40x24,0,0,1,39x24,41,0,2}", &[1]).unwrap_err(),
        ConvertError::NoBlock(PaneId(2))
    );
}

#[test]
fn a_pane_twice_is_refused() {
    assert_eq!(
        convert("80x24,0,0{40x24,0,0,1,39x24,41,0,1}", &[1]).unwrap_err(),
        ConvertError::DuplicatePane(PaneId(1))
    );
}

#[test]
fn every_node_has_its_own_id() {
    let root = convert(
        "80x24,0,0{40x24,0,0,1,39x24,41,0[39x12,41,0,2,39x11,41,13,3]}",
        &[1, 2, 3],
    )
    .unwrap();
    let mut ids = Vec::new();
    fn walk(n: &LayoutNode, ids: &mut Vec<String>) {
        ids.push(n.id.clone());
        n.children.iter().for_each(|c| walk(c, ids));
    }
    walk(&root, &mut ids);
    let mut sorted = ids.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), ids.len(), "{ids:?}");
    assert_eq!(ids.len(), 5);
}

#[test]
fn the_deepest_layout_read_converts() {
    // 31 nested splits, each holding a pane and the next split.
    let mut cells = String::from("10x10,0,0,99");
    let mut panes = vec![99];
    for depth in 0..31u32 {
        let (open, close) = if depth % 2 == 0 {
            ('{', '}')
        } else {
            ('[', ']')
        };
        cells = format!("10x10,0,0{open}1x10,0,0,{depth},{cells}{close}");
        panes.push(depth);
    }
    let layout = Layout::parse(&string(&cells)).expect("within the depth limit");
    let map = blocks(&panes);
    let mut n = 0;
    let root = to_layout_node(&layout, &map, &mut || {
        n += 1;
        n.to_string()
    })
    .unwrap();
    let mut depth = 0;
    let mut at = &root;
    while let Some(next) = at.children.last() {
        depth += 1;
        at = next;
    }
    assert_eq!(depth, 31);
}

/// A small deterministic generator, so a failure names its seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self, below: u32) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as u32) % below.max(1)
    }
}

/// What the converted tree must be.
enum Want {
    Pane {
        pane: u32,
        size: f32,
    },
    Group {
        direction: FlexDirection,
        size: f32,
        children: Vec<Want>,
    },
}

struct Built {
    cells: String,
    want: Want,
}

/// A random cell of `w` by `h` at (`x`, `y`), the weight it carries in a parent that measures
/// along `weight`.
#[allow(clippy::too_many_arguments)]
fn build(
    rng: &mut Rng,
    w: u32,
    h: u32,
    x: u32,
    y: u32,
    next_pane: &mut u32,
    depth: u32,
    weight: f32,
) -> Built {
    let head = format!("{w}x{h},{x},{y}");
    let split_row = rng.next(2) == 0;
    let room = if split_row { w } else { h };
    // k children plus k-1 borders need 2k-1 cells.
    let max_k = ((room + 1) / 2).min(4);
    if depth >= 6 || max_k < 2 || rng.next(4) == 0 {
        let pane = *next_pane;
        *next_pane += 1;
        return Built {
            cells: format!("{head},{pane}"),
            want: Want::Pane { pane, size: weight },
        };
    }
    let k = 2 + rng.next(max_k - 1);
    let usable = room - (k - 1);
    let mut parts: Vec<u32> = vec![1; k as usize];
    for _ in 0..(usable - k) {
        let at = rng.next(k) as usize;
        parts[at] += 1;
    }
    let mut at = if split_row { x } else { y };
    let mut text = Vec::new();
    let mut children = Vec::new();
    for part in parts {
        let child = if split_row {
            build(rng, part, h, at, y, next_pane, depth + 1, part as f32)
        } else {
            build(rng, w, part, x, at, next_pane, depth + 1, part as f32)
        };
        text.push(child.cells);
        children.push(child.want);
        at += part + 1;
    }
    let (open, close, direction) = if split_row {
        ('{', '}', FlexDirection::Row)
    } else {
        ('[', ']', FlexDirection::Column)
    };
    Built {
        cells: format!("{head}{open}{}{close}", text.join(",")),
        want: Want::Group {
            direction,
            size: weight,
            children,
        },
    }
}

fn matches(node: &LayoutNode, want: &Want) -> bool {
    match want {
        Want::Pane { pane, size } => {
            node.children.is_empty()
                && node.size == *size
                && node
                    .data
                    .as_ref()
                    .is_some_and(|d| d.block_id == format!("b{pane}"))
        }
        Want::Group {
            direction,
            size,
            children,
        } => {
            node.flex_direction == *direction
                && node.size == *size
                && node.children.len() == children.len()
                && node
                    .children
                    .iter()
                    .zip(children)
                    .all(|(n, w)| matches(n, w))
        }
    }
}

#[test]
fn random_layouts_convert_to_the_tree_they_describe() {
    for seed in 0..300u64 {
        let mut rng = Rng(seed + 1);
        let (w, h) = (3 + rng.next(200), 3 + rng.next(60));
        let mut next_pane = 0;
        let built = build(&mut rng, w, h, 0, 0, &mut next_pane, 0, 1.0);
        let text = string(&built.cells);
        let layout = Layout::parse(&text).unwrap_or_else(|e| panic!("seed {seed}: {text}: {e}"));
        let all: Vec<u32> = (0..next_pane).collect();
        let mut n = 0;
        let root = to_layout_node(&layout, &blocks(&all), &mut || {
            n += 1;
            n.to_string()
        })
        .unwrap_or_else(|e| panic!("seed {seed}: {text}: {e}"));
        assert!(matches(&root, &built.want), "seed {seed}: {text}");
    }
}
