// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The parts of `Terminal` that decide what reaches the PTY and what the agent
//! reads back (SPEC_AGENT_TERMINAL_DRIVING_2026_10_15.md §4.0, §6).

use super::*;

async fn call_terminal(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    call("Terminal", arguments, "", cx).await
}

#[test]
fn enter_is_cr_everywhere_and_line_breaks_are_typed_as_enter() {
    assert_eq!(key_bytes("Enter").as_deref(), Some("\r"));
    assert_eq!(key_bytes("return").as_deref(), Some("\r"));
    assert_eq!(to_cr("dir\n"), "dir\r");
    assert_eq!(to_cr("a\r\nb\nc"), "a\rb\rc");
    assert_eq!(to_cr("no break"), "no break");
}

#[test]
fn keys_by_name() {
    assert_eq!(key_bytes("Ctrl+C").as_deref(), Some("\u{3}"));
    assert_eq!(key_bytes("ctrl+d").as_deref(), Some("\u{4}"));
    assert_eq!(key_bytes("Ctrl+[").as_deref(), Some("\x1b"));
    assert_eq!(key_bytes("Esc").as_deref(), Some("\x1b"));
    assert_eq!(key_bytes("Tab").as_deref(), Some("\t"));
    assert_eq!(key_bytes("Shift+Tab").as_deref(), Some("\x1b[Z"));
    assert_eq!(key_bytes("Up").as_deref(), Some("\x1b[A"));
    assert_eq!(key_bytes("PageDown").as_deref(), Some("\x1b[6~"));
    assert_eq!(key_bytes("F1").as_deref(), Some("\x1bOP"));
    assert_eq!(key_bytes("F12").as_deref(), Some("\x1b[24~"));
    assert_eq!(key_bytes("Backspace").as_deref(), Some("\x7f"));
    assert_eq!(key_bytes("Space").as_deref(), Some(" "));
    // Alt keeps the key's case; Alt with a named key prefixes its sequence.
    assert_eq!(key_bytes("Alt+X").as_deref(), Some("\x1bX"));
    assert_eq!(key_bytes("Alt+Enter").as_deref(), Some("\x1b\r"));
}

#[test]
fn an_unknown_key_is_refused_never_typed() {
    for bad in ["Enterr", "Ctrl+", "Ctrl+Shift+C", "Hyper+A", "", "F13"] {
        assert!(key_bytes(bad).is_none(), "{bad:?}");
    }
    let err = key_list(&json!({ "keys": ["Enter", "Nope"] })).unwrap_err().to_string();
    assert!(err.contains("unknown key \"Nope\""), "{err}");
    assert_eq!(key_list(&json!({ "keys": "Ctrl+C" })).unwrap(), vec!["\u{3}".to_string()]);
}

#[test]
fn long_input_is_chunked_on_char_boundaries() {
    let s = "é".repeat(1000);
    let parts = chunks(&s, 400);
    assert_eq!(parts.len(), 3);
    assert!(parts.iter().all(|p| p.chars().count() <= 400));
    assert_eq!(parts.concat(), s);
    assert_eq!(chunks("", 400).len(), 0);
}

#[test]
fn output_reads_back_as_plain_text() {
    // Colour (CSI), a window title (OSC with BEL), a cwd report (OSC with ST),
    // cursor show/hide, CRLF.
    let raw = "\x1b[32mok\x1b[0m\r\n\x1b]0;C:\\Windows\x07\x1b]7;file:///c/x\x1b\\next\x1b[?25l line\r\n";
    assert_eq!(strip_ansi(raw), "ok\nnext line\n");
    // A progress bar redrawn with CR reads as its last state.
    assert_eq!(strip_ansi("10%\r50%\r100%\r\ndone"), "100%\ndone");
    // Backspace is applied; other control bytes go.
    assert_eq!(strip_ansi("abx\x08c\u{7}\n"), "abc\n");
    // A trailing prompt with no newline is kept.
    assert_eq!(strip_ansi("out\r\nC:\\work>"), "out\nC:\\work>");
    // ConPTY moving the cursor to the next row instead of writing CRLF.
    assert_eq!(strip_ansi("reserved.\x1b[4;1HC:\\work>"), "reserved.\nC:\\work>");
    // A cursor move on an empty line adds no blank line.
    assert_eq!(strip_ansi("\x1b[1;1Hfirst"), "first");
}

#[test]
fn the_exit_marker_is_in_the_shells_own_syntax() {
    assert_eq!(
        with_exit_marker("npm test", ShellFamily::Cmd, "ab12cd34"),
        "npm test & call echo __AMX_RC_ab12cd34_%^ERRORLEVEL%__"
    );
    assert_eq!(
        with_exit_marker("npm test", ShellFamily::Posix, "ab12cd34"),
        "npm test; echo \"__AMX_RC_ab12cd34_$?__\""
    );
    // fish has no $?: its status, braced so the name ends before the underscores.
    assert_eq!(
        with_exit_marker("npm test", ShellFamily::Fish, "ab12cd34"),
        "npm test; echo \"__AMX_RC_ab12cd34_\"$status\"__\""
    );
    // PowerShell: a native command's exit code, else the cmdlet's success.
    assert_eq!(
        with_exit_marker("npm test", ShellFamily::Pwsh, "n"),
        "npm test; echo \"__AMX_RC_n_$(if ($?) { 0 } elseif ($LASTEXITCODE) { $LASTEXITCODE } else { 1 })__\""
    );
    assert_eq!(clear_line(ShellFamily::Pwsh), "\x1b");
    assert_eq!(in_dir("x", "C:\\w", ShellFamily::Pwsh).unwrap(), "Set-Location -LiteralPath 'C:\\w'; x");
    // run's cwd is a cd in front of the command, in the shell's syntax.
    assert_eq!(in_dir("npm test", "D:\\w", ShellFamily::Cmd).unwrap(), "cd /d \"D:\\w\" && npm test");
    assert_eq!(in_dir("npm test", "/w", ShellFamily::Posix).unwrap(), "cd '/w' && npm test");
}

