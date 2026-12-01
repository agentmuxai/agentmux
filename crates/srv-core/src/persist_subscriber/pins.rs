// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Persisting pinned panes (`Command::PinBlock`, `UnpinBlock`, `SetPin`): the workspace's `pins` list and
//! `pinshelftabid`, the shelf tab (a tab row that is in no `tabids`), and the block's move to or from it.

use agentmux_common::ipc::Event;
use agentmux_common::PinRecord;

use crate::backend::obj::{LayoutState as PersistedLayoutState, Tab, Workspace};
use crate::backend::storage::store::Store;

/// The workspace row's pin list, and the shelf its pins point at.
fn store_pins(mstore: &Store, workspace_id: &str, shelf_tab_id: Option<&str>, pins: &[PinRecord]) -> Result<(), Box<dyn std::error::Error>> {
    mstore.with_tx(|tx| {
        if let Some(mut ws) = tx.get::<Workspace>(workspace_id)? {
            let shelf = shelf_tab_id.map_or(ws.pinshelftabid.clone(), str::to_string);
            if ws.pins != pins || ws.pinshelftabid != shelf {
                ws.pins = pins.to_vec();
                ws.pinshelftabid = shelf;
                tx.update(&mut ws)?;
            }
        }
        Ok(())
    })?;
    Ok(())
}

/// The shelf's tab row and layout row, made when missing. The shelf is in no workspace's `tabids`.
pub(super) fn ensure_shelf(mstore: &Store, shelf_tab_id: &str, shelf_name: &str) -> Result<(), Box<dyn std::error::Error>> {
    mstore.with_tx(|tx| {
        if tx.get::<Tab>(shelf_tab_id)?.is_none() {
            let mut layout = PersistedLayoutState { oid: uuid::Uuid::new_v4().to_string(), rootnode: None, ..Default::default() };
            tx.insert(&mut layout)?;
            let mut tab = Tab { oid: shelf_tab_id.to_string(), name: shelf_name.to_string(), layoutstate: layout.oid.clone(), ..Default::default() };
            tx.insert(&mut tab)?;
        }
        Ok(())
    })?;
    Ok(())
}

/// Apply a pin event (`BlockPinned`, `BlockUnpinned`, `PinsChanged`); any other event is a no-op.
pub(super) fn apply(mstore: &Store, event: &Event) -> Result<(), Box<dyn std::error::Error>> {
    match event {
        Event::BlockPinned { workspace_id, block_id, src_tab_id, shelf_tab_id, shelf_name, pins, members, .. } => {
            apply_block_pinned(mstore, workspace_id, (block_id, members), src_tab_id, shelf_tab_id, shelf_name, pins)
        }
        Event::BlockUnpinned { workspace_id, block_id, shelf_tab_id, dst_tab_id, dst_index, pins, members, .. } => {
            apply_block_unpinned(mstore, workspace_id, (block_id, members), shelf_tab_id, dst_tab_id, *dst_index, pins)
        }
        Event::PinsChanged { workspace_id, pins, .. } => store_pins(mstore, workspace_id, None, pins),
        _ => Ok(()),
    }
}

/// A pane was pinned: the shelf tab is made when this was the first pin (a tab row and its layout row, linked from the
/// workspace's `pinshelftabid`, never its `tabids`), then the block moves and the list is stored.
fn apply_block_pinned(
    mstore: &Store,
    workspace_id: &str,
    (block_id, members): (&str, &[String]),
    src_tab_id: &str,
    shelf_tab_id: &str,
    shelf_name: &str,
    pins: &[PinRecord],
) -> Result<(), Box<dyn std::error::Error>> {
    ensure_shelf(mstore, shelf_tab_id, shelf_name)?;
    store_pins(mstore, workspace_id, Some(shelf_tab_id), pins)?;
    for id in std::iter::once(block_id).chain(members.iter().map(String::as_str)) {
        super::apply_block_moved(mstore, id, src_tab_id, shelf_tab_id, u32::MAX)?;
    }
    Ok(())
}

