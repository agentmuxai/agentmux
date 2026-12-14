// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Proof that a login finished, for a harness whose sign-in is not a file AgentMux can watch.
//!
//! Copilot keeps its token in the operating system's keychain and lists the signed-in users in `config.json`, which
//! every run of the CLI rewrites, so no file in its folder moves when a login lands. The panel waits for a changed
//! credential beside the check reading "signed in" (an account that was signed in before the attempt otherwise looks
//! the same as one that still is), and for Copilot it never saw one: a login GitHub had confirmed was reported as
//! timed out. For such a harness the login child's clean exit is the change: the reaper writes a marker file into the
//! folder when the child exits with code 0, and the credential baseline watches that file.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The marker's name in the harness's config folder.
pub(super) const LOGIN_DONE_MARKER: &str = ".agentmux-login-done";

/// The config-folder variables of the harnesses whose login leaves no file of their own to watch.
const KEYCHAIN_HOMES: &[&str] = &["COPILOT_HOME"];

/// The marker file to watch for the harness whose config folder `dir_env_var` moves, under `dir`; `None` for a harness
/// whose sign-in is a file (or is watched by the Claude file name, as before).
pub(super) fn marker_for_env_var(dir_env_var: &str, dir: &Path) -> Option<PathBuf> {
    KEYCHAIN_HOMES.contains(&dir_env_var).then(|| dir.join(LOGIN_DONE_MARKER))
}

/// Whether `watched`, a credential baseline's path, is such a marker.
fn is_marker(watched: &Path) -> bool {
    watched.file_name().is_some_and(|n| n == LOGIN_DONE_MARKER)
}

/// When a login child exited with code 0 (`clean`): stamp the marker the baseline watches, so the credential reads as
/// changed. A baseline on a real credential file is left alone. A folder that cannot be written is the same as no
/// marker: the login is then reported as before.
pub(super) fn record_clean_exit(clean: bool, baseline: &Option<(PathBuf, Option<SystemTime>)>) {
    let Some((watched, _)) = baseline else { return };
    if !clean || !is_marker(watched) {
        return;
    }
    let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default();
    if let Err(e) = std::fs::write(watched, stamp.to_string()) {
        tracing::warn!(error = %e, "login: could not write the login-done marker");
    }
}