#[test]
fn a_cwd_is_taken_literally_except_for_home() {
    use ShellFamily::*;
    // Variables, globs, quotes and command syntax stay part of the path.
    assert_eq!(in_dir("x", "/w/$HOME/it's", Posix).unwrap(), "cd '/w/$HOME/it'\\''s' && x");
    assert_eq!(in_dir("x", "/w/a\\b's", Fish).unwrap(), "cd '/w/a\\\\b\\'s' && x");
    assert_eq!(in_dir("x", "C:\\w\\$env:X\\it's", Pwsh).unwrap(), "Set-Location -LiteralPath 'C:\\w\\$env:X\\it''s'; x");
    assert!(in_dir("x", "C:\\100%\\w", Cmd).is_err());
    // A leading ~ is still home.
    assert_eq!(in_dir("x", "~", Posix).unwrap(), "cd ~ && x");
    assert_eq!(in_dir("x", "~/my dir", Posix).unwrap(), "cd ~/'my dir' && x");
    assert_eq!(in_dir("x", "~/src", Pwsh).unwrap(), "Set-Location -LiteralPath (Join-Path $HOME 'src'); x");
    assert_eq!(in_dir("x", "~", Pwsh).unwrap(), "Set-Location -LiteralPath $HOME; x");
}

#[test]
fn output_without_an_echo_keeps_its_first_line() {
    // stty -echo: no echoed line, so nothing is cut.
    assert_eq!(exit_marker("first\nsecond\n__AMX_RC_e1_0__\n", "e1"), Some(("first\nsecond".to_string(), 0)));
    assert_eq!(exit_marker("__AMX_RC_e2_0__\n", "e2"), Some((String::new(), 0)));
    // An echo that wrapped over two lines is cut whole.
    let wrapped = "$ some very long command that the terminal wraps; echo \"__AMX_\nRC_e3_$?__\"\nout\n__AMX_RC_e3_0__\n";
    let (out, _) = exit_marker(wrapped, "e3").unwrap();
    assert!(out.ends_with("out"), "{out:?}");
}

#[test]
fn an_escape_cut_off_at_the_end_waits_for_the_next_read() {
    assert_eq!(incomplete_escape("ok\x1b["), 2);
    assert_eq!(incomplete_escape("ok\x1b[31"), 4);
    assert_eq!(incomplete_escape("ok\x1b"), 1);
    assert_eq!(incomplete_escape("ok\x1b]0;title"), 9);
    assert_eq!(incomplete_escape("ok\x1b[31m"), 0);
    assert_eq!(incomplete_escape("ok\x1b]0;t\x07 done"), 0);
    assert_eq!(incomplete_escape("plain"), 0);
    // One that never ends doesn't hold back what follows it for good.
    assert_eq!(incomplete_escape(&format!("\x1b]0;{}", "x".repeat(300))), 0);
    // run clears a half-typed line first: Esc in cmd, Ctrl+U in a Unix shell.
    assert_eq!(clear_line(ShellFamily::Cmd), "\x1b");
    assert_eq!(clear_line(ShellFamily::Posix), "\u{15}");
    assert_eq!(clear_line(ShellFamily::Fish), "\u{15}");
    assert!(at_prompt("~/x> ", ShellFamily::Fish));
}

#[test]
fn the_exit_marker_gives_the_commands_own_output_and_code() {
    // cmd: the echoed line, the output, the marker line, the next prompt.
    let cmd = "C:\\w>npm test & call echo __AMX_RC_n1_%^ERRORLEVEL%__\n1 passing\n2 failing\n__AMX_RC_n1_1__\n\nC:\\w>";
    assert_eq!(exit_marker(cmd, "n1"), Some(("1 passing\n2 failing".to_string(), 1)));
    // POSIX, a negative code, no output.
    let sh = "$ true; echo \"__AMX_RC_n2_$?__\"\n__AMX_RC_n2_-1__\n$ ";
    assert_eq!(exit_marker(sh, "n2"), Some((String::new(), -1)));
    // The echo alone (no digits) is not a result.
    assert_eq!(exit_marker("C:\\w>x & call echo __AMX_RC_n3_%^ERRORLEVEL%__\n", "n3"), None);
    assert_eq!(exit_marker("$ x; echo \"__AMX_RC_n4_$?__\"\nstill running", "n4"), None);
    // Output that doesn't end in a newline is kept: the marker follows it on its line.
    let printf = "$ printf x; echo \"__AMX_RC_n5_$?__\"\nx__AMX_RC_n5_0__\n$ ";
    assert_eq!(exit_marker(printf, "n5"), Some(("x".to_string(), 0)));
    // An earlier run's marker is not this run's result.
    assert_eq!(exit_marker("$ y; echo \"__AMX_RC_new_$?__\"\n__AMX_RC_old_0__\n", "new"), None);
}

#[test]
fn a_command_left_open_is_refused_not_run_into_the_marker() {
    use ShellFamily::*;
    assert_eq!(open_ending("npm start &", Posix), Some("&"));
    assert_eq!(open_ending("make && ", Fish), Some("&&"));
    assert_eq!(open_ending("cat x |", Pwsh), Some("|"));
    assert_eq!(open_ending("a ||", Cmd), Some("||"));
    assert_eq!(open_ending("echo one \\", Posix), Some("\\"));
    assert_eq!(open_ending("dir ^", Cmd), Some("^"));
    assert_eq!(open_ending("Get-Item `", Pwsh), Some("`"));
    // Escaped, the character is an argument; doubled, the escape is.
    assert_eq!(open_ending("echo \\&", Posix), None);
    assert_eq!(open_ending("echo ^|", Cmd), None);
    assert_eq!(open_ending("echo a\\\\", Posix), None);
    assert_eq!(open_ending("npm test", Posix), None);
}

