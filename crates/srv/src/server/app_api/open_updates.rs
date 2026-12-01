// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Telling every window what an open made: the new objects as they are in the store now, in one batched frame
//! (`EventBus::broadcast_mux_obj_updates`), so the renderer applies them in a single reactive flush and never
//! paints a block without its tab or a tab without its layout.

use super::*;

/// The update row of one stored object, as it is now.
fn row<T: obj::StoreObj>(oid: &str, value: &T) -> obj::MuxObjUpdate {
    obj::MuxObjUpdate { updatetype: "update".into(), otype: T::get_otype().to_string(), oid: oid.to_string(), obj: Some(obj::mux_obj_to_value(value)) }
}

/// A block that was opened in a tab: the block, the tab, then the tab's layout. What the store does not have is left out.
pub(super) fn broadcast_block_in_tab(state: &AppState, block_id: &str, tab_id: &str) {
    let mstore = &state.mstore;
    let mut updates = Vec::new();
    if let Ok(block) = mstore.must_get::<Block>(block_id) {
        updates.push(row(block_id, &block));
    }
    if let Ok(tab) = mstore.must_get::<Tab>(tab_id) {
        updates.push(row(tab_id, &tab));
        if let Ok(layout) = mstore.must_get::<obj::LayoutState>(&tab.layoutstate) {
            updates.push(row(&tab.layoutstate, &layout));
        }
    }
    state.event_bus.broadcast_mux_obj_updates(&updates);
}

/// A block that was opened floating, in a workspace and tab of its own: the workspace, the tab's layout, the tab,
/// then the block (the order the tear-off by drag sends).
pub(super) fn broadcast_new_floater(mstore: &Store, event_bus: &crate::backend::eventbus::EventBus, new_ws_id: &str, new_tab_id: &str, block_id: &str) {
    let mut updates = Vec::new();
    if let Ok(workspace) = mstore.must_get::<Workspace>(new_ws_id) {
        updates.push(row(new_ws_id, &workspace));
    }
    if let Ok(tab) = mstore.must_get::<Tab>(new_tab_id) {
        if let Ok(layout) = mstore.must_get::<obj::LayoutState>(&tab.layoutstate) {
            updates.push(row(&tab.layoutstate, &layout));
        }
        updates.push(row(new_tab_id, &tab));
    }
    if let Ok(block) = mstore.must_get::<Block>(block_id) {
        updates.push(row(block_id, &block));
    }
    event_bus.broadcast_mux_obj_updates(&updates);
}
