// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which blocks a tab owns and should be showing: the ones the bootstrap heal gives a pane back to.

use std::collections::HashSet;

use crate::backend::obj::{Block, LayoutState, Tab};
use crate::backend::storage::store::Store;
use crate::state::State;

/// The blocks of `tab_id` that may be given a leaf when they have none. Not one that a queued layout action still
/// names (a change to it is on its way), is parked (out of its tab by design), is a block's own child (an agent's
/// shell), or is listed by another tab too (which tab it belongs to isn't known). None at all when the tab's layout
/// row could not be read: it is then not to be written over.
pub(super) fn may_place(state: &State, mstore: &Store, blocks: &[Block], tab_id: &str) -> HashSet<String> {
    let Some(queued) = queued_blocks(mstore, tab_id) else { return HashSet::new() };
    let Some(tab) = state.tabs.get(tab_id) else { return HashSet::new() };
    tab.block_ids
        .iter()
        .filter(|id| {
            !queued.contains(*id)
                && state.tabs.values().filter(|t| t.block_ids.contains(*id)).count() == 1
                && blocks.iter().any(|b| &b.oid == *id && !super::is_parked(b) && !b.parentoref.starts_with("block:"))
        })
        .cloned()
        .collect()
}

/// The blocks a queued layout action of `tab_id` names that is recent enough to still be applied: a change to them is
/// on its way to a window. `None` when the tab's layout row could not be read.
fn queued_blocks(mstore: &Store, tab_id: &str) -> Option<HashSet<String>> {
    let tab = mstore.get::<Tab>(tab_id).ok()??;
    let layout = mstore.get::<LayoutState>(&tab.layoutstate).ok()??;
    let queue = crate::persist_subscriber::layout_queue::without_stale(layout.pendingbackendactions);
    Some(queue.unwrap_or_default().into_iter().map(|action| action.blockid).collect())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use agentmux_common::{LayoutNode, LayoutNodeData};
    use tokio::sync::Mutex;

    use super::*;
    use crate::backend::layout::find_leaf_containing_block;
    use crate::backend::obj::{LayoutActionData, Workspace};
    use crate::persist::bootstrap_state_from_mstore;

    #[tokio::test]
    async fn a_block_its_tab_owns_and_no_pane_shows_gets_a_pane_unless_a_change_to_it_is_queued() {
        let store = Store::open_in_memory().unwrap();
        for id in ["shown", "lost", "queued"] {
            let mut block = Block { oid: id.into(), parentoref: "tab:t".into(), ..Default::default() };
            store.insert(&mut block).unwrap();
        }
        let leaf = LayoutNode {
            id: "n".into(),
            size: 10.0,
            data: Some(LayoutNodeData { block_id: "shown".into(), ..Default::default() }),
            ..Default::default()
        };
        let waiting = LayoutActionData {
            actiontype: "insert".into(),
            actionid: "q".into(),
            blockid: "queued".into(),
            queuedat: Some(agentmux_common::time::now_ms()),
            ..Default::default()
        };
        let mut layout = LayoutState { oid: "l".into(), rootnode: Some(leaf), pendingbackendactions: Some(vec![waiting]), ..Default::default() };
        store.insert(&mut layout).unwrap();
        let blockids = vec!["shown".to_string(), "lost".to_string(), "queued".to_string()];
        let mut tab = Tab { oid: "t".into(), layoutstate: "l".into(), blockids, ..Default::default() };
        store.insert(&mut tab).unwrap();
        let mut ws: Workspace = serde_json::from_value(serde_json::json!({ "oid": "w", "version": 0, "tabids": ["t"] })).unwrap();
        store.insert(&mut ws).unwrap();

        let state = Arc::new(Mutex::new(State::default()));
        bootstrap_state_from_mstore(&state, &store).await;

        let s = state.lock().await;
        let stored = store.get::<LayoutState>("l").unwrap().unwrap();
        for tree in [s.tabs["t"].rootnode.as_ref().unwrap(), stored.rootnode.as_ref().unwrap()] {
            assert!(find_leaf_containing_block(tree, "shown").is_some());
            assert!(find_leaf_containing_block(tree, "lost").is_some(), "the lost block is on screen again");
            assert!(find_leaf_containing_block(tree, "queued").is_none(), "its own queued change places it");
        }
    }
}
