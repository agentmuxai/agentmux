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
            let beside = super::super::layout_intents::Placement::Split { target_block_id: block, horizontal: true, position: SplitPosition::After, size_fraction: None, focused: false };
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

/// The rule: pinning a pane, and unpinning it, change no layout, no tab and no block.
#[tokio::test]
async fn pinning_and_unpinning_change_nothing() {
    let state = test_state();
    let (ws, tabs, blocks) = seeded(&state).await;
    let before = everything(&state, &tabs).await;

    pin_block(&state, &ws, &blocks[0]).await.unwrap();
    assert_eq!(everything(&state, &tabs).await, before, "a pin moves nothing");
    assert_eq!(state.mstore.get::<Workspace>(&ws).unwrap().unwrap().tabids, tabs, "and makes no tab");
    assert_eq!(state.mstore.get::<Workspace>(&ws).unwrap().unwrap().pins.len(), 1, "the pin is stored");

    unpin_block(&state, &ws, &blocks[0]).await.unwrap();
    assert_eq!(everything(&state, &tabs).await, before, "nor does an unpin");
    assert!(state.srv_state.lock().await.workspaces[&ws].pins.is_empty());
    assert!(state.mstore.get::<Workspace>(&ws).unwrap().unwrap().pins.is_empty(), "in the store too");
}

/// The example: pin on Tab 1, show Tab 4, unpin there. The pane is still in Tab 1's tree and in no other tab, at the
/// place it had, and Tab 4 is as it was.
#[tokio::test]
async fn pin_on_tab_one_and_unpin_on_tab_four_leaves_the_pane_in_tab_one() {
    let state = test_state();
    let (ws, tabs, blocks) = seeded(&state).await;
    pin_block(&state, &ws, &blocks[0]).await.unwrap();
    state.srv_state.lock().await.workspaces.get_mut(&ws).unwrap().active_tab_id = Some(tabs[3].clone());
    let before = everything(&state, &tabs).await;
    unpin_block(&state, &ws, &blocks[0]).await.unwrap();

    assert_eq!(everything(&state, &tabs).await, before, "no tab, layout or block changed");
    assert_eq!(leaf_blocks(&state, &tabs[0]).await, vec![blocks[0].clone(), blocks[1].clone()], "Tab 1 still has both, in their places");
    assert_eq!(leaf_blocks(&state, &tabs[3]).await, vec![blocks[4].clone()], "Tab 4 did not take it");
    assert_eq!(state.mstore.get::<Workspace>(&ws).unwrap().unwrap().tabids, tabs, "no tab was closed");
    let s = state.srv_state.lock().await;
    assert_eq!(s.blocks[&blocks[0]].tab_id, tabs[0]);
    assert!(s.workspaces[&ws].pins.is_empty());
    assert_eq!(state.mstore.get::<Block>(&blocks[0]).unwrap().unwrap().parentoref, format!("tab:{}", tabs[0]), "and in the store");
}

/// A pane moved to another edge and resized while it is pinned is unpinned exactly where it was left in its own tab.
#[tokio::test]
async fn a_pane_moved_and_resized_while_pinned_is_unpinned_where_it_now_is() {
    let state = test_state();
    let (ws, tabs, blocks) = seeded(&state).await;
    pin_block(&state, &ws, &blocks[0]).await.unwrap();
    // a, the left half of Tab 1, goes to the right edge at a third of the tab.
    super::super::layout_intents::move_block_to_edge(&state, &tabs[0], &blocks[0], (agentmux_common::LayoutEdge::Right, Some(0.33))).await.unwrap();
    let moved = leaf_blocks(&state, &tabs[0]).await;
    assert_eq!(moved, vec![blocks[1].clone(), blocks[0].clone()], "now the right pane");
    let rect = pane_rect(&*state.srv_state.lock().await, &blocks[0]).unwrap();
    assert!(rect.left > 0.6 && rect.width < 0.4, "{}", format!("{rect:?}"));
    state.srv_state.lock().await.workspaces.get_mut(&ws).unwrap().active_tab_id = Some(tabs[2].clone());
    let before = everything(&state, &tabs).await;

    unpin_block(&state, &ws, &blocks[0]).await.unwrap();
    assert_eq!(everything(&state, &tabs).await, before, "the unpin changed nothing");
    assert_eq!(leaf_blocks(&state, &tabs[0]).await, moved, "the pane is where it was left");
    assert_eq!(leaf_blocks(&state, &tabs[2]).await, vec![blocks[3].clone()], "the tab that was showing did not take it");
    let s = state.srv_state.lock().await;
    assert_eq!(s.blocks[&blocks[0]].tab_id, tabs[0]);
    let after = pane_rect(&s, &blocks[0]).unwrap();
    assert_eq!((after.left, after.width), (rect.left, rect.width), "at the place and size it had");
}

/// A pane with a second pane tab is pinned whole, whichever of its tabs names it, and unpinned whole, from any tab.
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

    // Unpinned by the tab that has no pin of its own, with another tab showing: the pin goes and both tabs stay in Tab 1.
    state.srv_state.lock().await.workspaces.get_mut(&ws).unwrap().active_tab_id = Some(tabs[3].clone());
    let before = everything(&state, &tabs).await;
    unpin_block(&state, &ws, &blocks[0]).await.unwrap();
    assert_eq!(everything(&state, &tabs).await, before);
    let s = state.srv_state.lock().await;
    assert!(s.workspaces[&ws].pins.is_empty());
    assert!([&blocks[0], &second].iter().all(|b| s.blocks[*b].tab_id == tabs[0]), "no tab of it left Tab 1");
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

    unpin_block(&state, &ws, &blocks[0]).await.unwrap();
    mark_floating_window(&state, &ws).await;
    let floating = pin_block(&state, &ws, &blocks[0]).await.unwrap_err();
    assert!(floating.contains("floating"), "{floating}");
}

#[tokio::test]
async fn unpinning_needs_a_pin() {
    let state = test_state();
    let (ws, tabs, blocks) = seeded(&state).await;
    assert!(unpin_block(&state, &ws, &blocks[0]).await.unwrap_err().contains("not pinned"));
    pin_block(&state, &ws, &blocks[0]).await.unwrap();
    let before = everything(&state, &tabs).await;
    assert!(unpin_block(&state, &ws, &blocks[2]).await.unwrap_err().contains("not pinned"), "a pane that is not the pinned one");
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
