// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Saves an Incognito browser pane by every path srv has, then searches what would be on disk for its address.

use agentmux_common::ipc::{Command, Event};
use agentmux_common::{LayoutNode, LayoutNodeData};
use serde_json::{json, Value};

use crate::backend::layout_file::{export_workspace, ExportContext, WorkspaceWindow};
use crate::backend::obj::{Block, MetaMapType};
use crate::backend::session_snapshot::save_last_session_snapshot;
use crate::backend::storage::user_workspaces::UserWorkspaceRow;
use crate::server::service::session_restore::snapshot_workspace;
use crate::server::tests::{dispatch_apply, seed_tab, seed_workspace, test_state};

#[tokio::test]
async fn no_path_writes_an_incognito_panes_address() {
    let state = test_state();
    let store = state.mstore.clone();
    let ws = seed_workspace(&state, "w").await;
    let tab = seed_tab(&state, &ws, "t").await;
    let jar = format!("incognito:{}", uuid::Uuid::new_v4());

    // What the reducer records, and the event log is written from.
    let mut events = dispatch_apply(
        &state,
        Command::CreateBlock {
            tab_id: tab.clone(),
            meta: json!({ "view": "browser", "browser:identity": jar, "url": "https://hidden-site.example/a", "frame:title": "hidden-site" }),
        },
    )
    .await;
    let pane = events.iter().find_map(|e| match e { Event::BlockCreated { block_id, .. } => Some(block_id.clone()), _ => None }).unwrap();
    events.extend(dispatch_apply(&state, Command::UpdateBlockMeta { block_id: pane.clone(), meta_patch: json!({ "url": "https://hidden-site.example/b" }) }).await);
    let plain_events = dispatch_apply(&state, Command::CreateBlock { tab_id: tab.clone(), meta: json!({ "view": "browser", "url": "https://plain-site.example/" }) }).await;
    let plain = plain_events.iter().find_map(|e| match e { Event::BlockCreated { block_id, .. } => Some(block_id.clone()), _ => None }).unwrap();
    // Both panes placed in the tab: a layout file holds only what the tab's layout shows.
    let leaf = |block_id: &str| LayoutNode { id: format!("leaf-{block_id}"), size: 1.0, data: Some(LayoutNodeData { block_id: block_id.into(), ..Default::default() }), ..Default::default() };
    let tree = LayoutNode { id: "root".into(), children: vec![leaf(&pane), leaf(&plain)], ..Default::default() };
    events.extend(dispatch_apply(&state, Command::LayoutSetTree { tab_id: tab, new_tree: Some(tree), correlation_id: String::new(), slices: None }).await);

    // What the pane's view saves as the person browses.
    let mut patch = MetaMapType::new();
    patch.insert("url".into(), json!("https://hidden-site.example/c"));
    patch.insert("browser:sleep".into(), json!({ "url": "https://hidden-site.example/c", "title": "hidden-site", "favicon": "https://hidden-site.example/i.png" }));
    patch.insert("browser:popup_windows".into(), json!([{ "id": "p", "url": "https://hidden-site.example/popup" }]));
    // The sites a pane is limited to, and the ones it opened.
    for key in ["browser:allowed_origins", "browser:opened_origins"] {
        patch.insert(key.into(), json!(["https://hidden-site.example"]));
    }
    crate::server::http_shell::broadcast_meta_update(&state, &pane, &patch).unwrap();

    assert!(!events.iter().any(|e| matches!(e, Event::Error { .. })), "every command was taken: {events:?}");

    // The open tab still has all of it.
    assert_eq!(store.must_get::<Block>(&pane).unwrap().meta["url"], json!("https://hidden-site.example/c"));

    // The file that keeps an agent's panes, and the sites they are limited to, across an srv restart.
    crate::server::browser_owner::record(&pane, "lark");
    crate::server::browser_allowlist::set(&pane, vec!["https://hidden-site.example".to_string()]);
    let kept_over_restart = serde_json::to_string(&crate::server::browser_pane_records::to_write(&state)).unwrap();
    crate::server::browser_allowlist::drop_pane(&pane);
    crate::server::browser_owner::forget(&pane);

    // The records that copy panes: the last session, closed windows (the same snapshot), a saved workspace and a layout file.
    let snapshot = snapshot_workspace(&store, &ws).unwrap();
    assert!(save_last_session_snapshot(&store, snapshot.clone()));
    store.user_workspace_insert(&UserWorkspaceRow { id: "u".into(), name: "u".into(), record: Some(snapshot.to_string()), ..Default::default() }).unwrap();
    let ctx = ExportContext { home: None, app_version: "test".into(), instance: None, saved_at: String::new(), include_resume: false };
    let layout = export_workspace(&store, "w", &[WorkspaceWindow { workspace_id: ws.clone(), name: None, closed: false }], &ctx).unwrap();

    let dir = tempfile::tempdir().unwrap();
    store.vacuum_into(&dir.path().join("objects.db")).unwrap();
    let database = String::from_utf8_lossy(&std::fs::read(dir.path().join("objects.db")).unwrap()).into_owned();
    let logged: String = events.into_iter().map(|e| serde_json::to_string(&store.without_private(e)).unwrap()).collect();
    let written = [("database", database), ("layout file", serde_json::to_string(&layout.doc).unwrap()), ("event log", logged), ("pane records", kept_over_restart)];
    for (what, text) in &written {
        assert!(!text.contains("hidden-site"), "{what}");
    }
    assert!(written[0].1.contains("plain-site.example") && written[1].1.contains("plain-site.example"), "the search finds what is saved");
    let restored: Value = snapshot;
    assert!(restored.to_string().contains(&jar), "the tab is still recorded as an Incognito one");
}
