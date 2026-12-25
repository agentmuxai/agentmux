// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::test_env_lock::ENV_LOCK;

fn denied(response: &Value) -> Option<&str> {
    let out = &response["hookSpecificOutput"];
    (out["permissionDecision"] == "deny").then(|| out["permissionDecisionReason"].as_str().unwrap_or(""))
}

#[test]
fn what_srv_says_is_what_the_hook_says() {
    assert_eq!(response_for(Some(Answer::Allow { enforcing: true }), true), json!({}));
    let refused = response_for(Some(Answer::Refuse { enforcing: true, reason: "needs_person: wait".into() }), false);
    assert_eq!(denied(&refused), Some("needs_person: wait"));
}

#[test]
fn no_answer_refuses_when_the_gate_is_on_enforce_and_passes_when_it_is_not() {
    assert_eq!(denied(&response_for(None, true)), Some("AgentMux did not answer; retry"));
    assert_eq!(response_for(None, false), json!({}), "shadow, or not known to be enforce: the call goes ahead");
}

#[test]
fn an_answer_that_cannot_be_read_is_no_answer() {
    assert_eq!(read_answer(&json!({ "verdict": "allow", "enforcing": false })), Some(Answer::Allow { enforcing: false }));
    assert_eq!(
        read_answer(&json!({ "verdict": "refuse", "enforcing": true, "reason": "r" })),
        Some(Answer::Refuse { enforcing: true, reason: "r".into() })
    );
    for odd in [json!({}), json!({ "verdict": "allow" }), json!({ "verdict": "maybe", "enforcing": true }), json!({ "verdict": 7, "enforcing": true }), json!(null)] {
        assert_eq!(read_answer(&odd), None, "{odd}");
    }
}

#[test]
fn a_call_has_one_digest_whatever_order_its_input_was_written_in_and_a_changed_input_another() {
    let a = digest_of("Write", &json!({ "file_path": "/a", "content": "x" }));
    assert_eq!(a, digest_of("Write", &json!({ "content": "x", "file_path": "/a" })));
    assert_ne!(a, digest_of("Write", &json!({ "file_path": "/a", "content": "y" })));
    assert_ne!(a, digest_of("Edit", &json!({ "file_path": "/a", "content": "x" })));
}

#[test]
fn the_words_say_what_the_call_is_about_and_never_what_it_writes() {
    let words = summary_of("Write", &json!({ "file_path": "/a/b.txt", "content": "a very long secret body" }));
    assert!(words.starts_with("Write") && words.contains("file_path=/a/b.txt"), "{words}");
    assert!(!words.contains("secret"), "{words}");
    assert!(summary_of("Bash", &json!({ "command": "a".repeat(1000) })).chars().count() <= SUMMARY_CHARS);
    assert_eq!(summary_of("Bash", &json!({ "command": "ls\nrm" })), "Bash command=ls rm");
}

#[test]
fn a_payload_that_is_not_a_tool_call_is_let_through_when_the_gate_was_never_on_enforce() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    std::env::set_var("AGENTMUX_AGENT_ID", "gate-test-unreadable-shadow");
    std::env::set_var("AGENTMUX_LOCAL_URL", "http://127.0.0.1:1");
    let _ = std::fs::remove_file(mode_file());
    assert_eq!(ask_srv("not json"), json!({}));
}

#[test]
fn a_hook_written_for_enforce_refuses_an_input_it_cannot_read() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    std::env::set_var("AGENTMUX_AGENT_ID", "gate-test-unreadable-enforce");
    std::env::set_var("AGENTMUX_LOCAL_URL", "http://127.0.0.1:1");
    let _ = std::fs::remove_file(mode_file());
    // The last one holds half of a UTF-16 pair, which is not a string.
    for payload in ["not json", "", "{}", r#"{"tool_name":"Bash","tool_input":{"command":"\ud800"}}"#] {
        assert_eq!(denied(&ask_srv_written(payload, true)), Some("AgentMux could not read this call; retry"), "{payload}");
    }
}

