// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Phase E.2 — bootstrap helper: load SQLite-persistent state into
// the srv reducer at startup. The reducer's state is a SESSION-only
// projection in E.2/E.2b — it's populated from SQLite at boot,
// mutated by pipe-originated commands during the session, and
// discarded on restart (the next bootstrap re-reads SQLite).
//
// HTTP/WS RPC continues to write to SQLite directly via wcore. So
// SQLite stays authoritative for the duration of the session even
// though the reducer's view diverges as soon as a pipe command
// runs. That's intentional: pipe-originated commands have no
// client populating them yet (saga coordinator is empty in E.1a;
// E.5+ adds saga consumers). Once those exist, E.2c adds the
// persist subscriber that mirrors pipe-event effects back to SQLite.
//
// This module DOES NOT define a persist subscriber. The HWM /
// broadcast-lag concerns codex flagged are deferred to E.2c when
// the subscriber actually exists.

use std::sync::Arc;

use tokio::sync::Mutex;

use crate::backend::obj::{Block, Tab, Window, Workspace};
use crate::backend::storage::store::Store;
use crate::state::{BlockRecord, State, TabRecord, WindowRecord, WorkspaceRecord};

mod pins;
mod unplaced;

/// A block `Command::ParkBlock` left in no tab, which boot keeps (see `PARKED_META_KEY`). An agent pane that
/// names no agent holds nothing to keep.
fn is_parked(block: &Block) -> bool {
    crate::backend::obj::meta_get_bool(&block.meta, crate::persist_subscriber::parked::PARKED_META_KEY, false)
        && !crate::backend::obj::is_empty_agent_pane(&block.meta)
}

/// Whether `block` is a child of a block that is in the store (`parentoref` is `block:<id>`).
fn is_sub_block_of_a_stored_block(block: &Block, stored: &[Block]) -> bool {
    block.parentoref.strip_prefix("block:").is_some_and(|parent| stored.iter().any(|b| b.oid == parent))
}

/// Reports a stored block that is in no tab and is not parked, which the bootstrap skips. A block's own
/// child (an agent pane's shell) is in no tab by design and lives with its parent, which may be parked:
/// it is no orphan, the reducer never tracked it, and nothing is reported for it.
fn report_block_in_no_tab(block: &Block, stored: &[Block]) {
    if is_sub_block_of_a_stored_block(block, stored) {
        return;
    }
    tracing::warn!(
        target: "srv-persist",
        "[srv-persist] bootstrap: block {} has no parent tab in reducer state — skipping",
        block.oid
    );
}

/// The ids of the parked blocks that were parked from `tab_id`: out of its `blockids`, with their leaf still in its tree.
fn parked_from_tab(blocks: &[Block], tab_id: &str) -> std::collections::HashSet<String> {
    use crate::persist_subscriber::parked::PARKED_FROM_TAB_META_KEY;
    blocks
        .iter()
        .filter(|b| is_parked(b) && crate::backend::obj::meta_get_string(&b.meta, PARKED_FROM_TAB_META_KEY, "") == tab_id)
        .map(|b| b.oid.clone())
        .collect()
}

/// A row written by an earlier build can hold a leaf for a block the tab no longer owns, or the
/// pre-display-mode minimize fields; heal it before any window loads it, and store the healed row
/// through the same write an intent's events take. Without the block list nothing is pruned (the
/// tabs' block ids are incomplete), but the minimize fields are still converted: that needs no blocks.
fn heal_loaded_layouts(state: &mut State, mstore: &Store, blocks_loaded: bool, blocks: &[Block]) {
    if !blocks_loaded {
        tracing::warn!(target: "srv-persist", "[srv-persist] bootstrap: blocks could not be read; healing the layouts without pruning");
    }
    let tab_ids: Vec<String> = state.tabs.keys().cloned().collect();
    for tab_id in tab_ids {
        let parked_here = parked_from_tab(blocks, &tab_id);
        let mut events = crate::reducer::heal_loaded_layout(state, &tab_id, blocks_loaded, &parked_here);
        if blocks_loaded {
            let may_place = unplaced::may_place(state, mstore, blocks, &tab_id);
            events.extend(crate::reducer::place_unplaced_blocks(state, &tab_id, &may_place));
        }
        for ev in events {
            if let Err(e) = crate::persist_subscriber::apply_event_to_mstore(&ev, mstore) {
                tracing::warn!(target: "srv-persist", tab_id = %tab_id, "[srv-persist] bootstrap: storing the healed layout failed: {}", e);
            }
        }
    }
}

