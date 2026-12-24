// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `subprocessspawn`, `agentinput` and `agentstop` handlers, called without the RPC engine.

use super::*;
use crate::server::tests::test_state;

fn input(block_id: &str) -> CommandAgentInputData {
    serde_json::from_value(serde_json::json!({ "blockid": block_id, "message": "hello" })).unwrap()
}

#[tokio::test]
async fn an_agent_connection_cannot_type_into_a_composer() {
    let state = test_state();
    let deps = AgentTurnDeps::from_state(&state);
    let agent = RpcContext { agent_id: "SomeAgent".into(), ..Default::default() };
    let err = agent_input(&deps, &agent, input("blk-agent-input")).await.err().unwrap();
    assert!(err.starts_with("FORBIDDEN: only the AgentMux window"), "{err}");
}

#[tokio::test]
async fn the_window_typing_into_a_pane_with_no_controller_is_told_so() {
    let state = test_state();
    let deps = AgentTurnDeps::from_state(&state);
    let err = agent_input(&deps, &RpcContext::operator_for_tests(), input("blk-no-controller")).await.err().unwrap();
    assert_eq!(err, "no controller for block blk-no-controller");
}

#[tokio::test]
async fn a_message_id_srv_already_took_is_not_delivered_again() {
    let state = test_state();
    let deps = AgentTurnDeps::from_state(&state);
    let again = || CommandAgentInputData { message_id: Some("user_taken_once".into()), ..input("blk-gone") };
    crate::server::app_api::held_messages::claim("user_taken_once").new_claim().unwrap().delivered(&deps.mstore, "blk-gone");
    // With no controller a delivery would fail: this one is not tried.
    agent_input(&deps, &RpcContext::operator_for_tests(), again()).await.unwrap();
}

#[tokio::test]
async fn a_message_taken_back_is_refused_when_another_page_sends_it() {
    let state = test_state();
    let deps = AgentTurnDeps::from_state(&state);
    crate::server::app_api::held_messages::taken_back("user_taken_back");
    let cmd = CommandAgentInputData { message_id: Some("user_taken_back".into()), ..input("blk-web") };
    let err = agent_input(&deps, &RpcContext::operator_for_tests(), cmd).await.unwrap_err();
    assert_eq!(err, crate::server::app_api::held_messages::TAKEN_BACK);
}

#[tokio::test]
async fn a_message_whose_send_failed_can_be_sent_again() {
    let state = test_state();
    let deps = AgentTurnDeps::from_state(&state);
    let cmd = || CommandAgentInputData { message_id: Some("user_failed_once".into()), ..input("blk-gone-too") };
    for _ in 0..2 {
        let err = agent_input(&deps, &RpcContext::operator_for_tests(), cmd()).await.unwrap_err();
        assert_eq!(err, "no controller for block blk-gone-too");
    }
}

/// A pane showing the agent `shown`, and that agent.
fn pane_showing(state: &AppState, block_id: &str, shown: &str) {
    let sql = "INSERT OR IGNORE INTO db_agents (id, name, provider) VALUES ('a', 'A', 'claude')";
    state.mstore.conn().lock().unwrap().execute(sql, []).unwrap();
    let mut block = crate::backend::obj::Block { oid: block_id.into(), ..Default::default() };
    block.meta.insert("agentId".into(), serde_json::json!(shown));
    state.mstore.insert(&mut block).unwrap();
}

#[tokio::test]
async fn a_persons_message_that_is_refused_stays_saved_and_unsent() {
    let state = test_state();
    let deps = AgentTurnDeps::from_state(&state);
    pane_showing(&state, "blk-kept", "a");
    let cmd = CommandAgentInputData { message_id: Some("user_refused_kept".into()), ..input("blk-kept") };
    agent_input(&deps, &RpcContext::operator_for_tests(), cmd).await.unwrap_err();
    let kept = state.mstore.held_messages("a").unwrap();
    assert_eq!(kept.iter().map(|m| (m.text.as_str(), m.unsent)).collect::<Vec<_>>(), [("hello", true)]);
}

#[tokio::test]
async fn a_message_for_an_agent_the_pane_no_longer_shows_is_refused() {
    let state = test_state();
    let deps = AgentTurnDeps::from_state(&state);
    pane_showing(&state, "blk-moved-on", "b");
    let cmd = CommandAgentInputData { agent_id: Some("a".into()), message_id: Some("user_for_a".into()), ..input("blk-moved-on") };
    let err = agent_input(&deps, &RpcContext::operator_for_tests(), cmd).await.unwrap_err();
    assert_eq!(err, crate::server::app_api::held_messages::AGENT_LEFT);
    let kept = state.mstore.held_messages("a").unwrap();
    assert_eq!(kept.iter().map(|m| (m.text.as_str(), m.unsent)).collect::<Vec<_>>(), [("hello", true)], "kept for the agent it was for");
}

#[test]
fn stopping_a_block_with_no_controller_is_a_no_op_not_an_error() {
    let cmd: CommandAgentStopData = serde_json::from_value(serde_json::json!({ "blockid": "blk-never-started" })).unwrap();
    assert!(agent_stop(cmd).is_ok());
}

fn withdraw(block_id: &str) -> CommandAgentWithdrawData {
    CommandAgentWithdrawData { blockid: block_id.into(), message_id: "user_1".into() }
}

#[test]
fn an_agent_connection_cannot_take_a_message_back_from_any_pane() {
    for proven in [false, true] {
        let agent = RpcContext { agent_id: "SomeAgent".into(), operator_proven: proven, ..Default::default() };
        let err = agent_withdraw(&agent, &withdraw("blk-withdraw")).unwrap_err();
        assert!(err.starts_with("FORBIDDEN: only the AgentMux window"), "{err}");
    }
}

#[test]
fn the_window_taking_back_a_message_that_is_not_waiting_is_told_too_late() {
    let answer = agent_withdraw(&RpcContext::operator_for_tests(), &withdraw("blk-no-controller")).unwrap();
    assert!(!answer.withdrawn);
}