/// A pane was unpinned: the block moves into the tab and the list is stored.
fn apply_block_unpinned(
    mstore: &Store,
    workspace_id: &str,
    (block_id, members): (&str, &[String]),
    shelf_tab_id: &str,
    dst_tab_id: &str,
    dst_index: u32,
    pins: &[PinRecord],
) -> Result<(), Box<dyn std::error::Error>> {
    for (i, id) in std::iter::once(block_id).chain(members.iter().map(String::as_str)).enumerate() {
        super::apply_block_moved(mstore, id, shelf_tab_id, dst_tab_id, dst_index.saturating_add(i as u32).min(u32::MAX))?;
    }
    store_pins(mstore, workspace_id, None, pins)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::obj::Block;
    use agentmux_common::{PinEdge, PinRecord};

    fn pin(id: &str) -> PinRecord {
        PinRecord { block_id: id.into(), edge: PinEdge::Left, size: 0.3, order: 0 }
    }

    fn seeded() -> Store {
        let store = Store::open_in_memory().unwrap();
        let mut ws = Workspace { oid: "w".into(), tabids: vec!["t1".into(), "t2".into()], ..Default::default() };
        store.insert(&mut ws).unwrap();
        for (tab, blocks) in [("t1", vec!["a".to_string()]), ("t2", vec![])] {
            let mut t = Tab { oid: tab.into(), blockids: blocks, ..Default::default() };
            store.insert(&mut t).unwrap();
        }
        let mut a = Block { oid: "a".into(), parentoref: "tab:t1".into(), ..Default::default() };
        store.insert(&mut a).unwrap();
        store
    }

    #[test]
    fn pinning_makes_the_shelf_outside_the_strip_and_moves_the_block() {
        let store = seeded();
        apply_block_pinned(&store, "w", ("a", &[]), "t1", "shelf", "Pinned panes", &[pin("a")]).unwrap();
        let ws = store.get::<Workspace>("w").unwrap().unwrap();
        assert_eq!(ws.pinshelftabid, "shelf");
        assert_eq!(ws.pins, vec![pin("a")]);
        assert_eq!(ws.tabids, vec!["t1".to_string(), "t2".to_string()], "the shelf is never in tabids");
        assert_eq!(store.get::<Tab>("shelf").unwrap().unwrap().blockids, vec!["a".to_string()]);
        assert!(store.get::<Tab>("t1").unwrap().unwrap().blockids.is_empty());
        assert_eq!(store.get::<Block>("a").unwrap().unwrap().parentoref, "tab:shelf");
    }

    #[test]
    fn unpinning_moves_the_block_out_and_clears_the_pin() {
        let store = seeded();
        apply_block_pinned(&store, "w", ("a", &[]), "t1", "shelf", "Pinned panes", &[pin("a")]).unwrap();
        apply_block_unpinned(&store, "w", ("a", &[]), "shelf", "t2", 0, &[]).unwrap();
        let ws = store.get::<Workspace>("w").unwrap().unwrap();
        assert!(ws.pins.is_empty());
        assert_eq!(ws.pinshelftabid, "shelf", "the shelf stays for the next pin");
        assert_eq!(store.get::<Tab>("t2").unwrap().unwrap().blockids, vec!["a".to_string()]);
        assert_eq!(store.get::<Block>("a").unwrap().unwrap().parentoref, "tab:t2");
    }

    #[test]
    fn a_redelivered_pin_changes_nothing() {
        let store = seeded();
        for _ in 0..2 {
            apply_block_pinned(&store, "w", ("a", &[]), "t1", "shelf", "Pinned panes", &[pin("a")]).unwrap();
        }
        assert_eq!(store.get::<Tab>("shelf").unwrap().unwrap().blockids, vec!["a".to_string()]);
        assert_eq!(store.get_all::<Tab>().unwrap().len(), 3);
    }
}
