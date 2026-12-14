// Copyright 2024-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// `pane_open_reducer_tests`, moved out of server/app_api/mod.rs unchanged
// (SPEC_LARGE_FILE_MODULE_ANALYSIS_2026_09_30.md §4, item 9).

use super::*;
use crate::backend::rpc_types::CommandPaneOpenData;
use crate::server::tests::{dispatch_apply, test_state};
use agentmux_common::ipc::{Command, Event};

/// Regression for #1681: the docked `pane.open` path created its block
/// store-only (`wcore::create_block`), so the block was absent from the
/// reducer's `state.blocks` and a later TearOffBlock / RedockFloatingPane
/// was rejected "block not found". Assert the block now lands in `srv_state`
/// and a tear-off of the freshly-opened pane succeeds end-to-end.
#[tokio::test]
async fn docked_pane_open_block_is_in_reducer_and_tears_off() {
    let state = test_state();

    // Workspace + tab through the reducer (→ srv_state AND, via apply, mstore).
    let ws_evs = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() }).await;
    let ws_id = ws_evs
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_evs = dispatch_apply(
        &state,
        Command::CreateTab { workspace_id: ws_id.clone(), name: "t".into() },
    )
    .await;
    let tab_id = tab_evs
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();

    // Open a docked sysinfo pane (no required args).
    let cmd = CommandPaneOpenData {
        view: "sysinfo".into(),
        file: None,
        url: None,
        cwd: None,
        title: None,
        tab_id: Some(tab_id.clone()),
        origin_tab_id: None,
        split_direction: None,
        split_reference_block_id: None,
        focus: None,
        tree_expanded: None,
        floating: None,
        meta: None,
        skip_placement: None,
        stack_onto_block_id: None,
        reuse_editor_pane: None,
        target_block_id: None,
        from_link: None,
        message_of: None,
        follow_folder: None,
        viewer: None,
        offset: None,
        page: None,
        select: None,
        line: None,
        new: None,
        connection: None,
        auth: None,
        ..Default::default()
    };
    let res = open_pane(&state, cmd).await.expect("open_pane docked");

    // The block is now visible to the reducer (was the bug: store-only).
    {
        let s = state.srv_state.lock().await;
        assert!(
            s.blocks.contains_key(&res.block_id),
            "docked pane.open block must be tracked in srv_state"
        );
    }

    // And tearing it off no longer hits "block not found".
    let r = crate::sagas::tear_off_block::run(
        &state,
        res.block_id.clone(),
        tab_id.clone(),
        ws_id.clone(),
    )
    .await;
    assert!(r.is_ok(), "tear-off of an opened pane must succeed, got: {:?}", r.err());
}

