// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//! Which tab a `pane.open` lands in (`REPORT_ACTION_RESULTS_ALWAYS_VISIBLE_ACROSS_WINDOWS_2026_10_31.md` §4, step 2).
//!
//! The order is: the `tab_id` the caller names, the tab of the `split_reference_block_id` it names, the
//! `origin_tab_id` (the tab of the window the person acted in), and only then "the first workspace's active
//! tab". A window that sends none of them is refused, so a click can't open its pane in another window.

use super::*;

/// The tab a `pane.open` with these fields opens in.
pub(super) fn resolve_open_tab(
    mstore: &Store,
    tab_id: Option<&str>,
    split_reference_block_id: Option<&str>,
    origin_tab_id: Option<&str>,
) -> Result<String, String> {
    if let Some(explicit) = tab_id {
        return Ok(explicit.to_string());
    }
    if let Some(derived) = split_reference_block_id.and_then(|id| resolve_tab_id_for_block(mstore, id).ok()) {
        // Beside a pinned pane means in the tab that is showing: the pane's own tab is the pin shelf.
        return Ok(crate::server::service::pin_shelf::showing_tab(mstore, &derived));
    }
    if let Some(origin) = origin_tab_id.filter(|t| !t.is_empty()) {
        // A tab that is gone is an error, not a reason to open the pane in whichever tab is first.
        return match mstore.get::<Tab>(origin) {
            Ok(Some(_)) => Ok(origin.to_string()),
            _ => Err(format!("TAB_NOT_FOUND: the tab {origin} this was opened from is gone")),
        };
    }
    resolve_tab_id(mstore, None)
}

/// A pane opened beside or onto a pinned pane opens in the tab that is showing, in that tab's default place: a pinned
/// pane is in the pin shelf's layout, not in the tab's, so there is nothing to split or stack onto. The anchor is dropped,
/// with its split direction. When the pinned pane is the only anchor, `tab_id` (found without it) is replaced by the tab
/// showing in the pinned pane's own window, so the pane does not open in another window. Returns the tab to open in.
pub(super) fn leave_pinned_anchors(mstore: &Store, cmd: &mut CommandPaneOpenData, tab_id: String) -> String {
    use crate::server::service::pin_shelf::{is_pinned_block, showing_tab};
    let pinned = |b: &Option<String>| b.as_deref().is_some_and(|b| is_pinned_block(mstore, b));
    let mut tab_id = tab_id;
    if pinned(&cmd.stack_onto_block_id) {
        let shelf = cmd.stack_onto_block_id.as_deref().and_then(|b| resolve_tab_id_for_block(mstore, b).ok());
        if let (None, Some(shelf)) = (cmd.tab_id.as_deref(), shelf) {
            tab_id = showing_tab(mstore, &shelf);
        }
        cmd.stack_onto_block_id = None;
    }
    if pinned(&cmd.split_reference_block_id) {
        cmd.split_reference_block_id = None;
        cmd.split_direction = None;
    }
    tab_id
}

