// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What happens to a pane or a view that is added while the tab, window or pane it goes in is closing: the close waits
// for agents to stop, and whatever arrived meanwhile was never parked, stopped or looked at.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use agentmux_common::ipc::Command;
use agentmux_common::{LayoutNode, LayoutNodeData};
use serde_json::Value;

use super::park_agents_tests::{dispatch_apply, in_tab, seed_agent_block, seed_block, seed_workspace, set_always_available};
use crate::backend::blockcontroller::{self, BlockControllerRuntimeStatus, StopOutcome};
use crate::server::tests::test_state;
use crate::server::AppState;

/// A controller that takes `delay` to stop when it is asked properly, and notes that it was.
struct Slow {
    block_id: String,
    delay: Duration,
    asked: Arc<AtomicBool>,
}

impl blockcontroller::Controller for Slow {
    fn start(&self, _: crate::backend::obj::MetaMapType, _: Option<Value>, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn stop(&self, _: bool, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn shutdown(&self, _deadline: std::time::Instant) -> blockcontroller::ShutdownFuture {
        self.asked.store(true, Ordering::SeqCst);
        let delay = self.delay;
        Box::pin(async move {
            tokio::time::sleep(delay).await;
            StopOutcome::Exited
        })
    }
    fn get_runtime_status(&self) -> BlockControllerRuntimeStatus {
        BlockControllerRuntimeStatus { blockid: self.block_id.clone(), ..Default::default() }
    }
    fn send_input(&self, _: blockcontroller::BlockInputUnion, _: Option<u64>) -> Result<(), String> {
        Ok(())
    }
    fn controller_type(&self) -> &str {
        "slow-stop-test"
    }
    fn block_id(&self) -> &str {
        &self.block_id
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// Give `block_id` a controller that stops in `delay_ms`; the answer says whether it was asked to.
fn runs(block_id: &str, delay_ms: u64) -> Arc<AtomicBool> {
    let asked = Arc::new(AtomicBool::new(false));
    blockcontroller::register_controller(block_id, Arc::new(Slow { block_id: block_id.to_string(), delay: Duration::from_millis(delay_ms), asked: asked.clone() }));
    asked
}

const STOP_MS: u64 = 600;

/// Once `slow` is being stopped, and well before it has.
async fn while_stopping(slow: &AtomicBool) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !slow.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the close stops the agent");
}

fn term() -> Value {
    serde_json::json!({ "view": "term" })
}

fn leaf(id: &str, stack: &[&str]) -> LayoutNode {
    LayoutNode {
        id: id.into(),
        data: Some(LayoutNodeData {
            block_id: stack[0].to_string(),
            block_stack: stack.iter().map(|s| s.to_string()).collect(),
            active_block_id: stack[0].to_string(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

async fn attach(state: &AppState, block_id: &str, tab_id: &str) {
    dispatch_apply(state, Command::AttachBlock { block_id: block_id.to_string(), dst_tab_id: tab_id.to_string(), dst_index: u32::MAX }).await;
    assert_eq!(in_tab(state, block_id).await.as_deref(), Some(tab_id));
}

async fn set_tree(state: &AppState, tab_id: &str, tree: LayoutNode) {
    dispatch_apply(state, Command::LayoutSetTree { tab_id: tab_id.to_string(), new_tree: Some(tree), correlation_id: String::new(), slices: None }).await;
}

#[tokio::test]
async fn an_agent_added_to_a_closing_tab_is_kept_like_any_other() {
    let state = test_state();
    set_always_available(&state, true);
    let (ws, tabs) = seed_workspace(&state, 2).await;
    let slow = seed_block(&state, &tabs[1], term()).await;
    let stopping = runs(&slow, STOP_MS);
    let (closed, late) = tokio::join!(super::delete_tab::run(&state, ws, tabs[1].clone()), async {
        while_stopping(&stopping).await;
        seed_agent_block(&state, &tabs[1], "late-in-a-tab").await
    });
    closed.unwrap();
    assert_eq!(in_tab(&state, &late).await.as_deref(), Some(""), "parked: its block and conversation stay");
    assert_eq!(in_tab(&state, &slow).await, None);
}

/// The close parked this agent, and someone opened it again in the same tab before the rest had stopped: the same block.
#[tokio::test]
async fn an_agent_opened_again_in_the_tab_that_parked_it_is_parked_again() {
    let state = test_state();
    set_always_available(&state, true);
    let (ws, tabs) = seed_workspace(&state, 2).await;
    let agent = seed_agent_block(&state, &tabs[1], "back-again").await;
    let slow = seed_block(&state, &tabs[1], term()).await;
    let stopping = runs(&slow, STOP_MS);
    let (closed, ()) = tokio::join!(super::delete_tab::run(&state, ws, tabs[1].clone()), async {
        while_stopping(&stopping).await;
        assert_eq!(in_tab(&state, &agent).await.as_deref(), Some(""), "parked first");
        attach(&state, &agent, &tabs[1]).await;
    });
    closed.unwrap();
    assert_eq!(in_tab(&state, &agent).await.as_deref(), Some(""), "its block and conversation stay");
}

/// The same, but it can't be parked a second time (the setting was turned off meanwhile): it is stopped with the tab.
#[tokio::test]
async fn an_agent_that_came_back_and_can_not_be_parked_again_is_stopped() {
    let state = test_state();
    set_always_available(&state, true);
    let (ws, tabs) = seed_workspace(&state, 2).await;
    let agent = seed_agent_block(&state, &tabs[1], "back-to-stay").await;
    let slow = seed_block(&state, &tabs[1], term()).await;
    let stopping = runs(&slow, STOP_MS);
    let (closed, asked) = tokio::join!(super::delete_tab::run(&state, ws, tabs[1].clone()), async {
        while_stopping(&stopping).await;
        attach(&state, &agent, &tabs[1]).await;
        set_always_available(&state, false);
        runs(&agent, 1)
    });
    closed.unwrap();
    assert!(asked.load(Ordering::SeqCst), "stopped like the rest, not dropped");
    assert_eq!(in_tab(&state, &agent).await, None);
    assert!(blockcontroller::get_controller(&agent).is_none() && !blockcontroller::is_closing(&agent));
}

#[tokio::test]
async fn what_starts_in_a_closing_tab_is_asked_to_stop_too() {
    let state = test_state();
    set_always_available(&state, false);
    let (ws, tabs) = seed_workspace(&state, 2).await;
    let slow = seed_block(&state, &tabs[1], term()).await;
    let stopping = runs(&slow, STOP_MS);
    let (closed, (late, asked)) = tokio::join!(super::delete_tab::run(&state, ws, tabs[1].clone()), async {
        while_stopping(&stopping).await;
        let late = seed_block(&state, &tabs[1], term()).await;
        let asked = runs(&late, 1);
        (late, asked)
    });
    closed.unwrap();
    assert!(asked.load(Ordering::SeqCst), "stopped the way the others were, not dropped");
    assert_eq!(in_tab(&state, &late).await, None);
    assert!(blockcontroller::get_controller(&late).is_none() && !blockcontroller::is_closing(&late));
}

#[tokio::test]
async fn an_agent_added_to_a_closing_workspace_is_kept_like_any_other() {
    let state = test_state();
    set_always_available(&state, true);
    let (ws, tabs) = seed_workspace(&state, 2).await;
    let slow = seed_block(&state, &tabs[0], term()).await;
    let stopping = runs(&slow, STOP_MS);
    let (closed, late) = tokio::join!(super::delete_workspace::run(&state, ws), async {
        while_stopping(&stopping).await;
        seed_agent_block(&state, &tabs[1], "late-in-a-window").await
    });
    closed.unwrap();
    assert_eq!(in_tab(&state, &late).await.as_deref(), Some(""));
}

#[tokio::test]
async fn a_view_added_to_a_closing_pane_keeps_the_pane() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let slow = seed_block(&state, &tabs[0], term()).await;
    set_tree(&state, &tabs[0], leaf("pane", &[&slow])).await;
    let stopping = runs(&slow, STOP_MS);
    let (closed, late) = tokio::join!(super::close_pane::run(&state, vec![slow.clone()]), async {
        while_stopping(&stopping).await;
        let late = seed_block(&state, &tabs[0], term()).await;
        set_tree(&state, &tabs[0], leaf("pane", &[&slow, &late])).await;
        late
    });
    assert_eq!(closed.unwrap()["leaf_removed"], false);
    let s = state.srv_state.lock().await;
    let root = s.tabs[&tabs[0]].rootnode.as_ref().expect("the pane is still there");
    let pane = crate::backend::layout::find_leaf_containing_block(root, &late).expect("it holds the new view");
    let members = crate::backend::layout::leaf_members(pane.data.as_ref().unwrap());
    assert!(!members.iter().any(|m| *m == slow), "and not the closed one: {members:?}");
}

#[tokio::test]
async fn tearing_off_the_other_tab_waits_for_a_close_under_way() {
    let state = test_state();
    let (ws, tabs) = seed_workspace(&state, 2).await;
    let slow = seed_block(&state, &tabs[0], term()).await;
    let stopping = runs(&slow, STOP_MS);
    let (closed, torn) = tokio::join!(super::delete_tab::run(&state, ws.clone(), tabs[0].clone()), async {
        while_stopping(&stopping).await;
        super::tear_off_tab::run(&state, tabs[1].clone(), ws.clone()).await
    });
    closed.expect("the close that began first ends as it said");
    assert!(torn.unwrap_err().contains("last tab"), "what is left is the window's last tab");
    let s = state.srv_state.lock().await;
    assert_eq!(s.workspaces[&ws].tab_ids, vec![tabs[1].clone()]);
}

/// With a tab to spare the close can't be left with the last one, so the drag is not held up by it.
#[tokio::test]
async fn tearing_off_a_tab_of_three_does_not_wait_for_a_close() {
    let state = test_state();
    let (ws, tabs) = seed_workspace(&state, 3).await;
    let _closing = super::close_pane::workspace_close_lock(&ws).await;
    let torn = tokio::time::timeout(Duration::from_secs(5), super::tear_off_tab::run(&state, tabs[1].clone(), ws.clone())).await;
    torn.expect("it doesn't wait").unwrap();
    assert_eq!(state.srv_state.lock().await.workspaces[&ws].tab_ids, vec![tabs[0].clone(), tabs[2].clone()]);
}