/// Phase E.2 / E.2b — load workspaces and their tabs from SQLite
/// into the reducer state. Called once at srv startup before the
/// IPC server starts accepting commands. Async because we're inside
/// the tokio runtime.
///
/// Errors are logged but non-fatal: if a SQLite read fails (fresh
/// install, empty DB, transient I/O), the reducer starts with
/// whatever loaded successfully. Workspace and tab loads are
/// independent — a workspace-load failure does not prevent the tab
/// load from being attempted (and vice versa), since pipe commands
/// later in the session can populate either map.
pub async fn bootstrap_state_from_mstore(state: &Arc<Mutex<State>>, mstore: &Store) {
    let mut workspaces = mstore.get_all::<Workspace>().unwrap_or_else(|e| {
        tracing::warn!(
            target: "srv-persist",
            "[srv-persist] bootstrap: failed to load workspaces from mstore: {} — workspaces start empty",
            e
        );
        Vec::new()
    });
    let mut tabs = mstore.get_all::<Tab>().unwrap_or_else(|e| {
        tracing::warn!(
            target: "srv-persist",
            "[srv-persist] bootstrap: failed to load tabs from mstore: {} — tabs start empty",
            e
        );
        Vec::new()
    });
    // `get_all` fails as a whole when one row doesn't decode. Then every tab's
    // block list below is empty, which is not the truth on disk: the layout
    // heal must not run against it, or it would prune and store every tree
    // empty.
    let (blocks, blocks_loaded) = match mstore.get_all::<Block>() {
        Ok(blocks) => (blocks, true),
        Err(e) => {
            tracing::warn!(
                target: "srv-persist",
                "[srv-persist] bootstrap: failed to load blocks from mstore: {} — blocks start empty",
                e
            );
            (Vec::new(), false)
        }
    };
    pins::adopt_stored_shelves(&mut workspaces, &mut tabs, mstore);
    let mut state = state.lock().await;
    for ws in &workspaces {
        // The persistent `Workspace` carries two ordered lists:
        // `tabids` (regular tabs) and `pinnedtabids` (sticky tabs).
        // Both are equally "owned by this workspace" for reducer
        // purposes — only their UX semantics differ. Concatenate
        // pinned-then-regular (pinning convention puts pinned tabs
        // first), then filter against the tabs we actually loaded
        // to drop dangling references defensively. (codex P1 #612.)
        let tab_ids: Vec<String> = ws
            .pinnedtabids
            .iter()
            .chain(ws.tabids.iter())
            .filter(|tid| tabs.iter().any(|t| &t.oid == *tid))
            .cloned()
            .collect();
        let active_tab_id = if !ws.activetabid.is_empty()
            && tab_ids.iter().any(|tid| tid == &ws.activetabid)
        {
            Some(ws.activetabid.clone())
        } else {
            None
        };
        state.workspaces.insert(
            ws.oid.clone(),
            WorkspaceRecord { tab_ids, active_tab_id, pins: ws.pins.clone(), ..WorkspaceRecord::new(ws.oid.clone(), ws.name.clone()) },
        );
    }
    for tab in &tabs {
        // Each tab needs to know its parent workspace_id, which the
        // persistent `Tab` struct doesn't carry directly — we recover
        // it from whichever workspace lists this tab id in EITHER
        // `tabids` OR `pinnedtabids`. Tabs whose parent isn't loaded
        // are skipped (orphans). (codex P1 #612.)
        let Some(workspace_id) = workspaces
            .iter()
            .find(|ws| {
                ws.tabids
                    .iter()
                    .chain(ws.pinnedtabids.iter())
                    .any(|tid| tid == &tab.oid)
            })
            .map(|ws| ws.oid.clone())
        else {
            tracing::warn!(
                target: "srv-persist",
                "[srv-persist] bootstrap: tab {} has no parent workspace — skipping",
                tab.oid
            );
            continue;
        };
        // Phase E.3 — filter dangling block ids on the same defensive
        // basis we apply to tabs above.
        let block_ids: Vec<String> = tab
            .blockids
            .iter()
            .filter(|bid| blocks.iter().any(|b| &b.oid == *bid))
            .cloned()
            .collect();
        // Phase E.4 (Option A) — bootstrap focused/magnified node from
        // the tab's LayoutState row so the reducer's view matches what
        // the user last saw on disk. Empty when the layout row isn't
        // found or has no value (matches `LayoutState` defaults).
        //
        // Phase E.4.B — also bootstrap `rootnode` (the layout tree).
        // Until the wcore-direct writers migrate to dispatch through
        // the new layout reducer arms (Phase 7), the reducer's
        // rootnode is a passive shadow — refreshed on startup, never
        // diverging from disk because no reducer-arm writers exist
        // yet at runtime.
        let (focused_node_id, magnified_node_id, rootnode) = if tab.layoutstate.is_empty() {
            (String::new(), String::new(), None)
        } else {
            match mstore.get::<crate::backend::obj::LayoutState>(&tab.layoutstate) {
                Ok(Some(layout)) => (
                    layout.focusednodeid,
                    layout.magnifiednodeid,
                    layout.rootnode,
                ),
                _ => (String::new(), String::new(), None),
            }
        };
        state.tabs.insert(
            tab.oid.clone(),
            TabRecord {
                tab_id: tab.oid.clone(),
                workspace_id,
                name: tab.name.clone(),
                block_ids,
                focused_node_id,
                magnified_node_id,
                rootnode,
                recent_intent_ids: Vec::new(),
            },
        );
    }
    heal_loaded_layouts(&mut state, mstore, blocks_loaded, &blocks);
    for block in &blocks {
        // Phase E.3 — recover each block's parent tab via reverse
        // lookup against `state.tabs` (NOT raw `tabs` from SQLite):
        // tabs orphaned in the prior loop (no parent workspace) are
        // not in `state.tabs`, so blocks under them must also be
        // dropped to keep reducer state consistent. (reagent P1 #613.)
        let Some(tab_id) = state
            .tabs
            .values()
            .find(|t| t.block_ids.iter().any(|bid| bid == &block.oid))
            .map(|t| t.tab_id.clone())
            .or_else(|| is_parked(block).then(String::new))
        else {
            report_block_in_no_tab(block, &blocks);
            continue;
        };
        state.blocks.insert(
            block.oid.clone(),
            BlockRecord {
                block_id: block.oid.clone(),
                tab_id,
            },
        );
    }
    pins::reconcile(&mut state, mstore, blocks_loaded);
    // Phase E.5 — load Window→Workspace mappings. Used by sagas
    // (TearOff/Restore/CreateWindow/CloseWindow) that coordinate
    // window+workspace lifecycle. Skip windows whose `workspaceid`
    // refers to a workspace that didn't load — those are dangling
    // refs, same defensive treatment as orphan tabs/blocks.
    let windows = mstore.get_all::<Window>().unwrap_or_else(|e| {
        tracing::warn!(
            target: "srv-persist",
            "[srv-persist] bootstrap: failed to load windows from mstore: {} — windows start empty",
            e
        );
        Vec::new()
    });
    for window in &windows {
        if window.workspaceid.is_empty() {
            tracing::warn!(
                target: "srv-persist",
                "[srv-persist] bootstrap: window {} has empty workspaceid — skipping",
                window.oid
            );
            continue;
        }
        if !state.workspaces.contains_key(&window.workspaceid) {
            tracing::warn!(
                target: "srv-persist",
                "[srv-persist] bootstrap: window {} points at unknown workspace {} — skipping",
                window.oid, window.workspaceid
            );
            continue;
        }
        state.windows.insert(
            window.oid.clone(),
            WindowRecord {
                window_id: window.oid.clone(),
                workspace_id: window.workspaceid.clone(),
            },
        );
    }
    tracing::info!(
        target: "srv-persist",
        "[srv-persist] bootstrap loaded {} workspace(s) + {} tab(s) + {} block(s) + {} window(s) from mstore",
        state.workspaces.len(),
        state.tabs.len(),
        state.blocks.len(),
        state.windows.len()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(store: &Store, parent: &str, parked: bool) -> String {
        let mut meta = crate::backend::obj::MetaMapType::new();
        if parked {
            meta.insert(crate::persist_subscriber::parked::PARKED_META_KEY.to_string(), serde_json::json!(true));
        }
        let mut b = Block { oid: uuid::Uuid::new_v4().to_string(), parentoref: parent.to_string(), meta, ..Default::default() };
        store.insert(&mut b).unwrap();
        b.oid
    }

    /// A parked block survives a restart in the reducer's state with no tab; a block that belongs to
    /// no tab and is not marked is still dropped as the orphan it is.
    #[tokio::test]
    async fn boot_keeps_a_parked_block_and_still_drops_an_orphan() {
        let store = Store::open_in_memory().unwrap();
        let (shown, parked, orphan) = (block(&store, "tab:t1", false), block(&store, "", true), block(&store, "tab:gone", false));
        let mut tab = Tab { oid: "t1".into(), name: "Tab".into(), blockids: vec![shown.clone()], ..Default::default() };
        store.insert(&mut tab).unwrap();
        let mut ws = Workspace { oid: "w1".into(), tabids: vec!["t1".into()], ..Default::default() };
        store.insert(&mut ws).unwrap();

        let state = Arc::new(Mutex::new(State::default()));
        bootstrap_state_from_mstore(&state, &store).await;
        let s = state.lock().await;
        assert_eq!(s.blocks.get(&shown).map(|b| b.tab_id.as_str()), Some("t1"));
        assert_eq!(s.blocks.get(&parked).map(|b| b.tab_id.as_str()), Some(""));
        assert!(!s.blocks.contains_key(&orphan));
        assert_eq!(s.tabs["t1"].block_ids, vec![shown]);
    }

    /// An agent pane kept after its agent had left it holds nothing to come back to.
    #[tokio::test]
    async fn boot_drops_a_parked_agent_pane_that_names_no_agent() {
        let store = Store::open_in_memory().unwrap();
        let empty = block(&store, "", true);
        let mut stored: Block = store.get(&empty).unwrap().unwrap();
        stored.meta.insert("view".to_string(), serde_json::json!("agent"));
        store.update(&mut stored).unwrap();

        let state = Arc::new(Mutex::new(State::default()));
        bootstrap_state_from_mstore(&state, &store).await;
        assert!(!state.lock().await.blocks.contains_key(&empty));
    }

    /// An agent pane's shell is a child of the agent's block, in no tab. With its parent in the store
    /// (parked, here) it is not an orphan; with its parent gone it is.
    #[test]
    fn a_child_of_a_stored_block_is_not_an_orphan() {
        let child = |parent: &str| Block { oid: "shell".into(), parentoref: parent.to_string(), ..Default::default() };
        let stored = [Block { oid: "agent".into(), ..Default::default() }];
        assert!(is_sub_block_of_a_stored_block(&child("block:agent"), &stored));
        assert!(!is_sub_block_of_a_stored_block(&child("block:gone"), &stored));
        assert!(!is_sub_block_of_a_stored_block(&child("tab:agent"), &stored));
        assert!(!is_sub_block_of_a_stored_block(&child(""), &stored));
    }
}
