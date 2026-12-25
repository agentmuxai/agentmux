// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use serde_json::json;

fn calls(id: &str, tool: &str) -> Value {
    json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": id, "name": tool, "input": {} }] } })
}

fn answers(id: &str, is_error: bool, content: Value) -> Value {
    json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": id, "is_error": is_error, "content": content }] } })
}

/// A call that ran: `None` when it was asked about, else whether it is news.
fn ran(pane: &str, id: &str) -> Option<bool> {
    unasked(pane, &calls(id, "Bash"));
    unasked(pane, &answers(id, false, json!("ok"))).map(|(_, first)| first)
}

fn stands(pane: &str) -> bool {
    with_pane(pane, |p| p.ungated)
}

/// The tool `frame` shows to have run with no ask.
fn told(pane: &str, frame: &Value) -> Option<String> {
    unasked(pane, frame).map(|(tool, _)| tool)
}

#[test]
fn a_gated_call_that_was_asked_about_passes_and_one_that_was_not_is_told_of() {
    let pane = "asked-test-1";
    assert_eq!(unasked(pane, &calls("t1", "Bash")), None);
    asked(pane, "t1");
    assert_eq!(told(pane, &answers("t1", false, json!("ok"))), None);

    assert_eq!(unasked(pane, &calls("t2", "Write")), None);
    assert_eq!(told(pane, &answers("t2", false, json!("written"))).as_deref(), Some("Write"));
    assert!(stands(pane));
    new_process(pane, Runs::Persistent);
    assert!(!stands(pane), "a new process is judged by what it does");
}

#[test]
fn a_call_that_ran_and_failed_counts_and_one_that_never_ran_does_not() {
    let pane = "asked-test-2";
    for (n, content) in [
        json!("<tool_use_error>File has not been read yet</tool_use_error>"),
        json!("The user doesn't want to proceed with this tool use."),
        json!([{ "type": "text", "text": "[Request interrupted by user]" }]),
        json!("AgentMux did not answer; retry"),
        json!(crate::backend::turn_gate::UNPLACED),
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("r{n}");
        unasked(pane, &calls(&id, "Bash"));
        assert_eq!(told(pane, &answers(&id, true, content.clone())), None, "{content}");
    }
    unasked(pane, &calls("f1", "Bash"));
    let failed = json!("Exit code 1\nAgentMux did not answer; retry");
    assert_eq!(told(pane, &answers("f1", true, failed)).as_deref(), Some("Bash"), "a command's own output says nothing");
}

#[test]
fn free_tools_and_results_of_calls_not_seen_are_left_alone() {
    let pane = "asked-test-3";
    unasked(pane, &calls("t1", "Read"));
    assert_eq!(told(pane, &answers("t1", false, json!("x"))), None);
    assert_eq!(told(pane, &answers("never-seen", false, json!("x"))), None);
    assert_eq!(unasked(pane, &json!({ "type": "result", "is_error": false })), None);
}

#[test]
fn an_ask_that_names_no_call_accounts_for_none() {
    let pane = "asked-test-4";
    asked(pane, "");
    asked(pane, "");
    unasked(pane, &calls("t1", "Bash"));
    assert_eq!(told(pane, &answers("t1", false, json!("ok"))).as_deref(), Some("Bash"));
}

#[test]
fn only_the_first_call_with_no_ask_of_a_process_is_news_for_its_pane() {
    let pane = "asked-test-5";
    assert_eq!(ran(pane, "t1"), Some(true));
    assert_eq!(ran(pane, "t2"), Some(false));
    new_process(pane, Runs::Persistent);
    assert_eq!(ran(pane, "t3"), Some(true), "a new process is told of again");
}

#[test]
fn a_container_agent_stays_without_a_gate_until_its_container_is_another() {
    let pane = "asked-test-6";
    let first = || Runs::ContainerTurns("first".to_string());
    new_process(pane, first());
    assert_eq!(ran(pane, "t1"), Some(true));
    new_process(pane, first());
    assert!(stands(pane), "a second turn of the same container");
    asked(pane, "t2");
    assert!(stands(pane), "an ask does not clear it there");
    assert_eq!(ran(pane, "t3"), Some(false), "no second line");
    new_process(pane, Runs::ContainerTurns("second".to_string()));
    assert!(!stands(pane), "a new container is judged by what it does");
    assert_eq!(ran(pane, "t4"), Some(true));
}

#[test]
fn a_host_agent_run_a_turn_at_a_time_stays_without_a_gate_until_a_later_turn_asks_by_name() {
    let pane = "asked-test-7";
    new_process(pane, Runs::HostTurns);
    assert_eq!(ran(pane, "t1"), Some(true));
    asked(pane, "t2");
    assert!(stands(pane), "an ask of the turn it was found in");
    new_process(pane, Runs::HostTurns);
    assert!(stands(pane), "a new turn alone");
    asked(pane, "");
    assert!(stands(pane), "an ask that names no call");
    assert_eq!(ran(pane, "t3"), Some(false), "no second line");
    new_process(pane, Runs::HostTurns);
    asked(pane, "t4");
    assert!(!stands(pane));
    assert_eq!(ran(pane, "t5"), Some(true), "found again, and told of again");
}
