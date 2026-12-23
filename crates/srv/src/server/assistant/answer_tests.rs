// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a connected assistant's `get`, `claim` and `list` answers tell it about its tasks.

use serde_json::{json, Value};

use super::entry::{parse_list, Entry};
use super::gate::{ensure_board, find, run};
use crate::server::tests::test_state;
use crate::server::work_tasks::record;
use crate::server::AppState;

/// A connection as the service lists it, parsed, so a field it gains later needs nothing here.
fn entry() -> Entry {
    let body = r#"{"connections":[{"id":"conn_AbCdEf123456","name":"Claude","vendor":"claude","scopes":["tasks","tasks:write"],"status":"active","created_at":0,"last_used_at":null}]}"#;
    parse_list(body).pop().expect("one connection")
}

/// A task on the connection's board: its number and its work id.
fn file_task(state: &AppState, e: &Entry) -> (String, String) {
    ensure_board(state, e).expect("board");
    let now = agentmux_common::time::now_ms();
    let board = state.work_store.work_board_resolve(Some(&e.board_slug()), now).expect("the board");
    let (_, num) = crate::server::work_queue::enqueue_seeded(state, &board, "Write the thing", "do the thing", "", "", "", now).expect("filed");
    let num = num.expect("numbered").to_string();
    let task = find(state, e, &num).expect("read").expect("there");
    let id = task.get("id").and_then(Value::as_str).expect("an id").to_string();
    (num, id)
}

fn line(state: &AppState, work_id: &str, kind: &str, body: &str) {
    record(state, work_id, "operator", "operator", kind, "review", "claimed", body);
}

#[tokio::test]
async fn get_and_claim_say_why_a_task_was_sent_back_until_it_is_handed_in_again() {
    let state = test_state();
    let e = entry();
    let (num, id) = file_task(&state, &e);
    let get = json!({ "action": "get", "id": num });
    let claim = json!({ "action": "claim", "id": num });
    assert!(!run(&state, &e, "Tasks", &claim).await.is_error);
    assert!(!run(&state, &e, "Tasks", &get).await.text.contains("sent_back"));

    line(&state, &id, "sent_back", "please add the tests");
    let got = run(&state, &e, "Tasks", &get).await;
    assert!(got.text.contains("please add the tests"), "{}", got.text);
    assert!(!run(&state, &e, "Tasks", &json!({ "action": "release", "id": num, "reason": "later" })).await.is_error);
    let claimed = run(&state, &e, "Tasks", &claim).await;
    assert!(claimed.text.contains("please add the tests"), "{}", claimed.text);

    // It goes to a vendor: an address in the reason stays here.
    line(&state, &id, "sent_back", "see 192.0.2.7");
    let got = run(&state, &e, "Tasks", &get).await;
    assert!(!got.text.contains("192.0.2.7") && got.text.contains("private"), "{}", got.text);

    line(&state, &id, "submitted", "done again");
    assert!(!run(&state, &e, "Tasks", &get).await.text.contains("sent_back"));
}

#[tokio::test]
async fn get_gives_the_answer_to_a_question_until_the_next_one() {
    let state = test_state();
    let e = entry();
    let (num, id) = file_task(&state, &e);
    let get = json!({ "action": "get", "id": num });
    assert!(!run(&state, &e, "Tasks", &json!({ "action": "claim", "id": num })).await.is_error);
    line(&state, &id, "asked", "which one?");
    line(&state, &id, "answered", "the second one");
    let got = run(&state, &e, "Tasks", &get).await;
    assert!(got.text.contains("the second one"), "{}", got.text);
    line(&state, &id, "asked", "and then?");
    assert!(!run(&state, &e, "Tasks", &get).await.text.contains("the second one"));
}

#[tokio::test]
async fn list_says_how_many_tasks_there_are_and_which_it_leaves_out() {
    let state = test_state();
    let e = entry();
    for _ in 0..30 {
        file_task(&state, &e);
    }
    let listed = run(&state, &e, "Tasks", &json!({ "action": "list", "state": "open" })).await;
    let answer: Value = serde_json::from_str(listed.text.split_once('\n').expect("after the note").1).expect("json");
    assert_eq!((answer["count"].as_u64(), answer["total"].as_u64()), (Some(25), Some(30)));
    assert_eq!(answer["not_shown"].as_array().expect("numbers").len(), 5);
}
