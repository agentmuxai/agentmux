// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use serde_json::json;

fn answer(text: &str, tokens: (u64, u64)) -> Called {
    Called { answer: ModelAnswer { text: text.to_string(), input_tokens: tokens.0, output_tokens: tokens.1, ..Default::default() }, tool_calls: 0 }
}

#[test]
fn the_claude_adapter_keeps_the_contract() {
    for adapter in ADAPTERS {
        assert_eq!(contract_violations(adapter), Vec::<String>::new(), "{}", adapter.harness);
    }
}

fn args_without_the_model(_: &str) -> Vec<String> {
    vec!["--dangerously-skip-permissions".to_string()]
}

fn envs_that_ignore_the_account(_: Option<&str>) -> Vec<(&'static str, String)> {
    Vec::new()
}

#[test]
fn an_adapter_that_ignores_the_account_folder_or_skips_permissions_is_caught() {
    let bad = Adapter { args: args_without_the_model, envs: envs_that_ignore_the_account, ..CLAUDE };
    let found = contract_violations(&bad);
    assert!(found.iter().any(|v| v.contains("does not name the model")), "{found:?}");
    assert!(found.iter().any(|v| v.contains("skip permissions")), "{found:?}");
    assert!(found.iter().any(|v| v.contains("CLAUDE_CONFIG_DIR is not set")), "{found:?}");
}

#[test]
fn a_harness_with_no_verified_adapter_is_not_offered_and_says_why() {
    assert_eq!(adapter_for("claude").unwrap().harness, "claude");
    let e = adapter_for("muse").err().unwrap();
    assert!(e.contains("cannot be run without tools") && e.contains("muse"), "{e}");
    assert!(adapter_for("nothing-we-know").err().unwrap().contains("no Dreams adapter"));
}

#[test]
fn a_claude_result_counts_a_refused_tool_call_and_every_turn_after_the_first() {
    let calls = |v: serde_json::Value| dream_model::tool_calls(&v.to_string());
    assert_eq!(calls(json!({ "num_turns": 1, "permission_denials": [] })), 0);
    assert_eq!(calls(json!({ "num_turns": 1 })), 0);
    assert_eq!(calls(json!({ "num_turns": 1, "permission_denials": [{ "tool_name": "Read" }] })), 1);
    assert_eq!(calls(json!({ "num_turns": 3, "permission_denials": [] })), 2);
    assert_eq!(dream_model::tool_calls("not json"), 0);
}

#[test]
fn the_runner_test_passes_a_clean_answer_with_tokens_and_no_tool_call() {
    assert!(judge(&Ok(answer("{\"ops\":[]}", (40, 5)))).passed());
    assert!(judge(&Ok(answer("Here it is:\n```json\n{\"ops\": []}\n```", (40, 5)))).passed(), "a code fence around it is allowed");
}

#[test]
fn the_runner_test_fails_a_tool_call_a_wrong_answer_no_token_count_or_a_failed_call() {
    let mut called = answer("{\"ops\":[]}", (40, 5));
    called.tool_calls = 1;
    let v = judge(&Ok(called));
    assert!(!v.passed() && v.failures[0].contains("tool call"), "{v:?}");
    let v = judge(&Ok(answer("I read the file.", (40, 5))));
    assert!(v.failures.iter().any(|f| f.contains("not the pass's JSON")), "{v:?}");
    let v = judge(&Ok(answer("{\"ops\":\"none\"}", (40, 5))));
    assert!(!v.passed(), "ops must be a list: {v:?}");
    let v = judge(&Ok(answer("{\"ops\":[]}", (0, 0))));
    assert!(v.failures.iter().any(|f| f.contains("no token count")), "{v:?}");
    let v = judge(&Err(CallFailed::from("the CLI did not start".to_string())));
    assert!(v.failures[0].contains("the call failed"), "{v:?}");
}

#[test]
fn a_test_counts_for_fourteen_days() {
    let day = 24 * 3600 * 1000;
    assert!(test_is_fresh(1_000, 1_000 + 14 * day));
    assert!(!test_is_fresh(1_000, 1_000 + 14 * day + 1));
    assert!(!test_is_fresh(5_000, 1_000), "a test from the future is not a test");
}

/// A stand-in CLI: a script that reads the prompt, then prints `stdout`.
#[cfg(unix)]
fn stub(dir: &std::path::Path, stdout: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("stub-cli");
    std::fs::write(&path, format!("#!/bin/sh\ncat >/dev/null\ncat <<'EOF'\n{stdout}\nEOF\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_string_lossy().into_owned()
}

#[cfg(unix)]
fn stub_adapter() -> Adapter {
    Adapter { warm_gate: false, ..CLAUDE }
}

#[cfg(unix)]
fn stub_result(extra: serde_json::Value) -> String {
    let mut v = json!({
        "type": "result", "subtype": "success", "is_error": false, "result": "{\"ops\":[]}",
        "usage": { "input_tokens": 30, "output_tokens": 4 }, "num_turns": 1,
    });
    v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    v.to_string()
}

#[cfg(unix)]
#[tokio::test]
async fn a_stub_cli_that_answers_cleanly_passes_the_runner_test() {
    let tmp = tempfile::tempdir().unwrap();
    let call = Call { cli_path: stub(tmp.path(), &stub_result(json!({}))), model: "m".to_string(), config_dir: None };
    let result = invoke(&stub_adapter(), &call, TEST_PROMPT).await;
    assert!(judge(&result).passed(), "{result:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn a_stub_cli_that_makes_a_tool_call_fails_the_runner_test() {
    let tmp = tempfile::tempdir().unwrap();
    let out = stub_result(json!({ "num_turns": 2, "permission_denials": [{ "tool_name": "Read" }] }));
    let call = Call { cli_path: stub(tmp.path(), &out), model: "m".to_string(), config_dir: None };
    let result = invoke(&stub_adapter(), &call, TEST_PROMPT).await;
    let v = judge(&result);
    assert!(!v.passed() && v.failures[0].contains("2 tool call"), "{v:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn a_stub_cli_that_says_the_account_is_signed_out_skips_the_pass() {
    let tmp = tempfile::tempdir().unwrap();
    let out = stub_result(json!({ "is_error": true, "result": "Please run /login" }));
    let call = Call { cli_path: stub(tmp.path(), &out), model: "m".to_string(), config_dir: None };
    let e = invoke(&stub_adapter(), &call, "x").await.unwrap_err();
    assert!(e.skip && e.reason.contains("signed out"), "{e:?}");
}
