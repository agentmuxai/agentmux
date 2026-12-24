// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The host of a tmux mirror: its tabs and blocks are the app's, made through the reducer.

use agentmux_common::ipc::{Command, Event};
use agentmux_common::layout_types::{LayoutNode, LayoutNodeData};

use super::tmux_host::TmuxHost;
use super::AppState;
use crate::backend::obj::{Block, Tab};
use crate::backend::tmux_control::{Meta, MirrorHost};
use crate::server::tests::test_state;

async fn workspace_with_a_tab(state: &AppState) -> String {
    let events = crate::server::service::dispatch_to_reducer(state, Command::CreateWorkspace { name: "w".into() }).await;
    for event in &events {
        crate::persist_subscriber::apply_event_to_mstore(event, &state.mstore).unwrap();
    }
    let workspace_id = events
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .expect("a workspace");
    // A workspace keeps its last tab, so the mirrored one is never the last.
    let events = crate::server::service::dispatch_to_reducer(
        state,
        Command::CreateTab { workspace_id: workspace_id.clone(), name: "own".into() },
    )
    .await;
    for event in &events {
        crate::persist_subscriber::apply_event_to_mstore(event, &state.mstore).unwrap();
    }
    workspace_id
}

fn meta(pairs: &[(&str, &str)]) -> Meta {
    pairs.iter().map(|(k, v)| (k.to_string(), serde_json::json!(v))).collect()
}

fn leaf(id: &str, block_id: &str) -> LayoutNode {
    LayoutNode {
        id: id.into(),
        size: 1.0,
        data: Some(LayoutNodeData { block_id: block_id.into(), ..Default::default() }),
        ..Default::default()
    }
}

#[tokio::test]
async fn a_mirrored_window_is_a_tab_with_its_meta_and_a_terminal_block_in_it() {
    let state = test_state();
    let host = TmuxHost::new(state.clone(), workspace_with_a_tab(&state).await);

    let tab_id = host.create_tab("build".into(), meta(&[("tmux:session", "work")])).await.unwrap();
    let tab = state.mstore.must_get::<Tab>(&tab_id).unwrap();
    assert_eq!(tab.name, "build");
    assert_eq!(tab.meta.get("tmux:session").and_then(|v| v.as_str()), Some("work"));

    let block_id = host
        .create_block(tab_id.clone(), meta(&[("view", "term"), ("controller", "tmux"), ("tmux:pane", "%3")]))
        .await
        .unwrap();
    let block = state.mstore.must_get::<Block>(&block_id).unwrap();
    assert_eq!(block.meta.get("controller").and_then(|v| v.as_str()), Some("tmux"));
    assert!(state.mstore.must_get::<Tab>(&tab_id).unwrap().blockids.contains(&block_id));

    host.update_block_meta(block_id.clone(), meta(&[("tmux:window", "@2")])).await.unwrap();
    let block = state.mstore.must_get::<Block>(&block_id).unwrap();
    assert_eq!(block.meta.get("tmux:window").and_then(|v| v.as_str()), Some("@2"));
    assert_eq!(block.meta.get("tmux:pane").and_then(|v| v.as_str()), Some("%3"), "a patch merges");

    host.rename_tab(tab_id.clone(), "deploy".into()).await.unwrap();
    assert_eq!(state.mstore.must_get::<Tab>(&tab_id).unwrap().name, "deploy");
}

#[tokio::test]
async fn output_lands_in_the_blocks_terminal_file_and_a_layout_can_be_set() {
    let state = test_state();
    let host = TmuxHost::new(state.clone(), workspace_with_a_tab(&state).await);
    let tab_id = host.create_tab("t".into(), Meta::new()).await.unwrap();
    let block_id = host.create_block(tab_id.clone(), meta(&[("view", "term")])).await.unwrap();

    host.set_layout(tab_id, leaf(&host.new_node_id(), &block_id)).await.unwrap();
    host.append_output(block_id.clone(), b"hello\r\n".to_vec()).await.unwrap();

    let file = state.filestore.read_file(&block_id, "term").unwrap().expect("the term file");
    assert_eq!(file, b"hello\r\n");
}

#[tokio::test]
async fn closing_a_pane_and_a_tab_removes_them() {
    let state = test_state();
    let host = TmuxHost::new(state.clone(), workspace_with_a_tab(&state).await);
    let tab_id = host.create_tab("t".into(), Meta::new()).await.unwrap();
    let keep = host.create_block(tab_id.clone(), meta(&[("view", "term")])).await.unwrap();
    let gone = host.create_block(tab_id.clone(), meta(&[("view", "term")])).await.unwrap();
    host.set_layout(
        tab_id.clone(),
        LayoutNode {
            id: host.new_node_id(),
            size: 1.0,
            children: vec![leaf("a", &keep), leaf("b", &gone)],
            ..Default::default()
        },
    )
    .await
    .unwrap();

    host.delete_block(tab_id.clone(), gone.clone()).await.unwrap();
    let blocks = state.mstore.must_get::<Tab>(&tab_id).unwrap().blockids;
    assert!(blocks.contains(&keep) && !blocks.contains(&gone), "{blocks:?}");

    host.delete_tab(tab_id.clone()).await.unwrap();
    assert!(state.mstore.get::<Tab>(&tab_id).unwrap().is_none());
}