#[test]
fn a_trailing_semicolon_is_dropped_before_the_markers_own() {
    use ShellFamily::*;
    assert_eq!(without_trailing_semicolon("echo hi;", Posix), "echo hi");
    assert_eq!(without_trailing_semicolon("echo hi ; ", Fish), "echo hi");
    assert_eq!(without_trailing_semicolon("Get-Date;", Pwsh), "Get-Date");
    // Escaped, it's an argument; cmd has no separator to drop.
    assert_eq!(without_trailing_semicolon("echo \\;", Posix), "echo \\;");
    assert_eq!(without_trailing_semicolon("echo hi;", Cmd), "echo hi;");
    assert_eq!(without_trailing_semicolon("npm test", Posix), "npm test");
}

#[test]
fn the_echo_of_every_typed_line_is_skipped() {
    let text = "first\nsecond READY\nREADY\n";
    assert_eq!(after_lines(text, 0), text);
    assert_eq!(after_lines(text, 2), "READY\n");
    assert_eq!(after_lines(text, 5), "");
    assert_eq!(after_first_line(text), "second READY\nREADY\n");
}

#[test]
fn a_trailing_comment_is_dropped_so_it_cant_swallow_the_marker() {
    assert_eq!(without_trailing_comment("echo ok # explanation", ShellFamily::Posix), "echo ok");
    assert_eq!(without_trailing_comment("echo ok #", ShellFamily::Fish), "echo ok");
    // A # inside quotes, after an escape, or inside a word isn't a comment.
    assert_eq!(without_trailing_comment("echo '# not' \"# not\"", ShellFamily::Posix), "echo '# not' \"# not\"");
    assert_eq!(without_trailing_comment("echo \\# a#b", ShellFamily::Posix), "echo \\# a#b");
    assert_eq!(without_trailing_comment("git log --format=%H#x", ShellFamily::Posix), "git log --format=%H#x");
    // PowerShell escapes with a backtick; cmd has no # comments.
    assert_eq!(without_trailing_comment("echo `# x # y", ShellFamily::Pwsh), "echo `# x");
    assert_eq!(without_trailing_comment("echo a # b", ShellFamily::Cmd), "echo a # b");
}

#[test]
fn a_prompt_counts_for_any_shell_when_the_family_isnt_known() {
    assert!(at_any_prompt("C:\\w>", None));
    assert!(at_any_prompt("user@h:~$ ", None));
    assert!(!at_any_prompt("Building...", None));
    // A known family narrows it to that shell's prompt.
    assert!(!at_any_prompt("user@h:~$ ", Some(ShellFamily::Cmd)));
}

#[test]
fn a_remote_shell_is_told_apart_by_what_it_expands() {
    let line = probe_line("p1");
    assert_eq!(line, "echo __AMX_FAM_p1_%COMSPEC%_$FISH_VERSION.$PSVersionTable.end");
    // The echo of the probe line comes first and is skipped.
    let echo = format!("C:\\>{line}\n");
    assert_eq!(classify_probe(&format!("{echo}__AMX_FAM_p1_C:\\Windows\\system32\\cmd.exe_$FISH_VERSION.$PSVersionTable.end\n"), "p1"), Some(ShellFamily::Cmd));
    assert_eq!(classify_probe(&format!("{echo}__AMX_FAM_p1_%COMSPEC%_.System.Management.Automation.PSVersionHashTable.end\n"), "p1"), Some(ShellFamily::Pwsh));
    assert_eq!(classify_probe(&format!("{echo}__AMX_FAM_p1_%COMSPEC%_3.7.1..end\n"), "p1"), Some(ShellFamily::Fish));
    assert_eq!(classify_probe(&format!("{echo}__AMX_FAM_p1_%COMSPEC%_..end\n"), "p1"), Some(ShellFamily::Posix));
    // Only the echo so far: no answer yet.
    assert_eq!(classify_probe(&echo, "p1"), None);
}

#[test]
fn a_prompt_is_recognised_per_shell() {
    assert!(at_prompt("out\nC:\\Users\\a>", ShellFamily::Cmd));
    assert!(at_prompt("out\nC:\\Users\\a>\n\n", ShellFamily::Cmd));
    assert!(at_prompt("PS C:\\Users\\a>", ShellFamily::Cmd));
    assert!(!at_prompt("Building...", ShellFamily::Cmd));
    assert!(at_prompt("user@host:~/x$ ", ShellFamily::Posix));
    assert!(at_prompt("# ", ShellFamily::Posix));
    assert!(at_prompt("~/x ❯", ShellFamily::Posix));
    assert!(at_prompt("out\n➜  agentmux", ShellFamily::Posix));
    assert!(at_prompt("➜  agentmux git:(main)", ShellFamily::Posix));
    assert!(at_prompt("➜  ~ ", ShellFamily::Posix));
    assert!(at_prompt("➜  agentmux git:(main) ✗", ShellFamily::Posix));
    // A command typed at that prompt and still running is not a prompt.
    assert!(!at_prompt("➜  agentmux sleep 10", ShellFamily::Posix));
    assert!(!at_prompt("➜  agentmux ./build.sh", ShellFamily::Posix));
    assert!(!at_prompt("➜  agentmux git:(main) make", ShellFamily::Posix));
    assert!(!at_prompt("➜ ", ShellFamily::Posix));
    assert!(!at_prompt("Compiling crate", ShellFamily::Posix));
    assert!(!at_prompt("", ShellFamily::Posix));
}

