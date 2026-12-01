// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// What an open tells every window (open_updates.rs): the new objects in one batched frame, in a fixed order.

use super::*;
use crate::backend::eventbus::WsReceivers;
use crate::backend::rpc_types::CommandPaneOpenData;
use crate::server::tests::test_state;
use agentmux_common::ipc::{Command, Event};

/// A workspace with a window on it and one tab; the tab's id.
async fn tab_in_a_window(state: &AppState) -> String {
    let mut ids: Vec<String> = Vec::new();
    for step in 0..3 {
        let cmd = match step {
            0 => Command::CreateWorkspace { name: "w".into() },
            1 => Command::CreateWindow { window_id: format!("win-{}", ids[0]), workspace_id: ids[0].clone() },
            _ => Command::CreateTab { workspace_id: ids[0].clone(), name: "t".into() },
        };
        let events = crate::server::service::dispatch_to_reducer(state, cmd).await;
        for ev in &events {
            crate::persist_subscriber::apply_event_to_mstore(ev, &state.mstore).unwrap();
        }
        ids.push(events.iter().find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        }).unwrap_or_default());
    }
    ids.pop().unwrap()
}

/// Every batched update frame the connection got, each as its rows' `(otype, oid)`. A row must be an update whose
/// object says the same type as the row.
fn batches(rx: &mut WsReceivers) -> Vec<Vec<(String, String)>> {
    let mut frames = Vec::new();
    while let Ok(frame) = rx.priority.try_recv() {
        frames.push(frame);
    }
    while let Ok(frame) = rx.background.try_recv() {
        frames.push(frame);
    }
    frames
        .iter()
        .filter(|frame| frame["eventtype"] == "waveobj:batchedupdates")
        .map(|frame| {
            let rows = frame["data"].as_array().expect("a batch is a list of rows");
            rows.iter()
                .map(|row| {
                    assert_eq!(row["updatetype"], "update", "{row}");
                    assert_eq!(row["obj"]["otype"], row["otype"], "{row}");
                    assert_eq!(row["obj"]["oid"], row["oid"], "{row}");
                    (row["otype"].as_str().unwrap().to_string(), row["oid"].as_str().unwrap().to_string())
                })
                .collect()
        })
        .collect()
}

fn row(otype: &str, oid: &str) -> (String, String) {
    (otype.to_string(), oid.to_string())
}

#[tokio::test]
async fn a_docked_open_sends_the_block_its_tab_and_the_tabs_layout_in_one_frame() {
    let state = test_state();
    let tab = tab_in_a_window(&state).await;
    let mut rx = state.event_bus.register_ws("open-updates-docked", "");

    let meta = MetaMapType::from([("view".to_string(), serde_json::json!("term"))]);
    let res = open_pane(&state, CommandPaneOpenData { view: "term".into(), tab_id: Some(tab.clone()), meta: Some(meta), ..Default::default() }).await.unwrap();

    let layout = state.mstore.must_get::<Tab>(&tab).unwrap().layoutstate;
    assert_eq!(batches(&mut rx), vec![vec![row("block", &res.block_id), row("tab", &tab), row("layout", &layout)]]);
}

#[tokio::test]
async fn a_floating_open_sends_the_workspace_the_layout_the_tab_and_the_block_in_one_frame() {
    let state = test_state();
    let tab = tab_in_a_window(&state).await;
    let mut rx = state.event_bus.register_ws("open-updates-floating", "");

    let res = open_pane(&state, CommandPaneOpenData { view: "sysinfo".into(), tab_id: Some(tab.clone()), floating: Some(true), ..Default::default() }).await.unwrap();

    let workspace = state.srv_state.lock().await.tabs[&res.tab_id].workspace_id.clone();
    let layout = state.mstore.must_get::<Tab>(&res.tab_id).unwrap().layoutstate;
    let sent = batches(&mut rx);
    let floater: Vec<_> = sent.iter().filter(|rows| rows.contains(&row("block", &res.block_id))).collect();
    assert_eq!(floater, vec![&vec![row("workspace", &workspace), row("layout", &layout), row("tab", &res.tab_id), row("block", &res.block_id)]], "all frames: {sent:?}");
}
