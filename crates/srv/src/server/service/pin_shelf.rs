// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The pin shelf as the agent-facing readers see it (docs/specs/SPEC_PIN_PANE_TO_WINDOW_2026_11_23.md §6 o). A pinned
//! pane's block lives in its workspace's hidden shelf tab, which is in no `tabids`: a reader that walks block, tab,
//! workspace and window must find the workspace through the shelf, and "the tab the pane is in" for a pinned pane is
//! the tab that is showing.

use crate::backend::obj::Workspace;
use crate::backend::storage::store::Store;

/// The workspace whose pin shelf is `tab_id`; none for any other tab.
pub(crate) fn workspace_of_shelf(store: &Store, tab_id: &str) -> Option<Workspace> {
    if tab_id.is_empty() {
        return None;
    }
    store.get_all::<Workspace>().ok()?.into_iter().find(|w| w.pinshelftabid == tab_id)
}

/// Whether `block_id` is pinned to its window: its tab is a workspace's pin shelf.
pub(crate) fn is_pinned_block(store: &Store, block_id: &str) -> bool {
    let Ok(Some(block)) = store.get::<crate::backend::obj::Block>(block_id) else { return false };
    workspace_of_shelf(store, block.parentoref.strip_prefix("tab:").unwrap_or("")).is_some()
}

/// The tab a pane of `tab_id` is shown with: for a pinned pane (its tab is the shelf) the window's showing tab, for any
/// other pane `tab_id` itself.
pub(crate) fn showing_tab(store: &Store, tab_id: &str) -> String {
    match workspace_of_shelf(store, tab_id) {
        Some(ws) if !ws.activetabid.is_empty() => ws.activetabid,
        _ => tab_id.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::obj::Tab;

    fn window_with_shelf(store: &Store) {
        for (id, name) in [("t1", "One"), ("t2", "Two"), ("shelf", "")] {
            let mut t = Tab { oid: id.into(), name: name.into(), ..Default::default() };
            store.insert(&mut t).unwrap();
        }
        let mut ws = Workspace {
            oid: "ws1".into(),
            tabids: vec!["t1".into(), "t2".into()],
            activetabid: "t2".into(),
            pinshelftabid: "shelf".into(),
            ..Default::default()
        };
        store.insert(&mut ws).unwrap();
    }

    #[test]
    fn the_shelf_finds_its_workspace_and_no_other_tab_does() {
        let store = Store::open_in_memory().unwrap();
        window_with_shelf(&store);
        assert_eq!(workspace_of_shelf(&store, "shelf").map(|w| w.oid), Some("ws1".to_string()));
        assert!(workspace_of_shelf(&store, "t1").is_none());
        assert!(workspace_of_shelf(&store, "").is_none());
    }

    #[test]
    fn a_block_in_the_shelf_is_pinned() {
        let store = Store::open_in_memory().unwrap();
        window_with_shelf(&store);
        for (id, tab) in [("bp", "tab:shelf"), ("bd", "tab:t1")] {
            let mut b = crate::backend::obj::Block { oid: id.into(), parentoref: tab.into(), ..Default::default() };
            store.insert(&mut b).unwrap();
        }
        assert!(is_pinned_block(&store, "bp"));
        assert!(!is_pinned_block(&store, "bd"));
        assert!(!is_pinned_block(&store, "missing"));
    }

    #[test]
    fn a_pinned_panes_tab_is_the_tab_that_is_showing() {
        let store = Store::open_in_memory().unwrap();
        window_with_shelf(&store);
        assert_eq!(showing_tab(&store, "shelf"), "t2");
        assert_eq!(showing_tab(&store, "t1"), "t1");
    }
}
