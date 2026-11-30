// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use serde_json::json;

use super::*;

fn assistant(uses: &[(&str, &str)]) -> String {
    let blocks: Vec<_> = uses.iter().map(|(id, name)| json!({ "type": "tool_use", "id": id, "name": name, "input": { "path": "never kept" } })).collect();
    json!({ "type": "assistant", "parent_tool_use_id": null, "message": { "id": "m", "content": blocks } }).to_string()
}

fn result(id: &str) -> String {
    json!({ "type": "user", "parent_tool_use_id": null, "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": id, "content": "words that are never kept" }] } }).to_string()
}

fn message(kind: Option<&str>) -> String {
    let mut v = json!({ "type": "user", "message": { "role": "user", "content": "a message" } });
    if let Some(kind) = kind {
        v["amx"] = json!({ "v": 1, "origin": { "kind": kind, "from": "someone" } });
    }
    v.to_string()
}

fn feed(lines: &[String]) -> CauseState {
    let mut s = CauseState::default();
    for l in lines.iter().filter(|l| wants(l)) {
        s.see(l);
    }
    s
}

#[test]
fn a_call_after_a_tools_result_is_caused_by_that_tool() {
    let s = feed(&[assistant(&[("t1", "Read")]), result("t1")]);
    assert_eq!(s.cause(), "tool:Read");
    let s = feed(&[assistant(&[("t2", "mcp__agentmux__Tasks")]), result("t2")]);
    assert_eq!(s.cause(), "tool:Tasks", "an MCP tool is kept as its own name");
    assert_eq!(feed(&[result("never-seen")]).cause(), "tool", "a result whose call was not seen");
    assert_eq!(feed(&[assistant(&[("t3", "weird name; with text")]), result("t3")]).cause(), "tool", "a name with anything odd in it holds none of it");
}

#[test]
fn a_message_is_caused_by_the_origin_srv_stamped_on_it_and_never_by_its_words() {
    for kind in ["user", "agent", "service", "schedule", "task", "supervisor", "system", "broadcast"] {
        assert_eq!(feed(&[message(Some(kind))]).cause(), kind);
    }
    assert_eq!(feed(&[message(Some("not a kind"))]).cause(), "", "an origin outside the set");
    assert_eq!(feed(&[message(None)]).cause(), "", "no origin stamped: not guessed from the text");
    assert_eq!(feed(&[]).cause(), "", "nothing seen yet");
}

#[test]
fn the_calls_after_a_compaction_are_rebuilt_until_a_fresh_message() {
    let boundary = json!({ "type": "system", "subtype": "compact_boundary" }).to_string();
    let summary = json!({ "type": "user", "isCompactSummary": true, "message": { "role": "user", "content": "the summary" } }).to_string();
    let mut s = feed(&[assistant(&[("t1", "Read")]), boundary, summary]);
    assert_eq!(s.cause(), "rebuilt");
    for l in [assistant(&[("t2", "Read")]), result("t2")] {
        s.see(&l);
    }
    assert_eq!(s.cause(), "rebuilt", "a tool's answer while rebuilding is still the rebuild");
    s.see(&message(Some("user")));
    assert_eq!(s.cause(), "user");
    for l in [assistant(&[("t3", "Bash")]), result("t3")] {
        s.see(&l);
    }
    assert_eq!(s.cause(), "tool:Bash", "after a fresh message the tools are themselves again");
}

#[test]
fn a_subagents_events_do_not_change_what_the_parents_next_call_answers() {
    let mut s = feed(&[message(Some("agent"))]);
    let sub = json!({ "type": "user", "parent_tool_use_id": "toolu_parent", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "x" }] } }).to_string();
    s.see(&sub);
    assert_eq!(s.cause(), "agent");
}

#[test]
fn most_lines_are_not_looked_at_and_a_huge_result_is_a_tool_without_being_read() {
    assert!(!wants(&json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "hi" }] } }).to_string()));
    assert!(wants(&result("t1")));
    let big = format!("{{\"type\":\"user\",\"message\":{{\"content\":[{{\"type\":\"tool_result\",\"content\":\"{}\"}}]}}}}", "x".repeat(LINE_MAX));
    let mut s = CauseState::default();
    s.see(&big);
    assert_eq!(s.cause(), "tool");
}

#[test]
fn only_the_most_recent_calls_are_remembered() {
    let mut s = CauseState::default();
    for i in 0..(USES + 5) {
        s.see(&assistant(&[(&format!("t{i}"), "Read")]));
    }
    assert_eq!(s.uses.len(), USES);
    s.see(&result("t0"));
    assert_eq!(s.cause(), "tool", "the oldest was forgotten");
    s.see(&result(&format!("t{}", USES + 4)));
    assert_eq!(s.cause(), "tool:Read");
}