#[tokio::test]
async fn a_tab_in_a_workspace_that_is_gone_is_refused_with_the_reason() {
    let state = test_state();
    let host = TmuxHost::new(state, "no-such-workspace".into());
    let error = host.create_tab("t".into(), Meta::new()).await.unwrap_err();
    assert!(error.0.starts_with("tmux: create tab"), "{error}");
}

#[tokio::test]
async fn the_last_tab_of_a_workspace_is_replaced_by_a_blank_one_when_it_goes() {
    let state = test_state();
    let events = crate::server::service::dispatch_to_reducer(&state, Command::CreateWorkspace { name: "only".into() }).await;
    for event in &events {
        crate::persist_subscriber::apply_event_to_mstore(event, &state.mstore).unwrap();
    }
    let workspace_id = events
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .expect("a workspace");
    let host = TmuxHost::new(state.clone(), workspace_id.clone());
    let tab_id = host.create_tab("mirrored".into(), Meta::new()).await.unwrap();
    let count = |state: &AppState| state.srv_state.try_lock().unwrap().workspaces[&workspace_id].tab_ids.clone();
    let tabs_before = count(&state);
    assert_eq!(tabs_before, vec![tab_id.clone()], "the mirrored tab is the only one");

    host.delete_tab(tab_id.clone()).await.unwrap();

    let tabs = count(&state);
    assert_eq!(tabs.len(), 1, "{tabs:?}");
    assert_ne!(tabs[0], tab_id, "a blank tab took its place");
}

#[tokio::test]
async fn a_mirrored_tab_refuses_the_browser_agent_and_widget_panes_but_takes_terminals() {
    let state = test_state();
    let host = TmuxHost::new(state.clone(), workspace_with_a_tab(&state).await);
    let mirrored = host.create_tab("m".into(), meta(&[("tmux:session", "work")])).await.unwrap();
    let plain = host.create_tab("p".into(), Meta::new()).await.unwrap();

    for view in ["browser", "agent", "ext:acme.notes/main"] {
        let refused = crate::server::service::create_block_in_tab(&state, &mirrored, serde_json::json!({ "view": view }), "test").await;
        assert!(refused.unwrap_err().contains("tmux session"), "{view}");
        crate::server::service::create_block_in_tab(&state, &plain, serde_json::json!({ "view": view }), "test")
            .await
            .unwrap_or_else(|e| panic!("{view} in an ordinary tab: {e}"));
    }
    crate::server::service::create_block_in_tab(&state, &mirrored, serde_json::json!({ "view": "term" }), "test")
        .await
        .expect("a terminal is what a mirrored tab holds");
}

#[tokio::test]
async fn a_tmux_layout_change_keeps_a_tab_the_person_stacked_on_a_tmux_pane() {
    let state = test_state();
    let host = TmuxHost::new(state.clone(), workspace_with_a_tab(&state).await);
    let tab_id = host.create_tab("build".into(), meta(&[("tmux:session", "work")])).await.unwrap();
    let pane = host.create_block(tab_id.clone(), meta(&[("tmux:pane", "%1")])).await.unwrap();
    let own = host.create_block(tab_id.clone(), meta(&[("view", "term")])).await.unwrap();
    let mut stacked = leaf("a", &own);
    if let Some(data) = stacked.data.as_mut() {
        data.block_stack = vec![pane.clone(), own.clone()];
        data.active_block_id = own.clone();
    }
    host.set_layout(tab_id.clone(), stacked).await.unwrap();

    host.set_layout(tab_id.clone(), leaf("c", &pane)).await.unwrap();

    let root = state.srv_state.lock().await.tabs.get(&tab_id).and_then(|t| t.rootnode.clone()).expect("a tree");
    let data = root.data.as_ref().expect("one pane still");
    assert_eq!(data.block_stack, [pane.as_str(), own.as_str()], "{root:?}");
    assert_eq!(data.block_id, own, "the tab shown stays shown");
}

#[tokio::test]
async fn a_tmux_layout_change_keeps_a_pane_the_person_put_beside_tmuxs() {
    let state = test_state();
    let host = TmuxHost::new(state.clone(), workspace_with_a_tab(&state).await);
    let tab_id = host.create_tab("build".into(), meta(&[("tmux:session", "work")])).await.unwrap();
    let pane = host.create_block(tab_id.clone(), meta(&[("tmux:pane", "%1")])).await.unwrap();
    let own = host.create_block(tab_id.clone(), meta(&[("view", "term")])).await.unwrap();
    let split = LayoutNode {
        id: "root".into(),
        size: 1.0,
        children: vec![leaf("a", &pane), leaf("b", &own)],
        ..Default::default()
    };
    host.set_layout(tab_id.clone(), split).await.unwrap();

    // tmux resizes: its tree holds its own panes only.
    host.set_layout(tab_id.clone(), leaf("c", &pane)).await.unwrap();

    let root = state.srv_state.lock().await.tabs.get(&tab_id).and_then(|t| t.rootnode.clone()).expect("a tree");
    let shown: Vec<&str> = root.children.iter().filter_map(|n| n.data.as_ref()).map(|d| d.block_id.as_str()).collect();
    assert_eq!(shown, [pane.as_str(), own.as_str()], "{root:?}");
}
