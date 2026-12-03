// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::server::tests::{dispatch_apply, test_state};
use agentmux_common::SplitPosition;

async fn new_block(state: &AppState, tab: &str) -> String {
    dispatch_apply(state, Command::CreateBlock { tab_id: tab.into(), meta: serde_json::Value::Null })
        .await
        .iter()
        .find_map(|e| match e {
            Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
            _ => None,
        })
        .unwrap()
}

/// A workspace with tabs 1 to 4. Tab 1 holds two panes side by side, `[a | b]`; the others hold one pane each.
/// Returns (workspace, tabs, [a, b, tab 2's pane, tab 3's, tab 4's]).
async fn seeded(state: &AppState) -> (String, Vec<String>, Vec<String>) {
    let ws = dispatch_apply(state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let (mut tabs, mut blocks) = (Vec::new(), Vec::new());
    for n in 1..=4 {
        let tab = dispatch_apply(state, Command::CreateTab { workspace_id: ws.clone(), name: format!("Tab {n}") })
            .await
            .iter()
            .find_map(|e| match e {
                Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
                _ => None,
            })
            .unwrap();
        let block = new_block(state, &tab).await;
        super::super::layout_helpers::setup_torn_off_block_layout(state, &tab, &block).await.unwrap();
        blocks.push(block.clone());
        if n == 1 {
            let b = new_block(state, &tab).await;
            let beside = Placement::Split { target_block_id: block, horizontal: true, position: SplitPosition::After, size_fraction: None, focused: false };
            super::super::layout_intents::place_block(state, &tab, &b, beside).await.unwrap();
            blocks.push(b);
        }
        tabs.push(tab);
    }
    (ws, tabs, blocks)
}

async fn leaf_blocks(state: &AppState, tab: &str) -> Vec<String> {
    let s = state.srv_state.lock().await;
    let mut out = Vec::new();
    if let Some(root) = s.tabs[tab].rootnode.as_ref() {
        collect(root, &mut out);
    }
    out
}

fn collect(node: &agentmux_common::LayoutNode, out: &mut Vec<String>) {
    if let Some(d) = &node.data {
        out.push(d.block_id.clone());
    }
    node.children.iter().for_each(|c| collect(c, out));
}

/// Every tab's layout tree and block list, and every block's tab: what a pin must not change.
async fn everything(state: &AppState, tabs: &[String]) -> String {
    let s = state.srv_state.lock().await;
    let trees: Vec<_> = tabs.iter().map(|t| (s.tabs[t].rootnode.clone(), s.tabs[t].block_ids.clone())).collect();
    let mut homes: Vec<_> = s.blocks.values().map(|b| (b.block_id.clone(), b.tab_id.clone())).collect();
    homes.sort();
    format!("{trees:?} {homes:?}")
}

/// The rule: pinning a pane, and unpinning it in its own tab, change no layout, no tab and no block.
#[tokio::test]
async fn pinning_and_unpinning_in_its_own_tab_change_nothing() {
    let state = test_state();
    let (ws, tabs, blocks) = seeded(&state).await;
    let before = everything(&state, &tabs).await;

    pin_block(&state, &ws, &blocks[0]).await.unwrap();
    assert_eq!(everything(&state, &tabs).await, before, "a pin moves nothing");
    assert_eq!(state.mstore.get::<Workspace>(&ws).unwrap().unwrap().tabids, tabs, "and makes no tab");
    assert_eq!(state.mstore.get::<Workspace>(&ws).unwrap().unwrap().pins.len(), 1, "the pin is stored");

    unpin_block(&state, &ws, &blocks[0], &tabs[0]).await.unwrap();
    assert_eq!(everything(&state, &tabs).await, before, "nor does an unpin in the pane's own tab");
    assert!(state.srv_state.lock().await.workspaces[&ws].pins.is_empty());

    // With no tab named, the pane stays where it is too.
    pin_block(&state, &ws, &blocks[1]).await.unwrap();
    unpin_block(&state, &ws, &blocks[1], "").await.unwrap();
    assert_eq!(everything(&state, &tabs).await, before);
}

/// A move that fails after the first block has moved leaves nothing changed: no block, tab or layout.
#[tokio::test]
async fn a_pane_move_that_fails_halfway_puts_everything_back() {
    let state = test_state();
    let (_ws, tabs, blocks) = seeded(&state).await;
    let before = everything(&state, &tabs).await;
    // `a` moves, then the second member (a block that exists nowhere) cannot.
    let stack = vec![blocks[0].clone(), "no-such-block".to_string()];
    let failed = move_pane(&state, (&tabs[0], &tabs[3]), (&stack, &blocks[0]), None).await;
    assert!(failed.is_err(), "the second block cannot move");
    assert_eq!(everything(&state, &tabs).await, before, "the first is back where it was, in the list and in the layout");
    assert_eq!(state.mstore.get::<Block>(&blocks[0]).unwrap().unwrap().parentoref, format!("tab:{}", tabs[0]), "and in the store");
}

/// The same when it is a later step that fails, after the blocks are out of one layout: both layouts come back.
#[tokio::test]
async fn a_pane_move_that_fails_after_the_layouts_changed_puts_them_back() {
    let state = test_state();
    let (_ws, tabs, blocks) = seeded(&state).await;
    let before = everything(&state, &tabs).await;
    // The edge step is the last: a thickness that is no number is refused after the pane has left one layout and
    // been placed in the other.
    let stack = vec![blocks[0].clone()];
    let failed = move_pane(&state, (&tabs[0], &tabs[3]), (&stack, &blocks[0]), Some((agentmux_common::LayoutEdge::Left, f64::NAN))).await;
    assert!(failed.is_err(), "an edge band with no thickness is refused");
    assert_eq!(everything(&state, &tabs).await, before, "both layouts and every block are as they were");
}

/// Placed alone in an empty tab, a pinned pane's pin is settled away; putting the move back brings the pane to its own
/// tab and the pin with it. (A move that fails after the pane is placed is put back by the same `put_pane_back`; the
/// state it undoes is made here by a move that goes through, since no later step can be made to fail on an empty tab.)
#[tokio::test]
async fn putting_back_a_move_into_an_empty_tab_pins_the_pane_again() {
    let state = test_state();
    let (ws, tabs, blocks) = seeded(&state).await;
    let empty = dispatch_apply(&state, Command::CreateTab { workspace_id: ws.clone(), name: "Empty".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    pin_block(&state, &ws, &blocks[0]).await.unwrap();
    let mut all = tabs.clone();
    all.push(empty.clone());
    let before = everything(&state, &all).await;
    let pins_before = state.srv_state.lock().await.workspaces[&ws].pins.clone();
    let undo = Undo {
        moved: vec![(blocks[0].clone(), 0)],
        layouts: [tabs[0].as_str(), empty.as_str()].iter().filter_map(|t| layout_row(&state, t)).collect(),
        layouts_touched: true,
        pins: Some((ws.clone(), pins_before)),
    };

    let stack = vec![blocks[0].clone()];
    move_pane(&state, (&tabs[0], &empty), (&stack, &blocks[0]), None).await.unwrap();
    assert!(state.srv_state.lock().await.workspaces[&ws].pins.is_empty(), "alone in the empty tab, its pin was settled away");

    put_pane_back(&state, (&tabs[0], &empty), undo).await;
    assert_eq!(everything(&state, &all).await, before, "the pane and both layouts are as they were");
    let pins = state.srv_state.lock().await.workspaces[&ws].pins.clone();
    assert_eq!(pins.iter().map(|p| p.block_id.clone()).collect::<Vec<_>>(), vec![blocks[0].clone()], "and it is pinned again");
}

/// The example: pin on Tab 1, unpin on Tab 4. The pane is in Tab 4's tree and in no other tab, and Tab 1 keeps its
/// other pane.
#[tokio::test]
async fn pin_on_tab_one_and_unpin_on_tab_four_moves_the_pane() {
    let state = test_state();
    let (ws, tabs, blocks) = seeded(&state).await;
    pin_block(&state, &ws, &blocks[0]).await.unwrap();
    unpin_block(&state, &ws, &blocks[0], &tabs[3]).await.unwrap();

    assert_eq!(leaf_blocks(&state, &tabs[3]).await, vec![blocks[0].clone(), blocks[4].clone()], "on the left of Tab 4, where it was in Tab 1");
    assert_eq!(leaf_blocks(&state, &tabs[0]).await, vec![blocks[1].clone()], "Tab 1 keeps its other pane");
    assert_eq!(state.mstore.get::<Workspace>(&ws).unwrap().unwrap().tabids, tabs, "no tab was closed");
    let s = state.srv_state.lock().await;
    assert_eq!(s.blocks[&blocks[0]].tab_id, tabs[3]);
    assert!(s.workspaces[&ws].pins.is_empty());
    assert_eq!(state.mstore.get::<Block>(&blocks[0]).unwrap().unwrap().parentoref, format!("tab:{}", tabs[3]));
}

/// Unpinned into another tab, a pane goes to the edge it was on, not to the first free slot.
#[tokio::test]
async fn a_pane_unpinned_into_another_tab_keeps_its_edge() {
    let state = test_state();
    let (ws, tabs, blocks) = seeded(&state).await;
    // b is the right half of Tab 1.
    pin_block(&state, &ws, &blocks[1]).await.unwrap();
    unpin_block(&state, &ws, &blocks[1], &tabs[1]).await.unwrap();
    assert_eq!(leaf_blocks(&state, &tabs[1]).await, vec![blocks[2].clone(), blocks[1].clone()], "on the right, after the pane that was there");
}

/// A pane with a second pane tab is pinned whole, whichever of its tabs names it, and moves whole.
#[tokio::test]
async fn a_pane_with_several_tabs_pins_and_unpins_whole() {
    let state = test_state();
    let (ws, tabs, blocks) = seeded(&state).await;
    let second = new_block(&state, &tabs[0]).await;
    super::super::tear_off::redock_as_tab(&state, &tabs[0], &second, &blocks[0], true).await.unwrap();

    pin_block(&state, &ws, &second).await.unwrap();
    {
        let s = state.srv_state.lock().await;
        assert_eq!(s.workspaces[&ws].pins.len(), 1, "one pin for the pane");
        assert_eq!(pin_holding(&s, &ws, &blocks[0]).map(|p| p.block_id), Some(second.clone()), "its other tab finds the pane's pin");
        assert!(pane_rect(&s, &blocks[0]).is_some_and(|r| r.left == 0.0 && r.height == 1.0), "the left column of Tab 1");
    }
    assert_eq!(pin_block(&state, &ws, &blocks[0]).await.unwrap_err(), "that pane is already pinned");

    // Unpinned by the tab that has no pin of its own, into another tab: both tabs go, the same one showing.
    unpin_block(&state, &ws, &blocks[0], &tabs[3]).await.unwrap();
    let (moved, shown) = stack_in(&state, &tabs[3], &second).await;
    assert_eq!((moved.len(), shown.as_str()), (2, second.as_str()));
    assert_eq!(leaf_blocks(&state, &tabs[0]).await, vec![blocks[1].clone()], "no tab of it is left behind");
    let s = state.srv_state.lock().await;
    assert!(s.workspaces[&ws].pins.is_empty());
    assert!(moved.iter().all(|b| s.blocks[b].tab_id == tabs[3]));
}

#[tokio::test]
async fn what_cannot_be_pinned() {
    let state = test_state();
    let (ws, tabs, blocks) = seeded(&state).await;
    let before = everything(&state, &tabs).await;

    let lone = pin_block(&state, &ws, &blocks[2]).await.unwrap_err();
    assert!(lone.contains("only pane"), "{lone}");

    pin_block(&state, &ws, &blocks[0]).await.unwrap();
    let second = pin_block(&state, &ws, &blocks[1]).await.unwrap_err();
    assert!(second.contains(agentmux_common::pin::REFUSE_FULL), "{second}");
    assert_eq!(state.srv_state.lock().await.workspaces[&ws].pins.len(), 1);
    assert_eq!(everything(&state, &tabs).await, before, "a refusal changes nothing");

    unpin_block(&state, &ws, &blocks[0], "").await.unwrap();
    mark_floating_window(&state, &ws).await;
    let floating = pin_block(&state, &ws, &blocks[0]).await.unwrap_err();
    assert!(floating.contains("floating"), "{floating}");
}

#[tokio::test]
async fn unpinning_needs_a_pin_and_a_tab_of_the_window() {
    let state = test_state();
    let (ws, tabs, blocks) = seeded(&state).await;
    assert!(unpin_block(&state, &ws, &blocks[0], &tabs[1]).await.unwrap_err().contains("not pinned"));
    pin_block(&state, &ws, &blocks[0]).await.unwrap();
    let before = everything(&state, &tabs).await;
    assert!(unpin_block(&state, &ws, &blocks[0], "no-such-tab").await.unwrap_err().contains("not a tab of this window"));
    assert_eq!(everything(&state, &tabs).await, before);
    assert_eq!(state.srv_state.lock().await.workspaces[&ws].pins.len(), 1, "it stays pinned");
}

/// The pinned pane's neighbour closes: the pane is the only pane of its tab now, and is unpinned (in the store too).
#[tokio::test]
async fn a_pinned_pane_left_alone_in_its_tab_is_unpinned() {
    let state = test_state();
    let (ws, tabs, blocks) = seeded(&state).await;
    pin_block(&state, &ws, &blocks[0]).await.unwrap();
    super::super::layout_intents::remove_block_from_layout(&state, &tabs[0], &blocks[1]).await.unwrap();
    assert_eq!(leaf_blocks(&state, &tabs[0]).await, vec![blocks[0].clone()]);
    assert!(state.srv_state.lock().await.workspaces[&ws].pins.is_empty());
    assert!(state.mstore.get::<Workspace>(&ws).unwrap().unwrap().pins.is_empty(), "in the store too");
}

/// Closing a pinned pane closes its pin, and the window can pin another.
#[tokio::test]
async fn closing_the_pinned_pane_frees_the_pin() {
    let state = test_state();
    let (ws, tabs, blocks) = seeded(&state).await;
    pin_block(&state, &ws, &blocks[0]).await.unwrap();
    dispatch_apply(&state, Command::DeleteBlock { tab_id: tabs[0].clone(), block_id: blocks[0].clone() }).await;
    assert!(state.srv_state.lock().await.workspaces[&ws].pins.is_empty());
    assert!(state.mstore.get::<Workspace>(&ws).unwrap().unwrap().pins.is_empty(), "in the store too");
}
