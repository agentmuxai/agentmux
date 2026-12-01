// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Pinned panes at boot (`docs/specs/SPEC_PIN_PANE_TO_WINDOW_2026_11_23.md` §6 l, y): the workspace's pin list is
//! made to agree with what was loaded, so no pin names a block that is gone and no block on the shelf is
//! left without a pin (a pane nobody can see).

use agentmux_common::pin::{clamp_size, next_order, DEFAULT_PIN_SIZE};
use agentmux_common::{PinEdge, PinRecord};

use crate::backend::obj::{Tab, Workspace};
use crate::backend::storage::store::Store;
use crate::state::State;

/// The pin shelf and pin list a loaded workspace starts with: the shelf only when its tab row loaded (a missing
/// shelf drops the pins), the pins as stored (`reconcile` checks them against the blocks once those are loaded).
pub(super) fn shelf_and_pins(ws: &Workspace, tabs: &[Tab]) -> (Option<String>, Vec<PinRecord>) {
    if !ws.pinshelftabid.is_empty() && tabs.iter().any(|t| t.oid == ws.pinshelftabid) {
        (Some(ws.pinshelftabid.clone()), ws.pins.clone())
    } else {
        (None, Vec::new())
    }
}

/// Make each workspace's pins agree with its shelf's blocks: a pin whose block is not on the shelf goes, and a shelf
/// block with no pin is pinned again on the left edge (it is never lost). Stores each changed list. When the blocks
/// could not be read the tabs' block lists are empty, so every pin would look orphaned: nothing is changed then.
pub(super) fn reconcile(state: &mut State, mstore: &Store, blocks_loaded: bool) {
    if !blocks_loaded {
        tracing::warn!(target: "srv-persist", "[srv-persist] bootstrap: blocks could not be read; the pins are left as stored");
        return;
    }
    let ids: Vec<String> = state.workspaces.keys().cloned().collect();
    for id in ids {
        let Some(shelf) = state.workspaces[&id].pin_shelf_tab_id.clone() else { continue };
        let on_shelf: Vec<String> = state.tabs.get(&shelf).map(|t| t.block_ids.clone()).unwrap_or_default();
        let record = state.workspaces.get_mut(&id).expect("listed above");
        let before = record.pins.clone();
        record.pins.retain(|p| on_shelf.contains(&p.block_id));
        for block_id in &on_shelf {
            if !record.pins.iter().any(|p| &p.block_id == block_id) {
                tracing::warn!(target: "srv-persist", workspace = %id, block = %block_id, "[srv-persist] bootstrap: a block on the pin shelf had no pin; pinning it again");
                let order = next_order(&record.pins, PinEdge::Left);
                record.pins.push(PinRecord { block_id: block_id.clone(), edge: PinEdge::Left, size: clamp_size(DEFAULT_PIN_SIZE), order });
            }
        }
        if record.pins == before {
            continue;
        }
        let pins = record.pins.clone();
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

    fn pin(id: &str) -> PinRecord {
        PinRecord { block_id: id.into(), edge: PinEdge::Top, size: 0.2, order: 0 }
    }

    fn state_with_shelf(blocks_on_shelf: &[&str], pins: Vec<PinRecord>) -> (State, Store) {
        let store = Store::open_in_memory().unwrap();
        let mut ws = Workspace { oid: "w".into(), pinshelftabid: "shelf".into(), pins: pins.clone(), ..Default::default() };
        store.insert(&mut ws).unwrap();
        let mut state = State::default();
        let mut record = WorkspaceRecord::new("w".into(), String::new());
        record.pin_shelf_tab_id = Some("shelf".into());
        record.pins = pins;
        state.workspaces.insert("w".into(), record);
        state.tabs.insert(
            "shelf".into(),
            TabRecord {
                tab_id: "shelf".into(),
                workspace_id: "w".into(),
                block_ids: blocks_on_shelf.iter().map(|b| b.to_string()).collect(),
                ..Default::default()
            },
        );
        for b in blocks_on_shelf {
            state.blocks.insert(b.to_string(), BlockRecord { block_id: b.to_string(), tab_id: "shelf".into() });
        }
        (state, store)
    }

    #[test]
    fn a_pin_whose_block_is_gone_is_dropped() {
        let (mut state, store) = state_with_shelf(&["a"], vec![pin("a"), pin("gone")]);
        reconcile(&mut state, &store, true);
        assert_eq!(state.workspaces["w"].pins, vec![pin("a")]);
        assert_eq!(store.get::<Workspace>("w").unwrap().unwrap().pins, vec![pin("a")], "the stored list is corrected too");
    }

    #[test]
    fn nothing_is_dropped_when_the_blocks_could_not_be_read() {
        // With the block rows unreadable the shelf's block list is empty, which must not read as "every block is gone".
        let (mut state, store) = state_with_shelf(&[], vec![pin("a"), pin("b")]);
        reconcile(&mut state, &store, false);
        assert_eq!(state.workspaces["w"].pins, vec![pin("a"), pin("b")]);
        assert_eq!(store.get::<Workspace>("w").unwrap().unwrap().pins, vec![pin("a"), pin("b")], "the stored list is untouched too");
    }

    #[test]
    fn a_shelf_block_with_no_pin_is_pinned_again() {
        let (mut state, store) = state_with_shelf(&["a", "b"], vec![pin("a")]);
        reconcile(&mut state, &store, true);
        let pins = &state.workspaces["w"].pins;
        assert_eq!(pins.len(), 2);
        assert_eq!((pins[1].block_id.as_str(), pins[1].edge), ("b", PinEdge::Left));
    }

    #[test]
    fn a_missing_shelf_drops_the_pins() {
        let ws = Workspace { oid: "w".into(), pinshelftabid: "shelf".into(), pins: vec![pin("a")], ..Default::default() };
        assert_eq!(shelf_and_pins(&ws, &[]), (None, Vec::new()));
        let shelf = Tab { oid: "shelf".into(), ..Default::default() };
        assert_eq!(shelf_and_pins(&ws, &[shelf]), (Some("shelf".to_string()), vec![pin("a")]));
    }
}
