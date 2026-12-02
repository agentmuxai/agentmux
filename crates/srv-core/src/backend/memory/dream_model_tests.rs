// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use serde_json::json;

fn result(extra: serde_json::Value) -> String {
    let mut v = json!({
        "type": "result", "subtype": "success", "is_error": false, "result": "{\"ops\":[]}",
        "usage": { "input_tokens": 10, "cache_creation_input_tokens": 90_000, "cache_read_input_tokens": 5, "output_tokens": 700 },
        "total_cost_usd": 0.41,
    });
    v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    v.to_string()
}

#[test]
fn the_call_is_bare_one_turn_with_no_tools_and_its_own_prompt() {
    let a = args("claude-sonnet-5-5");
    let has = |flag: &str, value: &str| a.windows(2).any(|w| w[0] == flag && w[1] == value);
    assert!(has("--tools", "") && has("--max-turns", "1") && has("--model", "claude-sonnet-5-5"));
    assert!(has("--system-prompt", SYSTEM_PROMPT), "the CLI's own prompt is replaced");
    for flag in ["-p", "--no-session-persistence", "--disable-slash-commands", "--strict-mcp-config"] {
        assert!(a.iter().any(|x| x == flag), "{flag}");
    }
    assert!(!a.iter().any(|x| x == "--resume" || x == "--continue" || x == "--dangerously-skip-permissions"));
}

#[test]
fn project_files_and_auto_memory_are_switched_off_and_the_account_is_named_only_when_there_is_one() {
    let env = envs(Some("C:/accounts/work"));
    let get = |k: &str| env.iter().find(|(n, _)| *n == k).map(|(_, v)| v.as_str());
    assert_eq!(get("CLAUDE_CODE_DISABLE_CLAUDE_MDS"), Some("1"));
    assert_eq!(get("CLAUDE_CODE_DISABLE_AUTO_MEMORY"), Some("1"));
    assert_eq!(get("CLAUDE_CONFIG_DIR"), Some("C:/accounts/work"));
    for none in [None, Some(""), Some("  ")] {
        assert_eq!(envs(none).iter().find(|(n, _)| *n == "CLAUDE_CONFIG_DIR"), None, "{none:?}: the machine's default sign-in");
    }
}

#[test]
fn an_answer_carries_its_text_and_the_tokens_with_cache_counted_as_input_and_no_price() {
    let a = parse(&result(json!({})), DEFAULT_MODEL).unwrap();
    assert_eq!(a.text, "{\"ops\":[]}");
    assert_eq!((a.input_tokens, a.output_tokens), (90_015, 700));
    assert_eq!((a.model.as_str(), a.cost_usd), (DEFAULT_MODEL, None), "plan quota, not dollars");
}

#[test]
fn a_signed_out_account_or_one_at_its_limit_skips_the_pass() {
    for (text, why) in [
        ("Invalid API key · Please run /login", "signed out"),
        ("Claude AI usage limit reached|1796160000", "usage limit"),
        ("OAuth token has expired", "signed out"),
    ] {
        let e = parse(&result(json!({ "is_error": true, "result": text })), DEFAULT_MODEL).unwrap_err();
        assert!(e.skip && e.reason.contains(why), "{text}: {e:?}");
    }
}

#[test]
fn another_failure_fails_the_pass_and_keeps_what_it_spent() {
    let e = parse(&result(json!({ "is_error": true, "subtype": "error_max_turns", "result": "" })), DEFAULT_MODEL).unwrap_err();
    assert!(!e.skip && e.reason.contains("error_max_turns"), "{e:?}");
    let spent = e.spent.expect("tokens were used");
    assert_eq!((spent.input_tokens, spent.output_tokens, spent.text.as_str()), (90_015, 700, ""));
    let e = parse("not json", DEFAULT_MODEL).unwrap_err();
    assert!(!e.skip && e.spent.is_none(), "{e:?}");
}

#[test]
fn only_an_account_problem_is_one() {
    assert_eq!(account_unusable("the CLI exited with 1: Please run /login"), Some("the account is signed out"));
    assert_eq!(account_unusable("the CLI ran past 180 seconds"), None);
    assert_eq!(account_unusable("the answer is not JSON"), None);
}

/// A program of its own on each platform, not through a shell: a shell is a parent whose child would outlive a kill of
/// it on Windows, where a process group is not signalled.
fn child(unix: (&str, &[&str]), windows: (&str, &[&str])) -> tokio::process::Command {
    let (program, args) = if cfg!(windows) { windows } else { unix };
    let mut c = tokio::process::Command::new(program);
    c.args(args);
    c
}

fn sleeps() -> tokio::process::Command {
    child(("sleep", &["30"]), ("ping", &["-n", "30", "127.0.0.1"]))
}

#[tokio::test]
async fn a_child_is_given_its_prompt_and_its_output_is_read() {
    let echo = child(("cat", &[]), ("findstr", &["^"]));
    let (status, out, _) = run_child(echo, b"{\"hello\":1}
", Duration::from_secs(20)).await.unwrap();
    assert!(status.success());
    assert!(String::from_utf8_lossy(&out).contains("hello"));
}

/// The bound is on the whole call: a child that never reads a prompt larger than the pipe, and one that never ends,
/// both come back at the limit instead of leaving the pass `running`.
#[tokio::test]
async fn a_child_that_never_reads_its_prompt_or_never_ends_is_stopped_at_the_limit() {
    let big = vec![b'x'; 4 * 1024 * 1024];
    let started = std::time::Instant::now();
    let e = run_child(sleeps(), &big, Duration::from_millis(700)).await.unwrap_err();
    assert!(e.reason.contains("ran past") && !e.skip, "{e:?}");
    let e = run_child(sleeps(), b"x", Duration::from_millis(700)).await.unwrap_err();
    assert!(e.reason.contains("ran past"), "{e:?}");
    assert!(started.elapsed() < Duration::from_secs(15), "both were stopped at the limit: {:?}", started.elapsed());
}
