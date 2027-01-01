// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! AgentMux Core: application coordinator for storage + pub/sub.
//! Port of Go's pkg/wcore/wcore.go + window.go + workspace.go + block.go.
//!
//! Orchestrates Store mutations with MPS event publishing.

pub mod block;
pub mod event;
pub mod object_meta;
pub mod tab;
pub mod window;
pub mod workspace;

// Re-export all public APIs so callers can continue using `wcore::function_name`.
pub use block::*;
#[allow(unused_imports)]
pub use event::*;
pub use tab::*;
pub use window::*;
pub use workspace::*;

use uuid::Uuid;

use super::storage::store::Store;
use super::storage::StoreError;
use super::obj::*;

// ---- Core operations ----

/// Ensure initial data is present in the store.
/// Creates a default Client, Window, Workspace, Tab if the store is empty.
/// Returns `true` if this is a first launch (client was just created).
pub fn ensure_initial_data(store: &Store) -> Result<bool, StoreError> {
    let clients = store.get_all::<Client>()?;

    if !clients.is_empty() {
        // Already initialized
        let client = &clients[0];
        if client.tempoid.is_empty() {
            let mut client = client.clone();
            client.tempoid = Uuid::new_v4().to_string();
            store.update(&mut client)?;
        }
        // Check and fix windows
        for window_id in &client.windowids {
            window::check_and_fix_window(store, window_id)?;
        }
        return Ok(false);
    }

    // First launch: create client + window + workspace + tab
    let first_launch = true;

    // Go inserts client first (version 1), then updates TempOID (version 2).
    // We mirror that to keep the version counter in sync.
    let mut client = Client {
        oid: Uuid::new_v4().to_string(),
        windowids: vec![],
        tempoid: String::new(),
        // A new install, and only it, opens on the first start (frontend `view/start`).
        meta: MetaMapType::from_iter([("first_start:state".to_string(), serde_json::json!("pending"))]),
        ..Default::default()
    };

    store.insert(&mut client)?;

    // Separate update for TempOID (matches Go's version 2 update)
    client.tempoid = Uuid::new_v4().to_string();
    store.update(&mut client)?;

    // Create starter workspace
    let ws = create_workspace(store, "Starter workspace")?;

    // Create window pointing to workspace
    let mut win = create_window(store, &ws.oid)?;

    // Seed the window's display name (drives the OS/taskbar title) from
    // AGENTMUX_WINDOW_NAME if the launcher/caller set it. This lets an agent
    // bring up a recognizable instance, e.g. `AGENTMUX_WINDOW_NAME="repro #1503"
    // task dev`. Only applies to a fresh instance's first window (this
    // initial-data path); the runtime `SetWindowName` verb renames later.
    // See SPEC_AGENT_API_FIRST_CLASS_SURFACE_2026_06_17.md §4.4.
    if let Ok(name) = std::env::var("AGENTMUX_WINDOW_NAME") {
        let name = name.trim();
        if !name.is_empty() {
            win.meta.insert(
                "window:displayname".to_string(),
                serde_json::json!(name.chars().take(64).collect::<String>()),
            );
            store.update(&mut win)?;
        }
    }

    // Update client with window ID
    client.windowids.push(win.oid.clone());
    store.update(&mut client)?;

    // Create initial tab in workspace (pinned, matching Go's isInitialLaunch=true)
    let tab = create_tab_with_opts(store, &ws.oid, "", true)?;

    // Seed the default 3-pane launch layout (agent + sysinfo + swarm).
    // Shared with the new-window path so "Open another window"
    // matches first launch.
    seed_default_layout(store, &tab.oid)?;

    Ok(first_launch)
}

