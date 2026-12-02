// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Persisting pinned panes (`Command::PinBlock`, `UnpinBlock`): the workspace row's `pins` list. A pin moves no
//! block and no tab, so the list is all there is to store.

use agentmux_common::ipc::Event;

use crate::backend::obj::Workspace;
use crate::backend::storage::store::Store;

/// Apply a pin event (`PinsChanged`); any other event is a no-op.
pub(super) fn apply(mstore: &Store, event: &Event) -> Result<(), Box<dyn std::error::Error>> {
    let Event::PinsChanged { workspace_id, pins, .. } = event else { return Ok(()) };
    mstore.with_tx(|tx| {
        if let Some(mut ws) = tx.get::<Workspace>(workspace_id)? {
            if ws.pins != *pins {
                ws.pins = pins.clone();
                tx.update(&mut ws)?;
            }
        }
        Ok(())
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::obj::{Block, Tab};
    use agentmux_common::PinRecord;

    fn changed(pins: Vec<PinRecord>) -> Event {
        Event::PinsChanged { workspace_id: "w".into(), pins, version: 1 }
    }

    fn seeded() -> Store {
        let store = Store::open_in_memory().unwrap();
        let mut ws = Workspace { oid: "w".into(), tabids: vec!["t1".into()], ..Default::default() };
        store.insert(&mut ws).unwrap();
        let mut t = Tab { oid: "t1".into(), blockids: vec!["a".into()], ..Default::default() };
        store.insert(&mut t).unwrap();
        let mut a = Block { oid: "a".into(), parentoref: "tab:t1".into(), ..Default::default() };
        store.insert(&mut a).unwrap();
        store
    }

    #[test]
    fn a_pin_is_stored_on_the_workspace_and_moves_nothing() {
        let store = seeded();
        let pin = PinRecord { block_id: "a".into(), order: 0 };
        apply(&store, &changed(vec![pin.clone()])).unwrap();
        let ws = store.get::<Workspace>("w").unwrap().unwrap();
        assert_eq!(ws.pins, vec![pin]);
        assert_eq!(ws.tabids, vec!["t1".to_string()], "no tab is made for a pin");
        assert_eq!(store.get::<Tab>("t1").unwrap().unwrap().blockids, vec!["a".to_string()]);
        assert_eq!(store.get::<Block>("a").unwrap().unwrap().parentoref, "tab:t1");

        apply(&store, &changed(Vec::new())).unwrap();
        assert!(store.get::<Workspace>("w").unwrap().unwrap().pins.is_empty());
    }

    #[test]
    fn a_redelivered_change_writes_nothing() {
        let store = seeded();
        let pins = vec![PinRecord { block_id: "a".into(), order: 0 }];
        apply(&store, &changed(pins.clone())).unwrap();
        let version = store.get::<Workspace>("w").unwrap().unwrap().version;
        apply(&store, &changed(pins)).unwrap();
        assert_eq!(store.get::<Workspace>("w").unwrap().unwrap().version, version);
    }

    #[test]
    fn a_workspace_that_is_gone_is_skipped() {
        let store = seeded();
        let gone = Event::PinsChanged { workspace_id: "gone".into(), pins: Vec::new(), version: 1 };
        apply(&store, &gone).unwrap();
    }
}
