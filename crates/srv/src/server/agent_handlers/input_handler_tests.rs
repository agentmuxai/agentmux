// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `subprocessspawn`, `agentinput` and `agentstop` handlers, called without the RPC engine.

use super::*;
use crate::backend::rpc_types::MessageState;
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

#[test]
fn only_the_window_is_told_what_became_of_a_message_and_one_from_before_a_restart_is_unknown() {
    let cmd = CommandAgentMessageStatesData { blockid: "blk-no-controller".into(), message_ids: vec!["user_1".into(), "user_2".into()] };
    let agent = RpcContext { agent_id: "SomeAgent".into(), operator_proven: true, ..Default::default() };
    assert!(agent_message_states(&agent, &cmd).unwrap_err().starts_with("FORBIDDEN: only the AgentMux window"));
    let answer = agent_message_states(&RpcContext::operator_for_tests(), &cmd).unwrap();
    assert_eq!(answer.states, [MessageState::Unknown, MessageState::Unknown]);
}