/// Seed a tab with the default 3-pane launch layout (agent + sysinfo + swarm):
///
/// ```text
///   ┌────────────────┬──────────────┐
///   │                │   sysinfo    │  size 2 of 10 ≈ 20%
///   │     agent      ├──────────────┤
///   │    (tall)      │              │
///   │                │    swarm     │  size 8 of 10 ≈ 80%
///   │                │              │
///   └────────────────┴──────────────┘
///        50% width         50% width
/// ```
///
/// Connectors and Memory aren't in the starter set (each is one click away in
/// the widget bar) and sysinfo moved above swarm, keeping its previous 20% share
/// of the right column. Supersedes the 4-pane arrangement from
/// SPEC_DEFAULT_WIDGETS_REORDER_2026_08_25.md. Only affects tabs seeded from
/// here — first launch and newly-created windows; an existing persisted
/// layout is untouched.
///
/// Shared by first-launch bootstrap (`ensure_initial_data`) and the new-window
/// path (`server::service`'s `CreateWindow` with an empty workspace) so "Open
/// another window" gets the same starter layout instead of opening blank
/// (regression — see docs/retro/retro-blank-new-window-2026-06-21.md). The tab
/// must already exist with a valid `layoutstate`; both `create_tab_with_opts`
/// and the reducer's `apply_tab_created` provision one.
///
/// `rootnode` is built directly rather than queued via `pendingbackendactions`:
/// the frontend reducer races when draining multiple insert+split actions in one
/// cycle (`layoutPersistence.ts` + `layoutNodeModels.ts::getNodeByBlockId`); a
/// pre-built tree skips the reducer entirely and just renders.
pub(crate) fn seed_default_layout(store: &Store, tab_id: &str) -> Result<(), StoreError> {
    let tab = store.must_get::<Tab>(tab_id)?;

    let mut agent_meta = MetaMapType::new();
    agent_meta.insert("view".to_string(), serde_json::json!("agent"));
    let agent_block = create_block(store, &tab.oid, agent_meta)?;

    let mut swarm_meta = MetaMapType::new();
    swarm_meta.insert("view".to_string(), serde_json::json!("swarm"));
    let swarm_block = create_block(store, &tab.oid, swarm_meta)?;

    let mut sysinfo_meta = MetaMapType::new();
    sysinfo_meta.insert("view".to_string(), serde_json::json!("sysinfo"));
    let sysinfo_block = create_block(store, &tab.oid, sysinfo_meta)?;

    write_default_three_pane_layout(store, tab_id, &agent_block.oid, &swarm_block.oid, &sysinfo_block.oid)
}

/// Write the default 3-pane launch layout (`agent | [sysinfo / swarm]`) into
/// `tab_id`'s `LayoutState`, wrapping three block IDs that the caller has
/// ALREADY created.
///
/// Split out of `seed_default_layout` for the 2nd-window-tear-off desync fix
/// (#1681). `seed_default_layout` creates its blocks store-only via
/// `create_block`, which is correct for first-launch (`ensure_initial_data`
/// runs before bootstrap loads SQLite into the in-memory reducer `srv_state`).
/// But the post-bootstrap "open another window" path (`service.rs` CreateWindow)
/// must create the blocks THROUGH THE REDUCER so they also land in `srv_state`;
/// otherwise the new window's blocks live only in SQLite, the frontend renders
/// them, and `TearOffBlock` rejects them as "block not found" (the reducer never
/// saw them). Both callers share this one function for the tree shape so the
/// layout can never drift between the two paths.
pub(crate) fn write_default_three_pane_layout(
    store: &Store,
    tab_id: &str,
    agent_block_id: &str,
    swarm_block_id: &str,
    sysinfo_block_id: &str,
) -> Result<(), StoreError> {
    let tab = store.must_get::<Tab>(tab_id)?;
    let (rootnode, focused_node_id) =
        default_three_pane_tree(agent_block_id, swarm_block_id, sysinfo_block_id);
    let mut layout = store.must_get::<LayoutState>(&tab.layoutstate)?;
    layout.rootnode = Some(rootnode);
    layout.focusednodeid = focused_node_id;
    layout.pendingbackendactions = None;
    store.update(&mut layout)?;
    Ok(())
}

