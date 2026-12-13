// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether a harness is signed in, in one place: the three answers a look can give, which harness a program is, where each
//! keeps its sign-in file, and which account statuses mean its login cannot run an agent.
//!
//! These were written out in six tables and several tests of a program's path (a path that merely contained "claude" took the
//! Claude gate), and a look that could not answer (a timeout, a failed request) was read as "signed out".

use std::path::{Path, PathBuf};

/// What a look at a harness's sign-in found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignIn {
    /// A sign-in exists and the harness accepts it.
    SignedIn,
    /// The harness itself says it has no sign-in, or that the one it has is refused. Nothing else is "signed out": the person
    /// is sent to sign in on this answer alone.
    SignedOut,
    /// The look did not answer (the program did not start, took too long, the service could not be reached, a file was being
    /// written). Ask again; never show it as "Not authenticated".
    Unknown,
}

impl SignIn {
    /// `Some(true)` for a sign-in, `Some(false)` for the harness's refusal, `None` when the look did not answer.
    pub fn answer(self) -> Option<bool> {
        match self {
            SignIn::SignedIn => Some(true),
            SignIn::SignedOut => Some(false),
            SignIn::Unknown => None,
        }
    }
}

/// Where a harness keeps its sign-in: the provider, the environment variable that moves its config folder, and the file under it.
struct SignInFile {
    provider: &'static str,
    dir_env_var: &'static str,
    file: &'static [&'static str],
}

/// The harnesses whose sign-in is a file in their config folder.
const SIGN_IN_FILES: &[SignInFile] = &[
    SignInFile { provider: "claude", dir_env_var: "CLAUDE_CONFIG_DIR", file: &[".credentials.json"] },
    SignInFile { provider: "codex", dir_env_var: "CODEX_HOME", file: &["auth.json"] },
    SignInFile { provider: "grok", dir_env_var: "GROK_HOME", file: &["auth.json"] },
    SignInFile { provider: "muse", dir_env_var: "XDG_CONFIG_HOME", file: &["muse", "auth.json"] },
    SignInFile { provider: "agy", dir_env_var: "AGENTMUX_AGY_HOME", file: &["antigravity-cli", "antigravity-oauth-token"] },
];

/// The harnesses a program can be told as, by its file name.
const PROGRAMS: &[&str] = &["claude", "codex", "copilot", "agy", "grok", "muse"];

/// The harness a program is, by the stem of its file name (`claude`, `claude.cmd`, `muse-bin-1.4.7.exe`), never by a folder in
/// its path: a Codex program under a folder called "claude" is Codex.
pub fn provider_of_cli(cli_path: &str) -> Option<&'static str> {
    let stem = Path::new(cli_path).file_stem()?.to_str()?.to_ascii_lowercase();
    PROGRAMS.iter().copied().find(|name| stem == *name || stem.strip_prefix(*name).is_some_and(|rest| rest.starts_with('-')))
}

/// The sign-in file of `provider` under its config folder `dir`; `None` for a harness that keeps none there.
pub fn credential_file(provider: &str, dir: &Path) -> Option<PathBuf> {
    SIGN_IN_FILES.iter().find(|f| f.provider == provider).map(|f| f.file.iter().fold(dir.to_path_buf(), |p, part| p.join(part)))
}

/// The sign-in file for the harness whose config folder `dir_env_var` moves, under `dir`.
pub fn credential_file_for_env_var(dir_env_var: &str, dir: &Path) -> Option<PathBuf> {
    let found = SIGN_IN_FILES.iter().find(|f| f.dir_env_var == dir_env_var)?;
    credential_file(found.provider, dir)
}

/// Whether an account's sign-in status says its login cannot run an agent.
pub fn status_blocks_agent(status: &str) -> bool {
    matches!(status, "expired" | "needs_reauth" | "invalid")
}

#[cfg(test)]
#[path = "sign_in_tests.rs"]
mod tests;
