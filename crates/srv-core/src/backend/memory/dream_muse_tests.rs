// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use serde_json::json;

use super::super::dream_harness::{adapter_for, contract_violations, judge, Called};
use super::*;

fn event(kind: &str, payload: serde_json::Value) -> String {
    json!({ "schema_version": 1, "payload_type": kind, "payload": payload }).to_string()
}

fn proposed(task_kind: &str) -> String {
    event("task.lifecycle.proposed", json!({ "event": { "kind": "proposed", "task_kind": task_kind } }))
}

/// The shape of the checked run: a model response, a reminder pass that repeats the answer, usage and the terminal event.
fn run(text: &str, extra: &[String]) -> String {
    let mut lines = vec![
        "muse: workspace root: /scratch (explicit)".to_string(),
        event("run.model.configured", json!({ "model_id": "muse-wonder-1.0" })),
        proposed("model.meta.response"),
        event("run.output.delta", json!({ "text": "{\"ops" })),
        proposed("reminder.agent.verify-reminder"),
    ];
    lines.extend(extra.iter().cloned());
    lines.push(event("run.usage", json!({ "models": [{ "model": "muse-wonder-1.0", "input_tokens": 31_423, "cached_tokens": 15_220, "output_tokens": 243, "calls": 2 }] })));
    lines.push(event("run.terminal.completed", json!({ "terminal": "completed", "text": text, "reason": null })));
    lines.join("\n")
}

#[test]
fn the_adapter_keeps_the_contract_and_is_the_one_offered_for_muse() {
    assert_eq!(contract_violations(&MUSE), Vec::<String>::new());
    assert_eq!(adapter_for("muse").unwrap().binary, "muse");
    let a = args("muse-ember-1.1");
    assert!(a.windows(2).any(|w| w == ["--model", "muse-ember-1.1"]) && a.contains(&"--preset".to_string()) && a.contains(&"empty".to_string()));
    for off in ["--disable-shell", "--disable-write", "--disable-web-tools", "--disable-request-user-input", "--no-session-log"] {
        assert!(a.contains(&off.to_string()), "{off}");
    }
    assert!(a.windows(2).any(|w| w == ["--approval-mode", "never"]));
    assert!(!args(" ").contains(&"--model".to_string()), "no model named: the login's own");
    assert_eq!(&a[..3], ["exec", "--json", "--preset"].map(String::from), "the preset is named at once");
    assert_eq!(a[3], "empty", "the empty preset is what withholds the tools: no other preset is ever passed");
}

#[test]
fn a_run_is_answered_by_the_first_json_value_of_the_terminal_text_with_the_runs_tokens() {
    let out = run("{\"ops\":[]}{\"ops\":[]}", &[]);
    let answer = parse(&out, "muse-wonder-1.0").unwrap();
    assert_eq!((answer.text.as_str(), answer.input_tokens, answer.output_tokens, answer.cost_usd), ("{\"ops\":[]}", 31_423, 243, None));
    assert_eq!(tool_calls(&out), 0, "a model response and a reminder are not tool calls");
    assert!(judge(&Ok(Called { answer, tool_calls: 0 })).passed());
    assert_eq!(parse(&run("  {\"ops\":[{\"op\":\"x\"}]}\n", &[]), "m").unwrap().text, "{\"ops\":[{\"op\":\"x\"}]}");
    assert_eq!(parse(&run("no json here", &[]), "m").unwrap().text, "no json here", "text that is not JSON is left for the pass to refuse");
}

#[test]
fn a_task_of_any_other_kind_is_taken_for_a_tool_call_and_fails_the_runner_test() {
    let out = run("{\"ops\":[]}", &[proposed("tool.read_file"), proposed("shell.exec")]);
    assert_eq!(tool_calls(&out), 2);
    let with_events = run("{\"ops\":[]}", &[event("tool.call.started", json!({ "name": "read_file" })), proposed("model.meta.response")]);
    assert_eq!(tool_calls(&with_events), 1, "an event of a tool. type is a call even when no task names it");
    let answer = parse(&out, "m").unwrap();
    let verdict = judge(&Ok(Called { answer, tool_calls: tool_calls(&out) }));
    assert!(!verdict.passed() && verdict.failures[0].contains("2 tool call"), "{verdict:?}");
}

#[test]
fn a_proposed_task_with_no_readable_kind_is_taken_for_a_tool_call() {
    let no_kind = event("task.lifecycle.proposed", json!({ "event": { "kind": "proposed" } }));
    let not_a_string = event("task.lifecycle.proposed", json!({ "event": { "kind": "proposed", "task_kind": 7 } }));
    let null_kind = event("task.lifecycle.proposed", json!({ "event": { "kind": "proposed", "task_kind": null } }));
    let no_event = event("task.lifecycle.proposed", json!({}));
    for out in [no_kind, not_a_string, null_kind, no_event] {
        assert_eq!(tool_calls(&out), 1, "{out}");
    }
    let known = run("{\"ops\":[]}", &[proposed("model.meta.response"), proposed("reminder.agent.verify-reminder")]);
    assert_eq!(tool_calls(&known), 0, "the model's own response and a reminder are still not tool calls");
}