#[test]
fn a_wait_is_clamped_only_for_a_client_with_a_short_tool_call_limit() {
    // DeepSeek Harness gives a tool call 60 s; leave room for setup and the
    // answer, so the wait itself stops at 40 s rather than being killed.
    let dsh = wait_timeout(&json!({ "timeout_ms": 60_000 }), "dsh-mcp-client");
    assert_eq!((dsh.requested_ms, dsh.effective_ms, dsh.client_limit_ms), (60_000, 40_000, Some(60_000)));
    assert!(dsh.was_clamped());
    let mut out = json!({});
    add_timeout_clamp(&mut out, &dsh);
    assert_eq!(out["requested_timeout_ms"], 60_000);
    assert_eq!(out["timeout_ms"], 40_000);
    assert_eq!(out["clamped"], true);
    let note = out["note"].as_str().unwrap();
    assert!(note.contains("stops a tool call after 60 s"), "{note}");
    assert!(note.contains("clamped from 60 s to 40 s"), "{note}");
    assert!(note.contains("Call again to keep waiting"), "{note}");
    // An existing timeout note is kept, with the clamp appended.
    let mut out = json!({ "note": "still running" });
    add_timeout_clamp(&mut out, &dsh);
    assert!(out["note"].as_str().unwrap().starts_with("still running "), "{out}");
    // Another client keeps the full wait, with no clamp in the answer.
    for client in ["claude-code", "", "some-other-client"] {
        let wait = wait_timeout(&json!({ "timeout_ms": 600_000 }), client);
        assert_eq!((wait.requested_ms, wait.effective_ms), (600_000, 600_000), "{client}");
        let mut out = json!({});
        add_timeout_clamp(&mut out, &wait);
        assert_eq!(out, json!({}), "{client}: {out}");
    }
    // Defaults are unchanged: wait 30 s, run 120 s, then the hard maximum.
    assert_eq!(wait_timeout(&json!({}), "dsh-mcp-client").effective_ms, 30_000);
    assert_eq!(wait_timeout_or(&json!({}), "dsh-mcp-client", 120_000).effective_ms, 40_000);
    let short = wait_timeout(&json!({ "timeout_ms": 10_000 }), "dsh-mcp-client");
    assert_eq!(short.effective_ms, 10_000);
    assert_eq!(wait_timeout(&json!({ "timeout_ms": 9_999_999 }), "").effective_ms, MAX_TIMEOUT_MS);
    // A known client's budget covers the whole call, setup included, even
    // when the requested wait is already under the cap. For every other
    // client the budget starts when polling starts, as it always did, so
    // setup never eats into the requested wait.
    let call_started = Instant::now();
    let polling_started = call_started + Duration::from_secs(3);
    assert_eq!(dsh.budget_started(call_started, polling_started), call_started);
    assert_eq!(short.budget_started(call_started, polling_started), call_started);
    let other = wait_timeout(&json!({ "timeout_ms": 60_000 }), "claude-code");
    assert_eq!(other.budget_started(call_started, polling_started), polling_started);
}

#[tokio::test]
async fn a_wait_past_a_short_client_limit_returns_a_clamped_result_not_an_error() {
    use super::super::test_stub::{stub_srv, Fixture};
    // A terminal with no output: the pattern never matches, so the wait must
    // end at its budget rather than being killed by the caller.
    let srv = stub_srv("200 OK", json!({ "content": "", "truncated": false, "end": 0 }));
    let fx = Fixture::new(&srv);
    let wait = WaitTimeout { requested_ms: 60_000, effective_ms: 20, client_limit_ms: Some(60_000) };
    let out = wait_on_with_timeout(
        &json!({ "until": "pattern", "pattern": "READY" }),
        &fx.cx(),
        "sh-1",
        0,
        0,
        Instant::now(),
        wait,
    )
    .await
    .expect("a clamped wait is an ordinary result, not an error");
    assert_eq!(out["how"], "timeout");
    assert_eq!(out["requested_timeout_ms"], 60_000);
    assert_eq!(out["timeout_ms"], 20);
    assert_eq!(out["clamped"], true);
    let note = out["note"].as_str().unwrap();
    assert!(note.contains("clamped from 60 s"), "{note}");
    assert!(note.contains("Call again to keep waiting"), "{note}");
}

#[test]
fn a_wait_needs_a_known_condition() {
    assert!(parse_until(&json!({ "until": "pattern", "pattern": "ready on (\\d+)" })).is_ok());
    assert!(parse_until(&json!({ "until": "pattern", "pattern": "a.b", "fixed": true })).is_ok());
    let missing = parse_until(&json!({ "until": "pattern" })).unwrap_err().to_string();
    assert!(missing.contains("needs pattern"), "{missing}");
    let bad = parse_until(&json!({ "until": "pattern", "pattern": "(" })).unwrap_err().to_string();
    assert!(bad.starts_with("pattern:"), "{bad}");
    assert!(parse_until(&json!({ "until": "soon" })).is_err());
    assert!(parse_until(&json!({})).is_err());
    // fixed: true matches the text literally.
    if let Ok(Until::Pattern(re)) = parse_until(&json!({ "until": "pattern", "pattern": "a.b", "fixed": true })) {
        assert!(re.is_match("xa.by") && !re.is_match("axb"));
    } else {
        panic!("fixed pattern");
    }
}

#[test]
fn the_echo_of_a_typed_line_is_skipped() {
    assert_eq!(after_first_line("C:\\w>npm run dev\nready on 3000\n"), "ready on 3000\n");
    assert_eq!(after_first_line("only the echo"), "");
}

