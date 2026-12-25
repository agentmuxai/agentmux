// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The real binary's shells have no credential prompt (wish#84): a command under
//! `agentmux-bashwrap` sees the five values `common::credential_prompt` names, even when the
//! wrapper was started with a host's own askpass in its environment (Git for Windows' GUI
//! `git-askpass.exe`, the one that put a password box on a person's screen).
//!
//! The wrapper is started as Claude Code's shell prefix — `agentmux-bashwrap <program>`, one
//! argument — so this exercises the wrapper's own environment (the values it sets on itself before
//! any shell starts) without a PTY, on every platform. No test harness: the "program" is this
//! binary, printing what it sees, and the harness would print its own lines on stdout in that role.
//! It speaks just enough of cargo-nextest's custom-harness protocol for CI to list and run it
//! (https://nexte.st/docs/design/custom-test-harnesses/).

// This binary must hold this checkout's code (`agentmux_common::checkout`).
agentmux_common::checkout_guard!();

mod own_files;

use std::process::Command;

/// Set on the child (this binary, run as the wrapper's program) so it prints instead of testing.
const CHILD_ENV: &str = "BASHWRAP_TEST_PRINT_CREDENTIAL_ENV";
const TEST_NAME: &str = "an_agents_shell_gets_no_credential_prompt";

/// The five values, as the child prints them: `0|false|false|never|never`.
const WANTED: &str = "0|false|false|never|never";

fn main() {
    if std::env::var_os(CHILD_ENV).is_some() {
        let get = |k: &str| std::env::var(k).unwrap_or_default();
        println!(
            "{}|{}|{}|{}|{}",
            get("GIT_TERMINAL_PROMPT"),
            get("GIT_ASKPASS"),
            get("SSH_ASKPASS"),
            get("SSH_ASKPASS_REQUIRE"),
            get("GCM_INTERACTIVE")
        );
        std::process::exit(0);
    }

    // `--list --format terse` names the test (and no ignored ones); a run may name it, as a filter.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--list") {
        if !args.iter().any(|a| a == "--ignored") {
            println!("{TEST_NAME}: test");
        }
        return;
    }
    if args.iter().any(|a| a == "--ignored") {
        return;
    }
    if let Some(filter) = args.iter().find(|a| !a.starts_with('-')) {
        let exact = args.iter().any(|a| a == "--exact");
        if (exact && filter != TEST_NAME) || !TEST_NAME.contains(filter.as_str()) {
            return;
        }
    }

    let me = std::env::current_exe().unwrap();
    let me = me.to_str().unwrap();
    if me.contains(char::is_whitespace) {
        // The CLI joins a server's command line unquoted; a path with a space is a command line,
        // not a program, and bash would split it.
        println!("skipped: the test binary's path has a space in it ({me})");
        return;
    }

    let bin = env!("CARGO_BIN_EXE_agentmux-bashwrap");
    let out = Command::new(bin)
        .arg(me)
        .env("CLAUDE_CODE_SHELL_PREFIX", bin)
        .env(CHILD_ENV, "1")
        .envs(own_files::vars())
        // The environment a host hands a shell: Git for Windows points SSH_ASKPASS at its GUI
        // askpass, and an older tool may have been given the terminal prompt and the GCM UI.
        .env("SSH_ASKPASS", "C:/Program Files/Git/mingw64/bin/git-askpass.exe")
        .env("GIT_ASKPASS", "C:/Program Files/Git/mingw64/bin/git-askpass.exe")
        .env("SSH_ASKPASS_REQUIRE", "force")
        .env("GIT_TERMINAL_PROMPT", "1")
        .env("GCM_INTERACTIVE", "always")
        .output()
        .expect("start the real agentmux-bashwrap binary");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "the program did not run: {stdout:?} {}", String::from_utf8_lossy(&out.stderr));
    assert!(stdout.contains(WANTED), "the shell did not get the no-prompt values: {stdout:?}");
    assert!(!stdout.contains("git-askpass.exe"), "the host's askpass survived: {stdout:?}");
    own_files::assert_used();
    println!("ok: {TEST_NAME}");
}
