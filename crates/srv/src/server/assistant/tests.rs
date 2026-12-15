// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use serde_json::json;

use super::entry::{parse_list, Entry};
use super::gate::{ensure_board, run, UNTRUSTED_NOTE};
use crate::server::tests::test_state;

fn entry(scopes: &[&str], status: &str) -> Entry {
    Entry {
        id: "conn_AbCdEf123456".into(),
        name: "Claude".into(),
        vendor: "claude".into(),
        scopes: scopes.iter().map(|s| s.to_string()).collect(),
        status: status.into(),
    }
}

#[test]
fn the_connections_answer_parses_and_a_bad_one_gives_none() {
    let body = r#"{"connections":[{"id":"conn_1","name":"Claude","vendor":"claude","scopes":["tasks","status"],"status":"active","created_at":1,"last_used_at":null}]}"#;
    let list = parse_list(body);
    assert_eq!(list.len(), 1);
    assert!(list[0].active());
    assert!(list[0].holds("tasks") && !list[0].holds("memory:own"));
    assert!(parse_list("not json").is_empty());
    assert!(parse_list(r#"{"connections":"x"}"#).is_empty());
}

#[test]
fn the_board_is_the_connections_own_and_named_for_it() {
    let e = entry(&["tasks"], "active");
    assert_eq!(e.board_slug(), "assistant-ef123456");
    assert_eq!(e.board_name(), "Assistant: Claude");
    assert_eq!(e.actor(), "assistant:conn_AbCdEf123456");
    // A short or odd id still makes a valid slug.
    let short = Entry { id: "c_1".into(), ..e };
    assert_eq!(short.board_slug(), "assistant-c1");
}

#[tokio::test]
async fn a_paused_or_ended_connection_does_nothing() {
    let state = test_state();
    for status in ["paused", "revoked", ""] {
        let answer = run(&state, &entry(&["tasks"], status), "Tasks", &json!({ "action": "list" }));
        assert!(answer.is_error, "{status}");
        assert!(answer.text.contains("not active"));
    }
}

#[tokio::test]
async fn a_connection_without_the_kanban_scope_is_refused() {
    let state = test_state();
    let answer = run(&state, &entry(&["status"], "active"), "Tasks", &json!({ "action": "list" }));
    assert!(answer.is_error);
    assert!(answer.text.contains("not given the Kanban"));
}

#[tokio::test]
async fn an_unknown_tool_an_unknown_argument_and_an_action_not_offered_yet_are_refused() {
    let state = test_state();
    let e = entry(&["tasks"], "active");
    assert!(run(&state, &e, "Vault", &json!({ "action": "list" })).is_error);
    // A board, or anything else, is not an argument: the board is the connection's.
    let board = run(&state, &e, "Tasks", &json!({ "action": "list", "board": "main" }));
    assert!(board.is_error && board.text.contains("no argument named board"), "{}", board.text);
    for action in ["claim", "complete", "update", "enqueue", "delete"] {
        let a = run(&state, &e, "Tasks", &json!({ "action": action }));
        assert!(a.is_error && a.text.contains("not available yet"), "{action}: {}", a.text);
    }
    assert!(run(&state, &e, "Tasks", &json!({})).is_error);
    assert!(run(&state, &e, "Tasks", &json!("list")).is_error);
    assert!(run(&state, &e, "Tasks", &json!({ "action": "list", "state": "everything" })).is_error);
}

#[tokio::test]
async fn the_board_is_made_once_and_an_empty_one_lists_with_the_untrusted_note() {
    let state = test_state();
    let e = entry(&["tasks"], "active");
    ensure_board(&state, &e).expect("made");
    ensure_board(&state, &e).expect("a second time changes nothing");
    let answer = run(&state, &e, "Tasks", &json!({ "action": "list" }));
    assert!(!answer.is_error, "{}", answer.text);
    assert!(answer.text.starts_with(UNTRUSTED_NOTE));
    assert!(answer.text.contains("\"count\":0"));
    assert!(answer.text.contains("assistant-ef123456"));
}

#[tokio::test]
async fn a_task_that_is_not_on_the_board_is_not_there() {
    let state = test_state();
    let e = entry(&["tasks"], "active");
    ensure_board(&state, &e).unwrap();
    let missing = run(&state, &e, "Tasks", &json!({ "action": "get", "id": "999" }));
    assert!(missing.is_error && missing.text.contains("no such task"));
    assert!(run(&state, &e, "Tasks", &json!({ "action": "get" })).is_error);
}
