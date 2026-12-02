// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Pinned panes at boot (`docs/specs/SPEC_PIN_TRANSFORM_FACILITY_2026_12_02.md` §9): each workspace's pin list is
//! made to agree with what was loaded, so no pin names a block that is gone. A workspace stored by the pin band this
//! replaced gets its pinned panes back as an ordinary tab.

use agentmux_common::pin::MAX_PINS;

use crate::backend::obj::{LayoutState, Tab, Workspace};
use crate::backend::storage::store::Store;
use crate::state::State;

/// The pin band kept a window's pinned panes in a hidden shelf tab (`pinshelftabid`, a tab row in no `tabids`). A pin
/// is a flag on a pane of an ordinary tab now, so a stored shelf that still holds panes joins the strip as the
/// workspace's last tab, with its panes and its layout as they were, and an empty one is deleted. Its pins are dropped
/// (the panes are in a tab of their own, where the person can pin one again). Each changed workspace is stored, which
/// drops the `pinshelftabid` it was read with.
pub(super) fn adopt_stored_shelves(workspaces: &mut [Workspace], tabs: &mut Vec<Tab>, mstore: &Store) {
    for ws in workspaces.iter_mut().filter(|w| !w.pinshelftabid.is_empty()) {
        let shelf = std::mem::take(&mut ws.pinshelftabid);
        ws.pins.clear();
        match tabs.iter().position(|t| t.oid == shelf) {
            Some(at) if tabs[at].blockids.is_empty() => {
                let gone = tabs.remove(at);
                if !gone.layoutstate.is_empty() {
                    let _ = mstore.delete::<LayoutState>(&gone.layoutstate);
                }
                let _ = mstore.delete::<Tab>(&gone.oid);
            }
            Some(_) if !ws.tabids.contains(&shelf) => ws.tabids.push(shelf.clone()),
            _ => {}
        }
        tracing::info!(target: "srv-persist", workspace = %ws.oid, shelf = %shelf, "[srv-persist] bootstrap: the stored pin shelf is a tab of the workspace now");
        if let Err(e) = mstore.update(ws) {
            tracing::warn!(target: "srv-persist", workspace = %ws.oid, "[srv-persist] bootstrap: storing the workspace without its pin shelf failed: {}", e);
        }
    }
}

