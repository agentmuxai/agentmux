// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn marked(block: &str) {
    turn_gate::mark(block, "someone", "network-claimed", "msg-1", 1);
}

fn panel(block: &str) -> Vec<TurnGateCall> {
    view(block).calls
}

#[test]
fn the_same_call_is_one_line_counted_and_another_is_another_line() {
    let b = "panel-test-lines";
    marked(b);
    let digest = call_digest("POST", "/api/v1/agent/delete", br#"{"agent_id":"korp"}"#);
    refused(b, "Agents.delete", "/api/v1/agent/delete agent_id=korp", &digest);
    refused(b, "Agents.delete", "/api/v1/agent/delete agent_id=korp", &digest);
    let other = call_digest("POST", "/api/v1/agent/delete", br#"{"agent_id":"clamk"}"#);
    refused(b, "Agents.delete", "/api/v1/agent/delete agent_id=clamk", &other);
    let calls = panel(b);
    assert_eq!(calls.len(), 2);
    assert_eq!((calls[0].count, calls[1].count), (2, 1));
    assert_eq!(view(b).from, "someone");
    assert_eq!(view(b).status, "marked");
}

#[test]
fn a_call_is_the_same_whatever_order_its_body_was_written_in() {
    let a = call_digest("POST", "/x", br#"{"a":1,"b":2}"#);
    assert_eq!(a, call_digest("POST", "/x", br#"{"b":2,"a":1}"#));
    assert_ne!(a, call_digest("POST", "/x", br#"{"a":1,"b":3}"#));
    assert_ne!(a, call_digest("POST", "/y", br#"{"a":1,"b":2}"#));
    assert_ne!(a, call_digest("PATCH", "/x", br#"{"a":1,"b":2}"#));
    assert_ne!(call_digest("POST", "/ab", b"c"), call_digest("POST", "/a", b"bc"), "the parts are not run together");
}

#[test]
fn allow_lets_that_call_run_once_and_not_another_or_again() {
    let b = "panel-test-allow";
    marked(b);
    let digest = call_digest("POST", "/api/v1/agent/delete", br#"{"agent_id":"korp"}"#);
    refused(b, "Agents.delete", "s", &digest);
    assert!(!take_grant(b, &digest, 10), "nothing is allowed until the person says so");
    assert_eq!(answer(b, Answer::Allow, &digest, 100), "answered");
    assert!(panel(b).is_empty(), "an allowed call leaves the panel");
    assert!(!take_grant(b, &call_digest("POST", "/api/v1/agent/delete", br#"{"agent_id":"clamk"}"#), 101), "a changed argument is another call");
    assert!(!take_grant("another-agent", &digest, 101), "the allow is the agent's own");
    assert!(take_grant(b, &digest, 101));
    assert!(!take_grant(b, &digest, 102), "single use");
    assert!(turn_gate::mark_of(b).is_some(), "allow does not lift the mark");
}

#[test]
fn an_allow_runs_out() {
    let b = "panel-test-expiry";
    marked(b);
    let digest = call_digest("POST", "/x", b"");
    refused(b, "Agents.stop", "s", &digest);
    answer(b, Answer::Allow, &digest, 1_000);
    assert!(!take_grant(b, &digest, 1_000 + ALLOW_FOR_MS), "after ten minutes");
    refused(b, "Agents.stop", "s", &digest);
    answer(b, Answer::Allow, &digest, 2_000);
    assert!(take_grant(b, &digest, 2_000 + ALLOW_FOR_MS - 1));
}

#[test]
fn dont_allow_drops_the_call_and_grants_nothing() {
    let b = "panel-test-deny";
    marked(b);
    let digest = call_digest("POST", "/x", b"");
    refused(b, "Agents.stop", "s", &digest);
    assert_eq!(answer(b, Answer::Deny, &digest, 5), "answered");
    assert!(panel(b).is_empty());
    assert!(!take_grant(b, &digest, 6));
    assert_eq!(answer(b, Answer::Deny, &digest, 7), "too_late", "there was nothing left to answer");
}

#[test]
fn clear_the_mark_lifts_it_and_takes_the_panel_and_the_allows_with_it() {
    let b = "panel-test-clear";
    marked(b);
    let one = call_digest("POST", "/one", b"");
    let two = call_digest("POST", "/two", b"");
    refused(b, "Agents.stop", "s", &one);
    refused(b, "Agents.stop", "s", &two);
    answer(b, Answer::Allow, &one, 5);
    assert_eq!(answer(b, Answer::Clear, "", 6), "answered");
    assert!(turn_gate::mark_of(b).is_none());
    assert!(panel(b).is_empty());
    assert!(!take_grant(b, &one, 7), "an allow does not outlive the mark");
    assert_eq!(view(b).status, "cleared");
    assert_eq!(answer(b, Answer::Clear, "", 8), "too_late", "nothing was marked");
}

#[test]
fn the_persons_own_words_in_the_pane_take_the_panel_away_too() {
    let b = "panel-test-spoke";
    marked(b);
    refused(b, "Agents.stop", "s", &call_digest("POST", "/x", b""));
    turn_gate::person_spoke(b, &crate::backend::message_origin::MessageOrigin::user());
    assert!(panel(b).is_empty());
}

#[test]
fn a_panel_lists_a_dozen_different_calls_and_no_more() {
    let b = "panel-test-cap";
    marked(b);
    for n in 0..30 {
        refused(b, "Agents.stop", "s", &call_digest("POST", "/x", format!(r#"{{"id":{n}}}"#).as_bytes()));
    }
    assert_eq!(panel(b).len(), MAX_CALLS);
}

#[test]
fn the_words_show_the_route_and_a_few_fields_never_the_rest() {
    let body = br#"{"agent_id":"korp","message":"a long secret body","count":3,"name":"line\nbreak","nested":{"id":"x"}}"#;
    let words = summarize("/api/v1/agent/delete", body);
    assert!(words.starts_with("/api/v1/agent/delete"));
    assert!(words.contains("agent_id=korp") && words.contains("name=line break"), "{words}");
    assert!(!words.contains("secret") && !words.contains("nested"), "{words}");
    assert_eq!(summarize("/x", b"not json"), "/x");
    assert!(summarize("/x", format!(r#"{{"name":"{}"}}"#, "a".repeat(500)).as_bytes()).chars().count() <= SUMMARY_CHARS);
}

#[test]
fn an_answer_is_one_of_three_words() {
    assert_eq!(Answer::parse("allow"), Some(Answer::Allow));
    assert_eq!(Answer::parse("deny"), Some(Answer::Deny));
    assert_eq!(Answer::parse("clear"), Some(Answer::Clear));
    for other in ["", "Allow", "yes", "approve"] {
        assert_eq!(Answer::parse(other), None, "{other}");
    }
}
