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

/// `layout.open` and Import give the agent to a pane that is already on screen.
#[tokio::test]
async fn a_pane_already_on_screen_keeps_the_controller_its_window_started() {
    let state = test_state();
    let tab = new_tab(&state).await;
    let meta = serde_json::json!({ "view": "agent", "controller": "subprocess", "agentProvider": "claude" });
    let block = steps::create_agent_block(&state, &tab, meta, false).await.unwrap();
    let provider = providers::get_provider("claude").unwrap();
    // The window's own start, then `agent.open`'s.
    steps::start_controller(&state, provider, &tab, &block, false, true).unwrap();
    let first = crate::backend::blockcontroller::get_controller(&block).unwrap();
    steps::start_controller(&state, provider, &tab, &block, false, true).unwrap();
    assert!(Arc::ptr_eq(&first, &crate::backend::blockcontroller::get_controller(&block).unwrap()));
    crate::backend::blockcontroller::delete_controller(&block);
}

/// The controller of an agent that left a pane, whose process takes a while to end. It notes which agent the pane
/// named at the moment the process ended.
struct SlowToEnd {
    block: String,
    mstore: Arc<crate::backend::storage::store::Store>,
    named_when_ended: Arc<std::sync::Mutex<Option<String>>>,
    /// An agent the pane is given while this process is still ending.
    takes_the_pane: Option<&'static str>,
}

impl crate::backend::blockcontroller::Controller for SlowToEnd {
    fn start(&self, _: crate::backend::obj::MetaMapType, _: Option<serde_json::Value>, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn stop(&self, _: bool, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn shutdown(&self, _: std::time::Instant) -> crate::backend::blockcontroller::ShutdownFuture {
        let (block, mstore, seen) = (self.block.clone(), self.mstore.clone(), self.named_when_ended.clone());
        let takes_the_pane = self.takes_the_pane;
        Box::pin(async move {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            if let Some(agent) = takes_the_pane {
                let update: crate::backend::obj::MetaMapType = [("agentId".to_string(), serde_json::json!(agent))].into_iter().collect();
                crate::server::service::update_object_meta(&mstore, &format!("block:{block}"), &update).unwrap();
            }
            let meta = mstore.must_get::<crate::backend::obj::Block>(&block).unwrap().meta;
            *seen.lock().unwrap() = Some(crate::backend::obj::meta_get_string(&meta, "agentId", ""));
            crate::backend::blockcontroller::StopOutcome::Exited
        })
    }
    fn get_runtime_status(&self) -> crate::backend::blockcontroller::BlockControllerRuntimeStatus {
        crate::backend::blockcontroller::BlockControllerRuntimeStatus { blockid: self.block.clone(), ..Default::default() }
    }
    fn send_input(&self, _: crate::backend::blockcontroller::BlockInputUnion, _: Option<u64>) -> Result<(), String> {
        Ok(())
    }
    fn controller_type(&self) -> &str {
        "slow-to-end-test"
    }
    fn block_id(&self) -> &str {
        &self.block
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[tokio::test]
async fn a_left_agents_process_has_ended_before_the_pane_names_the_arriving_one() {
    let state = test_state();
    let tab = new_tab(&state).await;
    let meta = serde_json::json!({ "view": "agent" });
    let block = steps::create_agent_block(&state, &tab, meta, false).await.unwrap();
    let named_when_ended = Arc::new(std::sync::Mutex::new(None));
    let left = SlowToEnd { block: block.clone(), mstore: state.mstore.clone(), named_when_ended: named_when_ended.clone(), takes_the_pane: None };
    crate::backend::blockcontroller::register_controller(&block, Arc::new(left));
    steps::fill_existing_pane(&state, &block, serde_json::json!({ "agentId": "made-up" })).await.unwrap();
    assert!(crate::backend::blockcontroller::get_controller(&block).is_none());
    assert_eq!(named_when_ended.lock().unwrap().as_deref(), Some(""));
}

#[tokio::test]
async fn an_agent_given_a_pane_does_not_keep_the_backdrop_left_in_it() {
    let state = test_state();
    let tab = new_tab(&state).await;
    let meta = serde_json::json!({ "view": "agent", "backdrop": { "kind": "builtin", "id": "amber" } });
    let block = steps::create_agent_block(&state, &tab, meta, false).await.unwrap();
    steps::fill_existing_pane(&state, &block, serde_json::json!({ "agentId": "made-up" })).await.unwrap();
    let meta = state.mstore.must_get::<crate::backend::obj::Block>(&block).unwrap().meta;
    assert!(!meta.contains_key("backdrop"), "{meta:?}");
}

#[tokio::test]
async fn a_backdrop_that_follows_the_border_takes_the_panes_own_border_pick() {
    let state = test_state();
    let tab = new_tab(&state).await;
    let mut def = crate::backend::storage::agents::test_agent_def("agent-pick", "Pick", "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    let saved = crate::backend::storage::store::AgentContent {
        agent_id: def.id.clone(),
        content_type: "ui:backdrop".to_string(),
        content: "border".to_string(),
        updated_at: 1,
    };
    state.mstore.agent_content_set(&saved).unwrap();
    let meta = serde_json::json!({ "view": "agent", "frame:color": "violet" });
    let block = steps::create_agent_block(&state, &tab, meta, false).await.unwrap();
    let opening = serde_json::json!({ "agentId": def.id, "backdrop": { "kind": "builtin", "id": "teal" } });
    steps::fill_existing_pane(&state, &block, opening).await.unwrap();
    let meta = state.mstore.must_get::<crate::backend::obj::Block>(&block).unwrap().meta;
    assert_eq!(meta["backdrop"]["id"], "violet", "{meta:?}");
}

#[tokio::test]
async fn a_pane_given_an_agent_while_the_left_one_ends_keeps_that_agent() {
    let state = test_state();
    let tab = new_tab(&state).await;
    let meta = serde_json::json!({ "view": "agent" });
    let block = steps::create_agent_block(&state, &tab, meta, false).await.unwrap();
    let named_when_ended = Arc::new(std::sync::Mutex::new(None));
    let left = SlowToEnd { block: block.clone(), mstore: state.mstore.clone(), named_when_ended, takes_the_pane: Some("another") };
    crate::backend::blockcontroller::register_controller(&block, Arc::new(left));
    let filled = steps::fill_existing_pane(&state, &block, serde_json::json!({ "agentId": "made-up" })).await;
    assert!(filled.unwrap_err().contains("not an empty agent pane"));
    let meta = state.mstore.must_get::<crate::backend::obj::Block>(&block).unwrap().meta;
    assert_eq!(crate::backend::obj::meta_get_string(&meta, "agentId", ""), "another");
}