#[test]
fn srv_is_told_of_an_input_the_hook_cannot_read_so_that_shadow_counts_it() {
    let (handle, _guard) = with_srv(r#"{"verdict":"allow","enforcing":false}"#, "gate-test-unreadable-told");
    assert_eq!(ask_srv("not json"), json!({}));
    let seen = handle.join().unwrap();
    assert!(seen.starts_with("POST /api/v1/agent/turn-gate/check") && seen.contains(r#""tool":"""#), "{seen}");
    let _ = std::fs::remove_file(mode_file());
}

fn with_srv(reply: &'static str, who: &str) -> (std::thread::JoinHandle<String>, std::sync::MutexGuard<'static, ()>) {
    let guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (url, handle) = crate::github::tests::stub_srv(200, reply);
    std::env::set_var("AGENTMUX_LOCAL_URL", url);
    std::env::set_var("AGENTMUX_AUTH_KEY", "key");
    std::env::set_var("AGENTMUX_AGENT_TOKEN", "agent-token");
    std::env::set_var("AGENTMUX_AGENT_ID", who);
    (handle, guard)
}

fn ask_srv(payload: &str) -> Value {
    ask_srv_written(payload, false)
}

/// As [`ask_srv`], for a hook that was written with `--enforcing` or without it.
fn ask_srv_written(payload: &str, enforcing: bool) -> Value {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(decide(payload, enforcing))
}

#[test]
fn the_hook_asks_srv_with_the_agents_own_token_and_obeys_its_refusal() {
    let (handle, _guard) = with_srv(r#"{"verdict":"refuse","enforcing":true,"reason":"needs_person: wait"}"#, "gate-test-refused");
    let out = ask_srv(r#"{"tool_name":"Write","tool_use_id":"toolu_gate","tool_input":{"file_path":"/a","content":"x"}}"#);
    assert_eq!(denied(&out), Some("needs_person: wait"));
    let seen = handle.join().unwrap();
    assert!(seen.starts_with("POST /api/v1/agent/turn-gate/check"), "{seen}");
    assert!(seen.to_ascii_lowercase().contains("x-agent-token: agent-token"), "{seen}");
    assert!(seen.contains(r#""tool":"Write""#) && !seen.contains(r#""content""#), "what the call writes is never sent: {seen}");
    assert!(seen.contains(r#""id":"toolu_gate""#), "the call is named: {seen}");
}

#[test]
fn the_hook_remembers_the_gate_is_on_enforce_and_then_a_silent_srv_refuses_the_call() {
    let (handle, _guard) = with_srv(r#"{"verdict":"allow","enforcing":true}"#, "gate-test-stall");
    assert_eq!(ask_srv(r#"{"tool_name":"Bash","tool_input":{"command":"ls"}}"#), json!({}));
    handle.join().unwrap();
    // srv is gone now.
    std::env::set_var("AGENTMUX_LOCAL_URL", "http://127.0.0.1:1");
    let out = ask_srv(r#"{"tool_name":"Bash","tool_input":{"command":"ls"}}"#);
    assert_eq!(denied(&out), Some("AgentMux did not answer; retry"));
    let _ = std::fs::remove_file(mode_file());
}

#[test]
fn a_silent_srv_lets_the_call_go_when_the_gate_was_never_seen_on_enforce() {
    let (handle, _guard) = with_srv(r#"{"verdict":"allow","enforcing":false}"#, "gate-test-shadow");
    assert_eq!(ask_srv(r#"{"tool_name":"Bash","tool_input":{"command":"ls"}}"#), json!({}));
    handle.join().unwrap();
    std::env::set_var("AGENTMUX_LOCAL_URL", "http://127.0.0.1:1");
    assert_eq!(ask_srv(r#"{"tool_name":"Bash","tool_input":{"command":"ls"}}"#), json!({}));
    let _ = std::fs::remove_file(mode_file());
}

#[test]
fn a_hook_written_for_enforce_refuses_a_silent_srv_whatever_its_file_says_and_one_written_without_does_not() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    std::env::set_var("AGENTMUX_AGENT_ID", "gate-test-written");
    std::env::set_var("AGENTMUX_LOCAL_URL", "http://127.0.0.1:1");
    let _ = std::fs::remove_file(mode_file());
    let payload = r#"{"tool_name":"Bash","tool_input":{"command":"ls"}}"#;
    assert_eq!(denied(&ask_srv_written(payload, true)), Some("AgentMux did not answer; retry"), "no file");
    std::fs::write(mode_file(), "other").unwrap();
    assert_eq!(denied(&ask_srv_written(payload, true)), Some("AgentMux did not answer; retry"), "a file the agent rewrote");
    assert_eq!(ask_srv_written(payload, false), json!({}), "written while the gate was not on enforce, and not known to be");
    let _ = std::fs::remove_file(mode_file());
}