#[test]
fn only_the_preset_withholds_muses_tools_so_it_has_no_hard_switch() {
    assert!(!MUSE.hard_tool_switch, "the empty preset is the only guard: no flag withholds the tools by itself");
    assert!(super::super::dream_harness::CLAUDE.hard_tool_switch, "Claude's --tools \"\" does");
}

#[test]
fn a_failed_run_is_read_from_its_terminal_event_and_keeps_what_it_spent() {
    let failed_run = [
        event("run.usage", json!({ "models": [{ "input_tokens": 900, "output_tokens": 5 }] })),
        event("run.terminal.failed", json!({ "terminal": "failed", "reason": "model overloaded" })),
    ]
    .join("\n");
    let e = parse(&failed_run, "m").unwrap_err();
    assert_eq!((e.reason.as_str(), e.skip, e.spent.as_ref().map(|s| s.input_tokens)), ("model overloaded", false, Some(900)));
    let nothing = parse("muse: workspace root: /scratch\n", "m").unwrap_err();
    assert!(nothing.reason.contains("without a result"), "{nothing:?}");
    let signed_out = event("run.terminal.failed", json!({ "reason": "Please log in again: the session is signed out" }));
    let e = parse(&signed_out, "m").unwrap_err();
    assert!(e.skip && e.reason == "the account is signed out", "{e:?}");
    let spent = event("run.terminal.failed", json!({ "reason": "Weekly allowance used up until Monday" }));
    let e = parse(&spent, "m").unwrap_err();
    assert!(e.skip && e.reason == "the account is at its usage limit", "{e:?}");
}

#[test]
fn the_call_names_a_scratch_workspace_and_a_prompt_file_in_it() {
    let PromptIn::File(args) = MUSE.prompt else { panic!("Muse reads its prompt from a file") };
    let dir = std::path::Path::new("/scratch/call");
    let a = args(dir);
    let file = dir.join("prompt.txt").to_string_lossy().into_owned();
    assert_eq!(a, ["--workspace", "/scratch/call", "--prompt-file", file.as_str()].map(String::from));
}

#[test]
fn the_account_is_the_config_home_and_no_account_sets_nothing() {
    let env = envs(Some("/accounts/b"));
    assert!(env.iter().any(|(k, v)| *k == "XDG_CONFIG_HOME" && v == "/accounts/b"));
    assert!(env.iter().any(|(k, _)| *k == "TBH_DISABLE_TELEMETRY") && env.iter().any(|(k, _)| *k == "MUSE_NO_AUTO_UPDATE"));
    assert!(!envs(None).iter().any(|(k, _)| *k == "XDG_CONFIG_HOME"));
}

/// A stand-in `muse`: it records the prompt file it was named, the workspace and its own folder, then prints a finished run.
#[cfg(unix)]
fn stub_muse(dir: &std::path::Path, mark: &std::path::Path) -> String {
    use std::os::unix::fs::PermissionsExt;
    let done = run("{\"ops\":[]}{\"ops\":[]}", &[]);
    let path = dir.join("stub-muse");
    let script = format!(
        "#!/bin/sh\ncat >/dev/null\nwhile [ $# -gt 0 ]; do case \"$1\" in --prompt-file) f=\"$2\";; --workspace) w=\"$2\";; esac; shift; done\n\
         cp \"$f\" '{m}/prompt-seen'\nprintf '%s' \"$w\" > '{m}/workspace'\npwd -P > '{m}/cwd'\ncat <<'EOF'\n{done}\nEOF\n",
        m = mark.display()
    );
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_string_lossy().into_owned()
}

#[cfg(unix)]
#[tokio::test]
async fn a_call_gives_muse_its_prompt_in_a_scratch_folder_it_runs_in_and_removes_afterwards() {
    use super::super::dream_harness::{invoke, Call};
    let tmp = tempfile::tempdir().unwrap();
    let mark = tempfile::tempdir().unwrap();
    let call = Call { cli_path: stub_muse(tmp.path(), mark.path()), model: "muse-ember-1.1".to_string(), config_dir: None };

    let called = invoke(&MUSE, &call, "the pass's prompt").await.unwrap();

    assert_eq!((called.answer.text.as_str(), called.tool_calls), ("{\"ops\":[]}", 0));
    assert_eq!(std::fs::read_to_string(mark.path().join("prompt-seen")).unwrap(), "the pass's prompt", "the prompt is in the file, not on stdin");
    let workspace = std::fs::read_to_string(mark.path().join("workspace")).unwrap();
    let cwd = std::fs::read_to_string(mark.path().join("cwd")).unwrap();
    assert!(std::fs::canonicalize(&workspace).is_err(), "the scratch folder is gone when the call ends");
    assert_eq!(std::path::Path::new(cwd.trim()).file_name(), std::path::Path::new(&workspace).file_name(), "it ran in its scratch workspace");
}
