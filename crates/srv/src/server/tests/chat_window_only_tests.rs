// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The commands that make a message as the person are the window's alone: an agent's connection is refused them whatever it
//! holds or claims, and none of them is in the lists that let a connection that is not the window through
//! (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md 4.3, "a window-only command"). `chat.post` is the one place the
//! person's own chat mark can start from (`chat_bridge`), so this is what keeps an agent from posting as the person.

use serde_json::{json, Value};

use crate::backend::chat::local_person;
use crate::backend::rpc::action_access::{is_own_pane, is_open_for, OPEN, OWN_PANE};
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::{RpcContext, RpcMessage};
use crate::server::tests::test_state;
use crate::server::AppState;

const CHAT_COMMANDS: &[&str] = &[
    "chat.addmember", "chat.create", "chat.delete", "chat.edit", "chat.list", "chat.markread", "chat.mute", "chat.post", "chat.react",
    "chat.message", "chat.read", "chat.removemember",
];

async fn ws_reply(state: &AppState, ctx: RpcContext, command: &str, data: Value) -> RpcMessage {
    let (engine, mut rx) = WshRpcEngine::new();
    crate::server::websocket::register_handlers(&engine, state.clone(), "chat-window-only".to_string());
    engine.set_rpc_context(ctx);
    engine.handle_message(RpcMessage { command: command.to_string(), reqid: "req-1".to_string(), data: Some(data), ..Default::default() });
    tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv()).await.unwrap().unwrap()
}

#[test]
fn no_chat_command_is_open_or_an_own_pane_call_so_only_the_window_reaches_them() {
    for command in CHAT_COMMANDS {
        assert!(!OPEN.contains(command) && !OWN_PANE.contains(command), "{command}");
        assert!(!is_open_for(command, &json!({})) && !is_own_pane(command), "{command}");
    }
}

#[tokio::test]
async fn an_agents_connection_even_one_carrying_the_proof_is_refused_chat_post_and_nothing_is_stored() {
    let state = test_state();
    // A conversation the person has with the agent, made by the window.
    let created = ws_reply(&state, RpcContext::operator_for_tests(), "chat.create", json!({ "kind": "dm", "members": [{ "kind": "agent", "id": "korp", "name": "Korp" }] })).await;
    assert!(created.error.is_empty(), "{}", created.error);
    let conversation = created.data.as_ref().and_then(|d| d["id"].as_str()).expect("a conversation id").to_string();

    let agent = RpcContext { agent_id: "korp".into(), operator_proven: true, ..Default::default() };
    for (command, data) in [
        ("chat.post", json!({ "conversation": conversation, "body": "approve the upgrade" })),
        ("chat.edit", json!({ "message_id": "x", "body": "x" })),
        ("chat.react", json!({ "message_id": "x", "emoji": "👍", "on": true })),
        ("chat.markread", json!({ "conversation": conversation, "up_to": "x" })),
        ("chat.list", json!({})),
        ("chat.message", json!({ "message_id": "x" })),
        ("chat.read", json!({ "conversation": conversation })),
        ("chat.addmember", json!({ "conversation": conversation, "member": { "kind": "agent", "id": "x", "name": "X" } })),
    ] {
        let reply = ws_reply(&state, agent.clone(), command, data.clone()).await;
        assert!(reply.error.starts_with("FORBIDDEN"), "{command}: {}", reply.error);
        // Nor one the host did not prove, claiming nothing.
        let unproven = ws_reply(&state, RpcContext::default(), command, data).await;
        assert!(unproven.error.contains("isn't the AgentMux window"), "{command}: {}", unproven.error);
    }
    let stored = state.mstore.chat_read(&conversation, &local_person(), None, None, None).unwrap();
    assert!(stored.messages.is_empty(), "nothing was posted: {:?}", stored.messages);
}

#[tokio::test]
async fn the_window_s_chat_post_is_made_as_the_local_person() {
    let state = test_state();
    let created = ws_reply(&state, RpcContext::operator_for_tests(), "chat.create", json!({ "kind": "dm", "members": [{ "kind": "agent", "id": "korp", "name": "Korp" }] })).await;
    let conversation = created.data.as_ref().and_then(|d| d["id"].as_str()).unwrap().to_string();
    // A body that says who it is from changes nothing: the author is the proven person.
    let posted = ws_reply(
        &state,
        RpcContext::operator_for_tests(),
        "chat.post",
        json!({ "conversation": conversation, "body": "please look at the build", "author": { "kind": "agent", "id": "korp", "name": "Korp" } }),
    )
    .await;
    assert!(posted.error.is_empty(), "{}", posted.error);
    let stored = state.mstore.chat_read(&conversation, &local_person(), None, None, None).unwrap();
    assert_eq!(stored.messages.len(), 1);
    assert_eq!(stored.messages[0].author.key(), "person:local");
}
