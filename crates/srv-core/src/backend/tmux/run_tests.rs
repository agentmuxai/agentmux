// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `run`: the argument check, the result's helpers, and the timeout and cap on a real process.

use std::path::PathBuf;
use std::time::Duration;

use super::run::{arguments_are_passed, execute, Output, RunError, MAX_OUTPUT};
use super::transport::Launch;

#[test]
fn no_argument_may_hold_a_nul() {
    assert!(arguments_are_passed(&[
        "list-sessions",
        "-F",
        "#{session_name}"
    ]));
    assert!(arguments_are_passed(&[]));
    assert!(!arguments_are_passed(&["ok", "bad\0word"]));
}

#[test]
fn a_result_says_whether_it_succeeded_and_reads_its_bytes_lossily() {
    let output = Output {
        code: Some(0),
        stdout: b"hello\n".to_vec(),
        stderr: Vec::new(),
        truncated: false,
    };
    assert!(output.success());
    assert_eq!(output.stdout_lossy(), "hello\n");
    assert_eq!(output.stderr_lossy(), "");

    let failed = Output {
        code: Some(1),
        stdout: Vec::new(),
        stderr: b"no server\n".to_vec(),
        truncated: false,
    };
    assert!(!failed.success());
    assert_eq!(failed.stderr_lossy(), "no server\n");

    // A signal has no code; a truncated result still says it is one.
    let ended = Output {
        code: None,
        stdout: Vec::new(),
        stderr: Vec::new(),
        truncated: true,
    };
    assert!(!ended.success());
    assert!(ended.truncated);
}

#[test]
fn a_program_that_is_not_there_is_reported_where_it_was() {
    let launch = Launch {
        program: PathBuf::from("amx-no-such-program-xyz"),
        args: Vec::new(),
        env: Vec::new(),
    };
    let error = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(execute(launch, Duration::from_secs(1)))
        .unwrap_err();
    assert!(matches!(error, RunError::Spawn { .. }), "{error:?}");
    assert!(error.to_string().contains("amx-no-such-program-xyz"));
}

#[cfg(unix)]
fn sh(line: &str) -> Launch {
    Launch {
        program: PathBuf::from("/bin/sh"),
        args: vec!["-c".to_string(), line.to_string()],
        env: Vec::new(),
    }
}

#[cfg(unix)]
#[tokio::test]
async fn output_over_the_cap_is_cut_and_the_command_is_ended() {
    // More than the cap on stdout; the reader closes the pipe at the cap, so `yes` must end too.
    let launch = sh("yes x | head -c 2097152");
    let output = execute(launch, Duration::from_secs(15)).await.unwrap();
    assert!(output.truncated, "2 MiB is over the 1 MiB cap");
    assert_eq!(output.stdout.len(), MAX_OUTPUT);
}

#[cfg(unix)]
#[tokio::test]
async fn a_command_that_does_not_finish_is_killed_at_the_timeout() {
    let started = std::time::Instant::now();
    let error = execute(sh("sleep 10"), Duration::from_millis(150))
        .await
        .unwrap_err();
    assert!(matches!(error, RunError::Timeout { .. }), "{error:?}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the timeout must not wait for the command"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_command_under_the_cap_keeps_its_output_and_its_code() {
    let output = execute(
        sh("printf 'hello\\n'; printf 'bad\\n' >&2; exit 3"),
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert_eq!(output.code, Some(3));
    assert!(!output.truncated);
    assert_eq!(output.stdout_lossy(), "hello\n");
    assert_eq!(output.stderr_lossy(), "bad\n");
}
