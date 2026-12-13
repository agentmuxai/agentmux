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

/// Whether a login CLI should be given the user's login-shell PATH: the caller did not set a PATH of its own, and this app's
/// is launchd's bare one (an app opened from Finder or the Dock).
fn wants_login_path(env: &std::collections::HashMap<String, String>, inherited: &str) -> bool {
    !env.contains_key("PATH") && agentmux_common::looks_like_launchd_default(inherited)
}

/// The environment a login CLI is started with: the `auth_env` the caller passed, and the login-shell PATH when this app's
/// own is bare (`with_login_path`).
pub(super) async fn login_env(args: &serde_json::Value) -> std::collections::HashMap<String, String> {
    let passed: std::collections::HashMap<String, String> = args
        .get("auth_env")
        .or_else(|| args.get("authEnv"))
        .and_then(|v| v.as_object())
        .map(|obj| obj.iter().filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string()))).collect())
        .unwrap_or_default();
    with_login_path(passed).await
}

/// `env` with the user's login-shell PATH added when the caller set none. An app opened from Finder or the Dock has launchd's bare PATH
/// (`/usr/bin:/bin:...`), and a harness that is a node script (`#!/usr/bin/env node`, as Copilot and Pi are) cannot find
/// node with it: it never starts, and the sign-in falls back to a Terminal window with nothing in the panel (#50015,
/// #50014). Given the user's login-shell PATH, which srv's own children already get, it starts as it does everywhere else.
/// No other platform has a bare PATH, so nothing changes there.
async fn with_login_path(mut env: std::collections::HashMap<String, String>) -> std::collections::HashMap<String, String> {
    if wants_login_path(&env, &std::env::var("PATH").unwrap_or_default()) {
        // The one the host built when it started srv is used at once: a login shell takes a second or two, and the
        // sign-in's first keystrokes (Pi's Enter) are timed from its start. It is read again behind the sign-in, so a
        // toolchain installed since is found by the next one. Only when there is none yet is the shell waited for (off
        // the async worker).
        let found = match agentmux_common::last_resolved_login_path() {
            Some(known) => {
                drop(tokio::task::spawn_blocking(agentmux_common::resolve_login_path));
                Some(known)
            }
            None => tokio::task::spawn_blocking(agentmux_common::resolve_login_path).await.ok(),
        };
        if let Some(found) = found.filter(|f| f.source != agentmux_common::PathSource::Inherited) {
            env.insert("PATH".to_string(), found.path);
        }
    }
    env
}

/// Stop a piped login CLI and its group.
pub(super) async fn stop_login_child(child: &mut tokio::process::Child) {
    kill_group_of(child.id());
    let _ = child.kill().await;
}

#[cfg(test)]
mod tests {
    use super::wants_login_path;
    use std::collections::HashMap;

    const BARE: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

    #[test]
    fn an_app_opened_from_the_dock_gives_its_login_cli_the_users_path() {
        assert!(wants_login_path(&HashMap::new(), BARE));
    }

    #[test]
    fn a_path_that_already_finds_the_users_tools_is_left_alone() {
        assert!(!wants_login_path(&HashMap::new(), "/opt/homebrew/bin:/usr/bin:/bin"));
        assert!(!wants_login_path(&HashMap::new(), ""), "an empty PATH is not launchd's");
    }

    #[test]
    fn a_path_the_caller_set_is_never_replaced() {
        let env = HashMap::from([("PATH".to_string(), "/somewhere/bin".to_string())]);
        assert!(!wants_login_path(&env, BARE));
    }
}
