// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A login CLI and what it starts (cli_login.rs, #49968): a harness that signs in through a wrapper (a node shim that runs
// the native binary) leaves the native process, which holds the OAuth callback port, running when only the wrapper is
// killed. So the CLI is started as the leader of a process group of its own, and ending the sign-in takes the group.

/// Take down what a login CLI started along with it (its process group: a PTY child leads one as a session leader, a
/// piped one is spawned with its own): TERM, a short grace, then KILL, on a thread of its own so a cancel does not wait.
/// Only the wrapper dies otherwise, and the real process keeps the OAuth callback port (#49968).
pub(super) fn kill_group_of(pid: Option<u32>) {
    if let Some(pid) = pid {
        std::thread::spawn(move || agentmux_common::process::kill_process_group(pid));
    }
}

/// Start a piped login CLI as the leader of a process group of its own, so ending the sign-in can take what it started
/// too (`kill_group_of`).
pub(super) fn spawn_in_own_group(cmd: tokio::process::Command, cli_path: &str) -> Result<tokio::process::Child, String> {
    #[allow(unused_mut)] // only Unix sets the group
    let mut cmd = cmd;
    #[cfg(unix)]
    cmd.process_group(0);
    cmd.spawn().map_err(|e| format!("failed to spawn {cli_path}: {e}"))
}

/// Stop a piped login CLI and its group.
pub(super) async fn stop_login_child(child: &mut tokio::process::Child) {
    kill_group_of(child.id());
    let _ = child.kill().await;
}