/// In-pane tabs (SPEC_PANE_TAB_STRIP_AGENT_TERMINAL_2026_07_20.md §4.2):
/// `skip_placement` must create a reducer-tracked block (same as the
/// docked path) but leave the tab's layout tree completely untouched —
/// the caller is about to attach it to an existing leaf's block-stack,
/// not give it its own tile.
#[tokio::test]
async fn stack_onto_block_id_creates_the_block_as_a_tab_of_that_pane() {
    // SPEC_PANE_TABS_REDUCER_COMMANDS_2026_09_18.md §3.3: created and
    // placed in one step, plus a queued `stackpush` for the frontend.
    let state = test_state();
    let ws_id = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_id = dispatch_apply(&state, Command::CreateTab { workspace_id: ws_id, name: "t".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    let anchor = dispatch_apply(
        &state,
        Command::CreateBlock { tab_id: tab_id.clone(), meta: serde_json::json!({ "view": "agent" }) },
    )
    .await
    .iter()
    .find_map(|e| match e {
        Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
        _ => None,
    })
    .unwrap();
    dispatch_apply(
        &state,
        Command::LayoutSetTree {
            tab_id: tab_id.clone(),
            new_tree: Some(agentmux_common::LayoutNode {
                id: "pane".into(),
                data: Some(agentmux_common::LayoutNodeData { block_id: anchor.clone(), ..Default::default() }),
                ..Default::default()
            }),
            correlation_id: String::new(),
            slices: None,
        },
    )
    .await;

    let cmd = CommandPaneOpenData {
        view: "agent".into(),
        file: None,
        url: None,
        cwd: None,
        title: None,
        tab_id: None,
        origin_tab_id: None,
        split_direction: None,
        split_reference_block_id: None,
        focus: None,
        tree_expanded: None,
        floating: None,
        meta: Some({
            let mut m = MetaMapType::new();
            m.insert("view".to_string(), serde_json::json!("agent"));
            m
        }),
        skip_placement: None,
        stack_onto_block_id: Some(anchor.clone()),
        reuse_editor_pane: None,
        target_block_id: None,
        from_link: None,
        message_of: None,
        follow_folder: None,
        viewer: None,
        offset: None,
        page: None,
        select: None,
        line: None,
        new: None,
        connection: None,
        auth: None,
        ..Default::default()
    };
    let res = open_pane(&state, cmd).await.expect("open_pane stack_onto_block_id");
    assert!(res.created);
    assert_eq!(res.tab_id, tab_id, "tab derived from the target block");

    {
        let s = state.srv_state.lock().await;
        assert!(s.tabs[&tab_id].block_ids.contains(&res.block_id));
        let data = s.tabs[&tab_id].rootnode.as_ref().unwrap().data.clone().unwrap();
        assert_eq!(data.block_stack, vec![anchor.clone(), res.block_id.clone()]);
        assert_eq!(data.block_id, res.block_id, "the new tab is visible");
    }
    let tab = state.mstore.must_get::<crate::backend::obj::Tab>(&tab_id).unwrap();
    let layout = state.mstore.must_get::<crate::backend::obj::LayoutState>(&tab.layoutstate).unwrap();
    let actions = layout.pendingbackendactions.unwrap_or_default();
    assert!(
        actions.iter().any(|a| a.actiontype == "stackpush" && a.blockid == res.block_id && a.targetblockid == anchor),
        "frontend told via a queued stackpush: {actions:?}"
    );
    // The persisted tree agrees with the reducer (single writer).
    let persisted = layout.rootnode.expect("tree persisted");
    assert_eq!(persisted.data.unwrap().block_stack, vec![anchor, res.block_id]);
}

// ── pane.moveTab (SPEC_PANE_TAB_DRAG_AND_DROP_2026_09_19.md §4.1, Phase 3) ──

async fn seed_stacked_pane(state: &AppState, stack: &[&str]) -> (String, Vec<String>) {
    let ws_id = dispatch_apply(state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_id = dispatch_apply(state, Command::CreateTab { workspace_id: ws_id, name: "t".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    let mut block_ids = Vec::new();
    for _ in stack {
        let id = dispatch_apply(state, Command::CreateBlock { tab_id: tab_id.clone(), meta: serde_json::Value::Null })
            .await
            .iter()
            .find_map(|e| match e {
                Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
                _ => None,
            })
            .unwrap();
        block_ids.push(id);
    }
    dispatch_apply(
        state,
        Command::LayoutSetTree {
            tab_id: tab_id.clone(),
            new_tree: Some(agentmux_common::LayoutNode {
                id: "pane".into(),
                data: Some(agentmux_common::LayoutNodeData {
                    block_id: block_ids[0].clone(),
                    block_stack: block_ids.clone(),
                    active_block_id: block_ids[0].clone(),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            correlation_id: String::new(),
            slices: None,
        },
    )
    .await;
    (tab_id, block_ids)
}

#[tokio::test]
async fn move_tab_reorders_within_the_same_pane_and_queues_a_stackmove() {
    let state = test_state();
    let (tab_id, blocks) = seed_stacked_pane(&state, &["a", "b", "c"]).await;
    let (a, b, c) = (blocks[0].clone(), blocks[1].clone(), blocks[2].clone());

    move_tab(
        &state,
        CommandPaneMoveTabData {
            block_id: c.clone(),
            target_block_id: b.clone(),
            position: "before".into(),
            activate: false,
            action_id: None,
        },
    )
    .await
    .expect("move_tab reorder");

    let s = state.srv_state.lock().await;
    let data = s.tabs[&tab_id].rootnode.as_ref().unwrap().data.clone().unwrap();
    assert_eq!(data.block_stack, vec![a, c.clone(), b]);
    drop(s);

    let tab = state.mstore.must_get::<crate::backend::obj::Tab>(&tab_id).unwrap();
    let layout = state.mstore.must_get::<crate::backend::obj::LayoutState>(&tab.layoutstate).unwrap();
    let actions = layout.pendingbackendactions.unwrap_or_default();
    assert!(
        actions.iter().any(|a| a.actiontype == "stackmove"
            && a.blockid == c
            && a.targetblockid == blocks[1]
            && a.position == "before"
            && !a.focused), // activate: false rides on `focused` — see queue_target_stack_move's doc comment
        "frontend told via a queued stackmove: {actions:?}"
    );
}

// Phase 4 (SPEC_PANE_TAB_DRAG_AND_DROP_2026_09_19.md §3.4): a cross-pane
// target is now accepted — Codex P2 on PR #3444 had this rejected
// through Phase 3, until the frontend's pending-action handler could
// correctly mirror a cross-leaf "stackmove" to other windows/tabs
// (layoutPersistence.ts, via moveMemberAcrossStacks). That gap is
// closed; this test replaces the old rejection test.
#[tokio::test]
async fn move_tab_moves_a_tab_across_panes_and_queues_a_cross_pane_stackmove() {
    let state = test_state();
    let ws_id = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_id = dispatch_apply(&state, Command::CreateTab { workspace_id: ws_id, name: "t".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    let mut ids = Vec::new();
    for _ in 0..3 {
        let id = dispatch_apply(&state, Command::CreateBlock { tab_id: tab_id.clone(), meta: serde_json::Value::Null })
            .await
            .iter()
            .find_map(|e| match e {
                Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
                _ => None,
            })
            .unwrap();
        ids.push(id);
    }
    // Pane A is a real 2-member stack (so the source leaf survives the
    // move — a solo-member source, whose pane is removed, is covered by
    // the dedicated only-tab test below).
    let (a1, a2, b) = (ids[0].clone(), ids[1].clone(), ids[2].clone());
    dispatch_apply(
        &state,
        Command::LayoutSetTree {
            tab_id: tab_id.clone(),
            new_tree: Some(agentmux_common::LayoutNode {
                id: "root".into(),
                children: vec![
                    agentmux_common::LayoutNode {
                        id: "pane-a".into(),
                        data: Some(agentmux_common::LayoutNodeData {
                            block_id: a1.clone(),
                            block_stack: vec![a1.clone(), a2.clone()],
                            active_block_id: a1.clone(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                    agentmux_common::LayoutNode {
                        id: "pane-b".into(),
                        data: Some(agentmux_common::LayoutNodeData { block_id: b.clone(), ..Default::default() }),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }),
            correlation_id: String::new(),
            slices: None,
        },
    )
    .await;

    move_tab(
        &state,
        CommandPaneMoveTabData {
            block_id: a2.clone(),
            target_block_id: b.clone(),
            position: "end".into(),
            activate: true,
            action_id: None,
        },
    )
    .await
    .expect("cross-pane move_tab");

    let tree = state.srv_state.lock().await.tabs[&tab_id].rootnode.clone().unwrap();
    let pane_a = tree.children[0].data.as_ref().unwrap();
    assert_eq!(pane_a.block_stack, vec![a1], "removed from the source pane");
    let pane_b = tree.children[1].data.as_ref().unwrap();
    assert_eq!(pane_b.block_stack, vec![b.clone(), a2.clone()]);
    assert_eq!((pane_b.block_id.as_str(), pane_b.active_block_id.as_str()), (a2.as_str(), a2.as_str()));

    let tab = state.mstore.must_get::<crate::backend::obj::Tab>(&tab_id).unwrap();
    let layout = state.mstore.must_get::<crate::backend::obj::LayoutState>(&tab.layoutstate).unwrap();
    let actions = layout.pendingbackendactions.unwrap_or_default();
    assert!(
        actions.iter().any(|a| a.actiontype == "stackmove" && a.blockid == a2 && a.targetblockid == b && a.focused),
        "frontend told via a queued cross-pane stackmove: {actions:?}"
    );
}

#[tokio::test]
async fn move_tab_of_a_panes_only_tab_moves_it_and_removes_the_emptied_pane() {
    // Both panes live in the SAME tab (LayoutStackMove operates within
    // one tab's tree) — a solo-block leaf and a two-member stacked leaf
    // as siblings under one root. Moving the solo pane's only tab empties
    // it, so the pane goes and the block lives on in the destination.
    // SPEC_PANE_TAB_DRAG_LANDING_FLASH_AND_LAST_TAB_CLOSE_2026_09_24.md §4.
    let state = test_state();
    let ws_id = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_id = dispatch_apply(&state, Command::CreateTab { workspace_id: ws_id, name: "t".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    let mut ids = Vec::new();
    for _ in 0..3 {
        let id = dispatch_apply(&state, Command::CreateBlock { tab_id: tab_id.clone(), meta: serde_json::Value::Null })
            .await
            .iter()
            .find_map(|e| match e {
                Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
                _ => None,
            })
            .unwrap();
        ids.push(id);
    }
    let (solo, x, y) = (ids[0].clone(), ids[1].clone(), ids[2].clone());
    dispatch_apply(
        &state,
        Command::LayoutSetTree {
            tab_id: tab_id.clone(),
            new_tree: Some(agentmux_common::LayoutNode {
                id: "root".into(),
                children: vec![
                    agentmux_common::LayoutNode {
                        id: "solo-pane".into(),
                        data: Some(agentmux_common::LayoutNodeData { block_id: solo.clone(), ..Default::default() }),
                        ..Default::default()
                    },
                    agentmux_common::LayoutNode {
                        id: "dst-pane".into(),
                        data: Some(agentmux_common::LayoutNodeData {
                            block_id: x.clone(),
                            block_stack: vec![x.clone(), y.clone()],
                            active_block_id: x.clone(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }),
            correlation_id: String::new(),
            slices: None,
        },
    )
    .await;

    move_tab(
        &state,
        CommandPaneMoveTabData {
            block_id: solo.clone(),
            target_block_id: y.clone(),
            position: "end".into(),
            activate: true,
            action_id: None,
        },
    )
    .await
    .expect("moving a pane's only tab into another pane succeeds");

    let (tree, block_survives) = {
        let srv = state.srv_state.lock().await;
        (srv.tabs[&tab_id].rootnode.clone().unwrap(), srv.blocks.contains_key(&solo))
    };
    // The emptied pane is gone and the root collapsed onto the only
    // remaining leaf (delete_node's single-child collapse).
    assert!(tree.children.is_empty(), "one pane left: {tree:?}");
    let dst = tree.data.as_ref().expect("root is now the destination leaf");
    assert_eq!(dst.block_stack, vec![x.clone(), y.clone(), solo.clone()]);
    assert_eq!((dst.block_id.as_str(), dst.active_block_id.as_str()), (solo.as_str(), solo.as_str()));
    assert!(block_survives, "a move, not a close: the block itself must not be deleted");

    let tab = state.mstore.must_get::<crate::backend::obj::Tab>(&tab_id).unwrap();
    let layout = state.mstore.must_get::<crate::backend::obj::LayoutState>(&tab.layoutstate).unwrap();
    assert_eq!(layout.rootnode.as_ref(), Some(&tree), "db_layout persisted the post-move tree");
    let actions = layout.pendingbackendactions.unwrap_or_default();
    assert!(
        actions.iter().any(|a| a.actiontype == "stackmove" && a.blockid == solo && a.targetblockid == y),
        "other windows told via a queued stackmove: {actions:?}"
    );
}

#[tokio::test]
async fn skip_placement_creates_block_without_touching_the_layout_tree() {
    let state = test_state();

    let ws_evs = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() }).await;
    let ws_id = ws_evs
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_evs = dispatch_apply(
        &state,
        Command::CreateTab { workspace_id: ws_id.clone(), name: "t".into() },
    )
    .await;
    let tab_id = tab_evs
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();

    // A fresh tab has no layout tree yet — confirm that baseline before
    // asserting skip_placement doesn't add one.
    {
        let s = state.srv_state.lock().await;
        assert!(s.tabs.get(&tab_id).unwrap().rootnode.is_none());
    }

    let cmd = CommandPaneOpenData {
        view: "agent".into(),
        file: None,
        url: None,
        cwd: None,
        title: None,
        tab_id: Some(tab_id.clone()),
        origin_tab_id: None,
        split_direction: None,
        split_reference_block_id: None,
        focus: None,
        tree_expanded: None,
        floating: None,
        meta: Some({
            let mut m = MetaMapType::new();
            m.insert("view".to_string(), serde_json::json!("agent"));
            m
        }),
        skip_placement: Some(true),
        stack_onto_block_id: None,
        reuse_editor_pane: None,
        target_block_id: None,
        from_link: None,
        message_of: None,
        follow_folder: None,
        viewer: None,
        offset: None,
        page: None,
        select: None,
        line: None,
        new: None,
        connection: None,
        auth: None,
        ..Default::default()
    };
    let res = open_pane(&state, cmd).await.expect("open_pane skip_placement");
    assert!(res.created);

    let s = state.srv_state.lock().await;
    assert!(
        s.blocks.contains_key(&res.block_id),
        "skip_placement block must still be tracked in srv_state"
    );
    assert!(
        s.tabs.get(&tab_id).unwrap().rootnode.is_none(),
        "skip_placement must not place the block into the tab's layout tree"
    );
}

fn editor_open_cmd(
    tab_id: Option<String>,
    file: &str,
    split_reference_block_id: Option<String>,
    reuse_editor_pane: Option<bool>,
) -> CommandPaneOpenData {
    CommandPaneOpenData {
        view: "editor".into(),
        file: Some(file.to_string()),
        url: None,
        cwd: None,
        title: None,
        tab_id,
        origin_tab_id: None,
        split_direction: None,
        split_reference_block_id,
        focus: None,
        tree_expanded: None,
        floating: None,
        meta: None,
        skip_placement: None,
        stack_onto_block_id: None,
        reuse_editor_pane,
        target_block_id: None,
        from_link: None,
        message_of: None,
        follow_folder: None,
        viewer: None,
        offset: None,
        page: None,
        select: None,
        line: None,
        new: None,
        connection: None,
        auth: None,
        ..Default::default()
    }
}

/// No existing Editor pane in the caller's tab → today's unchanged
/// behavior: a new block is created (SPEC_EDITOR_MCP_OPEN_BLANK_PREVIEW_AND_PANE_REUSE_2026_08_03.md
/// Part 2's fall-through path).
#[tokio::test]
async fn open_editor_creates_new_pane_when_none_exists_in_tab() {
    let state = test_state();

    let ws_evs = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() }).await;
    let ws_id = ws_evs
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_evs = dispatch_apply(
        &state,
        Command::CreateTab { workspace_id: ws_id.clone(), name: "t".into() },
    )
    .await;
    let tab_id = tab_evs
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();

    // A "caller" pane in the tab (stands in for the calling agent's own
    // block) — but no Editor pane exists yet, so reuse must not trigger.
    let caller = open_pane(&state, {
        let mut cmd = editor_open_cmd(Some(tab_id.clone()), "/tmp/unused.txt", None, None);
        cmd.view = "sysinfo".into();
        cmd.file = None;
        cmd
    })
    .await
    .expect("open_pane caller");

    // tab_id passed explicitly (matching this file's other tests) —
    // resolve_tab_id's separate "first workspace" fallback is exercised
    // by test_state()'s own seeded default workspace/tab and isn't part
    // of what this test is checking.
    let cmd = editor_open_cmd(Some(tab_id), "/tmp/a.md", Some(caller.block_id.clone()), Some(true));
    let res = open_pane(&state, cmd).await.expect("open_pane editor");
    assert!(res.created, "must create a new Editor pane when none exists in the tab");
    assert_ne!(res.block_id, caller.block_id);
}

/// An agent that always passes `collapse_tree` (`tree_expanded: Some(false)`) still gets the
/// Editor pane its tab has: the option shapes only a pane the call creates (it once bypassed reuse,
/// which made a new Editor pane on every open).
#[tokio::test]
async fn open_editor_reuses_the_pane_even_with_collapse_tree() {
    let (state, tab_id, caller, existing_editor) = tab_with_caller_and_editor().await;
    show_panes(&state, &tab_id, &[&caller.block_id, &existing_editor.block_id]).await;

    let mut cmd = editor_open_cmd(None, "/tmp/collapsed.md", Some(caller.block_id.clone()), Some(true));
    cmd.tree_expanded = Some(false);
    let res = open_pane(&state, cmd).await.expect("open_pane collapse_tree request");
    assert!(!res.created, "collapse_tree must not force a new Editor pane");
    assert_eq!(res.block_id, existing_editor.block_id);
}

/// A tab, a caller pane in it (an agent's stand-in) and an Editor pane, none placed in the layout.
async fn tab_with_caller_and_editor() -> (AppState, String, PaneOpenResult, PaneOpenResult) {
    let state = test_state();
    let ws_evs = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() }).await;
    let ws_id = ws_evs
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_evs = dispatch_apply(&state, Command::CreateTab { workspace_id: ws_id, name: "t".into() }).await;
    let tab_id = tab_evs
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    let caller = open_pane(&state, {
        let mut cmd = editor_open_cmd(Some(tab_id.clone()), "/tmp/unused.txt", None, None);
        cmd.view = "sysinfo".into();
        cmd.file = None;
        cmd
    })
    .await
    .expect("open_pane caller");
    let editor = open_pane(&state, editor_open_cmd(Some(tab_id.clone()), "/tmp/existing.md", None, None))
        .await
        .expect("open_pane existing editor");
    (state, tab_id, caller, editor)
}

async fn set_tree(state: &AppState, tab_id: &str, root: agentmux_common::LayoutNode) {
    dispatch_apply(
        state,
        Command::LayoutSetTree {
            tab_id: tab_id.to_string(),
            new_tree: Some(root),
            correlation_id: String::new(),
            slices: None,
        },
    )
    .await;
}

fn leaf_of(id: &str, block: &str) -> agentmux_common::LayoutNode {
    agentmux_common::LayoutNode {
        id: id.into(),
        data: Some(agentmux_common::LayoutNodeData { block_id: block.into(), ..Default::default() }),
        ..Default::default()
    }
}

/// An Editor the user can't see is still the Editor to reuse, not a reason for a second one: a
/// minimized pane (the editor shows it again when it takes the file), a pane behind a magnified
/// one, and a background tab of a pane stack, which srv brings to the front because a tab that is
/// not showing never takes the file.
#[tokio::test]
async fn open_editor_reuses_an_editor_that_is_minimized_or_behind_another_tab() {
    // Minimized.
    let (state, tab_id, caller, editor) = tab_with_caller_and_editor().await;
    let mut chip = leaf_of("e", &editor.block_id);
    chip.minimized = true;
    set_tree(
        &state,
        &tab_id,
        agentmux_common::LayoutNode {
            id: "root".into(),
            children: vec![leaf_of("a", &caller.block_id), chip],
            ..Default::default()
        },
    )
    .await;
    let res = open_pane(
        &state,
        editor_open_cmd(None, "/tmp/m.md", Some(caller.block_id.clone()), Some(true)),
    )
    .await
    .expect("minimized editor");
    assert!(!res.created, "a minimized Editor pane is reused");
    assert_eq!(res.block_id, editor.block_id);

    // A background tab of a stack.
    let (state, tab_id, caller, editor) = tab_with_caller_and_editor().await;
    let mut stack = leaf_of("s", &caller.block_id);
    {
        let data = stack.data.as_mut().unwrap();
        data.block_stack = vec![caller.block_id.clone(), editor.block_id.clone()];
        data.active_block_id = caller.block_id.clone();
    }
    set_tree(&state, &tab_id, agentmux_common::LayoutNode { id: "root".into(), children: vec![stack], ..Default::default() })
        .await;
    let res = open_pane(
        &state,
        editor_open_cmd(None, "/tmp/s.md", Some(caller.block_id.clone()), Some(true)),
    )
    .await
    .expect("stacked editor");
    assert!(!res.created, "an Editor behind another tab of its pane is reused");
    assert_eq!(res.block_id, editor.block_id);
    let s = state.srv_state.lock().await;
    let leaf = crate::backend::layout::find_leaf_containing_block(
        s.tabs.get(&tab_id).unwrap().rootnode.as_ref().unwrap(),
        &editor.block_id,
    )
    .unwrap();
    assert_eq!(leaf.data.as_ref().unwrap().block_id, editor.block_id, "its tab is brought to the front");
}

/// A tab with the caller, an Editor first in layout order inside a group at the top, and an Editor
/// beside the caller: the open goes into the one beside the caller, and `target_block_id` names the other.
async fn tab_with_two_editors() -> (AppState, String, PaneOpenResult, PaneOpenResult, PaneOpenResult) {
    let (state, tab_id, caller, near) = tab_with_caller_and_editor().await;
    let far = open_pane(&state, editor_open_cmd(Some(tab_id.clone()), "/tmp/far.md", None, None))
        .await
        .expect("open_pane second editor");
    let group = |id: &str, children: Vec<agentmux_common::LayoutNode>| agentmux_common::LayoutNode {
        id: id.into(),
        children,
        ..Default::default()
    };
    set_tree(
        &state,
        &tab_id,
        group(
            "root",
            vec![
                group("top", vec![leaf_of("far", &far.block_id)]),
                group("bottom", vec![leaf_of("agent", &caller.block_id), leaf_of("near", &near.block_id)]),
            ],
        ),
    )
    .await;
    (state, tab_id, caller, near, far)
}

#[tokio::test]
async fn open_editor_picks_the_editor_beside_the_caller_over_one_first_in_layout_order() {
    let (state, _tab, caller, near, far) = tab_with_two_editors().await;
    let res = open_pane(&state, editor_open_cmd(None, "/tmp/r.md", Some(caller.block_id.clone()), Some(true)))
        .await
        .expect("open");
    assert!(!res.created);
    assert_eq!(res.block_id, near.block_id, "not {}", far.block_id);
}

#[tokio::test]
async fn open_editor_with_a_target_puts_the_file_in_that_editor() {
    let (state, tab_id, caller, near, far) = tab_with_two_editors().await;
    // No reuse flag and no reference pane are needed: the target says where.
    let mut cmd = editor_open_cmd(None, "/tmp/t.md", None, None);
    cmd.target_block_id = Some(far.block_id.clone());
    let res = open_pane(&state, cmd).await.expect("open into the named editor");
    assert!(!res.created);
    assert_eq!((res.block_id.as_str(), res.tab_id.as_str()), (far.block_id.as_str(), tab_id.as_str()));
    // The file is queued on that editor, not on the other one.
    let queued = |block: &str| {
        let s = state.mstore.get::<crate::backend::obj::Block>(block).unwrap().unwrap();
        s.meta.get("editor:pending_open_files").cloned().unwrap_or_default().to_string()
    };
    assert!(queued(&far.block_id).contains("/tmp/t.md"), "{}", queued(&far.block_id));
    assert!(!queued(&near.block_id).contains("/tmp/t.md"));

    // A target that is not an Editor is an error, never a different pane.
    let mut cmd = editor_open_cmd(None, "/tmp/u.md", Some(caller.block_id.clone()), Some(true));
    cmd.target_block_id = Some(caller.block_id.clone());
    let err = open_pane(&state, cmd).await.unwrap_err();
    assert!(err.starts_with("INVALID_ARG") && err.contains("not an Editor"), "{err}");
    let mut cmd = editor_open_cmd(None, "/tmp/v.md", None, None);
    cmd.target_block_id = Some("no-such-block".into());
    assert!(open_pane(&state, cmd).await.unwrap_err().starts_with("INVALID_ARG"));

    // Nor is it dropped for another option: named and floating is an error.
    let mut cmd = editor_open_cmd(None, "/tmp/w.md", None, None);
    cmd.target_block_id = Some(far.block_id.clone());
    cmd.floating = Some(true);
    assert!(open_pane(&state, cmd).await.unwrap_err().contains("floating"));
}

/// An Editor pane already open in the caller's own tab → reused (file
/// appended to META_PENDING_OPEN_FILES for the pane to drain) instead of
/// spawning a second Editor pane.
/// Puts `blocks` into the tab's layout as side-by-side panes on screen, as
/// the frontend does once it has placed them: editor reuse only considers an
/// editor the tab shows (`find_editor_block`).
async fn show_panes(state: &AppState, tab_id: &str, blocks: &[&String]) {
    let children = blocks
        .iter()
        .enumerate()
        .map(|(i, b)| agentmux_common::LayoutNode {
            id: format!("pane-{i}"),
            data: Some(agentmux_common::LayoutNodeData { block_id: (*b).clone(), ..Default::default() }),
            ..Default::default()
        })
        .collect();
    dispatch_apply(
        state,
        Command::LayoutSetTree {
            tab_id: tab_id.to_string(),
            new_tree: Some(agentmux_common::LayoutNode { id: "root".into(), children, ..Default::default() }),
            correlation_id: String::new(),
            slices: None,
        },
    )
    .await;
}

/// A pane counts as shown when it is not minimized, is the front tab of its stack, and is not
/// behind a magnified pane. Reuse prefers a shown editor; one that is not shown is the fallback
/// (`find_editor_block`).
#[test]
fn only_shown_panes_count_as_shown() {
    use crate::server::app_api::shown_block_ids;
    let leaf = |id: &str, block: &str| agentmux_common::LayoutNode {
        id: id.into(),
        data: Some(agentmux_common::LayoutNodeData { block_id: block.into(), ..Default::default() }),
        ..Default::default()
    };
    let layout = |root: agentmux_common::LayoutNode, magnified: &str| crate::backend::obj::LayoutState {
        rootnode: Some(root),
        magnifiednodeid: magnified.into(),
        ..Default::default()
    };
    let row = |children: Vec<agentmux_common::LayoutNode>| agentmux_common::LayoutNode {
        id: "root".into(),
        children,
        ..Default::default()
    };

    assert_eq!(shown_block_ids(&layout(row(vec![leaf("a", "agent"), leaf("e", "editor")]), "")), vec!["agent", "editor"]);

    let mut minimized = leaf("e", "editor");
    minimized.minimized = true;
    assert_eq!(shown_block_ids(&layout(row(vec![leaf("a", "agent"), minimized]), "")), vec!["agent"]);

    // A stack shows its active member only.
    let mut stacked = leaf("s", "term");
    stacked.data.as_mut().unwrap().block_stack = vec!["editor".into(), "term".into()];
    stacked.data.as_mut().unwrap().active_block_id = "term".into();
    assert_eq!(shown_block_ids(&layout(row(vec![leaf("a", "agent"), stacked]), "")), vec!["agent", "term"]);

    assert_eq!(shown_block_ids(&layout(row(vec![leaf("a", "agent"), leaf("e", "editor")]), "a")), vec!["agent"]);
}

#[tokio::test]
async fn open_editor_reuses_existing_pane_in_callers_tab() {
    let state = test_state();

    let ws_evs = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() }).await;
    let ws_id = ws_evs
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_evs = dispatch_apply(
        &state,
        Command::CreateTab { workspace_id: ws_id.clone(), name: "t".into() },
    )
    .await;
    let tab_id = tab_evs
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();

    // Caller's own pane (e.g. the agent pane that will call OpenEditor).
    let caller = open_pane(&state, {
        let mut cmd = editor_open_cmd(Some(tab_id.clone()), "/tmp/unused.txt", None, None);
        cmd.view = "sysinfo".into();
        cmd.file = None;
        cmd
    })
    .await
    .expect("open_pane caller");

    // An Editor pane already open in the same tab.
    let first_editor = open_pane(
        &state,
        editor_open_cmd(Some(tab_id.clone()), "/tmp/first.md", None, None),
    )
    .await
    .expect("open_pane first editor");
    assert!(first_editor.created);
    show_panes(&state, &tab_id, &[&caller.block_id, &first_editor.block_id]).await;

    // A second OpenEditor call from the caller, same tab, different file
    // — must reuse the existing Editor pane, not create a second one.
    let reused = open_pane(
        &state,
        editor_open_cmd(None, "/tmp/second.md", Some(caller.block_id.clone()), Some(true)),
    )
    .await
    .expect("open_pane reused editor");
    assert!(!reused.created, "must reuse the existing Editor pane, not create a second one");
    assert_eq!(reused.block_id, first_editor.block_id);
    assert_eq!(reused.tab_id, tab_id);
}

/// An Editor on an SSH host is never reused for a file on this computer (or
/// the other way): its reads and saves go to its host, so the file would be
/// read there (#4294). The same host is reused as before.
#[tokio::test]
async fn open_editor_reuses_only_an_editor_on_the_same_connection() {
    let state = test_state();
    let ws_id = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_id = dispatch_apply(&state, Command::CreateTab { workspace_id: ws_id, name: "t".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    let caller = open_pane(&state, {
        let mut cmd = editor_open_cmd(Some(tab_id.clone()), "/tmp/unused.txt", None, None);
        cmd.view = "sysinfo".into();
        cmd.file = None;
        cmd
    })
    .await
    .expect("open_pane caller");
    let on_host = open_pane(&state, {
        let mut cmd = editor_open_cmd(Some(tab_id.clone()), "/home/u/a.md", None, None);
        cmd.connection = Some("user@box".into());
        cmd
    })
    .await
    .expect("open_pane host editor");
    show_panes(&state, &tab_id, &[&caller.block_id, &on_host.block_id]).await;

    // A local file: a new Editor, not the host's.
    let local = open_pane(
        &state,
        editor_open_cmd(None, "/tmp/local.md", Some(caller.block_id.clone()), Some(true)),
    )
    .await
    .expect("open_pane local editor");
    assert!(local.created, "a host's editor must not take a local file");
    assert_ne!(local.block_id, on_host.block_id);

    // Another file on the same host: that editor, however the host is spelled.
    let same_host = open_pane(&state, {
        let mut cmd = editor_open_cmd(None, "/home/u/b.md", Some(caller.block_id.clone()), Some(true));
        cmd.connection = Some(" user@box ".into());
        cmd
    })
    .await
    .expect("open_pane same host");
    assert!(!same_host.created);
    assert_eq!(same_host.block_id, on_host.block_id);
}

/// Regression for codex P1 on PR #2404: 2+ reuse calls before the target
/// pane's frontend ever drains its pending-files meta must all survive,
/// not overwrite each other down to just the last one.
#[tokio::test]
async fn open_editor_reuse_queues_multiple_pending_files() {
    let state = test_state();

    let ws_evs = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() }).await;
    let ws_id = ws_evs
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_evs = dispatch_apply(
        &state,
        Command::CreateTab { workspace_id: ws_id.clone(), name: "t".into() },
    )
    .await;
    let tab_id = tab_evs
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();

    let caller = open_pane(&state, {
        let mut cmd = editor_open_cmd(Some(tab_id.clone()), "/tmp/unused.txt", None, None);
        cmd.view = "sysinfo".into();
        cmd.file = None;
        cmd
    })
    .await
    .expect("open_pane caller");

    let first_editor = open_pane(
        &state,
        editor_open_cmd(Some(tab_id.clone()), "/tmp/first.md", None, None),
    )
    .await
    .expect("open_pane first editor");
    show_panes(&state, &tab_id, &[&caller.block_id, &first_editor.block_id]).await;

    // Three back-to-back reuse calls, none of which drain the queue
    // (no frontend attached in this test) — all three must still be
    // present afterward, not just the last one.
    for path in ["/tmp/a.md", "/tmp/b.md", "/tmp/c.md"] {
        let res = open_pane(
            &state,
            editor_open_cmd(None, path, Some(caller.block_id.clone()), Some(true)),
        )
        .await
        .expect("open_pane reuse");
        assert!(!res.created);
        assert_eq!(res.block_id, first_editor.block_id);
    }

    let block: Block = state.mstore.must_get(&first_editor.block_id).unwrap();
    let pending = block
        .meta
        .get("editor:pending_open_files")
        .and_then(|v| v.as_array())
        .expect("pending_open_files must be an array");
    let paths: Vec<&str> = pending.iter().filter_map(|v| v.as_str()).collect();
    assert_eq!(
        paths,
        vec!["/tmp/a.md", "/tmp/b.md", "/tmp/c.md"],
        "all three stacked reuse requests must survive, in order, not just the last one"
    );
}

/// `viewer: "text"` (`muxsh edit`) reaches a reused Editor with its file,
/// next to a plain path and a follow-folder entry.
#[tokio::test]
async fn open_editor_reuse_queues_the_viewer_with_the_file() {
    let state = test_state();
    let ws_id = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_id = dispatch_apply(&state, Command::CreateTab { workspace_id: ws_id, name: "t".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    let caller = open_pane(&state, {
        let mut cmd = editor_open_cmd(Some(tab_id.clone()), "/tmp/unused.txt", None, None);
        cmd.view = "sysinfo".into();
        cmd.file = None;
        cmd
    })
    .await
    .expect("open_pane caller");
    let editor = open_pane(&state, editor_open_cmd(Some(tab_id.clone()), "/tmp/first.md", None, None))
        .await
        .expect("open_pane first editor");
    show_panes(&state, &tab_id, &[&caller.block_id, &editor.block_id]).await;

    let reuse = |file: &str, follow_folder: Option<bool>, viewer: Option<&str>| {
        let mut cmd = editor_open_cmd(None, file, Some(caller.block_id.clone()), Some(true));
        cmd.follow_folder = follow_folder;
        cmd.viewer = viewer.map(str::to_string);
        cmd
    };
    for cmd in [
        reuse("/tmp/photo.png", None, Some("text")),
        reuse("/tmp/plain.md", None, None),
        reuse("/tmp/render.png", Some(true), None),
    ] {
        assert_eq!(open_pane(&state, cmd).await.expect("open_pane reuse").block_id, editor.block_id);
    }
    let err = open_pane(&state, reuse("/tmp/photo.png", None, Some("hexdump"))).await.unwrap_err();
    assert!(err.starts_with("INVALID_ARG"), "{err}");

    // A position rides with the file: a hex offset, a PDF page, a text line (0 counts as absent).
    for (file, viewer, line, offset, page) in [
        ("/tmp/blob.bin", Some("hex"), None, Some(4096), None),
        ("/tmp/paper.pdf", Some("pdf"), None, None, Some(7)),
        ("/tmp/code.rs", None, Some(42), None, None),
        ("/tmp/zero.rs", None, Some(0), None, Some(0)),
    ] {
        let mut cmd = reuse(file, None, viewer);
        (cmd.line, cmd.offset, cmd.page) = (line, offset, page);
        assert_eq!(open_pane(&state, cmd).await.expect("open_pane reuse").block_id, editor.block_id);
    }

    let block: Block = state.mstore.must_get(&editor.block_id).unwrap();
    assert_eq!(
        block.meta["editor:pending_open_files"],
        serde_json::json!([
            { "path": "/tmp/photo.png", "viewer": "text" },
            "/tmp/plain.md",
            { "path": "/tmp/render.png", "follow_folder": true },
            { "path": "/tmp/blob.bin", "viewer": "hex", "offset": 4096 },
            { "path": "/tmp/paper.pdf", "viewer": "pdf", "page": 7 },
            { "path": "/tmp/code.rs", "line": 42 },
            "/tmp/zero.rs",
        ])
    );
}

/// Regression for reagent P1 on PR #2404: `EditorViewModel.openToTheSide`/
/// `openInTerminal` (in `frontend/app/view/editor/editor-model.ts`)
/// call the same generic `pane.open` RPC with `split_reference_block_id`
/// set to their OWN block id, for split placement only — never setting
/// `reuse_editor_pane`. Reuse must not trigger for them, or "Open to the
/// Side" would silently redirect into the calling pane itself instead of
/// creating the requested second pane.
#[tokio::test]
async fn open_editor_does_not_reuse_without_explicit_opt_in() {
    let state = test_state();

    let ws_evs = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() }).await;
    let ws_id = ws_evs
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_evs = dispatch_apply(
        &state,
        Command::CreateTab { workspace_id: ws_id.clone(), name: "t".into() },
    )
    .await;
    let tab_id = tab_evs
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();

    // The "current" Editor pane, standing in for the one openToTheSide
    // is called from.
    let current_editor = open_pane(
        &state,
        editor_open_cmd(Some(tab_id.clone()), "/tmp/current.md", None, None),
    )
    .await
    .expect("open_pane current editor");

    // openToTheSide's exact shape: split_reference_block_id = its own
    // block id, no reuse_editor_pane set.
    let side = open_pane(
        &state,
        editor_open_cmd(
            Some(tab_id.clone()),
            "/tmp/side.md",
            Some(current_editor.block_id.clone()),
            None,
        ),
    )
    .await
    .expect("open_pane openToTheSide");
    assert!(
        side.created,
        "openToTheSide must always create its own new pane, never reuse the calling pane"
    );
    assert_ne!(side.block_id, current_editor.block_id);
}

/// Regression for codex P1 on PR #2404: a `floating: true` OpenEditor
/// call must always get its own new floating window, even when an
/// Editor pane already exists (with reuse opted in) in the caller's tab
/// — reuse must not silently swallow it into the existing docked pane.
#[tokio::test]
async fn open_editor_floating_request_bypasses_reuse() {
    let state = test_state();

    let ws_evs = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() }).await;
    let ws_id = ws_evs
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_evs = dispatch_apply(
        &state,
        Command::CreateTab { workspace_id: ws_id.clone(), name: "t".into() },
    )
    .await;
    let tab_id = tab_evs
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();

    let caller = open_pane(&state, {
        let mut cmd = editor_open_cmd(Some(tab_id.clone()), "/tmp/unused.txt", None, None);
        cmd.view = "sysinfo".into();
        cmd.file = None;
        cmd
    })
    .await
    .expect("open_pane caller");

    let existing_editor = open_pane(
        &state,
        editor_open_cmd(Some(tab_id.clone()), "/tmp/existing.md", None, None),
    )
    .await
    .expect("open_pane existing editor");
    show_panes(&state, &tab_id, &[&caller.block_id, &existing_editor.block_id]).await;

    let mut floating_cmd = editor_open_cmd(
        None,
        "/tmp/floating.md",
        Some(caller.block_id.clone()),
        Some(true),
    );
    floating_cmd.floating = Some(true);
    let floating = open_pane(&state, floating_cmd)
        .await
        .expect("open_pane floating editor");
    assert_ne!(
        floating.block_id, existing_editor.block_id,
        "a floating OpenEditor request must never be swallowed into an existing docked pane"
    );
}

/// `view: "files"` (the Files pane, SPEC_FILE_BROWSER_PANE_2026_10_01.md
/// §8.1): the folder comes from `file`, else `cwd`, else home, and `select`
/// becomes the one-shot `files:select` only when it names something.
#[test]
fn files_view_meta_takes_the_folder_and_the_selection() {
    let mut cmd = editor_open_cmd(None, "/work/repo", None, None);
    cmd.view = "files".into();
    cmd.select = Some(vec!["src".into(), "README.md".into()]);
    let meta = pane::build_pane_meta(&cmd).unwrap();
    assert_eq!(meta["view"], "files");
    assert_eq!(meta["files:path"], "/work/repo");
    assert_eq!(meta["files:select"], serde_json::json!(["src", "README.md"]));

    cmd.file = None;
    cmd.cwd = Some("/from/cwd".into());
    cmd.select = Some(Vec::new());
    let meta = pane::build_pane_meta(&cmd).unwrap();
    assert_eq!(meta["files:path"], "/from/cwd");
    assert!(!meta.contains_key("files:select"), "an empty selection is no request");

    cmd.cwd = None;
    cmd.select = None;
    let meta = pane::build_pane_meta(&cmd).unwrap();
    let home = dirs::home_dir().unwrap().to_string_lossy().into_owned();
    assert_eq!(meta["files:path"], home.as_str(), "defaults to home");
}

/// `line` on an editor open (Remotes' "Edit in ssh config",
/// SPEC_REMOTES_PANE_2026_10_05.md §4.3) becomes the one-shot `editor:line`;
/// line 0 or no line is no request.
#[test]
fn editor_meta_carries_the_line_to_open_at() {
    let mut cmd = editor_open_cmd(None, "/home/u/.ssh/config", None, None);
    cmd.line = Some(12);
    let meta = pane::build_pane_meta(&cmd).unwrap();
    assert_eq!(meta["editor:line"], 12);

    cmd.line = Some(0);
    assert!(!pane::build_pane_meta(&cmd).unwrap().contains_key("editor:line"));
    cmd.line = None;
    assert!(!pane::build_pane_meta(&cmd).unwrap().contains_key("editor:line"));
}

/// `viewer` on an editor open (`muxsh edit`) becomes `editor:viewer`, which
/// the editor's initial open uses; only the editor's own viewers are taken.
#[test]
fn editor_meta_carries_the_viewer_to_open_in() {
    let mut cmd = editor_open_cmd(None, "/tmp/photo.png", None, None);
    assert!(!pane::build_pane_meta(&cmd).unwrap().contains_key("editor:viewer"));
    cmd.viewer = Some("text".into());
    assert_eq!(pane::build_pane_meta(&cmd).unwrap()["editor:viewer"], "text");
    cmd.viewer = Some("hex".into());
    assert_eq!(pane::build_pane_meta(&cmd).unwrap()["editor:viewer"], "hex");
    cmd.viewer = Some("hexdump".into());
    let err = pane::build_pane_meta(&cmd).unwrap_err();
    assert!(err.starts_with("INVALID_ARG") && err.contains("text") && err.contains("hex"), "{err}");

    let parsed: CommandPaneOpenData =
        serde_json::from_value(serde_json::json!({ "view": "editor", "file": "/tmp/a.png", "viewer": "text" })).unwrap();
    assert_eq!(parsed.viewer.as_deref(), Some("text"));
}

#[test]
fn an_unknown_view_names_files_among_the_supported_ones() {
    let mut cmd = editor_open_cmd(None, "/x", None, None);
    cmd.view = "nope".into();
    let err = pane::build_pane_meta(&cmd).unwrap_err();
    assert!(err.starts_with("INVALID_VIEW") && err.contains("files"), "{err}");
}

// ── OpenBrowser and agent-owned browser panes ───────────────────────────────
// SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §3, end to end through the
// real HTTP routes. No CEF host is registered in tests, and every Browser*
// handler checks ownership BEFORE contacting the host, so the status says
// what the ownership check decided: 503 (host not registered) means the
// caller got through; 403 and 404 mean it was stopped.

/// A fake agent registered on `block_id`, with a valid signed identity.
fn signed_agent_on(state: &AppState, block_id: &str) -> (String, serde_json::Value) {
    let agent_id = format!("browser-owner-agent-{}", uuid::Uuid::new_v4());
    let key = state.mstore.agent_jekt_key_ensure(&agent_id).unwrap();
    crate::backend::reactive::handler::get_global_handler()
        .register_agent(&agent_id, block_id, None)
        .unwrap();
    let ts_secs = agentmux_common::time::now_secs();
    let sig = agentmux_common::jekt_sign::sign_jekt(&key, "ui-automation-identity", &agent_id, "__srv__", ts_secs, "");
    (agent_id.clone(), serde_json::json!({ "agent_id": agent_id, "ts_secs": ts_secs, "sig": sig }))
}

async fn post_json(app: &axum::Router, uri: &str, body: serde_json::Value) -> (axum::http::StatusCode, serde_json::Value) {
    use ::tower::ServiceExt;
    let req = axum::http::Request::builder()
        .uri(uri)
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json")
        .body(axum::body::Body::from(body.to_string()))
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null))
}

fn merged(auth: &serde_json::Value, extra: serde_json::Value) -> serde_json::Value {
    let mut b = auth.clone();
    for (k, v) in extra.as_object().unwrap() {
        b[k] = v.clone();
    }
    b
}

async fn stand_in_pane(state: &AppState, tab_id: &str) -> String {
    let mut cmd = editor_open_cmd(Some(tab_id.to_string()), "/tmp/unused.txt", None, None);
    cmd.view = "sysinfo".into();
    cmd.file = None;
    open_pane(state, cmd).await.expect("open a stand-in pane").block_id
}

#[tokio::test]
async fn open_browser_gives_the_agent_a_pane_only_it_can_drive_until_the_user_takes_over() {
    use axum::http::StatusCode;
    let state = test_state();
    let ws_id = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_id = dispatch_apply(&state, Command::CreateTab { workspace_id: ws_id, name: "t".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    let own = stand_in_pane(&state, &tab_id).await;
    let (agent, auth) = signed_agent_on(&state, &own);
    let app = crate::server::build_router(state.clone());

    // OpenBrowser refuses anything but an http(s) URL.
    let (s, _) = post_json(&app, "/api/v1/ui/browser/open", merged(&auth, serde_json::json!({ "url": "file:///etc/passwd" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    // OpenBrowser opens a browser pane owned by the caller.
    let (s, body) = post_json(&app, "/api/v1/ui/browser/open", merged(&auth, serde_json::json!({ "url": "https://example.com/" }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let pane = body["data"]["pane"].as_str().expect("pane id").to_string();
    let block = state.mstore.must_get::<crate::backend::obj::Block>(&pane).unwrap();
    assert_eq!(block.meta.get("view").and_then(|v| v.as_str()), Some("browser"));
    assert_eq!(block.meta.get("browser:owner_agent").and_then(|v| v.as_str()), Some(agent.as_str()));

    let eval = |auth: &serde_json::Value, pane: &str| merged(auth, serde_json::json!({ "pane": pane, "script": "1" }));

    // The owner gets past the ownership check (and stops at the missing host).
    let (s, _) = post_json(&app, "/api/v1/ui/browser/focus_info", eval(&auth, &pane)).await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE);

    // Even the owner can't use the routes that could submit a form without
    // the approval banner (spec §5.4); typing a letter is still fine.
    let (s, body) = post_json(&app, "/api/v1/ui/browser/eval", eval(&auth, &pane)).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    assert!(body["error"].as_str().unwrap().contains("approval"), "{body}");
    let (s, _) = post_json(&app, "/api/v1/ui/click", merged(&auth, serde_json::json!({ "pane": pane, "selector": "button" }))).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let key = |k: &str| merged(&auth, serde_json::json!({ "pane": pane, "key": k }));
    let (s, _) = post_json(&app, "/api/v1/ui/browser/dispatch_key", key("Enter")).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = post_json(&app, "/api/v1/ui/browser/dispatch_key", merged(&auth, serde_json::json!({ "pane": pane, "text": "a\n" }))).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = post_json(&app, "/api/v1/ui/browser/dispatch_key", key("Tab")).await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE);

    // Another agent may not drive it.
    let other_own = stand_in_pane(&state, &tab_id).await;
    let (_, other) = signed_agent_on(&state, &other_own);
    let (s, body) = post_json(&app, "/api/v1/ui/browser/focus_info", eval(&other, &pane)).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");

    // A pane that isn't a browser pane is refused, even a real one.
    let (s, _) = post_json(&app, "/api/v1/ui/browser/focus_info", eval(&auth, &other_own)).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // A client can't make itself the owner by writing the meta key.
    let oref = format!("block:{pane}");
    let mut forged = crate::backend::obj::MetaMapType::new();
    forged.insert("browser:owner_agent".into(), serde_json::json!(agent));
    assert!(crate::server::browser_owner::guard_client_meta_write(&oref, &forged).is_err());

    // The user's Take over (a client clearing the key) ends ownership...
    let mut clear = crate::backend::obj::MetaMapType::new();
    clear.insert("browser:owner_agent".into(), serde_json::Value::Null);
    crate::server::browser_owner::guard_client_meta_write(&oref, &clear).unwrap();
    crate::server::service::update_object_meta(&state.mstore, &oref, &clear).unwrap();
    let (s, body) = post_json(&app, "/api/v1/ui/browser/focus_info", eval(&auth, &pane)).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");

    // ...for good: even with the key written straight back (bypassing the
    // client guard), the owner map no longer agrees.
    crate::server::service::update_object_meta(&state.mstore, &oref, &forged).unwrap();
    let (s, _) = post_json(&app, "/api/v1/ui/browser/focus_info", eval(&auth, &pane)).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // A closed pane is 404.
    crate::backend::wcore::delete_block(&state.mstore, &tab_id, &pane).unwrap();
    let (s, _) = post_json(&app, "/api/v1/ui/browser/focus_info", eval(&auth, &pane)).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // Without `pane`, the tools still act on the caller's own pane, as before.
    let (s, _) = post_json(&app, "/api/v1/ui/browser/eval", merged(&auth, serde_json::json!({ "script": "1" }))).await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE);
}

async fn post_json_headers(
    app: &axum::Router,
    uri: &str,
    body: serde_json::Value,
    extra: &[(&str, &str)],
) -> (axum::http::StatusCode, serde_json::Value) {
    use ::tower::ServiceExt;
    let mut b = axum::http::Request::builder()
        .uri(uri)
        .method("POST")
        .header("X-AuthKey", "test-secret-key")
        .header("Content-Type", "application/json");
    for (k, v) in extra {
        b = b.header(*k, *v);
    }
    let resp = app.clone().oneshot(b.body(axum::body::Body::from(body.to_string())).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null))
}

// SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §5.2: a hand-off shows a
// banner, pauses the agent's tools on the pane, and only the host (the
// user's click) can answer it; an agent with the instance auth key can't.
#[tokio::test]
async fn a_handoff_waits_for_the_users_answer_through_the_host_only() {
    use axum::http::StatusCode;
    let state = test_state();
    let ws_id = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_id = dispatch_apply(&state, Command::CreateTab { workspace_id: ws_id, name: "t".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    let own = stand_in_pane(&state, &tab_id).await;
    let (_agent, auth) = signed_agent_on(&state, &own);
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port: 1, token: "host-ipc-token".into() });
    let app = crate::server::build_router(state.clone());

    let (s, body) = post_json(&app, "/api/v1/ui/browser/open", merged(&auth, serde_json::json!({ "url": "https://example.com/" }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let pane = body["data"]["pane"].as_str().unwrap().to_string();

    // A hand-off on the agent's own (non-browser) pane is refused: nothing
    // would show the banner, and its tools would stay locked.
    let (s, _) = post_json(&app, "/api/v1/ui/browser/handoff", merged(&auth, serde_json::json!({ "reason": "x" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert_eq!(crate::server::browser_attention::waiting_on_user(&own), None);

    // The agent hands the pane to the user and waits.
    let waiting = {
        let app = app.clone();
        let body = merged(&auth, serde_json::json!({ "pane": pane, "reason": "Sign in to your Microsoft account" }));
        tokio::spawn(async move { post_json(&app, "/api/v1/ui/browser/handoff", body).await })
    };
    let mut banner = serde_json::Value::Null;
    for _ in 0..100 {
        let block = state.mstore.must_get::<crate::backend::obj::Block>(&pane).unwrap();
        if let Some(b) = block.meta.get("browser:attention").filter(|v| !v.is_null()) {
            banner = b.clone();
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(banner["kind"], "handoff", "{banner}");
    assert_eq!(banner["reason"], "Sign in to your Microsoft account");
    let id = banner["id"].as_str().unwrap().to_string();

    // While the user works, the agent's tools on that pane are paused.
    let (s, _) = post_json(&app, "/api/v1/ui/browser/eval", merged(&auth, serde_json::json!({ "pane": pane, "script": "1" }))).await;
    assert_eq!(s, StatusCode::CONFLICT);

    // The agent can't answer its own request with the instance auth key...
    let answer = serde_json::json!({ "block_id": pane, "id": id, "decision": "done" });
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_attention", answer.clone(), &[]).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_attention", answer.clone(), &[("X-Host-Token", "guess")]).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // ...only the host can, with its registered token.
    let (s, body) = post_json_headers(&app, "/api/v1/host/browser_attention", answer.clone(), &[("X-Host-Token", "host-ipc-token")]).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (s, body) = waiting.await.unwrap();
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["answer"], "done");
    // How long the banner was up is in the answer, and the Log says what the person did and how soon.
    assert!(body["data"]["open_secs"].is_u64(), "{body}");
    let (_, log) = crate::server::browser_actions::entries(&pane);
    let detail = log.iter().rev().find(|e| e.kind == crate::server::browser_actions::Kind::Handoff).and_then(|e| e.detail.clone());
    assert!(detail.is_some_and(|d| d.starts_with("the person clicked Done after ")), "the hand-off's Log line names the person's Done");

    // The banner is gone, the pane is the agent's again, and the answer was single use.
    let block = state.mstore.must_get::<crate::backend::obj::Block>(&pane).unwrap();
    assert!(block.meta.get("browser:attention").is_none_or(|v| v.is_null()));
    assert_eq!(crate::server::browser_attention::waiting_on_user(&pane), None);
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_attention", answer, &[("X-Host-Token", "host-ipc-token")]).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // An agent that gives up waiting (its request is dropped mid-wait)
    // doesn't leave the pane locked or the banner up.
    let abandoned = {
        let app = app.clone();
        let body = merged(&auth, serde_json::json!({ "pane": pane, "reason": "Solve the CAPTCHA" }));
        tokio::spawn(async move { post_json(&app, "/api/v1/ui/browser/handoff", body).await })
    };
    for _ in 0..100 {
        if crate::server::browser_attention::waiting_on_user(&pane).is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(crate::server::browser_attention::waiting_on_user(&pane).is_some());
    abandoned.abort();
    let _ = abandoned.await;
    assert_eq!(crate::server::browser_attention::waiting_on_user(&pane), None);
    let block = state.mstore.must_get::<crate::backend::obj::Block>(&pane).unwrap();
    assert!(block.meta.get("browser:attention").is_none_or(|v| v.is_null()));

    // A banner left over from before an srv restart (the meta persisted, the
    // request didn't): the user's answer gets a 404 and srv takes it down.
    let mut stale = crate::backend::obj::MetaMapType::new();
    stale.insert("browser:attention".into(), serde_json::json!({ "id": "stale-1", "kind": "approval" }));
    crate::server::service::update_object_meta(&state.mstore, &format!("block:{pane}"), &stale).unwrap();
    let answer = serde_json::json!({ "block_id": pane, "id": "stale-1", "decision": "approve" });
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_attention", answer, &[("X-Host-Token", "host-ipc-token")]).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let block = state.mstore.must_get::<crate::backend::obj::Block>(&pane).unwrap();
    assert!(block.meta.get("browser:attention").is_none_or(|v| v.is_null()));

    // Take over while the agent waits answers its request with Cancelled.
    let waiting = {
        let app = app.clone();
        let body = merged(&auth, serde_json::json!({ "pane": pane, "reason": "Pick a seat" }));
        tokio::spawn(async move { post_json(&app, "/api/v1/ui/browser/handoff", body).await })
    };
    for _ in 0..100 {
        if crate::server::browser_attention::waiting_on_user(&pane).is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let mut clear = crate::backend::obj::MetaMapType::new();
    clear.insert("browser:owner_agent".into(), serde_json::Value::Null);
    crate::server::browser_owner::guard_client_meta_write(&format!("block:{pane}"), &clear).unwrap();
    let (s, body) = waiting.await.unwrap();
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["answer"], "cancelled");
    assert_eq!(crate::server::browser_attention::waiting_on_user(&pane), None);

    // So does closing the pane: the agent isn't left blocked until the timeout.
    let (s, body) = post_json(&app, "/api/v1/ui/browser/open", merged(&auth, serde_json::json!({ "url": "https://example.com/" }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let second = body["data"]["pane"].as_str().unwrap().to_string();
    let waiting = {
        let app = app.clone();
        let body = merged(&auth, serde_json::json!({ "pane": second, "reason": "Pick a seat" }));
        tokio::spawn(async move { post_json(&app, "/api/v1/ui/browser/handoff", body).await })
    };
    for _ in 0..100 {
        if crate::server::browser_attention::waiting_on_user(&second).is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    // srv installs this at startup; a deleted pane cancels its pending hand-off through it.
    crate::server::browser_pane_gone::install();
    crate::backend::wcore::delete_block(&state.mstore, &tab_id, &second).unwrap();
    let (s, body) = tokio::time::timeout(std::time::Duration::from_secs(5), waiting).await.unwrap().unwrap();
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["answer"], "cancelled");
}

/// A browser pane's popup becomes a pane beside it, owned by whoever owns the
/// opener (SPEC_BROWSER_PANE_POPUPS_ADOPTED_2026_10_08.md).
#[tokio::test]
async fn a_popup_opens_as_a_pane_beside_its_opener_and_inherits_its_owner() {
    use axum::http::StatusCode;
    let state = test_state();
    let ws_id = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_id = dispatch_apply(&state, Command::CreateTab { workspace_id: ws_id, name: "t".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    let own = stand_in_pane(&state, &tab_id).await;
    let (agent, auth) = signed_agent_on(&state, &own);
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port: 1, token: "host-ipc-token".into() });
    let app = crate::server::build_router(state.clone());
    let host = [("X-Host-Token", "host-ipc-token")];

    // The agent's pane, and one the person opened.
    let (s, body) = post_json(&app, "/api/v1/ui/browser/open", merged(&auth, serde_json::json!({ "url": "https://console.example.com/" }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let agents = body["data"]["pane"].as_str().unwrap().to_string();
    let mut cmd = editor_open_cmd(Some(tab_id.clone()), "/tmp/unused.txt", None, None);
    cmd.view = "browser".into();
    cmd.file = None;
    cmd.url = Some("https://shop.example.net/".into());
    let persons = open_pane(&state, cmd).await.unwrap().block_id;

    let popup = |opener: &str, opener_url: &str, url: &str, gesture: bool| {
        serde_json::json!({ "opener": opener, "opener_url": opener_url, "url": url, "user_gesture": gesture })
    };
    let console = |url: &str| popup(&agents, "https://console.example.com/home", url, true);

    // Only the host can report a popup.
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_popup", console("https://signin.example.com/"), &[]).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_popup", console("https://signin.example.com/"), &[("X-Host-Token", "guess")]).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // A clicked popup from the agent's pane, even to another site, opens as a
    // pane the agent owns, saying where it came from. The agent's own click:
    // it called Browser on the pane a moment ago.
    crate::server::browser_agent_calls::note(&agents);
    let (s, body) = post_json_headers(&app, "/api/v1/host/browser_popup", console("https://idp.other.org/login"), &host).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["admitted"], true, "{body}");
    let p1 = body["data"]["pane"].as_str().unwrap().to_string();
    let block = state.mstore.must_get::<crate::backend::obj::Block>(&p1).unwrap();
    let meta = |k: &str| block.meta.get(k).and_then(|v| v.as_str()).map(str::to_string);
    assert_eq!(meta("view").as_deref(), Some("browser"));
    assert_eq!(meta("url").as_deref(), Some("https://idp.other.org/login"));
    assert_eq!(meta("browser:popup_of").as_deref(), Some(agents.as_str()));
    assert_eq!(meta("browser:popup_from").as_deref(), Some("https://console.example.com"));
    assert_eq!(meta("browser:owner_agent").as_deref(), Some(agent.as_str()));
    // The agent gets past the ownership check on it, and stops at the host,
    // which this test registered on a port nothing listens on.
    let (s, _) = post_json(&app, "/api/v1/ui/browser/focus_info", merged(&auth, serde_json::json!({ "pane": p1 }))).await;
    assert_eq!(s, StatusCode::BAD_GATEWAY);
    // And the opener's snapshot lists it.
    let listed = crate::server::ui_handlers::popup_listing(&state, &agents, &agent);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["pane"], p1.as_str());
    assert_eq!(listed[0]["yours"], true);

    // While the opener waits on the person (a hand-off), its popup is paused too.
    let waiting = {
        let app = app.clone();
        let body = merged(&auth, serde_json::json!({ "pane": agents, "reason": "Sign in" }));
        tokio::spawn(async move { post_json(&app, "/api/v1/ui/browser/handoff", body).await })
    };
    let mut banner_id = String::new();
    for _ in 0..100 {
        let b = state.mstore.must_get::<crate::backend::obj::Block>(&agents).unwrap();
        if let Some(id) = b.meta.get("browser:attention").and_then(|v| v.get("id")).and_then(|v| v.as_str()) {
            banner_id = id.to_string();
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(!banner_id.is_empty(), "the hand-off banner never showed");
    let (s, _) = post_json(&app, "/api/v1/ui/browser/focus_info", merged(&auth, serde_json::json!({ "pane": p1 }))).await;
    assert_eq!(s, StatusCode::CONFLICT);
    let answer = serde_json::json!({ "block_id": agents, "id": banner_id, "decision": "cancel" });
    let (s, body) = post_json_headers(&app, "/api/v1/host/browser_attention", answer, &host).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    waiting.await.unwrap();
    let (s, _) = post_json(&app, "/api/v1/ui/browser/focus_info", merged(&auth, serde_json::json!({ "pane": p1 }))).await;
    assert_eq!(s, StatusCode::BAD_GATEWAY);

    // A script with no click opens nothing new.
    let no_click = popup(&agents, "https://console.example.com/", "https://signin.example.com/", false);
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_popup", no_click, &host).await;
    assert_eq!(body["data"]["admitted"], false, "{body}");

    // The person's pane: its own site opens as a pane nobody owns; another
    // site goes to the system browser.
    let elsewhere = popup(&persons, "https://shop.example.net/", "https://pay.other.org/", true);
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_popup", elsewhere, &host).await;
    assert_eq!(body["data"]["admitted"], false, "{body}");
    let same_site = popup(&persons, "https://shop.example.net/", "https://checkout.example.net/", true);
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_popup", same_site, &host).await;
    assert_eq!(body["data"]["admitted"], true, "{body}");
    let p2 = body["data"]["pane"].as_str().unwrap().to_string();
    let block = state.mstore.must_get::<crate::backend::obj::Block>(&p2).unwrap();
    assert!(block.meta.get("browser:owner_agent").is_none_or(|v| v.is_null()));
    let (s, _) = post_json(&app, "/api/v1/ui/browser/focus_info", merged(&auth, serde_json::json!({ "pane": p2 }))).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // A popup opened by that popup is the agent's too, while the chain is.
    crate::server::browser_agent_calls::note(&p1);
    let from_popup = popup(&p1, "https://idp.other.org/login", "https://pay.third.org/", true);
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_popup", from_popup, &host).await;
    assert_eq!(body["data"]["admitted"], true, "{body}");
    let p3 = body["data"]["pane"].as_str().unwrap().to_string();
    let (s, _) = post_json(&app, "/api/v1/ui/browser/focus_info", merged(&auth, serde_json::json!({ "pane": p3 }))).await;
    assert_eq!(s, StatusCode::BAD_GATEWAY);

    // Take over on the opener ends the agent's hold on the popup it opened.
    let oref = format!("block:{agents}");
    let mut clear = crate::backend::obj::MetaMapType::new();
    clear.insert("browser:owner_agent".into(), serde_json::Value::Null);
    crate::server::browser_owner::guard_client_meta_write(&oref, &clear).unwrap();
    crate::server::service::update_object_meta(&state.mstore, &oref, &clear).unwrap();
    let (s, body) = post_json(&app, "/api/v1/ui/browser/focus_info", merged(&auth, serde_json::json!({ "pane": p1 }))).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    assert!(body["error"].as_str().unwrap_or("").contains("took over"), "{body}");
    // And on the popup's own popup, two levels down.
    let (s, body) = post_json(&app, "/api/v1/ui/browser/focus_info", merged(&auth, serde_json::json!({ "pane": p3 }))).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    // A new popup from that popup belongs to nobody: the chain is no longer the agent's.
    let after_take_over = popup(&p1, "https://idp.other.org/login", "https://idp.other.org/next", true);
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_popup", after_take_over, &host).await;
    if body["data"]["admitted"] == true {
        let p4 = body["data"]["pane"].as_str().unwrap().to_string();
        let b4 = state.mstore.must_get::<crate::backend::obj::Block>(&p4).unwrap();
        assert!(b4.meta.get("browser:owner_agent").is_none_or(|v| v.is_null()), "{body}");
    }

    // A popup reported for a pane that isn't a browser pane is refused.
    let not_browser = popup(&own, "https://x.example.com/", "https://x.example.com/a", true);
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_popup", not_browser, &host).await;
    assert_eq!(body["data"]["admitted"], false, "{body}");

    // At most MAX_POPUPS_PER_PANE open at once per chain: the popup's own
    // popups (p3, and p4 if it opened) count against the pane they started in.
    let mut admitted = 0;
    crate::server::browser_agent_calls::note(&agents);
    loop {
        let (_, body) = post_json_headers(&app, "/api/v1/host/browser_popup", console("https://signin.example.com/"), &host).await;
        if body["data"]["admitted"] != true {
            break;
        }
        admitted += 1;
        assert!(admitted <= agentmux_common::popup_rules::MAX_POPUPS_PER_PANE, "the cap never held");
    }
    let exists = |id: &str| matches!(state.mstore.get::<crate::backend::obj::Block>(id), Ok(Some(_)));
    // The whole chain: the root's own popups and p1's (p3, and p4 if it opened).
    let open = |id: &str| crate::server::browser_popup::open_popups(id, exists).len();
    assert_eq!(open(&agents) + open(&p1) + open(&p3), agentmux_common::popup_rules::MAX_POPUPS_PER_PANE);
    // A popup can't get round it by opening its own.
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_popup", popup(&p1, "https://idp.other.org/login", "https://idp.other.org/x", true), &host).await;
    assert_eq!(body["data"]["admitted"], false, "{body}");
    // Closing one makes room again.
    crate::backend::wcore::delete_block(&state.mstore, &tab_id, &p1).unwrap();
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_popup", console("https://signin.example.com/"), &host).await;
    assert_eq!(body["data"]["admitted"], true, "{body}");
}

/// The Microsoft sign-in from a Gmail pane an agent limited to google.com
/// (#18229): the person's click opened a popup that inherited the limit, and
/// the first redirect hop off the list left a blank pane. A click the person
/// made is theirs; the agent's own click keeps the limit.
#[tokio::test]
async fn a_popup_the_person_clicks_in_a_limited_pane_is_theirs_and_unlimited() {
    use axum::http::StatusCode;
    let state = test_state();
    let ws_id = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_id = dispatch_apply(&state, Command::CreateTab { workspace_id: ws_id, name: "t".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    let own = stand_in_pane(&state, &tab_id).await;
    let (agent, auth) = signed_agent_on(&state, &own);
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port: 1, token: "host-ipc-token".into() });
    let app = crate::server::build_router(state.clone());
    let host = [("X-Host-Token", "host-ipc-token")];
    let open = serde_json::json!({ "url": "https://mail.example.com/", "allowed_origins": ["mail.example.com", "*.example.com"] });
    let (s, body) = post_json(&app, "/api/v1/ui/browser/open", merged(&auth, open)).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let mail = body["data"]["pane"].as_str().unwrap().to_string();
    assert!(crate::server::browser_allowlist::list_for(&mail).is_some(), "the pane is limited");
    let popup = |url: &str| {
        serde_json::json!({ "opener": mail, "opener_url": "https://mail.example.com/u/0", "url": url, "user_gesture": true })
    };
    let block_of = |pane: &str| state.mstore.must_get::<crate::backend::obj::Block>(pane).unwrap();
    let is_null = |b: &crate::backend::obj::Block, k: &str| b.meta.get(k).is_none_or(|v| v.is_null());
    // The Microsoft chain: the first address is a link in the mail (on the
    // list), every later hop is a site the mail pane was never opened for.
    let first = "https://mail.example.com/url?q=https://nam.safelink.emails.azure.net/redirect";
    let off_list = "https://admin.microsoft.com/?source=tcemail";

    // The person clicked, and the agent has not called Browser on the pane
    // lately: a pane of their own, with no limit and no agent.
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_popup", popup(first), &host).await;
    assert_eq!(body["data"]["admitted"], true, "{body}");
    let theirs = body["data"]["pane"].as_str().unwrap().to_string();
    let b = block_of(&theirs);
    assert!(is_null(&b, "browser:owner_agent"), "no agent drives the person's popup");
    assert!(is_null(&b, "browser:allowed_origins"), "and it is not limited");
    assert!(crate::server::browser_allowlist::list_for(&theirs).is_none());
    assert!(crate::server::browser_owner::owner_of(&theirs).is_none());
    // An address off the opener's list is no reason to refuse the person either.
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_popup", popup(off_list), &host).await;
    assert_eq!(body["data"]["admitted"], true, "{body}");
    // The agent can't drive the person's pane; the opener keeps its limit and owner.
    let (s, _) = post_json(&app, "/api/v1/ui/browser/focus_info", merged(&auth, serde_json::json!({ "pane": theirs }))).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert!(crate::server::browser_allowlist::list_for(&mail).is_some());
    assert_eq!(crate::server::browser_owner::owner_of(&mail).as_deref(), Some(agent.as_str()));

    // The agent's own click (it called Browser on the pane a moment ago) keeps
    // the limit: an off-list popup is refused, an on-list one is the agent's.
    crate::server::browser_agent_calls::note(&mail);
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_popup", popup(off_list), &host).await;
    assert_eq!(body["data"]["admitted"], false, "{body}");
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_popup", popup("https://docs.example.com/"), &host).await;
    assert_eq!(body["data"]["admitted"], true, "{body}");
    let agents_popup = body["data"]["pane"].as_str().unwrap().to_string();
    assert_eq!(block_of(&agents_popup).meta.get("browser:owner_agent").and_then(|v| v.as_str()), Some(agent.as_str()));
    assert!(crate::server::browser_allowlist::list_for(&agents_popup).is_some(), "it shares the opener's limit");
}

/// An agent's browsers through the route: the first has a pane of its own below the agent, the next ones are tabs of
/// that pane and the newest is the one shown; a browser that asks for a split still splits.
#[tokio::test]
async fn an_agents_first_browser_has_its_own_pane_and_the_next_are_tabs_of_it() {
    use axum::http::StatusCode;
    let state = test_state();
    let ws_id = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_id = dispatch_apply(&state, Command::CreateTab { workspace_id: ws_id, name: "t".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    let own = stand_in_pane(&state, &tab_id).await;
    let (_, auth) = signed_agent_on(&state, &own);
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port: 1, token: "host-ipc-token".into() });
    let app = crate::server::build_router(state.clone());
    let leaf_of = |id: &str| {
        let s = state.srv_state.try_lock().expect("srv state free");
        let root = s.tabs[&tab_id].rootnode.clone().expect("layout tree");
        let leaf = crate::backend::layout::find_leaf_containing_block(&root, id).expect("a pane holds the block").clone();
        let data = leaf.data.clone().unwrap();
        (leaf.id.clone(), data.block_id, data.block_stack)
    };
    let mut open = |url: &str, extra: serde_json::Value| {
        let mut body = serde_json::json!({ "url": url });
        for (k, v) in extra.as_object().unwrap() {
            body[k] = v.clone();
        }
        merged(&auth, body)
    };

    let (s, body) = post_json(&app, "/api/v1/ui/browser/open", open("https://one.example.com/", serde_json::json!({}))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let first = body["data"]["pane"].as_str().unwrap().to_string();
    let (own_leaf, _, _) = leaf_of(&own);
    let (first_leaf, shown, _) = leaf_of(&first);
    assert_ne!(first_leaf, own_leaf, "the first browser has a pane of its own");
    assert_eq!(shown, first);

    let (s, body) = post_json(&app, "/api/v1/ui/browser/open", open("https://two.example.com/", serde_json::json!({}))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let second = body["data"]["pane"].as_str().unwrap().to_string();
    let (second_leaf, shown, stack) = leaf_of(&second);
    assert_eq!(second_leaf, first_leaf, "the next browser is a tab of the first browser's pane");
    assert_eq!(stack, vec![first.clone(), second.clone()]);
    assert_eq!(shown, second, "the person sees the browser the agent drives");
    assert_eq!(leaf_of(&own).2.len(), 0, "the agent's own pane gained no tab");

    let (s, body) = post_json(&app, "/api/v1/ui/browser/open", open("https://three.example.com/", serde_json::json!({ "split": "right" }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let third = body["data"]["pane"].as_str().unwrap().to_string();
    assert_ne!(leaf_of(&third).0, first_leaf, "a split asked for is a split");
}

/// A link that opens a new tab joins the opener's pane as a pane tab; a new
/// window (shift-click) opens beside it. The person's click shows the new tab;
/// an agent's popup doesn't take the person's view.
#[tokio::test]
async fn a_popup_tab_stacks_onto_its_opener_and_a_popup_window_splits() {
    use axum::http::StatusCode;
    let state = test_state();
    let ws_id = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_id = dispatch_apply(&state, Command::CreateTab { workspace_id: ws_id, name: "t".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    let own = stand_in_pane(&state, &tab_id).await;
    let (_, auth) = signed_agent_on(&state, &own);
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port: 1, token: "host-ipc-token".into() });
    let app = crate::server::build_router(state.clone());
    let host = [("X-Host-Token", "host-ipc-token")];

    let (s, body) = post_json(&app, "/api/v1/ui/browser/open", merged(&auth, serde_json::json!({ "url": "https://console.example.com/" }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let agents = body["data"]["pane"].as_str().unwrap().to_string();
    let mut cmd = editor_open_cmd(Some(tab_id.clone()), "/tmp/unused.txt", None, None);
    cmd.view = "browser".into();
    cmd.file = None;
    cmd.url = Some("https://shop.example.net/".into());
    let persons = open_pane(&state, cmd).await.unwrap().block_id;

    // The pane holding `id`: its visible block and its stack.
    let leaf_of = |id: &str| {
        let s = state.srv_state.try_lock().expect("srv state free");
        let root = s.tabs[&tab_id].rootnode.clone().expect("layout tree");
        let leaf = crate::backend::layout::find_leaf_containing_block(&root, id).expect("a pane holds the block").clone();
        let data = leaf.data.clone().unwrap();
        (leaf.id.clone(), data.block_id, data.block_stack)
    };
    let popup = |opener: &str, opener_url: &str, url: &str, asked: Option<&str>| {
        let mut b = serde_json::json!({ "opener": opener, "opener_url": opener_url, "url": url, "user_gesture": true });
        if let Some(a) = asked {
            b["asked"] = serde_json::json!(a);
        }
        b
    };

    // The person's pane, a new tab: a pane tab in the same pane, shown. An older
    // host that sends no `asked` gets the same.
    let (opener_leaf, _, _) = leaf_of(&persons);
    for asked in [Some("tab"), None] {
        let body = popup(&persons, "https://shop.example.net/", "https://checkout.example.net/", asked);
        let (_, body) = post_json_headers(&app, "/api/v1/host/browser_popup", body, &host).await;
        assert_eq!(body["data"]["admitted"], true, "{body}");
        let tab = body["data"]["pane"].as_str().unwrap().to_string();
        let (leaf, visible, stack) = leaf_of(&tab);
        assert_eq!(leaf, opener_leaf, "the tab joins the opener's pane");
        assert!(stack.contains(&persons) && stack.contains(&tab), "{stack:?}");
        assert_eq!(visible, tab, "the person's click shows the new tab");
        let block = state.mstore.must_get::<crate::backend::obj::Block>(&tab).unwrap();
        assert_eq!(block.meta.get("browser:popup_of").and_then(|v| v.as_str()), Some(persons.as_str()));
    }

    // A new window opens beside the opener, in a pane of its own.
    let body = popup(&persons, "https://shop.example.net/", "https://checkout.example.net/", Some("window"));
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_popup", body, &host).await;
    assert_eq!(body["data"]["admitted"], true, "{body}");
    let win = body["data"]["pane"].as_str().unwrap().to_string();
    let (leaf, visible, stack) = leaf_of(&win);
    assert_ne!(leaf, opener_leaf, "a window gets its own pane");
    assert_eq!(visible, win);
    assert!(!stack.contains(&persons));

    // The agent's pane: its popup tab joins the pane without switching the
    // person's view away from the page they are looking at.
    crate::server::browser_agent_calls::note(&agents);
    // The agent's own browser is a background tab of its pane group (an agent's open names no split), so what shows is
    // whatever the person had open there: the popup must leave that as it is.
    let (_, shown_before, _) = leaf_of(&agents);
    let body = popup(&agents, "https://console.example.com/home", "https://signin.example.com/", Some("tab"));
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_popup", body, &host).await;
    assert_eq!(body["data"]["admitted"], true, "{body}");
    let tab = body["data"]["pane"].as_str().unwrap().to_string();
    let (agents_leaf, visible, stack) = leaf_of(&agents);
    assert_eq!(leaf_of(&tab).0, agents_leaf, "the agent's popup tab joins its pane");
    assert!(stack.contains(&tab), "{stack:?}");
    assert_eq!(visible, shown_before, "an agent's popup doesn't take the view");
}

/// A popup window (a native window a pane's page opened) is driven by the
/// agent that owns its opener, through the opener
/// (SPEC_BROWSER_PANE_NATIVE_POPUPS_AGENT_DRIVEN_2026_10_08.md §4–§7).
#[tokio::test]
async fn a_popup_window_is_driven_through_the_pane_that_opened_it() {
    use axum::http::StatusCode;
    let state = test_state();
    let ws_id = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_id = dispatch_apply(&state, Command::CreateTab { workspace_id: ws_id, name: "t".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    let own = stand_in_pane(&state, &tab_id).await;
    let (agent, auth) = signed_agent_on(&state, &own);
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port: 1, token: "host-ipc-token".into() });
    let app = crate::server::build_router(state.clone());
    let host = [("X-Host-Token", "host-ipc-token")];

    let (s, body) = post_json(&app, "/api/v1/ui/browser/open", merged(&auth, serde_json::json!({ "url": "https://console.example.com/" }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let opener = body["data"]["pane"].as_str().unwrap().to_string();
    // The agent's pane is in the set srv pushes to the host.
    assert!(crate::server::browser_owner::owned_panes().contains(&opener));

    let report = |event: &str, popup: &str, opener: &str, url: &str| {
        serde_json::json!({ "event": event, "popup": popup, "opener": opener, "url": url })
    };
    let win = "popup-test-native-1";
    let drive = |pane: &str| merged(&auth, serde_json::json!({ "pane": pane }));

    // Only the host reports popup windows, by their popup id.
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_popup_window", report("opened", win, &opener, "https://pay.other.org/"), &[]).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_popup_window", report("opened", "not-a-popup", &opener, "x"), &host).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_popup_window", report("renamed", win, &opener, "x"), &host).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    // Not yet reported: unknown.
    let (s, _) = post_json(&app, "/api/v1/ui/browser/focus_info", drive(win)).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    let (s, body) = post_json_headers(&app, "/api/v1/host/browser_popup_window", report("opened", win, &opener, "https://pay.other.org/"), &host).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    // The owner drives it (and stops at the host, which isn't listening here).
    let (s, _) = post_json(&app, "/api/v1/ui/browser/focus_info", drive(win)).await;
    assert_eq!(s, StatusCode::BAD_GATEWAY);
    // Another agent may not.
    let other_own = stand_in_pane(&state, &tab_id).await;
    let (_, other) = signed_agent_on(&state, &other_own);
    let (s, _) = post_json(&app, "/api/v1/ui/browser/focus_info", merged(&other, serde_json::json!({ "pane": win }))).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    // The opener's strip and snapshot listing show it.
    let block = state.mstore.must_get::<crate::backend::obj::Block>(&opener).unwrap();
    assert_eq!(
        block.meta.get("browser:popup_windows").cloned(),
        Some(serde_json::json!([{ "id": win, "url": "https://pay.other.org/" }]))
    );
    let listed = crate::server::ui_handlers::popup_listing(&state, &opener, &agent);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["kind"], "window");
    assert_eq!(listed[0]["yours"], true);
    // Navigating updates the strip.
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_popup_window", report("navigated", win, "", "https://pay.other.org/confirm"), &host).await;
    assert_eq!(s, StatusCode::OK);
    let block = state.mstore.must_get::<crate::backend::obj::Block>(&opener).unwrap();
    assert_eq!(block.meta["browser:popup_windows"][0]["url"], "https://pay.other.org/confirm");

    // The routes that could submit a form without the approval banner are
    // refused on a popup window, as on any driven pane.
    let (s, body) = post_json(&app, "/api/v1/ui/browser/eval", merged(&auth, serde_json::json!({ "pane": win, "script": "1" }))).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    assert!(body["error"].as_str().unwrap_or("").contains("popup window"), "{body}");
    let (s, _) = post_json(&app, "/api/v1/ui/click", merged(&auth, serde_json::json!({ "pane": win, "selector": "button" }))).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = post_json(&app, "/api/v1/ui/browser/dispatch_key", merged(&auth, serde_json::json!({ "pane": win, "key": "Enter" }))).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // A hand-off on the window shows on the opener's banner, naming the
    // window, and pauses both.
    let waiting = {
        let app = app.clone();
        let body = merged(&auth, serde_json::json!({ "pane": win, "reason": "Confirm the payment" }));
        tokio::spawn(async move { post_json(&app, "/api/v1/ui/browser/handoff", body).await })
    };
    let mut banner = serde_json::Value::Null;
    for _ in 0..100 {
        let b = state.mstore.must_get::<crate::backend::obj::Block>(&opener).unwrap();
        if let Some(a) = b.meta.get("browser:attention").filter(|v| !v.is_null()) {
            banner = a.clone();
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(banner["reason"], "Confirm the payment", "{banner}");
    assert_eq!(banner["window"], "https://pay.other.org/confirm", "{banner}");
    let (s, _) = post_json(&app, "/api/v1/ui/browser/focus_info", drive(win)).await;
    assert_eq!(s, StatusCode::CONFLICT);
    let answer = serde_json::json!({ "block_id": opener, "id": banner["id"], "decision": "done" });
    let (s, body) = post_json_headers(&app, "/api/v1/host/browser_attention", answer, &host).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (s, body) = waiting.await.unwrap();
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["answer"], "done");

    // Take over on the opener ends the agent's hold on its window.
    let oref = format!("block:{opener}");
    let mut clear = crate::backend::obj::MetaMapType::new();
    clear.insert("browser:owner_agent".into(), serde_json::Value::Null);
    crate::server::browser_owner::guard_client_meta_write(&oref, &clear).unwrap();
    crate::server::service::update_object_meta(&state.mstore, &oref, &clear).unwrap();
    assert!(!crate::server::browser_owner::owned_panes().contains(&opener));
    let (s, body) = post_json(&app, "/api/v1/ui/browser/focus_info", drive(win)).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    assert!(body["error"].as_str().unwrap_or("").contains("took over"), "{body}");

    // Closed: gone, and off the strip.
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_popup_window", report("closed", win, "", ""), &host).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) = post_json(&app, "/api/v1/ui/browser/focus_info", drive(win)).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let block = state.mstore.must_get::<crate::backend::obj::Block>(&opener).unwrap();
    assert!(block.meta.get("browser:popup_windows").is_none_or(|v| v.is_null()));

    // A window from a pane nobody owns is listed but driven by nobody.
    let mut cmd = editor_open_cmd(Some(tab_id.clone()), "/tmp/unused.txt", None, None);
    cmd.view = "browser".into();
    cmd.file = None;
    cmd.url = Some("https://shop.example.net/".into());
    let persons = open_pane(&state, cmd).await.unwrap().block_id;
    let win2 = "popup-test-native-2";
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_popup_window", report("opened", win2, &persons, "https://checkout.example.net/"), &host).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) = post_json(&app, "/api/v1/ui/browser/focus_info", drive(win2)).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // When the host registers (either side restarted), every popup window
    // record and every saved strip goes: those windows are gone or unknown.
    assert!(state.mstore.must_get::<crate::backend::obj::Block>(&persons).unwrap().meta["browser:popup_windows"].is_array());
    crate::server::ui_handlers::reset_popup_windows(&state);
    assert!(crate::server::browser_popup::window(win2).is_none());
    let block = state.mstore.must_get::<crate::backend::obj::Block>(&persons).unwrap();
    assert!(block.meta.get("browser:popup_windows").is_none_or(|v| v.is_null()));
}

/// A stand-in CEF host for the bypass tests: `eval` answers the page's
/// address (`url`), and `act` asks for approval of a click named `what` on
/// that page, then makes it only when sent back exactly what it asked. The
/// click's `description` (a menu item's text under its name) rides along.
/// With `plain` set, `act` just acts, as for a fill or an ordinary click.
#[derive(Clone, Default)]
struct BypassFakeHost {
    url: std::sync::Arc<std::sync::Mutex<String>>,
    what: std::sync::Arc<std::sync::Mutex<String>>,
    description: std::sync::Arc<std::sync::Mutex<String>>,
    clicks: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    plain: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// When set, `eval` refuses the way the real one does on a page that holds a secret
    /// or is too large to scan for them; srv's own address reads must not depend on it.
    eval_refused: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// What srv answered page dialogs with (`dialog_answer`).
    dialog_answers: std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
    /// When set, `act` pauses this pane (as the person's Pause would) before
    /// it answers: a Pause that lands while the agent's act is in flight.
    pause_on_act: std::sync::Arc<std::sync::Mutex<Option<(AppState, String)>>>,
}

impl BypassFakeHost {
    fn ask(&self) -> serde_json::Value {
        serde_json::json!({
            "what": self.what.lock().unwrap().clone(),
            "description": self.description.lock().unwrap().clone(),
            "page": self.url.lock().unwrap().clone(),
            "action": null,
            "fields": [],
            "fingerprint": "fp",
        })
    }

    async fn serve(&self) -> u16 {
        use axum::{routing::post, Json, Router};
        let (h1, h2, h3, h4) = (self.clone(), self.clone(), self.clone(), self.clone());
        let app = Router::new()
            .route(
                "/agentmux/browser/page_url",
                post(move |Json(_b): Json<serde_json::Value>| {
                    let h = h4.clone();
                    async move {
                        let url = h.url.lock().unwrap().clone();
                        Json(serde_json::json!({ "ok": true, "data": { "url": url } }))
                    }
                }),
            )
            .route(
                "/agentmux/browser/eval",
                post(move |Json(_b): Json<serde_json::Value>| {
                    let h = h1.clone();
                    async move {
                        if h.eval_refused.load(std::sync::atomic::Ordering::SeqCst) {
                            return Json(serde_json::json!({ "ok": false, "error": "eval is refused on this tab: AgentMux couldn't check all of the page for Vault values or secrets it shows once" }));
                        }
                        let url = h.url.lock().unwrap().clone();
                        Json(serde_json::json!({ "ok": true, "data": { "result": url, "type": "string", "exception": null } }))
                    }
                }),
            )
            .route(
                "/agentmux/browser/act",
                post(move |Json(b): Json<serde_json::Value>| {
                    let h = h2.clone();
                    async move {
                        if let Some((state, pane)) = h.pause_on_act.lock().unwrap().take() {
                            crate::server::browser_actions::set_paused(&state, &pane, true);
                        }
                        if h.plain.load(std::sync::atomic::Ordering::SeqCst) {
                            return Json(serde_json::json!({ "ok": true, "data": { "after": { "tag": "input" } } }));
                        }
                        let ask = h.ask();
                        if b["approved"].as_bool() == Some(true) {
                            if b["approved_as"] != ask {
                                return Json(serde_json::json!({ "ok": false, "error": "the form changed" }));
                            }
                            h.clicks.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                            return Json(serde_json::json!({ "ok": true, "data": { "after": { "tag": "button" } } }));
                        }
                        Json(serde_json::json!({ "ok": true, "data": { "after": { "needs_approval": ask } } }))
                    }
                }),
            )
            .route(
                "/agentmux/browser/dialog_answer",
                post(move |Json(b): Json<serde_json::Value>| {
                    let h = h3.clone();
                    async move {
                        h.dialog_answers.lock().unwrap().push(b);
                        Json(serde_json::json!({ "ok": true, "data": {} }))
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        port
    }
}

async fn wait_for_banner(state: &AppState, pane: &str) -> serde_json::Value {
    for _ in 0..200 {
        let block = state.mstore.must_get::<crate::backend::obj::Block>(pane).unwrap();
        if let Some(b) = block.meta.get("browser:attention").filter(|v| !v.is_null()) {
            return b.clone();
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("no banner on {pane}");
}

// SPEC_BROWSER_PANE_BYPASS_2026_10_16.md: only the person grants a bypass,
// through the host; under it the agent's committing clicks on the granted
// site run without a banner; off that site, and for payments, they ask; the
// agent can end it but never start it.
#[tokio::test]
async fn bypass_is_granted_only_through_the_host_and_lifts_approvals_on_its_site() {
    use axum::http::StatusCode;
    let state = test_state();
    let ws_id = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_id = dispatch_apply(&state, Command::CreateTab { workspace_id: ws_id, name: "t".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    let own = stand_in_pane(&state, &tab_id).await;
    let (agent, auth) = signed_agent_on(&state, &own);
    let fake = BypassFakeHost::default();
    *fake.url.lock().unwrap() = "https://github.com/example/repo/issues/1".into();
    *fake.what.lock().unwrap() = "Click \"Delete draft\"".into();
    let port = fake.serve().await;
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port, token: "host-ipc-token".into() });
    let app = crate::server::build_router(state.clone());
    let host = [("X-Host-Token", "host-ipc-token")];

    let (s, body) = post_json(&app, "/api/v1/ui/browser/open", merged(&auth, serde_json::json!({ "url": "https://github.com/" }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let pane = body["data"]["pane"].as_str().unwrap().to_string();
    let grant = |origins: serde_json::Value, who: &str| {
        serde_json::json!({ "block_id": pane, "on": true, "minutes": 15, "agent": who, "origins": origins })
    };

    // Without bypass, eval on a driven pane is refused.
    let (s, _) = post_json(&app, "/api/v1/ui/browser/eval", merged(&auth, serde_json::json!({ "pane": pane, "script": "1" }))).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // An agent can't grant itself one: the host route wants the host's token.
    let ok_grant = grant(serde_json::json!(["https://github.com"]), &agent);
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_bypass", ok_grant.clone(), &[]).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_bypass", ok_grant.clone(), &[("X-Host-Token", "guess")]).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    // The host's grant holds only if what the person was shown still holds.
    let (s, body) = post_json_headers(&app, "/api/v1/host/browser_bypass", grant(serde_json::json!(["https://github.com"]), "someone-else"), &host).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    let (s, body) = post_json_headers(&app, "/api/v1/host/browser_bypass", grant(serde_json::json!(["https://evil.example"]), &agent), &host).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert!(crate::server::browser_bypass::active_for(&pane, &agent).is_none());

    // The person's button must not depend on the agent's `eval`, which scans the page for
    // secrets first: on a large page that outlasts the button, and on a page that shows
    // a secret it refuses. It reads the address the browser keeps.
    fake.eval_refused.store(true, std::sync::atomic::Ordering::SeqCst);
    let (s, body) = post_json_headers(&app, "/api/v1/host/browser_bypass", ok_grant.clone(), &host).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["minutes"], 15);
    fake.eval_refused.store(false, std::sync::atomic::Ordering::SeqCst);
    let block = state.mstore.must_get::<crate::backend::obj::Block>(&pane).unwrap();
    assert_eq!(block.meta.get("browser:bypass").unwrap()["agent"], agent.as_str());

    // A committing click on the granted site is made at once, with no banner.
    let click = merged(&auth, serde_json::json!({ "pane": pane, "ref": "e1", "action": "click" }));
    let (s, body) = post_json(&app, "/api/v1/ui/browser/act", click.clone()).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["bypassed"], true);
    assert_eq!(fake.clicks.load(std::sync::atomic::Ordering::SeqCst), 1);
    let block = state.mstore.must_get::<crate::backend::obj::Block>(&pane).unwrap();
    assert!(block.meta.get("browser:attention").is_none_or(|v| v.is_null()));
    // A description under the name rides along to the banner (roadblocks
    // report R7) and changes nothing about a click it doesn't make a payment.
    *fake.description.lock().unwrap() = "This can't be undone".into();
    let (s, body) = post_json(&app, "/api/v1/ui/browser/act", click.clone()).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["bypassed"], true);
    assert_eq!(fake.clicks.load(std::sync::atomic::Ordering::SeqCst), 2);
    *fake.description.lock().unwrap() = String::new();
    // Eval stays refused: bypass covers committing clicks only, where the
    // payment and secret-field checks hold.
    let (s, _) = post_json(&app, "/api/v1/ui/browser/eval", merged(&auth, serde_json::json!({ "pane": pane, "script": "1" }))).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // A payment still asks.
    *fake.what.lock().unwrap() = "Click \"Pay now\"".into();
    let asking = {
        let (app, click) = (app.clone(), click.clone());
        tokio::spawn(async move { post_json(&app, "/api/v1/ui/browser/act", click).await })
    };
    let banner = wait_for_banner(&state, &pane).await;
    assert_eq!(banner["kind"], "approval");
    let answer = serde_json::json!({ "block_id": pane, "id": banner["id"], "decision": "cancel" });
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_attention", answer, &host).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(asking.await.unwrap().0, StatusCode::FORBIDDEN);
    assert_eq!(fake.clicks.load(std::sync::atomic::Ordering::SeqCst), 2);
    *fake.what.lock().unwrap() = "Click \"Delete draft\"".into();

    // So does a payment word on a later line of the element's text: the
    // description can only make a click ask, never stop it asking (R7).
    *fake.what.lock().unwrap() = "Click \"$20.00\"".into();
    *fake.description.lock().unwrap() = "Pay now".into();
    let asking = {
        let (app, click) = (app.clone(), click.clone());
        tokio::spawn(async move { post_json(&app, "/api/v1/ui/browser/act", click).await })
    };
    let banner = wait_for_banner(&state, &pane).await;
    assert_eq!(banner["kind"], "approval");
    assert_eq!(banner["description"], "Pay now");
    let answer = serde_json::json!({ "block_id": pane, "id": banner["id"], "decision": "cancel" });
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_attention", answer, &host).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(asking.await.unwrap().0, StatusCode::FORBIDDEN);
    assert_eq!(fake.clicks.load(std::sync::atomic::Ordering::SeqCst), 2);
    *fake.what.lock().unwrap() = "Click \"Delete draft\"".into();
    *fake.description.lock().unwrap() = String::new();

    // Off the granted site, a committing click asks again.
    *fake.url.lock().unwrap() = "https://accounts.google.com/o/oauth2".into();
    let asking = {
        let (app, click) = (app.clone(), click.clone());
        tokio::spawn(async move { post_json(&app, "/api/v1/ui/browser/act", click).await })
    };
    let banner = wait_for_banner(&state, &pane).await;
    assert_eq!(banner["kind"], "approval");
    let answer = serde_json::json!({ "block_id": pane, "id": banner["id"], "decision": "cancel" });
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_attention", answer, &host).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(asking.await.unwrap().0, StatusCode::FORBIDDEN);
    assert_eq!(fake.clicks.load(std::sync::atomic::Ordering::SeqCst), 2);
    *fake.url.lock().unwrap() = "https://github.com/example/repo/issues/1".into();

    // The agent can end its own bypass; the strip goes, and clicks ask again.
    let (s, body) = post_json(&app, "/api/v1/ui/browser/end_bypass", merged(&auth, serde_json::json!({ "pane": pane }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["ended"], true);
    let block = state.mstore.must_get::<crate::backend::obj::Block>(&pane).unwrap();
    assert_eq!(block.meta["browser:bypass"], serde_json::json!({ "agent": agent, "ended": "the agent turned it off" }));
    assert!(crate::server::browser_bypass::active_for(&pane, &agent).is_none());

    // The agent asks; the person's Allow, through the host, grants it.
    let request = merged(&auth, serde_json::json!({ "pane": pane, "reason": "Delete 75 old drafts", "minutes": 60 }));
    let asking = {
        let (app, request) = (app.clone(), request.clone());
        tokio::spawn(async move { post_json(&app, "/api/v1/ui/browser/request_bypass", request).await })
    };
    let banner = wait_for_banner(&state, &pane).await;
    assert_eq!(banner["kind"], "bypass");
    assert_eq!(banner["reason"], "Delete 75 old drafts");
    assert_eq!(banner["origins"], serde_json::json!(["https://github.com"]));
    assert_eq!(banner["minutes"], 60);
    // Not by the agent itself.
    let answer = serde_json::json!({ "block_id": pane, "id": banner["id"], "decision": "approve" });
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_attention", answer.clone(), &[]).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_attention", answer, &host).await;
    assert_eq!(s, StatusCode::OK);
    let (s, body) = asking.await.unwrap();
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["answer"], "granted");
    assert_eq!(body["data"]["minutes"], 60);
    assert!(crate::server::browser_bypass::active_for(&pane, &agent).is_some());

    // The person's End bypass, through the host.
    let (s, body) = post_json_headers(&app, "/api/v1/host/browser_bypass", serde_json::json!({ "block_id": pane, "on": false }), &host).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert!(crate::server::browser_bypass::active_for(&pane, &agent).is_none());
    // The person ended it: the strip just goes, with no note telling them so.
    let block = state.mstore.must_get::<crate::backend::obj::Block>(&pane).unwrap();
    assert!(block.meta.get("browser:bypass").is_none_or(|v| v.is_null()));

    // A No cools down: the agent can't ask again at once.
    let asking = {
        let (app, request) = (app.clone(), request.clone());
        tokio::spawn(async move { post_json(&app, "/api/v1/ui/browser/request_bypass", request).await })
    };
    let banner = wait_for_banner(&state, &pane).await;
    let answer = serde_json::json!({ "block_id": pane, "id": banner["id"], "decision": "cancel" });
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_attention", answer, &host).await;
    assert_eq!(s, StatusCode::OK);
    let (s, body) = asking.await.unwrap();
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["answer"], "declined");
    let (s, _) = post_json(&app, "/api/v1/ui/browser/request_bypass", request).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS);
}

/// What `request_bypass` answers for each way the request can be refused and for each answer the
/// person gives: bad powers, no reason, Allow but ask each line, Always, and a take-over during the banner.
#[tokio::test]
async fn a_bypass_request_is_refused_or_answered_by_what_the_person_chooses() {
    use axum::http::StatusCode;
    let state = test_state();
    let ws_id = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_id = dispatch_apply(&state, Command::CreateTab { workspace_id: ws_id, name: "t".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    let own = stand_in_pane(&state, &tab_id).await;
    let (agent, auth) = signed_agent_on(&state, &own);
    let fake = BypassFakeHost::default();
    *fake.url.lock().unwrap() = "https://github.com/example/repo/issues/1".into();
    let port = fake.serve().await;
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port, token: "host-ipc-token".into() });
    let app = crate::server::build_router(state.clone());
    let host = [("X-Host-Token", "host-ipc-token")];
    let (s, body) = post_json(&app, "/api/v1/ui/browser/open", merged(&auth, serde_json::json!({ "url": "https://github.com/" }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let pane = body["data"]["pane"].as_str().unwrap().to_string();
    let request = |extra: serde_json::Value| {
        let mut base = serde_json::json!({ "pane": pane, "reason": "Delete 75 old drafts" });
        base.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        merged(&auth, base)
    };
    // The person's answer to the banner, then the agent's reply.
    let ask_and_answer = |extra: serde_json::Value, decision: &'static str| {
        let (app, state, pane, host, req) = (app.clone(), state.clone(), pane.clone(), host, request(extra));
        async move {
            let asking = {
                let (app, req) = (app.clone(), req.clone());
                tokio::spawn(async move { post_json(&app, "/api/v1/ui/browser/request_bypass", req).await })
            };
            let banner = wait_for_banner(&state, &pane).await;
            let answer = serde_json::json!({ "block_id": pane, "id": banner["id"], "decision": decision });
            let (s, _) = post_json_headers(&app, "/api/v1/host/browser_attention", answer, &host).await;
            assert_eq!(s, StatusCode::OK);
            asking.await.unwrap()
        }
    };

    // A power that does not exist, and no reason, are refused before anyone is asked.
    let (s, body) = post_json(&app, "/api/v1/ui/browser/request_bypass", request(serde_json::json!({ "powers": ["no-such-power"] }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap_or_default().contains("unknown power"), "{body}");
    let (s, body) = post_json(&app, "/api/v1/ui/browser/request_bypass", request(serde_json::json!({ "reason": "   " }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap_or_default().contains("what you need it for"), "{body}");

    // Allow, but ask on each terminal line: the grant carries the asking form of the power.
    let (s, body) = ask_and_answer(serde_json::json!({ "powers": ["terminal"] }), "approve_ask").await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["answer"], "granted");
    let asking_form = crate::server::browser_powers::names(&[crate::server::browser_powers::Power::Clicks, crate::server::browser_powers::Power::TerminalAsk]);
    assert_eq!(body["data"]["powers"], serde_json::json!(asking_form));
    assert_eq!(body["data"]["always"], false);
    let (s, _) = post_json(&app, "/api/v1/ui/browser/end_bypass", merged(&auth, serde_json::json!({ "pane": pane }))).await;
    assert_eq!(s, StatusCode::OK);

    // Always: the sites on the banner become a standing row, and the grant is made from it.
    let (s, body) = ask_and_answer(serde_json::json!({}), "approve_always").await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["answer"], "granted");
    assert_eq!(body["data"]["always"], true);
    let (s, _) = post_json(&app, "/api/v1/ui/browser/end_bypass", merged(&auth, serde_json::json!({ "pane": pane }))).await;
    assert_eq!(s, StatusCode::OK);
    for row in crate::server::browser_standing::list().into_iter().filter(|r| r.agent == agent) {
        let _ = crate::server::browser_standing::revoke(&state, &row.id);
    }

    // A take-over while the banner is up ends it: the agent is told it was declined and holds no grant.
    let asking = {
        let (app, req) = (app.clone(), request(serde_json::json!({})));
        tokio::spawn(async move { post_json(&app, "/api/v1/ui/browser/request_bypass", req).await })
    };
    let banner = wait_for_banner(&state, &pane).await;
    let oref = format!("block:{pane}");
    let mut clear = crate::backend::obj::MetaMapType::new();
    clear.insert("browser:owner_agent".into(), serde_json::Value::Null);
    crate::server::browser_owner::guard_client_meta_write(&oref, &clear).unwrap();
    crate::server::service::update_object_meta(&state.mstore, &oref, &clear).unwrap();
    let _ = banner;
    let (s, body) = tokio::time::timeout(std::time::Duration::from_secs(5), asking).await.expect("the request ends").unwrap();
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["answer"], "declined");
    assert!(crate::server::browser_bypass::active_for(&pane, &agent).is_none());
}

/// The entries of `pane`'s action log, as the header reads them.
fn logged(state: &AppState, pane: &str) -> Vec<serde_json::Value> {
    let block = state.mstore.must_get::<crate::backend::obj::Block>(pane).unwrap();
    block.meta.get("browser:actions").and_then(|v| v["entries"].as_array().cloned()).unwrap_or_default()
}

// PLAN_BROWSER_DRIVER_FIXES_2026_10_17.md §5: what an agent does in a pane it
// drives is logged with how it went (never what it typed); only the person
// pauses it, through the host; a pause refuses the agent's calls and stops
// an Auto-approve grant's clock, and Resume restores both; an agent reads the
// log of its own panes only, even while paused.
#[tokio::test]
async fn a_driven_panes_actions_are_logged_and_only_the_person_pauses_them() {
    use axum::http::StatusCode;
    use std::sync::atomic::Ordering::SeqCst;
    let state = test_state();
    let ws_id = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_id = dispatch_apply(&state, Command::CreateTab { workspace_id: ws_id, name: "t".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    let own = stand_in_pane(&state, &tab_id).await;
    let (agent, auth) = signed_agent_on(&state, &own);
    let other_own = stand_in_pane(&state, &tab_id).await;
    let (_other, other_auth) = signed_agent_on(&state, &other_own);
    let fake = BypassFakeHost::default();
    *fake.url.lock().unwrap() = "https://github.com/example/repo/issues/1".into();
    *fake.what.lock().unwrap() = "Click \"Delete draft\"".into();
    let port = fake.serve().await;
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port, token: "host-ipc-token".into() });
    let app = crate::server::build_router(state.clone());
    let host = [("X-Host-Token", "host-ipc-token")];

    let (s, body) = post_json(&app, "/api/v1/ui/browser/open", merged(&auth, serde_json::json!({ "url": "https://github.com/" }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let pane = body["data"]["pane"].as_str().unwrap().to_string();

    // A fill is logged by its field, never its value.
    fake.plain.store(true, SeqCst);
    let fill = merged(&auth, serde_json::json!({ "pane": pane, "ref": "e4", "action": "fill", "text": "hunter2-typed" }));
    let (s, body) = post_json(&app, "/api/v1/ui/browser/act", fill.clone()).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let log = logged(&state, &pane);
    assert_eq!(log.len(), 1);
    assert_eq!(log[0]["kind"], "fill");
    assert_eq!(log[0]["target"], "e4");
    assert_eq!(log[0]["how"], "allowed");
    assert_eq!(log[0]["agent"], agent.as_str());
    let block = state.mstore.must_get::<crate::backend::obj::Block>(&pane).unwrap();
    assert!(!serde_json::to_string(&block.meta).unwrap().contains("hunter2"));

    // A refusal is logged with its reason.
    let (s, _) = post_json(&app, "/api/v1/ui/browser/eval", merged(&auth, serde_json::json!({ "pane": pane, "script": "1" }))).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let log = logged(&state, &pane);
    assert_eq!(log[1]["kind"], "eval");
    assert!(log[1]["how"].as_str().unwrap().starts_with("refused: "), "{}", log[1]);

    // The person's Auto-approve, and a click made under it, with its page.
    fake.plain.store(false, SeqCst);
    let grant = serde_json::json!({ "block_id": pane, "on": true, "minutes": 15, "agent": agent, "origins": ["https://github.com"] });
    let (s, body) = post_json_headers(&app, "/api/v1/host/browser_bypass", grant, &host).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let click = merged(&auth, serde_json::json!({ "pane": pane, "ref": "e9", "action": "click" }));
    let (s, body) = post_json(&app, "/api/v1/ui/browser/act", click.clone()).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let log = logged(&state, &pane);
    assert_eq!(log[2]["kind"], "auto-approve-on");
    assert_eq!(log[2]["how"], "by the user");
    assert_eq!(log[3]["kind"], "click");
    assert_eq!(log[3]["how"], "auto-approved");
    assert_eq!(log[3]["target"], "\"Delete draft\"");
    assert_eq!(log[3]["url"], "https://github.com/example/repo/issues/1");

    // Only the person pauses: an agent with the auth key alone gets 403.
    let pause = serde_json::json!({ "block_id": pane, "paused": true });
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_pause", pause.clone(), &[]).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_pause", pause.clone(), &[("X-Host-Token", "guess")]).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert!(!crate::server::browser_actions::is_paused(&pane));
    let (s, body) = post_json_headers(&app, "/api/v1/host/browser_pause", pause, &host).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["paused"], true);
    let block = state.mstore.must_get::<crate::backend::obj::Block>(&pane).unwrap();
    assert_eq!(block.meta.get("browser:paused"), Some(&serde_json::json!(true)));
    // The grant's clock stands still while paused.
    assert!(block.meta["browser:bypass"]["paused_left"].as_u64().is_some_and(|ms| ms > 14 * 60 * 1000));
    assert!(crate::server::browser_bypass::active_for(&pane, &agent).unwrap().paused_at.is_some());

    // Paused: every call on the pane is refused, and nothing is made.
    let (s, body) = post_json(&app, "/api/v1/ui/browser/act", click.clone()).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert!(body["error"].as_str().unwrap().contains("the user paused this pane"), "{body}");
    let (s, _) = post_json(&app, "/api/v1/ui/browser/snapshot", merged(&auth, serde_json::json!({ "pane": pane }))).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(fake.clicks.load(SeqCst), 1);
    // Its log is still the agent's to read, and only its own.
    let (s, body) = post_json(&app, "/api/v1/ui/browser/actions", merged(&auth, serde_json::json!({ "pane": pane }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["paused"], true);
    let entries = body["data"]["entries"].as_array().unwrap();
    assert_eq!(entries.last().unwrap()["kind"], "pause");
    assert_eq!(entries.last().unwrap()["how"], "by the user");
    let (s, _) = post_json(&app, "/api/v1/ui/browser/actions", merged(&other_auth, serde_json::json!({ "pane": pane }))).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // Resume, through the host, restores the agent and the grant's clock.
    let (s, body) = post_json_headers(&app, "/api/v1/host/browser_pause", serde_json::json!({ "block_id": pane, "paused": false }), &host).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert!(crate::server::browser_bypass::active_for(&pane, &agent).unwrap().paused_at.is_none());
    let block = state.mstore.must_get::<crate::backend::obj::Block>(&pane).unwrap();
    assert!(block.meta.get("browser:paused").is_none_or(|v| v.is_null()));
    assert!(block.meta["browser:bypass"].get("paused_left").is_none());
    let (s, body) = post_json(&app, "/api/v1/ui/browser/act", click).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(fake.clicks.load(SeqCst), 2);
    let log = logged(&state, &pane);
    let kinds: Vec<&str> = log.iter().map(|e| e["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["fill", "eval", "auto-approve-on", "click", "pause", "resume", "click"]);

    // A Pause that lands after the act passed target_block_id still stops
    // the click Auto-approve would have made.
    *fake.pause_on_act.lock().unwrap() = Some((state.clone(), pane.clone()));
    let (s, body) = post_json(&app, "/api/v1/ui/browser/act", merged(&auth, serde_json::json!({ "pane": pane, "ref": "e9", "action": "click" }))).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(fake.clicks.load(SeqCst), 2, "nothing was clicked");
    let log = logged(&state, &pane);
    assert_eq!(log.last().unwrap()["kind"], "click");
    assert!(log.last().unwrap()["how"].as_str().unwrap().starts_with("refused: the user paused this pane"), "{}", log.last().unwrap());

    // Take over ends the pause, and the header's copy of it too; the log
    // outlives it, and goes with the pane.
    let mut clear = crate::backend::obj::MetaMapType::new();
    clear.insert("browser:owner_agent".into(), serde_json::Value::Null);
    crate::server::browser_owner::guard_client_meta_write(&format!("block:{pane}"), &clear).unwrap();
    assert!(!crate::server::browser_actions::is_paused(&pane));
    let block = state.mstore.must_get::<crate::backend::obj::Block>(&pane).unwrap();
    assert!(block.meta.get("browser:paused").is_none_or(|v| v.is_null()), "{:?}", block.meta.get("browser:paused"));
    assert_eq!(crate::server::browser_actions::entries(&pane).1.len(), 9);
    crate::server::browser_actions::drop_pane(&pane);
    assert_eq!(crate::server::browser_actions::entries(&pane).0, 0);
}

/// An Auto-approve grant ends after its agent goes quiet on the pane, and the
/// strip says why; a Browser call keeps it alive. Take over takes the strip
/// down with the grant (roadblocks report R9, R11).
#[tokio::test]
async fn auto_approve_ends_when_its_agent_goes_quiet_or_the_user_takes_over() {
    use axum::http::StatusCode;
    use crate::server::browser_bypass;
    let state = test_state();
    let ws_id = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_id = dispatch_apply(&state, Command::CreateTab { workspace_id: ws_id, name: "t".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    let own = stand_in_pane(&state, &tab_id).await;
    let (agent, auth) = signed_agent_on(&state, &own);
    let fake = BypassFakeHost::default();
    *fake.url.lock().unwrap() = "https://github.com/example/repo/issues/1".into();
    let port = fake.serve().await;
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port, token: "host-ipc-token".into() });
    let app = crate::server::build_router(state.clone());
    let (s, body) = post_json(&app, "/api/v1/ui/browser/open", merged(&auth, serde_json::json!({ "url": "https://github.com/" }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let pane = body["data"]["pane"].as_str().unwrap().to_string();
    let strip = |state: &AppState| {
        let block = state.mstore.must_get::<crate::backend::obj::Block>(&pane).unwrap();
        block.meta.get("browser:bypass").cloned().unwrap_or(serde_json::Value::Null)
    };

    // A grant that ends after one quiet second.
    let idle = std::time::Duration::from_secs(1);
    browser_bypass::tests_grant_idle(&state, &pane, &agent, idle);
    assert_eq!(strip(&state)["agent"], agent.as_str());
    // A Browser call on the pane, before the second is up, keeps it alive past it.
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    let (s, body) = post_json(&app, "/api/v1/ui/browser/request_bypass", merged(&auth, serde_json::json!({ "pane": pane, "reason": "x" }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["answer"], "granted");
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    assert!(browser_bypass::active_for(&pane, &agent).is_some(), "touched 0.6 s ago, so not quiet yet");
    // Then nothing: it ends, and the strip says why.
    let mut ended = serde_json::Value::Null;
    for _ in 0..100 {
        ended = strip(&state);
        if ended.get("ended").is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(ended, serde_json::json!({ "agent": agent, "ended": browser_bypass::IDLE_REASON }));
    assert!(browser_bypass::active_for(&pane, &agent).is_none());

    // Take over ends a grant and takes its strip down.
    browser_bypass::tests_grant_idle(&state, &pane, &agent, std::time::Duration::from_secs(600));
    assert_eq!(strip(&state)["agent"], agent.as_str());
    let oref = format!("block:{pane}");
    let mut clear = crate::backend::obj::MetaMapType::new();
    clear.insert("browser:owner_agent".into(), serde_json::Value::Null);
    crate::server::browser_owner::guard_client_meta_write(&oref, &clear).unwrap();
    crate::server::service::update_object_meta(&state.mstore, &oref, &clear).unwrap();
    assert!(browser_bypass::active_for(&pane, &agent).is_none());
    assert!(strip(&state).is_null(), "{}", strip(&state));
}

// SPEC_BROWSER_PANE_NATIVE_DIALOGS_2026_10_17.md: only the host reports a
// page's dialog; an alert is accepted and a prompt cancelled; a confirm asks
// the person, unless it follows the agent's own click under auto-approve; and
// the agent hears of each one.
#[tokio::test]
async fn a_page_dialog_is_decided_by_policy_or_asked_and_only_the_host_reports_one() {
    use axum::http::StatusCode;
    let state = test_state();
    let ws_id = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_id = dispatch_apply(&state, Command::CreateTab { workspace_id: ws_id, name: "t".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    let own = stand_in_pane(&state, &tab_id).await;
    let (agent, auth) = signed_agent_on(&state, &own);
    let fake = BypassFakeHost::default();
    *fake.url.lock().unwrap() = "https://github.com/example/repo/issues/1".into();
    *fake.what.lock().unwrap() = "Click \"Delete revision\"".into();
    let port = fake.serve().await;
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port, token: "host-ipc-token".into() });
    let app = crate::server::build_router(state.clone());
    let host = [("X-Host-Token", "host-ipc-token")];
    let (s, body) = post_json(&app, "/api/v1/ui/browser/open", merged(&auth, serde_json::json!({ "url": "https://github.com/" }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let pane = body["data"]["pane"].as_str().unwrap().to_string();
    let report = |id: &str, kind: &str, message: &str| {
        serde_json::json!({ "id": id, "target": pane, "kind": kind, "message": message, "origin": "https://github.com" })
    };
    let decision = |body: &serde_json::Value| body["data"]["decision"].as_str().unwrap_or("").to_string();

    // Only the host reports one.
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_dialog", report("d0", "confirm", "Sure?"), &[]).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // An alert only informs; a prompt wants typed text.
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_dialog", report("d1", "alert", "Saved"), &host).await;
    assert_eq!(decision(&body), "accept");
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_dialog", report("d2", "prompt", "Name?"), &host).await;
    assert_eq!(decision(&body), "cancel");

    // A confirm the page shows on its own asks the person, and the agent's
    // tools on the pane wait meanwhile.
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_dialog", report("d3", "confirm", "Leave this <b>page</b>?"), &host).await;
    assert_eq!(decision(&body), "parked");
    let banner = wait_for_banner(&state, &pane).await;
    assert_eq!(banner["kind"], "dialog");
    assert_eq!(banner["dialogKind"], "confirm");
    assert_eq!(banner["message"], "Leave this <b>page</b>?");
    assert_eq!(banner["origin"], "https://github.com");
    let click = merged(&auth, serde_json::json!({ "pane": pane, "ref": "e1", "action": "click" }));
    let (s, _) = post_json(&app, "/api/v1/ui/browser/act", click.clone()).await;
    assert_eq!(s, StatusCode::CONFLICT);
    // The person's OK goes to the host as the dialog's answer.
    let answer = serde_json::json!({ "block_id": pane, "id": banner["id"], "decision": "approve" });
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_attention", answer, &host).await;
    assert_eq!(s, StatusCode::OK);
    for _ in 0..200 {
        if !fake.dialog_answers.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(*fake.dialog_answers.lock().unwrap(), vec![serde_json::json!({ "id": "d3", "accept": true })]);

    // Under auto-approve, the confirm that follows the agent's own click is
    // accepted for it; a second one is not that click's.
    let grant = serde_json::json!({ "block_id": pane, "on": true, "minutes": 15, "agent": agent, "origins": ["https://github.com"] });
    for _ in 0..200 {
        if crate::server::browser_attention::waiting_on_user(&pane).is_none() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let (s, body) = post_json_headers(&app, "/api/v1/host/browser_bypass", grant, &host).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (s, body) = post_json(&app, "/api/v1/ui/browser/act", click).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_dialog", report("d4", "confirm", "Are you sure?"), &host).await;
    assert_eq!(decision(&body), "accept");
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_dialog", report("d5", "confirm", "Really delete everything?"), &host).await;
    assert_eq!(decision(&body), "parked");
    wait_for_banner(&state, &pane).await;
    // The page navigated away: the question comes down.
    let ended = serde_json::json!({ "id": "d5", "target": pane, "ended": true });
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_dialog", ended, &host).await;
    assert_eq!(s, StatusCode::OK);
    for _ in 0..200 {
        if crate::server::browser_attention::waiting_on_user(&pane).is_none() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(crate::server::browser_attention::waiting_on_user(&pane).is_none());

    // The agent hears of every one, with what became of it, once.
    let (s, body) = post_json(&app, "/api/v1/ui/browser/dialogs", auth.clone()).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let seen: Vec<(String, String)> = body["data"]["dialogs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| (d["kind"].as_str().unwrap().to_string(), d["decision"].as_str().unwrap().to_string()))
        .collect();
    for want in [("alert", "accepted"), ("prompt", "cancelled"), ("confirm", "asking the user"), ("confirm", "accepted")] {
        assert!(seen.contains(&(want.0.to_string(), want.1.to_string())), "{want:?} in {seen:?}");
    }
    assert!(seen.contains(&("dialog".to_string(), "ended".to_string())), "{seen:?}");
    // Ended is what became of it: not a Cancel the user never gave.
    assert_eq!(seen.iter().filter(|(_, d)| d == "cancelled").count(), 1, "only the prompt: {seen:?}");
    let (_, body) = post_json(&app, "/api/v1/ui/browser/dialogs", auth).await;
    assert!(body["data"]["dialogs"].as_array().unwrap().is_empty());
}

/// A CEF host stand-in that records the addresses srv loads in a pane
/// (`navigate`) and takes srv's pushes of the owned panes.
#[derive(Clone, Default)]
struct NavFakeHost {
    loads: std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
}

impl NavFakeHost {
    async fn serve(&self) -> u16 {
        use axum::{routing::post, Json, Router};
        let h = self.clone();
        let app = Router::new()
            .route(
                "/agentmux/browser/navigate",
                post(move |Json(b): Json<serde_json::Value>| {
                    let h = h.clone();
                    async move {
                        h.loads.lock().unwrap().push(b);
                        Json(serde_json::json!({ "ok": true, "data": {} }))
                    }
                }),
            )
            .route(
                "/agentmux/browser/owned_panes",
                post(|| async { Json(serde_json::json!({ "ok": true, "data": {} })) }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        port
    }

    async fn wait_for_loads(&self, n: usize) -> Vec<serde_json::Value> {
        for _ in 0..200 {
            if self.loads.lock().unwrap().len() >= n {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        self.loads.lock().unwrap().clone()
    }
}

async fn wait_for_banner_where(state: &AppState, pane: &str, want: impl Fn(&serde_json::Value) -> bool) -> serde_json::Value {
    let mut last = serde_json::Value::Null;
    for _ in 0..200 {
        let block = state.mstore.must_get::<crate::backend::obj::Block>(pane).unwrap();
        last = block.meta.get("browser:attention").cloned().unwrap_or(serde_json::Value::Null);
        if want(&last) {
            return last;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("the banner on {pane} never matched; last {last}");
}

// REPORT_BROWSER_PANE_BLANK_AFTER_BLOCKED_SIGN_IN_REDIRECT_RCA_2026_10_16.md
// §6.4: a navigation the host stopped during a hand-off (a sign-in leaving
// the pane's sites) is asked about over the hand-off; answering it brings the
// hand-off back, still waiting; Allow loads the address; Block and an address
// that isn't a web one end in a notice, never in nothing.
#[tokio::test]
async fn a_navigation_stopped_during_a_handoff_is_asked_about_over_it() {
    use axum::http::StatusCode;
    let state = test_state();
    let ws_id = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_id = dispatch_apply(&state, Command::CreateTab { workspace_id: ws_id, name: "t".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    let own = stand_in_pane(&state, &tab_id).await;
    let (_agent, auth) = signed_agent_on(&state, &own);
    let fake = NavFakeHost::default();
    let port = fake.serve().await;
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port, token: "host-ipc-token".into() });
    let app = crate::server::build_router(state.clone());
    let host = [("X-Host-Token", "host-ipc-token")];
    let open = merged(&auth, serde_json::json!({ "url": "https://github.com/login", "allowed_origins": ["github.com"] }));
    let (s, body) = post_json(&app, "/api/v1/ui/browser/open", open).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let pane = body["data"]["pane"].as_str().unwrap().to_string();
    let report = |url: &str| serde_json::json!({ "pane": pane, "target": pane, "url": url, "kind": "navigate" });
    let answer = |id: &serde_json::Value, decision: &str| serde_json::json!({ "block_id": pane, "id": id, "decision": decision });

    // The agent hands the pane over to sign in, and waits.
    let handoff = {
        let app = app.clone();
        let body = merged(&auth, serde_json::json!({ "pane": pane, "reason": "Sign in to GitHub" }));
        tokio::spawn(async move { post_json(&app, "/api/v1/ui/browser/handoff", body).await })
    };
    let h = wait_for_banner(&state, &pane).await;
    assert_eq!(h["kind"], "handoff");

    // "Continue with Google": the host stopped the redirect. Only the host reports one.
    let google = "https://accounts.google.com/o/oauth2/v2/auth?client_id=x";
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_navigation", report(google), &[]).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, body) = post_json_headers(&app, "/api/v1/host/browser_navigation", report(google), &host).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["asked"], true, "{body}");
    assert_eq!(body["data"]["settled"], "asking");
    let q = wait_for_banner_where(&state, &pane, |b| b["kind"] == "navigation").await;
    assert_eq!(q["origin"], "https://accounts.google.com");
    assert_eq!(q["url"], google);

    // Another attempt while that question is up is dropped, with a reason,
    // and no second banner.
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_navigation", report("https://accounts.google.com/x"), &host).await;
    assert_eq!(body["data"]["asked"], false, "{body}");
    assert_eq!(body["data"]["settled"], "busy");
    assert!(!body["data"]["reason"].as_str().unwrap_or("").is_empty());
    assert_eq!(wait_for_banner(&state, &pane).await["id"], q["id"]);

    // Allow: the site joins the list, the address loads, and the hand-off's
    // banner is back with the hand-off still waiting.
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_attention", answer(&q["id"], "approve"), &host).await;
    assert_eq!(s, StatusCode::OK);
    let loads = fake.wait_for_loads(1).await;
    assert_eq!(loads, vec![serde_json::json!({ "block_id": pane, "url": google })]);
    let back = wait_for_banner_where(&state, &pane, |b| b["kind"] == "handoff").await;
    assert_eq!(back["id"], h["id"]);
    assert!(crate::server::browser_allowlist::list_for(&pane).unwrap().contains(&"https://accounts.google.com".to_string()));
    assert!(!handoff.is_finished(), "the hand-off still waits for Done");
    assert_eq!(crate::server::browser_attention::waiting_on_user(&pane), Some(crate::server::browser_attention::Kind::Handoff));

    // Block ends in a notice saying so, with Allow still on offer; Allow
    // there loads it after all.
    let microsoft = "https://login.microsoftonline.com/common/oauth2";
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_navigation", report(microsoft), &host).await;
    assert_eq!(body["data"]["asked"], true, "{body}");
    let q = wait_for_banner_where(&state, &pane, |b| b["kind"] == "navigation").await;
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_attention", answer(&q["id"], "cancel"), &host).await;
    assert_eq!(s, StatusCode::OK);
    let n = wait_for_banner_where(&state, &pane, |b| b["kind"] == "notice").await;
    assert_eq!(n["why"], "You blocked it.");
    assert_eq!(n["allow"], true);
    assert_eq!(n["origin"], "https://login.microsoftonline.com");
    assert!(n["sites"].as_array().unwrap().contains(&serde_json::json!("https://github.com")));
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_attention", answer(&n["id"], "approve"), &host).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(fake.wait_for_loads(2).await[1], serde_json::json!({ "block_id": pane, "url": microsoft }));
    wait_for_banner_where(&state, &pane, |b| b["id"] == h["id"]).await;

    // An address that isn't a web one is never asked about: the pane says why.
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_navigation", report("data:text/html,hi"), &host).await;
    assert_eq!(body["data"]["settled"], "notice", "{body}");
    let n = wait_for_banner_where(&state, &pane, |b| b["kind"] == "notice").await;
    assert_eq!(n["allow"], false);
    // Dismissed (or Back), the hand-off is back.
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_attention", answer(&n["id"], "cancel"), &host).await;
    assert_eq!(s, StatusCode::OK);
    wait_for_banner_where(&state, &pane, |b| b["id"] == h["id"]).await;
    assert!(!handoff.is_finished());

    // Done ends the hand-off as before.
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_attention", answer(&h["id"], "done"), &host).await;
    assert_eq!(s, StatusCode::OK);
    let (s, body) = handoff.await.unwrap();
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["answer"], "done");
    wait_for_banner_where(&state, &pane, |b| b.is_null()).await;

    // A notice locks nothing: with one up, the agent's tools still reach the pane.
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_navigation", report("data:,x"), &host).await;
    assert_eq!(body["data"]["settled"], "notice", "{body}");
    wait_for_banner_where(&state, &pane, |b| b["kind"] == "notice").await;
    assert_eq!(crate::server::browser_attention::waiting_on_user(&pane), None);
    let (s, body) = post_json(&app, "/api/v1/ui/browser/focus_info", merged(&auth, serde_json::json!({ "pane": pane }))).await;
    assert_ne!(s, StatusCode::CONFLICT, "{body}");
}

// SPEC_BROWSER_PANE_FORMS_IN_FRAMES_AND_VISUAL_FALLBACK_2026_10_16.md §5.3: a
// snapshot that finds a frame from a site off the pane's list has the host
// report the site (kind `frame`); the person is asked in the banner, and Allow
// adds the site to the list without loading anything, while Dismiss changes
// nothing. It is a notice, so the agent's tools on the pane are never paused.
#[tokio::test]
async fn a_frame_from_a_site_off_the_list_is_asked_about_and_allowing_it_loads_nothing() {
    use axum::http::StatusCode;
    let state = test_state();
    let ws_id = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_id = dispatch_apply(&state, Command::CreateTab { workspace_id: ws_id, name: "t".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    let own = stand_in_pane(&state, &tab_id).await;
    let (_agent, auth) = signed_agent_on(&state, &own);
    let fake = NavFakeHost::default();
    let port = fake.serve().await;
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port, token: "host-ipc-token".into() });
    let app = crate::server::build_router(state.clone());
    let host = [("X-Host-Token", "host-ipc-token")];
    let open = merged(&auth, serde_json::json!({ "url": "https://www.example.gov/", "allowed_origins": ["www.example.gov"] }));
    let (s, body) = post_json(&app, "/api/v1/ui/browser/open", open).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let pane = body["data"]["pane"].as_str().unwrap().to_string();
    let report = |site: &str| serde_json::json!({ "pane": pane, "target": pane, "url": site, "kind": "frame" });
    let answer = |id: &serde_json::Value, decision: &str| serde_json::json!({ "block_id": pane, "id": id, "decision": decision });

    // Only the host reports one.
    let forms = "https://forms.example.gov";
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_navigation", report(forms), &[]).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // The question is a navigation banner marked as a frame's.
    let (s, body) = post_json_headers(&app, "/api/v1/host/browser_navigation", report(forms), &host).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["settled"], "notice", "{body}");
    let q = wait_for_banner_where(&state, &pane, |b| b["kind"] == "notice").await;
    assert_eq!(q["frame"], true);
    assert_eq!(q["origin"], forms);
    assert_eq!(q["allow"], true);
    assert_eq!(crate::server::browser_attention::waiting_on_user(&pane), None, "an incidental frame doesn't pause the agent's tools");

    // Allow: the site joins the list and nothing is loaded.
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_attention", answer(&q["id"], "approve"), &host).await;
    assert_eq!(s, StatusCode::OK);
    wait_for_banner_where(&state, &pane, |b| b.is_null()).await;
    assert!(crate::server::browser_allowlist::list_for(&pane).unwrap().contains(&forms.to_string()));
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    assert!(fake.wait_for_loads(0).await.is_empty(), "allowing a frame's site loads no address");

    // Reported again once allowed, it is settled without a question.
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_navigation", report(forms), &host).await;
    assert_eq!(body["data"]["settled"], "replayed", "{body}");
    assert!(fake.wait_for_loads(0).await.is_empty());

    // Block: no navigation notice, no change to the list, nothing loaded.
    let ads = "https://ads.example.net";
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_navigation", report(ads), &host).await;
    assert_eq!(body["data"]["settled"], "notice", "{body}");
    let q = wait_for_banner_where(&state, &pane, |b| b["kind"] == "notice").await;

    // A second site while the first's notice is up doesn't replace it: srv says
    // busy, so the host asks about it at a later snapshot. The same site again
    // is already on show.
    let other = "https://other.example.org";
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_navigation", report(other), &host).await;
    assert_eq!(body["data"]["settled"], "busy", "{body}");
    assert_eq!(wait_for_banner(&state, &pane).await["id"], q["id"], "the first site's notice stays");
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_navigation", report(ads), &host).await;
    assert_eq!(body["data"]["settled"], "notice", "{body}");
    assert_eq!(wait_for_banner(&state, &pane).await["id"], q["id"]);

    // Dismissed: nothing is allowed, and the second site can be shown now.
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_attention", answer(&q["id"], "cancel"), &host).await;
    assert_eq!(s, StatusCode::OK);
    wait_for_banner_where(&state, &pane, |b| b.is_null()).await;
    assert!(!crate::server::browser_allowlist::list_for(&pane).unwrap().contains(&ads.to_string()));
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_navigation", report(other), &host).await;
    assert_eq!(body["data"]["settled"], "notice", "{body}");
    let q = wait_for_banner_where(&state, &pane, |b| b["kind"] == "notice").await;
    assert_eq!(q["origin"], other);
    let (s, _) = post_json_headers(&app, "/api/v1/host/browser_attention", answer(&q["id"], "cancel"), &host).await;
    assert_eq!(s, StatusCode::OK);
    wait_for_banner_where(&state, &pane, |b| b.is_null()).await;
    assert!(fake.wait_for_loads(0).await.is_empty());

    // What isn't a web site is never asked about.
    let (_, body) = post_json_headers(&app, "/api/v1/host/browser_navigation", report("null"), &host).await;
    assert_eq!(body["data"]["settled"], "notice", "{body}");
    wait_for_banner_where(&state, &pane, |b| b.is_null()).await;
}

/// What a container agent's `OpenBrowser` really does: the request the MCP tool sends, with the container's
/// token in the key header, opens a pane in a jar of its own (never the user's Personal profile) and says so.
#[tokio::test]
async fn a_container_agents_browser_open_gets_its_own_incognito_jar() {
    use ::tower::ServiceExt;
    let state = test_state();
    let ws_id = dispatch_apply(&state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    let tab_id = dispatch_apply(&state, Command::CreateTab { workspace_id: ws_id, name: "t".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
    let own = stand_in_pane(&state, &tab_id).await;
    let (agent, auth) = signed_agent_on(&state, &own);
    *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port: 1, token: "host-ipc-token".into() });
    let app = crate::server::build_router(state.clone());
    let token = crate::backend::container::credential::token_for_block(&own, Some(&agent));

    let open = |key: String, extra: serde_json::Value| {
        let app = app.clone();
        let body = merged(&auth, merged(&serde_json::json!({ "url": "https://example.com/" }), extra));
        async move {
            let req = axum::http::Request::builder()
                .uri("/api/v1/ui/browser/open")
                .method("POST")
                .header("X-AuthKey", key)
                .header("Content-Type", "application/json")
                .body(axum::body::Body::from(body.to_string()))
                .unwrap();
            let resp = app.oneshot(req).await.unwrap();
            let status = resp.status();
            let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
            (status, serde_json::from_slice::<serde_json::Value>(&bytes).unwrap_or_default())
        }
    };
    let identity_of = |body: &serde_json::Value| {
        let pane = body["data"]["pane"].as_str().unwrap().to_string();
        state.mstore.must_get::<crate::backend::obj::Block>(&pane).unwrap().meta.get("browser:identity").cloned()
    };

    // As KCont sent it: a site limit and a title, and no profile.
    let (s, body) = open(token.clone(), serde_json::json!({ "allowed_origins": ["https://example.com"], "title": "dev", "profile": "incognito" })).await;
    assert_eq!(s, axum::http::StatusCode::OK, "{body}");
    let jar = identity_of(&body).expect("the pane has a jar of its own, not Personal");
    assert!(jar.as_str().is_some_and(|j| j.starts_with("incognito:")), "{jar}");
    assert_eq!(body["data"]["browsing_as"], "incognito");

    let (s, body) = open(token.clone(), serde_json::json!({ "profile": "personal" })).await;
    assert_eq!(s, axum::http::StatusCode::BAD_REQUEST, "{body}");

    // The same request with the instance key (an agent on the user's machine) can ask for the user's own.
    let (s, body) = open("test-secret-key".to_string(), serde_json::json!({ "profile": "personal" })).await;
    assert_eq!(s, axum::http::StatusCode::OK, "{body}");
    assert_eq!(identity_of(&body), None);
    assert_eq!(body["data"]["browsing_as"], "personal");

    // And a pane that is a container agent's is one whichever key asks: the jar follows the agent, not the header.
    let mut block = state.mstore.must_get::<crate::backend::obj::Block>(&own).unwrap();
    block.meta.insert("agentMode".into(), serde_json::json!("container"));
    block.meta.insert("agentId".into(), serde_json::json!(agent));
    state.mstore.update(&mut block).unwrap();
    let (s, body) = open("test-secret-key".to_string(), serde_json::json!({ "profile": "personal" })).await;
    assert_eq!(s, axum::http::StatusCode::BAD_REQUEST, "{body}");
}

/// A title given to a browser pane at open is kept with the address it was given at, so the pane can drop the
/// title when it moves to another site; other views and untitled panes carry no such marker.
#[test]
fn a_browser_panes_given_title_is_kept_with_its_address() {
    let mut cmd = editor_open_cmd(None, "/work/repo", None, None);
    cmd.view = "browser".into();
    cmd.url = Some("https://signup.example.com/start".into());
    cmd.title = Some("Signup".into());
    let meta = pane::build_pane_meta(&cmd).unwrap();
    assert_eq!(meta["frame:title"], "Signup");
    assert_eq!(meta["frame:title_url"], "https://signup.example.com/start");

    cmd.title = None;
    assert!(!pane::build_pane_meta(&cmd).unwrap().contains_key("frame:title_url"), "no title, no marker");

    let mut files = editor_open_cmd(None, "/work/repo", None, None);
    files.view = "files".into();
    files.title = Some("Notes".into());
    files.url = Some("https://example.com".into());
    assert!(!pane::build_pane_meta(&files).unwrap().contains_key("frame:title_url"), "only a browser pane has an address");
}