/// Make each workspace's pins agree with its blocks: a pin whose block is not a pane of one of the workspace's tabs
/// goes, and so does any pin past the limit. Stores each changed list. When the blocks could not be read no block is
/// known, so every pin would look orphaned: nothing is changed then.
pub(super) fn reconcile(state: &mut State, mstore: &Store, blocks_loaded: bool) {
    if !blocks_loaded {
        tracing::warn!(target: "srv-persist", "[srv-persist] bootstrap: blocks could not be read; the pins are left as stored");
        return;
    }
    let ids: Vec<String> = state.workspaces.iter().filter(|(_, w)| !w.pins.is_empty()).map(|(id, _)| id.clone()).collect();
    for id in ids {
        let tab_ids = state.workspaces[&id].tab_ids.clone();
        let in_window = |block_id: &str| state.blocks.get(block_id).is_some_and(|b| tab_ids.contains(&b.tab_id));
        let mut pins = state.workspaces[&id].pins.clone();
        pins.retain(|p| in_window(&p.block_id));
        pins.sort_by_key(|p| p.order);
        pins.truncate(MAX_PINS);
        if pins == state.workspaces[&id].pins {
            continue;
        }
        tracing::warn!(target: "srv-persist", workspace = %id, "[srv-persist] bootstrap: dropped pins that name no pane of the workspace");
        state.workspaces.get_mut(&id).expect("listed above").pins = pins.clone();
        if let Ok(Some(mut ws)) = mstore.get::<Workspace>(&id) {
            ws.pins = pins;
            if let Err(e) = mstore.update(&mut ws) {
                tracing::warn!(target: "srv-persist", workspace = %id, "[srv-persist] bootstrap: storing the corrected pins failed: {}", e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{BlockRecord, TabRecord, WorkspaceRecord};
    use agentmux_common::PinRecord;

    fn pin(id: &str, order: u32) -> PinRecord {
        PinRecord { block_id: id.into(), order }
    }

    /// A workspace "w" with tab "t1" holding `blocks`, and the given pins, in the state and in the store.
    fn state_with(blocks: &[&str], pins: Vec<PinRecord>) -> (State, Store) {
        let store = Store::open_in_memory().unwrap();
        let mut ws = Workspace { oid: "w".into(), tabids: vec!["t1".into()], pins: pins.clone(), ..Default::default() };
        store.insert(&mut ws).unwrap();
        let mut state = State::default();
        let mut record = WorkspaceRecord::new("w".into(), String::new());
        record.tab_ids = vec!["t1".into()];
        record.pins = pins;
        state.workspaces.insert("w".into(), record);
        state.tabs.insert(
            "t1".into(),
            TabRecord { tab_id: "t1".into(), workspace_id: "w".into(), block_ids: blocks.iter().map(|b| b.to_string()).collect(), ..Default::default() },
        );
        for b in blocks {
            state.blocks.insert(b.to_string(), BlockRecord { block_id: b.to_string(), tab_id: "t1".into() });
        }
        (state, store)
    }

    #[test]
    fn a_pin_whose_block_is_gone_is_dropped() {
        let (mut state, store) = state_with(&["a"], vec![pin("gone", 0), pin("a", 1)]);
        reconcile(&mut state, &store, true);
        assert_eq!(state.workspaces["w"].pins, vec![pin("a", 1)]);
        assert_eq!(store.get::<Workspace>("w").unwrap().unwrap().pins, vec![pin("a", 1)], "the stored list is corrected too");
    }

    #[test]
    fn a_pin_on_a_block_of_no_tab_of_the_workspace_is_dropped() {
        let (mut state, store) = state_with(&["a"], vec![pin("a", 0)]);
        state.blocks.get_mut("a").unwrap().tab_id = "elsewhere".into();
        reconcile(&mut state, &store, true);
        assert!(state.workspaces["w"].pins.is_empty());
    }

    #[test]
    fn pins_past_the_limit_are_dropped_oldest_kept() {
        let (mut state, store) = state_with(&["a", "b"], vec![pin("b", 1), pin("a", 0)]);
        reconcile(&mut state, &store, true);
        assert_eq!(state.workspaces["w"].pins, vec![pin("a", 0)]);
    }

    #[test]
    fn nothing_is_dropped_when_the_blocks_could_not_be_read() {
        let (mut state, store) = state_with(&[], vec![pin("a", 0)]);
        reconcile(&mut state, &store, false);
        assert_eq!(state.workspaces["w"].pins, vec![pin("a", 0)]);
        assert_eq!(store.get::<Workspace>("w").unwrap().unwrap().pins, vec![pin("a", 0)], "the stored list is untouched too");
    }

    /// A workspace row as the pin band stored it: tab "t1" in the strip, the shelf outside it, one pin.
    fn stored_with_shelf(shelf_blocks: &[&str]) -> (Vec<Workspace>, Vec<Tab>, Store) {
        let store = Store::open_in_memory().unwrap();
        let mut layout = LayoutState { oid: "shelf-layout".into(), ..Default::default() };
        store.insert(&mut layout).unwrap();
        let mut t1 = Tab { oid: "t1".into(), ..Default::default() };
        let mut shelf =
            Tab { oid: "shelf".into(), name: "Pinned panes".into(), layoutstate: "shelf-layout".into(), blockids: shelf_blocks.iter().map(|b| b.to_string()).collect(), ..Default::default() };
        store.insert(&mut t1).unwrap();
        store.insert(&mut shelf).unwrap();
        let row = serde_json::json!({ "oid": "w", "version": 0, "tabids": ["t1"], "pinshelftabid": "shelf", "pins": [{ "blockid": "a", "edge": "left", "size": 0.3, "order": 0 }] });
        let mut ws: Workspace = serde_json::from_value(row).unwrap();
        store.insert(&mut ws).unwrap();
        (vec![ws], vec![t1, shelf], store)
    }

    #[test]
    fn a_stored_shelf_with_panes_becomes_the_last_tab_of_the_strip() {
        let (mut workspaces, mut tabs, store) = stored_with_shelf(&["a"]);
        adopt_stored_shelves(&mut workspaces, &mut tabs, &store);
        assert_eq!(workspaces[0].tabids, vec!["t1".to_string(), "shelf".to_string()]);
        assert!(workspaces[0].pins.is_empty() && workspaces[0].pinshelftabid.is_empty());
        let stored = store.get::<Workspace>("w").unwrap().unwrap();
        assert_eq!(stored.tabids, vec!["t1".to_string(), "shelf".to_string()], "and it is stored that way");
        assert!(stored.pinshelftabid.is_empty() && stored.pins.is_empty());
        assert_eq!(store.get::<Tab>("shelf").unwrap().unwrap().blockids, vec!["a".to_string()], "its panes are untouched");

        // A second boot finds nothing to do.
        let mut again = vec![stored];
        adopt_stored_shelves(&mut again, &mut tabs, &store);
        assert_eq!(again[0].tabids, vec!["t1".to_string(), "shelf".to_string()]);
    }

    #[test]
    fn an_empty_stored_shelf_is_deleted() {
        let (mut workspaces, mut tabs, store) = stored_with_shelf(&[]);
        adopt_stored_shelves(&mut workspaces, &mut tabs, &store);
        assert_eq!(workspaces[0].tabids, vec!["t1".to_string()]);
        assert_eq!(tabs.iter().map(|t| t.oid.as_str()).collect::<Vec<_>>(), vec!["t1"]);
        assert!(store.get::<Tab>("shelf").unwrap().is_none());
        assert!(store.get::<LayoutState>("shelf-layout").unwrap().is_none());
        assert!(store.get::<Workspace>("w").unwrap().unwrap().pinshelftabid.is_empty());
    }
}