#[test]
fn every_action_is_in_the_schema() {
    let schema: Value = serde_json::from_str(crate::tool_schemas::TERMINAL_TOOL).unwrap();
    let listed: Vec<&str> = schema["inputSchema"]["properties"]["action"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    let mut want = ACTIONS.to_vec();
    want.sort();
    let mut got = listed.clone();
    got.sort();
    assert_eq!(got, want);
}

#[tokio::test]
async fn an_unknown_action_lists_the_actions() {
    let client = reqwest::Client::new();
    let loops = crate::LoopRegistry::default();
    let counter = std::sync::atomic::AtomicU64::new(0);
    let cx = ToolCtx { local_url: "", auth_key: "", block_id: "", client: &client, loops: &loops, loop_counter: &counter };
    let err = call_terminal(&json!({ "action": "launch" }), &cx).await.unwrap_err().to_string();
    assert!(err.contains("unknown action \"launch\"") && err.contains("open, type, read"), "{err}");
    let err = call_terminal(&json!({}), &cx).await.unwrap_err().to_string();
    assert!(err.starts_with("missing required parameter: action"), "{err}");
}

#[tokio::test]
async fn a_malformed_capture_is_refused_before_anything_runs() {
    let client = reqwest::Client::new();
    let loops = crate::LoopRegistry::default();
    let counter = std::sync::atomic::AtomicU64::new(0);
    // No srv here: a run that got as far as the terminal or a job would fail differently.
    let cx = ToolCtx { local_url: "", auth_key: "", block_id: "", client: &client, loops: &loops, loop_counter: &counter };
    let one_rule = json!({ "as": { "kind": "api-key", "label": "GitHub token" }, "from": { "stdout": "all" } });
    for capture in [one_rule, json!([]), json!("all"), json!([1])] {
        let err = call_terminal(&json!({ "action": "run", "command": "gh auth token", "capture": capture }), &cx).await.unwrap_err().to_string();
        assert!(err.starts_with("capture is a list of rules") && err.contains("did not run"), "{capture}: {err}");
    }
}

#[tokio::test]
async fn a_run_with_arguments_that_cannot_work_is_refused_before_anything_runs() {
    let client = reqwest::Client::new();
    let loops = crate::LoopRegistry::default();
    let counter = std::sync::atomic::AtomicU64::new(0);
    let cx = ToolCtx { local_url: "", auth_key: "", block_id: "", client: &client, loops: &loops, loop_counter: &counter };
    let run = |extra: Value| {
        let mut args = json!({ "action": "run", "command": "echo hi" });
        args.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        args
    };
    let err = call_terminal(&json!({ "action": "run" }), &cx).await.unwrap_err().to_string();
    assert_eq!(err, "run needs command");
    let err = call_terminal(&json!({ "action": "run", "command": "  " }), &cx).await.unwrap_err().to_string();
    assert_eq!(err, "run needs command");
    for key in ["secrets", "secret_files"] {
        for bad in [json!("A=b"), json!(["A"]), json!({ "A": 3 })] {
            let err = call_terminal(&run(json!({ key: bad })), &cx).await.unwrap_err().to_string();
            assert!(err.starts_with(&format!("{key} must be an object of environment variable names to Vault entry ids")), "{key} {bad}: {err}");
        }
    }
    for bad in [json!(3), json!(["x"]), json!({ "a": 1 })] {
        let err = call_terminal(&run(json!({ "stdin_secret": bad })), &cx).await.unwrap_err().to_string();
        assert_eq!(err, "stdin_secret is one Vault entry id, e.g. \"api-key-registry\"", "{bad}");
    }
    // One command line: a script goes in a file (when it holds secrets) or through type.
    let err = call_terminal(&run(json!({ "command": "a\nb" })), &cx).await.unwrap_err().to_string();
    assert_eq!(err, "run takes one command line; join steps with && (or use type for a script)");
    let err = call_terminal(&run(json!({ "command": "a\nb", "secrets": { "A": "api-key-a" } })), &cx).await.unwrap_err().to_string();
    assert_eq!(err, "run takes one command line; join steps with && (or put them in a script file)");
}

#[tokio::test]
async fn a_background_run_starts_a_job_and_says_how_to_wait_for_it() {
    use super::super::test_stub::{stub_srv, Fixture};
    let srv = stub_srv("200 OK", json!({ "shell_id": "sh-bg-1" }));
    let fx = Fixture::new(&srv);
    let said: Value = serde_json::from_str(
        &call_terminal(
            &json!({ "action": "run", "command": " make ", "background": true, "connection": "me@box", "cwd": "/w" }),
            &fx.cx(),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!((said["terminal"].as_str(), said["kind"].as_str()), (Some("sh-bg-1"), Some("background")));
    assert_eq!(said["shell"].as_str(), Some("the remote host's login shell"), "{said}");
    assert!(said["note"].as_str().unwrap().starts_with("Runs as a background job; its output streams into a shell row in this conversation. wait with until \"exit\""), "{said}");
    let seen = srv.seen.lock().unwrap().clone();
    assert_eq!(seen.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(), ["/api/v1/shell/create"]);
    assert_eq!((seen[0].1["cmd"].as_str(), seen[0].1["connection"].as_str(), seen[0].1["cwd"].as_str()), (Some("make"), Some("me@box"), Some("/w")));
    // The job is remembered as a background one on that connection, and is not a capture job.
    let known = known("sh-bg-1");
    assert_eq!((known.kind, known.connection.as_deref()), (Kind::Background, Some("me@box")));
    assert!(!CAPTURES.lock().unwrap().contains("sh-bg-1"));
}

#[tokio::test]
async fn a_background_run_with_capture_rules_is_remembered_as_a_capture_job() {
    use super::super::test_stub::{stub_srv, Fixture};
    let srv = stub_srv("200 OK", json!({ "shell_id": "sh-bg-2" }));
    let fx = Fixture::new(&srv);
    let capture = json!([{ "as": { "kind": "api-key", "label": "GitHub token" }, "from": { "stdout": "all" } }]);
    call_terminal(&json!({ "action": "run", "command": "gh auth token", "background": true, "capture": capture }), &fx.cx()).await.unwrap();
    assert!(CAPTURES.lock().unwrap().contains("sh-bg-2"));
    // The capture rules go on to srv with the job.
    assert_eq!(srv.seen.lock().unwrap()[0].1["capture"], capture);
}

#[test]
fn a_job_shell_is_named_for_where_it_runs() {
    // Local: cmd.exe on Windows, sh elsewhere (the pipe job's shell, not the PTY's).
    assert_eq!(job_shell_label(None), if cfg!(windows) { "cmd.exe" } else { "sh" });
    assert_eq!(job_shell_label(Some("local")), if cfg!(windows) { "cmd.exe" } else { "sh" });
    // WSL: the distro's sh. SSH: the remote login shell, whatever it is.
    assert_eq!((job_shell(Some("wsl://Ubuntu")), job_shell_label(Some("wsl://Ubuntu"))), (JobShell::Posix, "sh in the distro"));
    assert_eq!((job_shell(Some("me@box")), job_shell_label(Some("me@box"))), (JobShell::Remote, "the remote host's login shell"));
}

#[test]
fn only_the_forms_a_shell_does_not_expand_are_flagged() {
    let names = vec!["API_KEY".to_string(), "TOKEN".to_string()];
    // cmd.exe expands %NAME% only: $NAME, ${NAME} and $env:NAME go in literally.
    assert_eq!(
        unexpanded_forms("deploy %API_KEY% $TOKEN ${TOKEN} $env:API_KEY", &names, JobShell::Cmd),
        ["$TOKEN".to_string(), "$env:API_KEY".to_string(), "${TOKEN}".to_string()]
    );
    // sh expands $NAME and ${NAME}: $env:NAME (PowerShell) and %NAME% (cmd.exe) do not reach the command.
    assert_eq!(
        unexpanded_forms("deploy $API_KEY %TOKEN% $env:TOKEN", &names, JobShell::Posix),
        ["$env:TOKEN".to_string(), "%TOKEN%".to_string()]
    );
    // A form a child shell the command starts would expand is not flagged:
    // PowerShell reads $env:NAME (quoting permitting, below), bash reads $NAME under cmd.exe.
    assert!(unexpanded_forms("pwsh -Command \"deploy $env:API_KEY\"", &names, JobShell::Cmd).is_empty());
    // Under a POSIX outer shell, double-quoted $env: is expanded by sh itself ($env
    // goes empty, PowerShell sees `:API_KEY`), so it is flagged; single-quoted it
    // reaches PowerShell intact and is exempt.
    assert_eq!(
        unexpanded_forms("pwsh -Command \"deploy $env:API_KEY\"", &names, JobShell::Posix),
        ["$env:API_KEY".to_string()]
    );
    // A backslash-escaped dollar survives the POSIX outer shell, including
    // inside double quotes, so PowerShell receives the expression intact.
    assert!(unexpanded_forms("pwsh -Command \"deploy \\$env:API_KEY\"", &names, JobShell::Posix).is_empty());
    assert_eq!(
        unexpanded_forms("pwsh -Command \"deploy \\\\$env:API_KEY\"", &names, JobShell::Posix),
        ["$env:API_KEY".to_string()]
    );
    assert!(unexpanded_forms("pwsh -Command 'deploy $env:API_KEY'", &names, JobShell::Posix).is_empty());
    // Single quotes inside a double-quoted argument are literal there, not quoting:
    // sh still expands $env inside the double quotes, so the reference is flagged.
    assert_eq!(
        unexpanded_forms("pwsh -Command \"Write-Host '$env:API_KEY'\"", &names, JobShell::Posix),
        ["$env:API_KEY".to_string()]
    );
    // A real single-quoted span after a double-quoted one is still a span.
    assert!(unexpanded_forms("pwsh -Command \"x\" 'deploy $env:API_KEY'", &names, JobShell::Posix).is_empty());
    assert_eq!(
        unexpanded_forms("pwsh -Command deploy $env:API_KEY", &names, JobShell::Posix),
        ["$env:API_KEY".to_string()]
    );
    // One protected and one unprotected occurrence: still flagged.
    assert_eq!(
        unexpanded_forms("pwsh -Command 'deploy $env:API_KEY' \"$env:API_KEY\"", &names, JobShell::Posix),
        ["$env:API_KEY".to_string()]
    );
    assert!(unexpanded_forms("bash -c \"deploy $API_KEY\"", &names, JobShell::Cmd).is_empty());
    assert!(unexpanded_forms("cmd /c \"deploy %API_KEY%\"", &names, JobShell::Posix).is_empty());
    // Only a shell in command position counts: a shell name as an argument or path starts nothing.
    assert_eq!(
        unexpanded_forms("deploy ./cmd/config.json %API_KEY%", &names, JobShell::Posix),
        ["%API_KEY%".to_string()]
    );
    assert_eq!(
        unexpanded_forms("echo bash $API_KEY", &names, JobShell::Cmd),
        ["$API_KEY".to_string()]
    );
    assert!(unexpanded_forms("make && pwsh -Command \"deploy $env:API_KEY\"", &names, JobShell::Cmd).is_empty());
    // A child shell exempts only its own step: placeholders in other steps run
    // under the outer shell, which never hands them to that child.
    assert_eq!(
        unexpanded_forms("bash -c \"echo ready\" && deploy $API_KEY", &names, JobShell::Cmd),
        ["$API_KEY".to_string()]
    );
    assert_eq!(
        unexpanded_forms("deploy $API_KEY && bash -c \"echo $API_KEY\"", &names, JobShell::Cmd),
        ["$API_KEY".to_string()]
    );
    assert!(unexpanded_forms("deploy stamped && bash -c \"echo $API_KEY\"", &names, JobShell::Cmd).is_empty());
    // A separator inside the child shell's own quoted script does not end its step.
    assert!(unexpanded_forms("bash -c \"cd app && deploy $API_KEY\"", &names, JobShell::Cmd).is_empty());
    assert!(unexpanded_forms("pwsh -Command \"Get-Date; Write-Host $env:API_KEY\"", &names, JobShell::Cmd).is_empty());
    assert!(unexpanded_forms("pwsh -Command 'cd app; deploy $env:API_KEY'", &names, JobShell::Posix).is_empty());
    // The scan follows the outer shell's quoting: under cmd.exe an apostrophe is
    // ordinary text, so the && after it still separates steps and the bash step
    // keeps its exemption; a placeholder in the echo step stays flagged.
    assert!(unexpanded_forms("echo don't && bash -c \"deploy $API_KEY\"", &names, JobShell::Cmd).is_empty());
    assert_eq!(
        unexpanded_forms("echo don't && deploy $API_KEY", &names, JobShell::Cmd),
        ["$API_KEY".to_string()]
    );
    // An unbalanced quote makes the rest of the line one step under that quote:
    // flagged where the outer shell expands it, exempt where the child still gets it.
    assert_eq!(
        unexpanded_forms("pwsh -Command \"deploy $env:API_KEY", &names, JobShell::Posix),
        ["$env:API_KEY".to_string()]
    );
    assert!(unexpanded_forms("bash -c \"deploy $API_KEY", &names, JobShell::Cmd).is_empty());
    // ...but the child only rescues its own forms: pwsh does not read a bare $NAME from the environment.
    assert_eq!(
        unexpanded_forms("pwsh -Command \"deploy $API_KEY\"", &names, JobShell::Cmd),
        ["$API_KEY".to_string()]
    );
    // A longer name sharing the secret's prefix is a different variable, not a placeholder for it.
    assert!(unexpanded_forms("deploy $API_KEY_2 $env:API_KEY_2", &names, JobShell::Cmd).is_empty());
    assert_eq!(
        unexpanded_forms("deploy $API_KEY_2 $API_KEY", &names, JobShell::Cmd),
        ["$API_KEY".to_string()]
    );
    // A form starting right after another $ is no placeholder: the second $ starts no reference, so the name after it is literal.
    assert!(unexpanded_forms("echo $$API_KEY $${TOKEN}", &names, JobShell::Cmd).is_empty());
    assert_eq!(
        unexpanded_forms("echo $$API_KEY $API_KEY", &names, JobShell::Cmd),
        ["$API_KEY".to_string()]
    );
    // Parity decides which dollar of a run a pair consumes: in $$$NAME the first $$ is the pair and the
    // third $ starts the reference; in $$$$NAME the form's $ is the second half of the second pair.
    assert_eq!(unexpanded_forms("echo $$$API_KEY", &names, JobShell::Cmd), ["$API_KEY".to_string()]);
    assert_eq!(unexpanded_forms("echo $$$env:API_KEY", &names, JobShell::Cmd), ["$env:API_KEY".to_string()]);
    assert!(unexpanded_forms("echo $$$$API_KEY", &names, JobShell::Cmd).is_empty());
    // An escaped first dollar pairs with nothing, so the form at the second dollar is a reference.
    assert_eq!(unexpanded_forms("echo \\$$API_KEY", &names, JobShell::Cmd), ["$API_KEY".to_string()]);
    // The right form for the shell, and names nobody was given, are not flagged.
    assert!(unexpanded_forms("deploy $API_KEY ${TOKEN}", &names, JobShell::Posix).is_empty());
    assert!(unexpanded_forms("deploy %API_KEY%", &names, JobShell::Cmd).is_empty());
    assert!(unexpanded_forms("deploy $OTHER %OTHER%", &names, JobShell::Cmd).is_empty());
}

#[test]
fn a_secrets_note_names_the_shell_the_variables_and_the_unexpanded_forms() {
    // srv refuses Vault values over WSL and SSH, so over those connections only a
    // capture-only run gets a note: it names the shell, with no variable list.
    let capture = json!([{ "as": { "kind": "api-key", "label": "made-up token" }, "from": { "stdout": "all" } }]);
    let args = json!({ "capture": capture, "connection": "me@box" });
    let note = secrets_note(&args, "deploy %API_KEY%");
    assert_eq!(note, "Ran in the remote host's login shell.", "{note}");
    let args = json!({ "capture": capture, "connection": "wsl://Ubuntu" });
    let note = secrets_note(&args, "deploy $env:API_KEY");
    assert_eq!(note, "Ran in sh in the distro.", "{note}");
    // Locally, the note lists the variables and this shell's syntax for reading them,
    // and warns on a form it does not expand. Which local shell depends on this machine.
    let args = json!({ "secrets": { "API_KEY": "api-key-made-up" } });
    if cfg!(windows) {
        let note = secrets_note(&args, "deploy $env:API_KEY");
        assert!(note.contains("Ran in cmd.exe."), "{note}");
        assert!(note.contains("environment variables (API_KEY)"), "{note}");
        assert!(note.contains("%NAME% (e.g. %API_KEY%)"), "{note}");
        assert!(note.contains("Warning: $env:API_KEY in the command"), "{note}");
        assert!(note.contains("use %NAME%"), "{note}");
    } else {
        let note = secrets_note(&args, "deploy %API_KEY%");
        assert!(note.contains("Ran in sh."), "{note}");
        assert!(note.contains("environment variables (API_KEY)"), "{note}");
        assert!(note.contains("$NAME (e.g. $API_KEY)"), "{note}");
        assert!(note.contains("Warning: %API_KEY% in the command"), "{note}");
        assert!(note.contains("use $NAME"), "{note}");
    }
    // No value (here only the made-up entry id the agent named) ever reaches the note as a value.
    let note = secrets_note(&args, "deploy");
    assert!(!note.contains("made-up-value"), "{note}");
    // secret_files variables hold paths, not values, and are named as such.
    if cfg!(windows) {
        let args = json!({ "secret_files": { "KEY_FILE": "api-key-made-up" } });
        let note = secrets_note(&args, "deploy --key %KEY_FILE%");
        assert!(note.contains("secret_files put the path to the file holding each value in environment variable(s) (KEY_FILE)"), "{note}");
        assert!(!note.contains("The secrets are environment variables"), "{note}");
        assert!(!note.contains("Warning:"), "{note}");
        // Both kinds together: values as variables, files as paths, one warning scan over both names.
        let args = json!({ "secrets": { "API_KEY": "api-key-made-up" }, "secret_files": { "KEY_FILE": "api-key-made-up" } });
        let note = secrets_note(&args, "deploy $KEY_FILE");
        assert!(note.contains("The secrets are environment variables (API_KEY)"), "{note}");
        assert!(note.contains("environment variable(s) (KEY_FILE)"), "{note}");
        assert!(note.contains("Warning: $KEY_FILE in the command"), "{note}");
    }
}

#[tokio::test]
async fn a_run_with_secrets_says_which_shell_ran_it() {
    use super::super::test_stub::{stub_srv, Fixture};
    // One body serves both calls: the create answer's shell_id and the output poll's ended job.
    let srv = stub_srv("200 OK", json!({ "shell_id": "sh-sec-1", "running": false, "exit_code": 7, "output": "deployed\n", "truncated": false }));
    let fx = Fixture::new(&srv);
    let said: Value = serde_json::from_str(
        &call_terminal(
            &json!({ "action": "run", "command": "deploy --token $API_KEY", "secrets": { "API_KEY": "api-key-made-up" } }),
            &fx.cx(),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    let label = if cfg!(windows) { "cmd.exe" } else { "sh" };
    assert_eq!(said["shell"].as_str(), Some(label), "{said}");
    assert_eq!(said["exit_code"].as_i64(), Some(7), "{said}");
    let note = said["note"].as_str().unwrap();
    assert!(note.contains(&format!("Ran in {label}.")), "{note}");
    assert!(note.contains("environment variables (API_KEY)"), "{note}");
    if cfg!(windows) {
        // cmd.exe does not expand $API_KEY: the answer says so.
        assert!(note.contains("Warning: $API_KEY in the command"), "{note}");
        assert!(note.contains("use %NAME%"), "{note}");
    } else {
        assert!(!note.contains("Warning:"), "{note}");
    }
    // The names went to srv; no value was ever in this process to print.
    let seen = srv.seen.lock().unwrap().clone();
    assert_eq!(seen[0].0, "/api/v1/shell/create");
    assert_eq!(seen[0].1["secrets"], json!({ "API_KEY": "api-key-made-up" }));
    assert!(!said.to_string().contains("made-up-value"), "{said}");
}

#[tokio::test]
async fn a_background_capture_run_over_ssh_names_the_remote_shell() {
    use super::super::test_stub::{stub_srv, Fixture};
    // srv refuses Vault values over SSH, so over SSH only a capture-only run names
    // a shell: the remote login shell, with no variables to list.
    let srv = stub_srv("200 OK", json!({ "shell_id": "sh-sec-2" }));
    let fx = Fixture::new(&srv);
    let capture = json!([{ "as": { "kind": "api-key", "label": "made-up token" }, "from": { "stdout": "all" } }]);
    let said: Value = serde_json::from_str(
        &call_terminal(
            &json!({
                "action": "run", "command": "deploy",
                "background": true, "connection": "me@box", "capture": capture,
            }),
            &fx.cx(),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(said["shell"].as_str(), Some("the remote host's login shell"), "{said}");
    let note = said["note"].as_str().unwrap();
    assert!(note.contains("Ran in the remote host's login shell."), "{note}");
    assert!(!note.contains("environment variables"), "{note}");
    assert!(srv.seen.lock().unwrap()[0].1.get("secrets").is_none_or(|s| s.is_null()), "{said}");
}

#[tokio::test]
async fn a_background_job_from_an_earlier_turn_is_still_a_background_job() {
    use super::super::test_stub::{stub_srv_by_path, Fixture};
    // The job runs; this process never saw its id. The PTY side knows nothing of it.
    let srv = stub_srv_by_path(&[
        ("/api/v1/shell/status", json!({ "running": true, "line_count": 3 })),
        ("/api/v1/ptyshell/status", json!({ "running": false })),
        ("/api/v1/shell/stop", json!({ "stopped": true })),
    ]);
    let fx = Fixture::new(&srv);
    let waited: Value = serde_json::from_str(
        &call_terminal(&json!({ "action": "wait", "terminal": "sh-earlier-turn", "until": "exit", "timeout_ms": 1500 }), &fx.cx())
            .await
            .unwrap(),
    )
    .unwrap();
    assert_ne!(waited["how"].as_str(), Some("exited"), "{waited}");
    assert_eq!(known("sh-earlier-turn").kind, Kind::Background);
    let _ = call_terminal(&json!({ "action": "close", "terminal": "sh-earlier-turn" }), &fx.cx()).await;
    let seen: Vec<String> = srv.seen.lock().unwrap().iter().map(|(p, _)| p.clone()).collect();
    assert!(seen.iter().any(|p| p == "/api/v1/shell/stop"), "{seen:?}");
    assert!(!seen.iter().any(|p| p.starts_with("/api/v1/ptyshell/")), "{seen:?}");
}
