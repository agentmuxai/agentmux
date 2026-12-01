// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The split of a hovered pane that a drop on one of its sides commits, by the
//! drop direction the window sends (a redock of a floating pane, a move
//! between window tabs, a pane docked beside another).
//!
//! The splits are not written here: they are
//! `frontend/layout/lib/drop-splits.json`, the list the window shows its drop
//! from (`dropSplits.ts`). What the window shows for a direction and what srv
//! commits for it are one entry of that list. srv's tree for every entry is in
//! `frontend/layout/tests/fixtures/drop-split-vectors.json`, which the
//! window's reducer replays (`dropSplits.test.ts`).

use std::sync::LazyLock;

use agentmux_common::SplitPosition;
use serde::Deserialize;

/// One split of the list: the direction that asks for it and the split it makes.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DropSplit {
    /// The window's `DropDirection` code.
    pub direction: u8,
    /// Side by side (`splithorizontal`), else one above the other.
    pub horizontal: bool,
    pub position: SplitPosition,
    /// The share of the hovered pane the new pane takes.
    pub size_fraction: f64,
}

#[derive(Deserialize)]
struct DropSplitsFile {
    splits: Vec<DropSplit>,
}

static DROP_SPLITS: LazyLock<Vec<DropSplit>> = LazyLock::new(|| {
    serde_json::from_str::<DropSplitsFile>(include_str!("../../../../../frontend/layout/lib/drop-splits.json"))
        .expect("frontend/layout/lib/drop-splits.json is the shared list of drop splits and must parse")
        .splits
});

/// Every split srv commits for a drop on a pane's side.
pub fn drop_splits() -> &'static [DropSplit] {
    &DROP_SPLITS
}

/// The split srv commits for `direction`; `None` where it has no split (the
/// middle of a pane, an unknown code) and the block is inserted instead.
pub fn drop_split(direction: u8) -> Option<DropSplit> {
    drop_splits().iter().copied().find(|s| s.direction == direction)
}

#[cfg(test)]
mod tests {
    use agentmux_common::{FlexDirection, LayoutIntent, LayoutNode, LayoutNodeData};

    use super::super::intent::{apply_intent, NodeIds};
    use super::*;

    #[test]
    fn the_list_is_the_four_sides_of_a_pane_and_the_four_beside_its_group() {
        // The window's DropDirection: Top, Right, Bottom, Left, then the Outer four.
        let expected: &[(u8, bool, SplitPosition, f64)] = &[
            (0, false, SplitPosition::Before, 0.5),
            (1, true, SplitPosition::After, 0.5),
            (2, false, SplitPosition::After, 0.5),
            (3, true, SplitPosition::Before, 0.5),
            (4, false, SplitPosition::Before, 0.2),
            (5, true, SplitPosition::After, 0.2),
            (6, false, SplitPosition::After, 0.2),
            (7, true, SplitPosition::Before, 0.2),
        ];
        let listed: Vec<_> = drop_splits().iter().map(|s| (s.direction, s.horizontal, s.position, s.size_fraction)).collect();
        assert_eq!(listed, expected);
    }

    #[test]
    fn a_direction_is_listed_once_and_the_rest_have_no_split() {
        for direction in 0..=u8::MAX {
            let listed = drop_splits().iter().filter(|s| s.direction == direction).count();
            assert_eq!(listed, usize::from(direction < 8), "direction {direction}");
            assert_eq!(drop_split(direction).is_some(), direction < 8, "direction {direction}");
        }
    }

    // ── Vectors shared with the frontend ───────────────────────────────────

    const VECTORS: &str = "../../frontend/layout/tests/fixtures/drop-split-vectors.json";
    const ACTION: &str = "a0000001-0000-4000-8000-00000000abcd";

    fn leaf(id: &str) -> LayoutNode {
        LayoutNode {
            id: id.into(),
            flex_direction: FlexDirection::Row,
            size: 10.0,
            data: Some(LayoutNodeData { block_id: format!("b-{id}"), ..Default::default() }),
            ..Default::default()
        }
    }

    fn branch(id: &str, dir: FlexDirection, children: Vec<LayoutNode>) -> LayoutNode {
        LayoutNode { id: id.into(), flex_direction: dir, size: 10.0, children, ..Default::default() }
    }

    /// The hovered pane is `t` in each.
    fn trees() -> Vec<(&'static str, LayoutNode)> {
        vec![
            ("a lone pane", leaf("t")),
            ("a pane in a row", branch("r", FlexDirection::Row, vec![leaf("a"), leaf("t"), leaf("c")])),
            ("a pane in a column", branch("r", FlexDirection::Column, vec![leaf("a"), leaf("t")])),
        ]
    }

    /// The intent `place_block` applies for `split` (crates/srv/src/server/service/layout_intents.rs).
    fn intent_of(split: DropSplit) -> LayoutIntent {
        let (target_node_id, new_node) = ("t".to_string(), leaf("n"));
        let (position, size_fraction, focused) = (split.position, Some(split.size_fraction), true);
        if split.horizontal {
            LayoutIntent::SplitHorizontal { target_node_id, new_node, position, size_fraction, focused }
        } else {
            LayoutIntent::SplitVertical { target_node_id, new_node, position, size_fraction, focused }
        }
    }

    fn vectors_json() -> serde_json::Value {
        let mut cases = Vec::new();
        for (name, tree) in trees() {
            for split in drop_splits() {
                let intent = intent_of(*split);
                let mut root = Some(tree.clone());
                apply_intent(&mut root, intent.clone(), &mut NodeIds::new(ACTION)).expect("srv splits the pane");
                cases.push(serde_json::json!({
                    "name": name,
                    "direction": split.direction,
                    "actionId": ACTION,
                    "initial": tree,
                    "intent": intent,
                    "final": root,
                }));
            }
        }
        serde_json::json!({
            "about": "Generated by crates/srv-core/src/backend/layout/drop_split.rs (srv's tree for every split of frontend/layout/lib/drop-splits.json). Regenerate with UPDATE_DROP_SPLIT_VECTORS=1 cargo test -p agentmux-srv-core drop_split_vectors.",
            "cases": cases,
        })
    }

    /// srv's trees for the list are the committed ones; the frontend replays
    /// the same file through its own reducer.
    #[test]
    fn drop_split_vectors_match_the_committed_file() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(VECTORS);
        let generated = vectors_json();
        if std::env::var_os("UPDATE_DROP_SPLIT_VECTORS").is_some() {
            // One case per line: a reviewable diff.
            let lines: Vec<String> = generated["cases"].as_array().unwrap().iter().map(|v| v.to_string()).collect();
            let text = format!("{{\"about\":{},\n\"cases\":[\n{}\n]}}\n", generated["about"], lines.join(",\n"));
            std::fs::write(&path, text).unwrap();
        }
        let committed: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("{}: {e}; generate it with UPDATE_DROP_SPLIT_VECTORS=1", path.display())),
        )
        .unwrap();
        assert_eq!(committed["about"], generated["about"], "the file's first line");
        let (committed, generated) = (committed["cases"].as_array().unwrap(), generated["cases"].as_array().unwrap());
        assert_eq!(committed.len(), generated.len(), "the number of cases");
        for (was, now) in committed.iter().zip(generated) {
            assert!(
                was == now,
                "{} is stale: regenerate it with UPDATE_DROP_SPLIT_VECTORS=1 cargo test -p agentmux-srv-core drop_split_vectors\n the file has: {was}\n srv makes:    {now}",
                path.display()
            );
        }
    }
}
