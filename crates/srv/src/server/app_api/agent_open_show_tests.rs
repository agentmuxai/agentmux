// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A new agent pane is placed only after its agent has started: a window that can see the pane starts the agent
//! itself, and `agent.open`'s forced start would then kill that process and run another.

use super::*;
use crate::server::tests::{dispatch_apply, test_state};
use agentmux_common::ipc::{Command, Event};

fn drawn(state: &AppState, tab: &str, block: &str) -> bool {
    let s = state.srv_state.try_lock().expect("nothing else holds the state here");
    let root = s.tabs.get(tab).and_then(|t| t.rootnode.as_ref());
    root.is_some_and(|root| crate::backend::layout::find_leaf_containing_block(root, block).is_some())
}

async fn new_tab(state: &AppState) -> String {
    let workspace = dispatch_apply(state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    dispatch_apply(state, Command::CreateTab { workspace_id: workspace, name: "Tab".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap()
}

#[tokio::test]
async fn a_new_agent_pane_has_no_place_while_its_agent_starts_and_gets_one_after() {
    let state = test_state();
    let tab = new_tab(&state).await;
    let cmd = CommandAgentOpenData {
        agent_id: "made-up".to_string(),
        tab_id: Some(tab.clone()),
        split_direction: None,
        split_reference_block_id: None,
        focus: None,
        into_block_id: None,
    };
    // A start that works, then one that is refused: the pane is placed either way.
    for outcome in [Ok(()), Err("no credentials".to_string())] {
        let meta = serde_json::json!({ "view": "agent" });
        let block = steps::create_agent_block(&state, &tab, meta, false).await.unwrap();
        let mut drawn_at_start = None;
        let result = steps::start_then_show(&state, &tab, &block, true, &cmd, || {
            drawn_at_start = Some(drawn(&state, &tab, &block));
            outcome.clone()
        })
        .await;
        assert_eq!(result, outcome);
        assert_eq!(drawn_at_start, Some(false));
        assert!(drawn(&state, &tab, &block));
    }
}
