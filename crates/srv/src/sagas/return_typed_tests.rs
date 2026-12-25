// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::server::tests::test_state;

/// A block of agent `uid-r` with `messages` held for it, the way the person's window stores them.
fn block_holding(state: &AppState, messages: serde_json::Value) -> String {
    let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    block.meta.insert("agentId".into(), "uid-r".into());
    state.mstore.insert(&mut block).unwrap();
    let held = serde_json::json!({ "agentId": "uid-r", "messages": messages, "proven": true });
    state.mstore.set_person_text(&block.oid, "agent:held_input", Some(held)).unwrap();
    block.oid
}

fn define_agent(state: &AppState) {
    state.mstore.conn().lock().unwrap().execute("INSERT INTO db_agents (id, name, provider) VALUES ('uid-r', 'R', 'claude')", []).unwrap();
}

#[test]
fn queued_messages_come_before_held_ones_without_the_list_of_files_srv_added() {
    let with_list = format!("look\n\n{BLOCK_OPEN}\n- a.png\n{BLOCK_CLOSE}");
    let held = vec![("typed during an outage".to_string(), false), (String::new(), true)];
    let (texts, files) = gather(vec!["queued first".to_string(), with_list], held);
    assert_eq!(texts, ["queued first", "look", "typed during an outage"]);
    assert!(files);
    let quoted = format!("why does {BLOCK_OPEN} appear?");
    assert_eq!(gather(vec![quoted.clone()], Vec::new()), (vec![quoted], false));
}

#[test]
fn what_the_box_holds_stays_and_what_does_not_fit_is_left_out() {
    let texts = vec!["x".repeat(INPUT_HISTORY_MAX_TEXT), "short".to_string()];
    assert_eq!(add_to("half typed\n".to_string(), &texts), ("half typed\n\nshort".to_string(), 1));
}

#[tokio::test]
async fn a_second_shut_down_adds_nothing_twice() {
    let state = test_state();
    define_agent(&state);
    let block = block_holding(&state, serde_json::json!([{ "id": "m1", "text": "held", "heldAt": 1, "attachments": [{ "id": "a" }] }]));
    let first = return_waiting_typed(&state, &block);
    assert_eq!((first.saved, first.unsaved, first.files), (1, 0, true));
    let second = return_waiting_typed(&state, &block);
    assert_eq!((second.saved, second.unsaved), (0, 0));
    assert_eq!(state.mstore.input_draft_get("uid-r").unwrap().as_deref(), Some("held"));
}

#[tokio::test]
async fn words_that_cannot_be_saved_are_counted_not_dropped_silently() {
    let state = test_state();
    let block = block_holding(&state, serde_json::json!([{ "id": "m1", "text": "held", "heldAt": 1 }]));
    let returned = return_waiting_typed(&state, &block);
    assert_eq!((returned.saved, returned.unsaved), (0, 1));
}

#[tokio::test]
async fn a_close_returns_what_srv_held_and_app_exit_leaves_it_on_the_block() {
    use crate::sagas::agent_teardown::{run, Policy};
    let state = test_state();
    define_agent(&state);
    let block = block_holding(&state, serde_json::json!([{ "id": "m1", "text": "held", "heldAt": 1 }]));
    run(&state, &block, Policy::app_exit()).await;
    assert_eq!(state.mstore.input_draft_get("uid-r").unwrap(), None);
    run(&state, &block, Policy::close()).await;
    assert_eq!(state.mstore.input_draft_get("uid-r").unwrap().as_deref(), Some("held"));
}
