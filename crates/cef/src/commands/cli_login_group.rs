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

/// Held while an attempt is claimed and while a cancel runs, so the two cannot interleave: two attempts that start together
/// cannot swap their numbers and marks, and a cancel is never undone by a claim that was already halfway.
static CLAIM: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(super) fn claim_lock() -> std::sync::MutexGuard<'static, ()> {
    CLAIM.lock().unwrap_or_else(|p| p.into_inner())
}

/// The id a sign-in was asked for under, or the one a cancel names.
pub(super) fn login_id(args: &serde_json::Value) -> Option<String> {
    args.get("loginId").or_else(|| args.get("login_id")).and_then(|v| v.as_str()).map(str::to_string)
}

/// A cancel ends the running sign-in when it names that one, or names none. One that names another sign-in is from a
/// surface whose own sign-in is over (a pane that closed, a clean-up that came late).
pub(super) fn cancel_applies(named: Option<&str>, running: Option<&str>) -> bool {
    named.is_none() || named == running
}

/// The message of an attempt that was cancelled or superseded before it could take the login slot.
pub(super) const REPLACED: &str = "the sign-in was cancelled or replaced before its CLI started";

/// Whether attempt `generation` may still put its CLI in the login slot: no newer attempt has claimed it and no cancel
/// has ended it. Ask with the claim lock held.
pub(super) fn still_wanted(state: &crate::state::AppState, generation: u64) -> bool {
    use std::sync::atomic::Ordering::SeqCst;
    state.cli_login.generation.load(SeqCst) == generation && state.cli_login.cancelled.load(SeqCst) != generation
}

/// The login slot is taken only by the attempt that is still wanted: `put` puts its handles in, with the way to cancel it,
/// under the claim lock. A slower, older attempt must neither take the slot back nor be left without a cancel.
pub(super) fn take_slot(state: &crate::state::AppState, generation: u64, put: impl FnOnce()) -> bool {
    let _claim = claim_lock();
    let wanted = still_wanted(state, generation);
    if wanted {
        put();
        state.cli_login_active.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    wanted
}

/// Take the next attempt number: the attempt in progress is ended first, and this one is marked as waiting to start.
fn claim_attempt(state: &std::sync::Arc<crate::state::AppState>, id: Option<String>) -> u64 {
    let _claim = claim_lock();
    let _ = super::cli_login::cancel_cli_login_locked(state);
    let generation = state.cli_login.generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    *state.cli_login.id.lock() = id;
    mark_starting(&STARTING, generation);
    generation
}

/// The attempt that has claimed a login but not started its CLI yet (it is waiting for the user's login PATH), or 0. A cancel
/// clears it and a newer attempt replaces it, so the waiting start can tell it is no longer wanted.
static STARTING: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn mark_starting(starting: &std::sync::atomic::AtomicU64, generation: u64) {
    starting.store(generation, std::sync::atomic::Ordering::SeqCst);
}

/// A cancel (or a newer attempt) while this one waited for the login PATH leaves nothing to start.
pub(super) fn cancel_starting() {
    clear_starting(&STARTING);
}

fn clear_starting(starting: &std::sync::atomic::AtomicU64) {
    starting.store(0, std::sync::atomic::Ordering::SeqCst);
}

/// Whether `generation` is still the attempt that should start its CLI; true once, for the one attempt that is.
fn take_starting(starting: &std::sync::atomic::AtomicU64, generation: u64) -> bool {
    starting
        .compare_exchange(generation, 0, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::SeqCst)
        .is_ok()
}

/// Begin a login attempt: claim it first, so a cancel or a newer attempt during the wait for the login PATH (a login
/// shell takes a second or two when the app has not built it yet) is seen, then give back the attempt's number and the
/// environment its CLI starts with. `None` when the attempt was cancelled or superseded while it waited.
pub(super) async fn begin_attempt(
    state: &std::sync::Arc<crate::state::AppState>,
    args: &serde_json::Value,
) -> Option<(u64, std::collections::HashMap<String, String>)> {
    let generation = claim_attempt(state, login_id(args));
    let env = login_env(args).await;
    if take_starting(&STARTING, generation) {
        return Some((generation, env));
    }
    // Cancelled while it waited: the login this attempt replaced left its slots marked live, and its own reaper skips
    // them now that the number moved on. When no newer attempt has taken over, nothing is running, so clear them.
    if state.cli_login.generation.load(std::sync::atomic::Ordering::SeqCst) == generation {
        *state.cli_login_stdin.lock() = None;
        state.cli_login_active.store(false, std::sync::atomic::Ordering::SeqCst);
    }
    None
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
        // The one the host built at startup is used at once: a login shell takes a second or two, and the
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
    use super::{cancel_applies, clear_starting, mark_starting, take_starting, wants_login_path};
    use std::collections::HashMap;
    use std::sync::atomic::AtomicU64;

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
    fn an_attempt_nobody_cancelled_starts_its_cli_once() {
        let starting = AtomicU64::new(0);
        mark_starting(&starting, 3);
        assert!(take_starting(&starting, 3));
        assert!(!take_starting(&starting, 3), "a second start of the same attempt is refused");
    }

    #[test]
    fn a_cancel_while_the_attempt_waits_leaves_nothing_to_start() {
        let starting = AtomicU64::new(0);
        mark_starting(&starting, 3);
        clear_starting(&starting);
        assert!(!take_starting(&starting, 3));
    }

    #[test]
    fn a_newer_attempt_wins_over_an_older_one_still_waiting() {
        let starting = AtomicU64::new(0);
        mark_starting(&starting, 3);
        mark_starting(&starting, 4);
        assert!(!take_starting(&starting, 3), "the older start must not launch, nor end the newer one");
        assert!(take_starting(&starting, 4));
    }

    #[test]
    fn a_cancel_ends_only_the_sign_in_it_names() {
        assert!(cancel_applies(Some("b"), Some("b")));
        assert!(cancel_applies(None, Some("b")), "a cancel that names none ends whatever runs");
        assert!(!cancel_applies(Some("a"), Some("b")), "a late cancel of an older sign-in leaves the newer one");
        assert!(!cancel_applies(Some(""), Some("b")), "a surface with no sign-in of its own ends none");
        assert!(!cancel_applies(Some("a"), None));
    }

    #[test]
    fn a_path_the_caller_set_is_never_replaced() {
        let env = HashMap::from([("PATH".to_string(), "/somewhere/bin".to_string())]);
        assert!(!wants_login_path(&env, BARE));
    }
}
