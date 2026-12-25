// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agent.send`, called as `agent_io::agent_send(&state, cmd)` without the engine.

use super::agent_io::agent_send;
use crate::backend::obj;
use crate::backend::rpc_types::CommandAgentSendData;
use crate::backend::storage::agents::test_agent_def;
use crate::server::tests::test_state;
use std::sync::Arc;

fn send_cmd(block_id: &str) -> CommandAgentSendData {
    CommandAgentSendData { block_id: block_id.to_string(), message: "hello".to_string() }
}

fn subprocess_controller(block_id: &str) -> Arc<crate::backend::blockcontroller::subprocess::SubprocessController> {
    Arc::new(crate::backend::blockcontroller::subprocess::SubprocessController::new(
        "tab-send".to_string(),
        block_id.to_string(),
        None,
        None,
        None,
        None,
        None,
        Arc::from("test-boot"),
    ))
}

fn insert_agent_block(state: &crate::server::AppState, block_id: &str, agent_id: &str) {
    let mut meta = obj::MetaMapType::new();
    meta.insert("view".to_string(), serde_json::json!("agent"));
    meta.insert("agentId".to_string(), serde_json::json!(agent_id));
    let mut block = crate::backend::obj::Block {
        oid: block_id.to_string(),
        parentoref: String::new(),
        version: 0,
        runtimeopts: None,
        stickers: None,
        meta,
        subblockids: None,
    };
    state.mstore.insert(&mut block).unwrap();
}

/// No controller for the block: nothing is running to receive the message.
#[tokio::test]
async fn agent_send_to_a_block_with_no_controller_is_not_running() {
    let state = test_state();
    let err = agent_send(&state, send_cmd("send-no-ctrl")).await.unwrap_err();
    assert_eq!(err, "NOT_RUNNING: no controller for block send-no-ctrl");
}

/// A controller with no block row behind it is reported as a missing block.
#[tokio::test]
async fn agent_send_with_a_controller_but_no_block_row_is_block_not_found() {
    let state = test_state();
    crate::backend::blockcontroller::register_controller("send-no-row", subprocess_controller("send-no-row"));
    let err = agent_send(&state, send_cmd("send-no-row")).await.unwrap_err();
    assert_eq!(err, "BLOCK_NOT_FOUND: send-no-row");
}

/// An OAuth-class agent with no bound account is refused before any spawn.
#[tokio::test]
async fn agent_send_refuses_at_the_identity_gate_before_spawning() {
    let state = test_state();
    let mut def = test_agent_def("send-gate-agent", "SendGate", "claude", "agent", 1, "");
    def.slug = "sendgate".to_string();
    state.mstore.agent_def_insert(&mut def).unwrap();
    insert_agent_block(&state, "send-gate-block", "send-gate-agent");
    crate::backend::blockcontroller::register_controller("send-gate-block", subprocess_controller("send-gate-block"));

    let err = agent_send(&state, send_cmd("send-gate-block")).await.unwrap_err();
    assert!(err.starts_with("identity spawn gate: "), "{err}");
    assert!(err.contains("no claude account is linked to this agent"), "{err}");
}

/// The text of `agent.send` goes into the agent's input unmarked, as the person's own turn: a connection that is not the
/// AgentMux window does not send it, whether it registered as an agent or not.
#[tokio::test]
async fn agent_send_is_the_windows_alone_and_a_connection_that_is_not_gets_what_to_use() {
    use crate::backend::rpc_types::RpcContext;
    let state = test_state();
    let cmd = || send_cmd("no-such-block");
    let registered = RpcContext { agent_id: "agent9".into(), ..Default::default() };
    let unproven = RpcContext::default();
    for ctx in [registered, unproven] {
        let refused = super::agent_io::agent_send_from(&state, &ctx, cmd()).await.unwrap_err();
        assert!(refused.starts_with("FORBIDDEN") && refused.contains("Message tool"), "{refused}");
    }
    // The window is not refused: it reaches the send itself, which finds no controller for this block.
    let reached = super::agent_io::agent_send_from(&state, &RpcContext::operator_for_tests(), cmd()).await.unwrap_err();
    assert!(reached.starts_with("NOT_RUNNING"), "{reached}");
}

/// A slash command sent this way arrives as written; the note that waits goes with the message after it.
#[tokio::test]
async fn agent_send_leaves_a_slash_command_as_written_and_the_note_goes_with_the_next_message() {
    use crate::backend::blockcontroller::{self, persistent::PersistentSubprocessController};
    let state = test_state();
    let block_id = "send-command-block";
    let mut meta = obj::MetaMapType::new();
    meta.insert("view".to_string(), serde_json::json!("agent"));
    meta.insert("cmd".to_string(), serde_json::json!("claude"));
    let mut block = crate::backend::obj::Block { oid: block_id.to_string(), meta, ..Default::default() };
    state.mstore.insert(&mut block).unwrap();
    let pane = Arc::new(PersistentSubprocessController::new(
        "tab-send".to_string(),
        block_id.to_string(),
        Some(state.broker.clone()),
        None,
        Some(state.mstore.clone()),
        Some(state.filestore.clone()),
    ));
    // Takes every message, as a running agent's process does.
    let mut stdin = pane.take_stdin_for_test();
    blockcontroller::register_controller(block_id, pane);
    crate::backend::reactive::held_notes::hold(block_id, "test-note", "[AgentMux] a waiting note");
    let cmd = |message: &str| CommandAgentSendData { block_id: block_id.to_string(), message: message.to_string() };

    agent_send(&state, cmd("/compact")).await.unwrap();
    let line = stdin.recv().await.unwrap();
    assert!(line.contains("\"/compact\"") && !line.contains("a waiting note"), "{line}");

    agent_send(&state, cmd("carry on")).await.unwrap();
    let line = stdin.recv().await.unwrap();
    assert!(line.contains("carry on") && line.contains("a waiting note"), "{line}");
}