/// A window's `pane.open` must say where it was asked from. An agent may leave it out (srv then picks its
/// own tab); a window may not, because "the first workspace" need not be the window the person clicked in.
pub(super) fn window_open_names_a_tab(cmd: &CommandPaneOpenData) -> Result<(), String> {
    let names = |t: &Option<String>| t.as_deref().is_some_and(|t| !t.is_empty());
    if names(&cmd.tab_id) || names(&cmd.split_reference_block_id) || names(&cmd.origin_tab_id) || names(&cmd.stack_onto_block_id) {
        return Ok(());
    }
    Err("INVALID_ARG: pane.open from a window needs origin_tab_id (the tab the person acted in), tab_id or split_reference_block_id".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::tests::test_state;
    use agentmux_common::ipc::{Command, Event};

    async fn new_tab(state: &AppState, name: &str) -> String {
        let mut tab = None;
        for cmd in [Command::CreateWorkspace { name: name.into() }] {
            let evs = crate::server::service::dispatch_to_reducer(state, cmd).await;
            for ev in &evs {
                crate::persist_subscriber::apply_event_to_mstore(ev, &state.mstore).unwrap();
            }
            let ws = evs.iter().find_map(|e| match e {
                Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
                _ => None,
            });
            let evs = crate::server::service::dispatch_to_reducer(state, Command::CreateTab { workspace_id: ws.unwrap(), name: name.into() }).await;
            for ev in &evs {
                crate::persist_subscriber::apply_event_to_mstore(ev, &state.mstore).unwrap();
            }
            tab = evs.iter().find_map(|e| match e {
                Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
                _ => None,
            });
        }
        tab.unwrap()
    }

    fn open(origin: Option<&str>, tab: Option<&str>) -> CommandPaneOpenData {
        CommandPaneOpenData {
            view: "sysinfo".into(),
            origin_tab_id: origin.map(str::to_string),
            tab_id: tab.map(str::to_string),
            ..Default::default()
        }
    }

    fn holds(state: &AppState, tab_id: &str, block_id: &str) -> bool {
        state.mstore.must_get::<Tab>(tab_id).unwrap().blockids.iter().any(|b| b == block_id)
    }

    #[tokio::test]
    async fn the_tab_a_window_acted_in_gets_the_pane_not_the_first_workspaces() {
        let state = test_state();
        let seeded = resolve_tab_id(&state.mstore, None).expect("the seeded workspace has a tab");
        let acted_in = new_tab(&state, "second").await;
        assert_ne!(seeded, acted_in);
        let res = open_pane(&state, open(Some(&acted_in), None)).await.expect("open from the second window");
        assert!(holds(&state, &acted_in, &res.block_id), "the pane is in the tab the person acted in");
        assert!(!holds(&state, &seeded, &res.block_id), "and not in the first workspace's tab");
    }

    #[tokio::test]
    async fn a_named_tab_still_beats_the_origin_and_a_gone_origin_is_an_error() {
        let state = test_state();
        let (named, origin) = (new_tab(&state, "named").await, new_tab(&state, "origin").await);
        let res = open_pane(&state, open(Some(&origin), Some(&named))).await.expect("open with both");
        assert!(holds(&state, &named, &res.block_id), "tab_id is the more exact answer");
        let err = open_pane(&state, open(Some("no-such-tab"), None)).await.unwrap_err();
        assert!(err.starts_with("TAB_NOT_FOUND"), "{err}");
    }

    /// `resolve_tab_id` falls back to the first workspace's active tab when it is given none, which may be
    /// another window's. Only these files may call it: `pane.open`'s tab choice (after the caller's own tab
    /// and the origin), and the agent-open paths, where the caller is an agent with no window of its own.
    /// A new caller has to come through `resolve_open_tab`, or be added here on purpose.
    #[test]
    fn nothing_else_asks_for_the_first_workspaces_tab() {
        // By path under `src`, so a file of the same name elsewhere is not let through.
        const ALLOWED: [&str; 4] = [
            "server/app_api/pane_open_tab.rs",
            "server/app_api/agent_block.rs",
            "server/app_api/agent_attach.rs",
            "server/app_api/mod.rs",
        ];
        fn walk(root: &std::path::Path, dir: &std::path::Path, hits: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(root, &path, hits);
                    continue;
                }
                let name = path.file_name().unwrap().to_string_lossy().to_string();
                let relative = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                let in_tests = name.ends_with("_tests.rs") || path.components().any(|c| c.as_os_str() == "tests");
                if !name.ends_with(".rs") || in_tests || ALLOWED.contains(&relative.as_str()) {
                    continue;
                }
                // The text without line comments (a `//` that starts the line or follows a space, not one inside
                // a URL), so a call split over lines or with any argument counts.
                let code: String = std::fs::read_to_string(&path)
                    .unwrap()
                    .lines()
                    .map(|l| match l.find("//") {
                        Some(at) if l[..at].trim().is_empty() || l[..at].ends_with(char::is_whitespace) => &l[..at],
                        _ => l,
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                let mut at = 0;
                while let Some(i) = code[at..].find("resolve_tab_id") {
                    let start = at + i;
                    let rest = code[start + "resolve_tab_id".len()..].trim_start();
                    let before = code[..start].trim_end();
                    let is_call = rest.starts_with('(') && !before.ends_with("fn");
                    let own_ident = code[..start].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_');
                    if is_call && !own_ident {
                        hits.push(format!("{relative} (byte {start})"));
                    }
                    at = start + "resolve_tab_id".len();
                }
            }
        }
        let mut hits = Vec::new();
        for root in crate::test_support::server_src_roots() {
            walk(&root, &root, &mut hits);
        }
        assert!(
            hits.is_empty(),
            "resolve_tab_id picks the first workspace's tab when it is given none, which may be another window's. Use pane_open_tab::resolve_open_tab, or name the tab. Found: {hits:?}"
        );
    }

    #[test]
    fn a_window_open_must_say_where_it_was_asked_from() {
        assert!(window_open_names_a_tab(&open(None, None)).is_err(), "nothing named: refused");
        assert!(window_open_names_a_tab(&open(Some(""), None)).is_err(), "an empty id names nothing");
        assert!(window_open_names_a_tab(&open(Some("t1"), None)).is_ok());
        assert!(window_open_names_a_tab(&open(None, Some("t1"))).is_ok());
        let beside = CommandPaneOpenData { split_reference_block_id: Some("b1".into()), ..open(None, None) };
        assert!(window_open_names_a_tab(&beside).is_ok());
        let stacked = CommandPaneOpenData { stack_onto_block_id: Some("b1".into()), ..open(None, None) };
        assert!(window_open_names_a_tab(&stacked).is_ok());
    }
}

#[cfg(test)]
mod pinned_tests {
    use super::*;
    use crate::backend::obj::{Block, Workspace};

    #[test]
    fn beside_a_pinned_pane_is_the_tab_that_is_showing() {
        let store = Store::open_in_memory().unwrap();
        let mut b = Block { oid: "own".into(), parentoref: "tab:shelf".into(), ..Default::default() };
        store.insert(&mut b).unwrap();
        for (id, blocks) in [("t1", vec![]), ("t2", vec![]), ("shelf", vec!["own".to_string()])] {
            let mut t = Tab { oid: id.into(), blockids: blocks, ..Default::default() };
            store.insert(&mut t).unwrap();
        }
        let mut ws = Workspace { oid: "ws1".into(), tabids: vec!["t1".into(), "t2".into()], activetabid: "t2".into(), pinshelftabid: "shelf".into(), ..Default::default() };
        store.insert(&mut ws).unwrap();
        assert_eq!(resolve_open_tab(&store, None, Some("own"), None).unwrap(), "t2", "the tab showing, not the shelf");
    }

    /// A window of tabs `t1` and `t2` (showing `t2`) with `own` pinned: its block is in the shelf tab.
    fn pinned_window(store: &Store) {
        let mut b = Block { oid: "own".into(), parentoref: "tab:shelf".into(), ..Default::default() };
        store.insert(&mut b).unwrap();
        for (id, blocks) in [("t1", vec![]), ("t2", vec![]), ("shelf", vec!["own".to_string()])] {
            let mut t = Tab { oid: id.into(), blockids: blocks, ..Default::default() };
            store.insert(&mut t).unwrap();
        }
        let mut ws = Workspace { oid: "ws1".into(), tabids: vec!["t1".into(), "t2".into()], activetabid: "t2".into(), pinshelftabid: "shelf".into(), ..Default::default() };
        store.insert(&mut ws).unwrap();
    }

    #[test]
    fn stacking_onto_a_pinned_pane_opens_in_the_tab_showing_in_its_window() {
        let store = Store::open_in_memory().unwrap();
        pinned_window(&store);
        let mut cmd: CommandPaneOpenData = serde_json::from_value(serde_json::json!({ "view": "editor", "stack_onto_block_id": "own" })).unwrap();
        // The tab found without the anchor is another window's: it is replaced by the tab showing in the pinned pane's window.
        let tab = leave_pinned_anchors(&store, &mut cmd, "elsewhere".into());
        assert_eq!(tab, "t2");
        assert_eq!(cmd.stack_onto_block_id, None);
    }

    #[test]
    fn beside_a_pinned_pane_drops_the_split_and_a_named_tab_is_kept() {
        let store = Store::open_in_memory().unwrap();
        pinned_window(&store);
        let mut cmd: CommandPaneOpenData =
            serde_json::from_value(serde_json::json!({ "view": "browser", "split_reference_block_id": "own", "split_direction": "down:half" })).unwrap();
        assert_eq!(leave_pinned_anchors(&store, &mut cmd, "t2".into()), "t2");
        assert_eq!((cmd.split_reference_block_id, cmd.split_direction), (None, None));
        let mut named: CommandPaneOpenData =
            serde_json::from_value(serde_json::json!({ "view": "editor", "tab_id": "t1", "stack_onto_block_id": "own" })).unwrap();
        assert_eq!(leave_pinned_anchors(&store, &mut named, "t1".into()), "t1", "a tab the caller names wins");
    }
}
