// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Agent-facing introspection: `AgentContext` resolution plus the read-only
//! window → workspace → tab → pane snapshots that back `/api/v1/self`,
//! `/api/v1/layout`, and the naming verbs. Pure mstore reads — no reducer.

use serde_json::json;

use crate::backend::obj::*;
use crate::backend::storage::store::Store;

/// The agent pane's place in the object tree, resolved from its block id.
/// Powers `GET /api/v1/self` and lets naming verbs default to "my own X".
#[derive(Debug, serde::Serialize)]
pub(crate) struct AgentContext {
    pub block_id: String,
    pub block_title: String,
    pub tab_id: String,
    pub tab_name: String,
    pub window_id: Option<String>,
    pub window_name: String,
    pub workspace_id: Option<String>,
    pub workspace_name: String,
    /// The pane is pinned to its window: every tab shows it, and `tab_id` is its own tab.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
}

/// Find the id of the workspace that owns `tab_id` (in `tabids` or
/// `pinnedtabids`), or `None` if no workspace references it.
pub(crate) fn workspace_id_for_tab(store: &Store, tab_id: &str) -> Option<String> {
    store
        .get_all::<Workspace>()
        .unwrap_or_default()
        .into_iter()
        .find(|w| {
            w.tabids.iter().any(|t| t == tab_id) || w.pinnedtabids.iter().any(|t| t == tab_id)
        })
        .map(|w| w.oid)
}