/// Pure builder for the default 3-pane tree (`agent | [sysinfo / swarm]`).
/// Returns `(rootnode, focused_node_id)`. Shared by
/// the pre-bootstrap store-direct writer above (first launch — reducer not
/// hydrated yet) and the post-bootstrap reducer-routed CreateWindow seed
/// (SPEC_864 Phase 3, `seed_layout_via_reducer`), so the layout shape can
/// never drift between the two paths.
///
/// Parameter order is semantic (agent/swarm/sysinfo), NOT top-to-bottom
/// display order — sysinfo renders above swarm in the right column. Callers
/// that build their block list positionally must keep passing them by
/// meaning, not by visual position.
pub fn default_three_pane_tree(
    agent_block_id: &str,
    swarm_block_id: &str,
    sysinfo_block_id: &str,
) -> (LayoutNode, String) {
    // Node IDs for each tree position. Leaves get their own node IDs distinct
    // from the block IDs they wrap.
    let agent_node_id = Uuid::new_v4().to_string();
    let swarm_node_id = Uuid::new_v4().to_string();
    let sysinfo_node_id = Uuid::new_v4().to_string();
    let right_col_id = Uuid::new_v4().to_string();
    let root_id = Uuid::new_v4().to_string();

    // Phase E.4.B Phase 2 — typed LayoutNode (was inline JSON).
    let rootnode = LayoutNode {
        id: root_id,
        flex_direction: FlexDirection::Row,
        size: 10.0,
        data: None,
        children: vec![
            LayoutNode {
                id: agent_node_id.clone(),
                flex_direction: FlexDirection::Column,
                size: 5.0,
                children: Vec::new(),
                data: Some(LayoutNodeData {
                    block_id: agent_block_id.to_string(),
                    ..Default::default()
                }),
                ..Default::default()
            },
            LayoutNode {
                id: right_col_id,
                flex_direction: FlexDirection::Column,
                size: 5.0,
                children: vec![
                    // sysinfo (CPU) sits ABOVE swarm, keeping the same 20%
                    // share of the right column it had in the 4-pane layout.
                    LayoutNode {
                        id: sysinfo_node_id,
                        flex_direction: FlexDirection::Row,
                        size: 2.0,
                        children: Vec::new(),
                        data: Some(LayoutNodeData {
                            block_id: sysinfo_block_id.to_string(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                    LayoutNode {
                        id: swarm_node_id,
                        flex_direction: FlexDirection::Row,
                        size: 8.0,
                        children: Vec::new(),
                        data: Some(LayoutNodeData {
                            block_id: swarm_block_id.to_string(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                ],
                data: None,
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    (rootnode, agent_node_id)
}

/// Pure builder for a single-pane tree wrapping exactly one block — no
/// splits. Used by the post-bootstrap CreateWindow seed
/// (`handle_create_window`) when the caller supplies a specific `seed_view`
/// (e.g. "Open in New Window" on a widget) instead of wanting the default
/// 3-pane launch layout — the new window's sole pane is the requested
/// widget, not that widget plus the default agent/swarm/sysinfo split.
pub fn single_leaf_tree(block_id: &str) -> (LayoutNode, String) {
    let node_id = Uuid::new_v4().to_string();
    let rootnode = LayoutNode {
        id: node_id.clone(),
        flex_direction: FlexDirection::Column,
        size: 10.0,
        children: Vec::new(),
        data: Some(LayoutNodeData {
            block_id: block_id.to_string(),
            ..Default::default()
        }),
        ..Default::default()
    };
    (rootnode, node_id)
}

/// Get the singleton client record.
pub fn get_client(store: &Store) -> Result<Client, StoreError> {
    let clients = store.get_all::<Client>()?;
    clients.into_iter().next().ok_or(StoreError::NotFound)
}

// ====================================================================
// Tests
// ====================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn make_store() -> Store {
        Store::open_in_memory().unwrap()
    }

    #[test]
    fn test_ensure_initial_data_first_launch() {
        let store = make_store();
        let first = ensure_initial_data(&store).unwrap();
        assert!(first);

        // Should have created client, window, workspace, tab
        let client = get_client(&store).unwrap();
        assert_eq!(client.windowids.len(), 1);
        assert!(!client.tempoid.is_empty());
        assert_eq!(client.meta.get("first_start:state").and_then(|v| v.as_str()), Some("pending"));

        let windows = store.get_all::<Window>().unwrap();
        assert_eq!(windows.len(), 1);
        // Window should have pos:{0,0} and winsize:{0,0} (matching Go)
        assert_eq!(windows[0].pos.x, 0);
        assert_eq!(windows[0].pos.y, 0);
        assert_eq!(windows[0].winsize.width, 0);
        assert_eq!(windows[0].winsize.height, 0);

        let workspaces = store.get_all::<Workspace>().unwrap();
        assert_eq!(workspaces.len(), 1);
        assert_eq!(workspaces[0].name, "Starter workspace");
        // Starter tab should be pinned (matching Go's isInitialLaunch=true)
        assert_eq!(workspaces[0].pinnedtabids.len(), 1);
        assert_eq!(workspaces[0].tabids.len(), 0);

        let tabs = store.get_all::<Tab>().unwrap();
        assert_eq!(tabs.len(), 1);
        // Tab should be named "Tab 1" (per SPEC_TAB_GAPS_AND_NAMING_2026_04_25 —
        // auto-generated tabs use the `Tab N` convention, not the older
        // `Untitled1` name; revised from plain `tabN` 2026-09-02).
        assert_eq!(tabs[0].name, "Tab 1");
    }

    #[test]
    fn test_ensure_initial_data_idempotent() {
        let store = make_store();
        let first = ensure_initial_data(&store).unwrap();
        assert!(first);

        let second = ensure_initial_data(&store).unwrap();
        assert!(!second);

        // Should still have exactly 1 client
        assert_eq!(store.count::<Client>().unwrap(), 1);
    }

    #[test]
    fn test_create_and_delete_workspace() {
        let store = make_store();
        let ws = create_workspace(&store, "Test WS").unwrap();
        assert_eq!(ws.name, "Test WS");

        // Create tabs in workspace
        let t1 = create_tab(&store, &ws.oid).unwrap();
        let t2 = create_tab(&store, &ws.oid).unwrap();

        let ws = get_workspace(&store, &ws.oid).unwrap();
        assert_eq!(ws.tabids.len(), 2);

        // Delete workspace cascades to tabs
        let t1_oid = t1.oid.clone();
        let t2_oid = t2.oid.clone();
        delete_workspace(&store, &ws.oid).unwrap();
        assert!(store.get::<Workspace>(&ws.oid).unwrap().is_none());
        assert!(store.get::<Tab>(&t1_oid).unwrap().is_none());
        assert!(store.get::<Tab>(&t2_oid).unwrap().is_none());
    }

    #[test]
    fn test_create_and_delete_tab() {
        let store = make_store();
        let ws = create_workspace(&store, "WS").unwrap();
        let tab1 = create_tab(&store, &ws.oid).unwrap();
        let tab2 = create_tab(&store, &ws.oid).unwrap();

        let ws = get_workspace(&store, &ws.oid).unwrap();
        assert_eq!(ws.tabids.len(), 2);
        assert_eq!(ws.activetabid, tab1.oid);

        // Delete active tab — active should switch to tab2
        delete_tab(&store, &ws.oid, &tab1.oid).unwrap();
        let ws = get_workspace(&store, &ws.oid).unwrap();
        assert_eq!(ws.tabids.len(), 1);
        assert_eq!(ws.activetabid, tab2.oid);
    }

    #[test]
    fn test_create_and_delete_block() {
        let store = make_store();
        let ws = create_workspace(&store, "WS").unwrap();
        let tab = create_tab(&store, &ws.oid).unwrap();

        let mut meta = MetaMapType::new();
        meta.insert("view".to_string(), serde_json::json!("term"));
        let block = create_block(&store, &tab.oid, meta).unwrap();

        let tab = store.must_get::<Tab>(&tab.oid).unwrap();
        assert_eq!(tab.blockids.len(), 1);
        assert_eq!(tab.blockids[0], block.oid);

        let loaded = store.must_get::<Block>(&block.oid).unwrap();
        assert_eq!(loaded.parentoref, format!("tab:{}", tab.oid));
        assert_eq!(loaded.meta.get("view").unwrap(), "term");

        delete_block(&store, &tab.oid, &block.oid).unwrap();
        assert!(store.get::<Block>(&block.oid).unwrap().is_none());
        let tab = store.must_get::<Tab>(&tab.oid).unwrap();
        assert!(tab.blockids.is_empty());
    }

    /// Several agents of a tab shut down in the same instant: the tab lists no pane that is gone, and none is lost.
    #[test]
    fn panes_deleted_and_made_at_the_same_moment_leave_the_tab_listing_just_those_that_are_there() {
        let store = make_store();
        let ws = create_workspace(&store, "WS").unwrap();
        for _ in 0..20 {
            let tab_id = create_tab(&store, &ws.oid).unwrap().oid;
            let old: Vec<String> = (0..8).map(|_| create_block(&store, &tab_id, MetaMapType::new()).unwrap().oid).collect();
            let at_once = std::sync::Barrier::new(old.len());
            let mut made: Vec<String> = std::thread::scope(|s| {
                let (store, tab_id, at_once) = (&store, &tab_id, &at_once);
                let threads: Vec<_> = old
                    .iter()
                    .map(|id| {
                        s.spawn(move || {
                            at_once.wait();
                            delete_block(store, tab_id, id).unwrap();
                            create_block(store, tab_id, MetaMapType::new()).unwrap().oid
                        })
                    })
                    .collect();
                threads.into_iter().map(|t| t.join().unwrap()).collect()
            });
            let mut listed = store.must_get::<Tab>(&tab_id).unwrap().blockids;
            made.sort();
            listed.sort();
            assert_eq!(listed, made);
        }
    }

    #[test]
    fn seed_default_layout_creates_three_pane_layout() {
        // Regression: "Open another window" opened blank because new windows
        // never received the default layout (only first launch did). This is
        // the shared primitive both paths now use.
        // See docs/retro/retro-blank-new-window-2026-06-21.md.
        let store = make_store();
        let ws = create_workspace(&store, "WS").unwrap();
        let tab = create_tab(&store, &ws.oid).unwrap();
        assert!(tab.blockids.is_empty(), "fresh tab starts blank");
        let layout = store.must_get::<LayoutState>(&tab.layoutstate).unwrap();
        assert!(layout.rootnode.is_none(), "fresh tab has no layout");

        seed_default_layout(&store, &tab.oid).unwrap();

        // 3 blocks: agent + swarm + sysinfo. Connectors and Memory are deliberately
        // NOT seeded — both stay reachable from the widget bar.
        let tab = store.must_get::<Tab>(&tab.oid).unwrap();
        assert_eq!(tab.blockids.len(), 3, "agent + swarm + sysinfo");
        let views: Vec<String> = tab
            .blockids
            .iter()
            .map(|bid| {
                store
                    .must_get::<Block>(bid)
                    .unwrap()
                    .meta
                    .get("view")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string()
            })
            .collect();
        assert!(views.contains(&"agent".to_string()));
        assert!(views.contains(&"swarm".to_string()));
        assert!(views.contains(&"sysinfo".to_string()));
        for view in ["connectors", "memory"] {
            assert!(!views.contains(&view.to_string()), "{view} must not be seeded");
        }

        // Layout populated (the regression was new windows getting rootnode=None).
        let layout = store.must_get::<LayoutState>(&tab.layoutstate).unwrap();
        assert!(layout.rootnode.is_some(), "rootnode must be populated, not blank");
        assert!(!layout.focusednodeid.is_empty(), "the agent pane starts focused");
    }

    /// The right column is `[sysinfo, swarm]` top-to-bottom — CPU above
    /// swarm, not below it — and sysinfo keeps the 20% share it had in the
    /// old 4-pane layout.
    #[test]
    fn default_three_pane_tree_puts_sysinfo_above_swarm() {
        let (root, focused) = default_three_pane_tree("b-agent", "b-swarm", "b-sysinfo");

        assert_eq!(root.children.len(), 2, "agent | right-column");
        let agent = &root.children[0];
        assert_eq!(agent.data.as_ref().unwrap().block_id, "b-agent");
        assert_eq!(focused, agent.id, "agent pane starts focused");

        let right = &root.children[1];
        assert_eq!(right.flex_direction, FlexDirection::Column);
        assert_eq!(right.children.len(), 2, "sysinfo + swarm only");
        assert_eq!(right.children[0].data.as_ref().unwrap().block_id, "b-sysinfo", "sysinfo on top");
        assert_eq!(right.children[1].data.as_ref().unwrap().block_id, "b-swarm", "swarm below");
        assert_eq!(right.children[0].size, 2.0);
        assert_eq!(right.children[1].size, 8.0);
    }

    #[test]
    fn single_leaf_tree_wraps_exactly_one_block_with_no_split() {
        let (root, focused) = single_leaf_tree("b-widget");

        assert!(root.children.is_empty(), "no split — the root node IS the leaf");
        assert_eq!(root.data.as_ref().unwrap().block_id, "b-widget");
        assert_eq!(focused, root.id, "the sole pane starts focused");
    }

    #[test]
    fn test_focus_window() {
        let store = make_store();
        ensure_initial_data(&store).unwrap();

        let ws = create_workspace(&store, "WS2").unwrap();
        let w2 = create_window(&store, &ws.oid).unwrap();
        let mut client = get_client(&store).unwrap();
        client.windowids.push(w2.oid.clone());
        store.update(&mut client).unwrap();

        // w2 should be last, focus should move it first
        focus_window(&store, &w2.oid).unwrap();
        let client = get_client(&store).unwrap();
        assert_eq!(client.windowids[0], w2.oid);
    }

    #[test]
    fn test_resolve_block_id_prefix() {
        let store = make_store();
        let ws = create_workspace(&store, "WS").unwrap();
        let tab = create_tab(&store, &ws.oid).unwrap();

        let meta = MetaMapType::new();
        let block = create_block(&store, &tab.oid, meta).unwrap();
        let prefix = &block.oid[..8];

        let resolved = resolve_block_id_from_prefix(&store, &tab.oid, prefix).unwrap();
        assert_eq!(resolved, block.oid);

        // Non-matching prefix
        let result = resolve_block_id_from_prefix(&store, &tab.oid, "00000000");
        assert!(result.is_err());
    }

    #[test]
    fn test_list_workspaces() {
        let store = make_store();
        create_workspace(&store, "WS1").unwrap();
        create_workspace(&store, "WS2").unwrap();
        create_workspace(&store, "WS3").unwrap();

        let all = list_workspaces(&store).unwrap();
        assert_eq!(all.len(), 3);
    }

    #[test]
    fn test_check_and_fix_window_missing_workspace() {
        let store = make_store();
        // Create a window pointing to a non-existent workspace
        let mut window = Window {
            oid: Uuid::new_v4().to_string(),
            workspaceid: "nonexistent".to_string(),
            pos: Point { x: 0, y: 0 },
            winsize: WinSize {
                width: 800,
                height: 600,
            },
            meta: MetaMapType::new(),
            ..Default::default()
        };
        store.insert(&mut window).unwrap();

        window::check_and_fix_window(&store, &window.oid).unwrap();

        // Should have created a new workspace and pointed window to it
        let fixed = store.must_get::<Window>(&window.oid).unwrap();
        assert_ne!(fixed.workspaceid, "nonexistent");
        let ws = store.must_get::<Workspace>(&fixed.workspaceid).unwrap();
        assert_eq!(ws.tabids.len(), 1); // should have created a tab too
    }
}