/// Read-only snapshot of the window → workspace → tab → pane tree, for agent
/// introspection (`GET /api/v1/layout`). Pure mstore reads — no reducer, so
/// it's hermetic and safe. Lookups use linear scans (a handful of objects).
pub(crate) fn agent_layout(store: &Store) -> serde_json::Value {
    let windows = store.get_all::<Window>().unwrap_or_default();
    let workspaces = store.get_all::<Workspace>().unwrap_or_default();
    let tabs = store.get_all::<Tab>().unwrap_or_default();
    let blocks = store.get_all::<Block>().unwrap_or_default();

    let panes_of = |tab: &Tab| -> Vec<serde_json::Value> {
        // What fraction of the tab each docked pane has (`pane_share`).
        let shares = store
            .get::<LayoutState>(&tab.layoutstate)
            .ok()
            .flatten()
            .and_then(|l| l.rootnode)
            .map(|root| super::pane_share::shares(&root))
            .unwrap_or_default();
        tab.blockids
            .iter()
            .filter_map(|bid| blocks.iter().find(|b| &b.oid == bid))
            .map(|b| {
                let mut pane = json!({
                    "block_id": b.oid,
                    "view": meta_get_string(&b.meta, "view", ""),
                    "title": meta_get_string(&b.meta, "frame:title", ""),
                });
                if let Some(share) = shares.get(&b.oid) {
                    pane["share"] = json!(super::pane_share::rounded(*share));
                }
                // A hibernated browser pane: its page reloads on the next
                // Browser call (SPEC_BROWSER_PANE_HIBERNATION_2026_10_20.md).
                if b
                    .meta
                    .get(crate::server::browser_hibernation::SLEEP_META_KEY)
                    .is_some_and(|v| v.is_object())
                {
                    pane["hibernated"] = json!(true);
                }
                // Who drives a browser pane: an agent's id, or `person` (docs/specs/SPEC_BROWSER_RETAKE_AND_COMMANDEER_2026_11_04.md §2.1).
                if b.meta.get("view").and_then(|v| v.as_str()) == Some("browser") {
                    if let Some(driver) = crate::server::browser_owner::driver_of(&b.meta) {
                        pane["driver"] = json!(driver);
                    }
                }
                pane
            })
            .collect()
    };

    let windows_json: Vec<serde_json::Value> = windows
        .iter()
        .map(|w| {
            let ws = workspaces.iter().find(|x| x.oid == w.workspaceid);
            let tabs_json: Vec<serde_json::Value> = ws
                .map(|ws| {
                    // Pinned tabs render first, then the regular tab order.
                    ws.pinnedtabids
                        .iter()
                        .chain(ws.tabids.iter())
                        .filter_map(|tid| tabs.iter().find(|t| &t.oid == tid))
                        .map(|t| {
                            json!({
                                "tab_id": t.oid,
                                "name": t.name,
                                "active": ws.activetabid == t.oid,
                                "panes": panes_of(t),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let mut window = json!({
                "window_id": w.oid,
                "name": meta_get_string(&w.meta, "window:displayname", ""),
                "workspace_id": w.workspaceid,
                "workspace_name": ws.map(|x| x.name.clone()).unwrap_or_default(),
                "tabs": tabs_json,
            });
            // The pane pinned to the window shows in every tab: it is a pane of its own tab, and is named here too.
            let pinned = ws.map(|ws| pinned_panes(ws, &blocks)).unwrap_or_default();
            if !pinned.is_empty() {
                window["pinned"] = json!(pinned);
            }
            window
        })
        .collect();

    json!({ "windows": windows_json })
}

/// The window's pinned panes: the pane, its view and its own tab.
fn pinned_panes(ws: &Workspace, blocks: &[Block]) -> Vec<serde_json::Value> {
    let mut pins: Vec<&agentmux_common::PinRecord> = ws.pins.iter().collect();
    pins.sort_by_key(|p| p.order);
    pins.iter()
        .map(|p| {
            let block = blocks.iter().find(|b| b.oid == p.block_id);
            let view = block.map(|b| meta_get_string(&b.meta, "view", "")).unwrap_or_default();
            let tab = block.and_then(|b| b.parentoref.strip_prefix("tab:")).unwrap_or_default();
            json!({ "pane": p.block_id, "view": view, "tab_id": tab })
        })
        .collect()
}

/// Flat list of all windows (id, display name, assigned workspace).
pub(crate) fn agent_windows(store: &Store) -> serde_json::Value {
    let workspaces = store.get_all::<Workspace>().unwrap_or_default();
    let windows: Vec<serde_json::Value> = store
        .get_all::<Window>()
        .unwrap_or_default()
        .iter()
        .map(|w| {
            let ws_name = workspaces
                .iter()
                .find(|x| x.oid == w.workspaceid)
                .map(|x| x.name.clone())
                .unwrap_or_default();
            json!({
                "window_id": w.oid,
                "name": meta_get_string(&w.meta, "window:displayname", ""),
                "workspace_id": w.workspaceid,
                "workspace_name": ws_name,
            })
        })
        .collect();
    json!({ "windows": windows })
}

/// Flat list of all workspaces (id, name, tab count, active tab).
pub(crate) fn agent_workspaces(store: &Store) -> serde_json::Value {
    let workspaces: Vec<serde_json::Value> = store
        .get_all::<Workspace>()
        .unwrap_or_default()
        .iter()
        .map(|w| {
            json!({
                "workspace_id": w.oid,
                "name": w.name,
                "tab_count": w.tabids.len() + w.pinnedtabids.len(),
                "active_tab_id": w.activetabid,
            })
        })
        .collect();
    json!({ "workspaces": workspaces })
}

/// Flat list of tabs (id, name, pane count). When `workspace_id` is given,
/// only that workspace's tabs are returned.
pub(crate) fn agent_tabs(store: &Store, workspace_id: Option<&str>) -> serde_json::Value {
    let workspaces = store.get_all::<Workspace>().unwrap_or_default();
    let scope: Option<Vec<String>> = workspace_id.map(|wid| {
        workspaces
            .iter()
            .find(|w| w.oid == wid)
            .map(|w| w.pinnedtabids.iter().chain(w.tabids.iter()).cloned().collect())
            .unwrap_or_default()
    });
    let tabs: Vec<serde_json::Value> = store
        .get_all::<Tab>()
        .unwrap_or_default()
        .iter()
        .filter(|t| scope.as_ref().map(|ids| ids.contains(&t.oid)).unwrap_or(true))
        .map(|t| {
            json!({
                "tab_id": t.oid,
                "name": t.name,
                "pane_count": t.blockids.len(),
            })
        })
        .collect();
    json!({ "tabs": tabs })
}

/// Whether the pane that holds `block_id` is pinned in `ws`: a pin names one block, and covers every tab of its pane's stack.
fn pin_covers(store: &Store, tab: &Tab, ws: &Workspace, block_id: &str) -> bool {
    if ws.pins.iter().any(|p| p.block_id == block_id) {
        return true;
    }
    let members = store
        .get::<LayoutState>(&tab.layoutstate)
        .ok()
        .flatten()
        .and_then(|l| l.rootnode)
        .and_then(|root| crate::backend::layout::find_leaf_containing_block(&root, block_id).and_then(|leaf| leaf.data.as_ref().map(crate::backend::layout::leaf_members)))
        .unwrap_or_default();
    ws.pins.iter().any(|p| members.contains(&p.block_id))
}

/// Walk block → tab → workspace → window from an agent pane's block id.
///
/// Tabs carry no parent reference, so the workspace and window are found by
/// reverse lookup: the workspace whose `tabids`/`pinnedtabids` contains the
/// tab, then the window assigned that workspace. `window_id`/`workspace_id`
/// are `None` when the tab isn't attached to a live window (e.g. a torn-off
/// tab mid-transition) — callers should treat that as "no window to name".
pub(crate) fn resolve_agent_context(store: &Store, block_id: &str) -> Result<AgentContext, String> {
    let block = store
        .get::<Block>(block_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("block not found: {block_id}"))?;
    let block_title = meta_get_string(&block.meta, "frame:title", "");
    let tab_id = block.parentoref.strip_prefix("tab:").unwrap_or("").to_string();
    let tab = store
        .get::<Tab>(&tab_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("tab not found for block {block_id}"))?;
    let mut pinned = false;

    let mut workspace_id = None;
    let mut workspace_name = String::new();
    let mut window_id = None;
    let mut window_name = String::new();

    if let Ok(workspaces) = store.get_all::<Workspace>() {
        if let Some(ws) = workspaces
            .into_iter()
            .find(|w| w.tabids.contains(&tab_id) || w.pinnedtabids.contains(&tab_id))
        {
            workspace_name = ws.name.clone();
            workspace_id = Some(ws.oid.clone());
            pinned = pin_covers(store, &tab, &ws, block_id);
            if let Ok(windows) = store.get_all::<Window>() {
                if let Some(win) = windows.into_iter().find(|w| w.workspaceid == ws.oid) {
                    window_name = meta_get_string(&win.meta, "window:displayname", "");
                    window_id = Some(win.oid);
                }
            }
        }
    }

    Ok(AgentContext {
        block_id: block_id.to_string(),
        block_title,
        tab_id,
        tab_name: tab.name,
        window_id,
        window_name,
        workspace_id,
        workspace_name,
        pinned,
    })
}

#[cfg(test)]
mod agent_context_tests {
    use super::{resolve_agent_context, workspace_id_for_tab};
    use crate::backend::obj::Tab;
    use crate::backend::storage::store::Store;
    use crate::backend::wcore;

    #[test]
    fn workspace_id_for_tab_finds_owner_and_misses_cleanly() {
        let store = Store::open_in_memory().unwrap();
        wcore::ensure_initial_data(&store).unwrap();
        let tab = store
            .get_all::<Tab>()
            .unwrap()
            .into_iter()
            .next()
            .expect("seeded tab");
        assert!(workspace_id_for_tab(&store, &tab.oid).is_some(), "owner found");
        assert!(workspace_id_for_tab(&store, "nope").is_none(), "miss is None");
    }

    // `ensure_initial_data` seeds one workspace ("Starter workspace") with a
    // window and an initial tab holding a default agent block. The resolver
    // must walk that agent block back up to its tab, workspace, and window.
    #[test]
    fn resolves_block_to_tab_workspace_and_window() {
        let store = Store::open_in_memory().unwrap();
        wcore::ensure_initial_data(&store).unwrap();

        let tab = store
            .get_all::<Tab>()
            .unwrap()
            .into_iter()
            .next()
            .expect("seeded tab");
        let block_id = tab.blockids.first().expect("seeded agent block").clone();

        let ctx = resolve_agent_context(&store, &block_id).expect("resolves context");
        assert_eq!(ctx.tab_id, tab.oid);
        assert_eq!(ctx.workspace_name, "Starter workspace");
        assert!(ctx.workspace_id.is_some(), "workspace should resolve");
        assert!(ctx.window_id.is_some(), "window should resolve via reverse lookup");
    }

    #[test]
    fn unknown_block_errors() {
        let store = Store::open_in_memory().unwrap();
        wcore::ensure_initial_data(&store).unwrap();
        let err = resolve_agent_context(&store, "does-not-exist").unwrap_err();
        assert!(err.contains("block not found"), "unexpected error: {err}");
    }
}

#[cfg(test)]
mod pinned_tests {
    use super::{agent_layout, resolve_agent_context};
    use crate::backend::obj::*;
    use crate::backend::storage::store::Store;

    /// A window of tabs `t1` and `t2` (showing `t2`), with `bp`, a pane of `t1`, pinned.
    fn pinned_window(store: &Store) {
        let mut block = Block { oid: "bp".into(), parentoref: "tab:t1".into(), ..Default::default() };
        block.meta.insert("view".into(), serde_json::json!("term"));
        store.insert(&mut block).unwrap();
        for (id, name, blocks) in [("t1", "One", vec!["bp".to_string()]), ("t2", "Two", vec![])] {
            let mut t = Tab { oid: id.into(), name: name.into(), blockids: blocks, ..Default::default() };
            store.insert(&mut t).unwrap();
        }
        let pin = agentmux_common::PinRecord { block_id: "bp".into(), order: 0 };
        let mut ws = Workspace { oid: "ws1".into(), tabids: vec!["t1".into(), "t2".into()], activetabid: "t2".into(), pins: vec![pin], ..Default::default() };
        store.insert(&mut ws).unwrap();
        let mut w = Window { oid: "w1".into(), workspaceid: "ws1".into(), ..Default::default() };
        store.insert(&mut w).unwrap();
    }

    #[test]
    fn a_pinned_pane_knows_its_window_and_stays_in_its_own_tab() {
        let store = Store::open_in_memory().unwrap();
        pinned_window(&store);
        let ctx = resolve_agent_context(&store, "bp").unwrap();
        assert!(ctx.pinned);
        assert_eq!(ctx.tab_id, "t1", "its own tab, whichever is showing");
        assert_eq!(ctx.tab_name, "One");
        assert_eq!(ctx.workspace_id.as_deref(), Some("ws1"));
        assert_eq!(ctx.window_id.as_deref(), Some("w1"));
        assert_eq!(serde_json::to_value(&ctx).unwrap()["pinned"], true);
    }

    #[test]
    fn every_tab_of_a_pinned_panes_stack_is_pinned() {
        let store = Store::open_in_memory().unwrap();
        pinned_window(&store);
        // `bq` is a second tab of the pane `bp` leads: the pin names `bp`, and covers the whole stack.
        let mut stacked = Block { oid: "bq".into(), parentoref: "tab:t1".into(), ..Default::default() };
        store.insert(&mut stacked).unwrap();
        let mut other = Block { oid: "bo".into(), parentoref: "tab:t1".into(), ..Default::default() };
        store.insert(&mut other).unwrap();
        let leaf = |id: &str, stack: Vec<&str>| agentmux_common::LayoutNode {
            id: id.into(),
            size: 10.0,
            data: Some(agentmux_common::LayoutNodeData {
                block_id: stack.first().copied().unwrap_or(id).into(),
                active_block_id: stack.first().map(|s| s.to_string()).unwrap_or_default(),
                block_stack: stack.iter().map(|s| s.to_string()).collect(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let root = agentmux_common::LayoutNode {
            id: "root".into(),
            size: 10.0,
            children: vec![leaf("n1", vec!["bp", "bq"]), leaf("n2", vec!["bo"])],
            ..Default::default()
        };
        let mut layout = LayoutState { oid: "l1".into(), rootnode: Some(root), ..Default::default() };
        store.insert(&mut layout).unwrap();
        let mut t = store.get::<Tab>("t1").unwrap().unwrap();
        t.layoutstate = "l1".into();
        t.blockids = vec!["bp".into(), "bq".into(), "bo".into()];
        store.update(&mut t).unwrap();
        assert!(resolve_agent_context(&store, "bp").unwrap().pinned, "the block the pin names");
        assert!(resolve_agent_context(&store, "bq").unwrap().pinned, "another tab of its stack");
        assert!(!resolve_agent_context(&store, "bo").unwrap().pinned, "a pane beside it is not");
    }

    #[test]
    fn a_docked_pane_is_not_pinned_and_says_nothing_of_it() {
        let store = Store::open_in_memory().unwrap();
        pinned_window(&store);
        let mut b = Block { oid: "bd".into(), parentoref: "tab:t2".into(), ..Default::default() };
        store.insert(&mut b).unwrap();
        let mut t = store.get::<Tab>("t2").unwrap().unwrap();
        t.blockids.push("bd".into());
        store.update(&mut t).unwrap();
        let ctx = resolve_agent_context(&store, "bd").unwrap();
        assert!(!ctx.pinned);
        assert!(serde_json::to_value(&ctx).unwrap().get("pinned").is_none());
    }

    #[test]
    fn the_layout_names_the_pinned_pane_under_the_window_and_lists_it_in_its_tab() {
        let store = Store::open_in_memory().unwrap();
        pinned_window(&store);
        let layout = agent_layout(&store);
        let window = &layout["windows"][0];
        assert_eq!(window["pinned"][0], serde_json::json!({ "pane": "bp", "view": "term", "tab_id": "t1" }));
        let in_tabs = window["tabs"].as_array().unwrap().iter().flat_map(|t| t["panes"].as_array().unwrap().clone()).count();
        assert_eq!(in_tabs, 1, "it is a pane of its own tab, listed there once");
    }
}
