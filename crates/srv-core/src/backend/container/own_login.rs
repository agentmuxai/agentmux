// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A container agent's own Claude sign-in.
//!
//! A container never receives the host's Claude login. The host's `.credentials.json` holds a refresh token, and a
//! refresh token is spent when it is used: a container that held a copy of it refreshed it and left the host's file
//! with a token the provider had already replaced, so the host's CLI was refused and blanked its own file
//! (`token_warmup`'s note on a second CLI that "presents the token the first just spent").
//!
//! A container signs in with Claude's own flow instead (`claude auth login` in the agent's Shell drawer, which runs in the
//! container). Its login is kept in one file per account on this computer, under [`LOGIN_ROOT`], and that single file is
//! bind-mounted at `~/.claude/.credentials.json` in every container of the account, so one sign-in serves them all.
//!
//! AgentMux only makes the file exist and mounts it. It never opens an existing one, never copies it, never writes into it
//! and never syncs it with any other file: the CLI in the container signs in and refreshes it, as the CLI does anywhere.
//! The host's own login is not touched by any of this.

use std::path::{Path, PathBuf};

use super::CLAUDE_CREDENTIALS_FILE;

/// Folder under the AgentMux root that holds one folder per account, each with that account's container login.
pub(crate) const LOGIN_ROOT: &str = "container-logins";

/// What a file with no sign-in in it holds: an empty JSON object, which the CLI reads as signed out (a zero-byte file
/// is a parse error to it).
const SIGNED_OUT: &[u8] = b"{}";

/// The folder of the container login for the account whose host config dir is `config_dir`, under the AgentMux `root`.
/// It is named by the account, so an agent bound to another account mounts another path.
pub(crate) fn login_dir(root: &Path, config_dir: &str) -> PathBuf {
    use sha2::{Digest, Sha256};
    let account = hex::encode(&Sha256::digest(config_dir.as_bytes())[..6]);
    root.join(LOGIN_ROOT).join(account)
}

/// [`login_dir`] under this computer's AgentMux root, as the string a mount takes; `None` when the root is not known.
pub fn login_dir_for(config_dir: &str) -> Option<String> {
    let root = agentmux_common::data_paths::agentmux_root().ok()?;
    Some(login_dir(&root, config_dir).to_string_lossy().into_owned())
}

/// Whether `dir` is a folder of this module under `root`, so a start makes its file when it is missing (Docker refuses a bind
/// whose source is not there, and makes a folder of it when asked the other way).
fn is_login_dir(root: &Path, dir: &Path) -> bool {
    dir.starts_with(root.join(LOGIN_ROOT))
}

/// Whether a folder bound into a container (`bound`: the host side of every other bind) is the folder that holds the
/// logins, or one above it: the container would then see every account's login, not its own.
pub(crate) fn is_exposed(root: &Path, bound: &[String]) -> bool {
    let logins = root.join(LOGIN_ROOT);
    bound.iter().filter(|dir| !dir.is_empty()).any(|dir| logins.starts_with(Path::new(dir)))
}

#[cfg(unix)]
fn private(path: &Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}
#[cfg(not(unix))]
fn private(_: &Path, _: u32) -> std::io::Result<()> {
    Ok(())
}

/// Makes the login file in `dir` when there is none, signed out and private to the user. A file that exists is not
/// opened, read or written: creating is the only thing done, and it fails when the file is there.
fn make_file(dir: &Path) -> std::io::Result<()> {
    use std::io::Write as _;
    std::fs::create_dir_all(dir)?;
    // The account's folder and the shared folder above it.
    for folder in dir.ancestors().take(2) {
        private(folder, 0o700)?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    match options.open(dir.join(CLAUDE_CREDENTIALS_FILE)) {
        Ok(mut file) => file.write_all(SIGNED_OUT),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e),
    }
}

/// Before a container is made: the login file of `host_dir`, the folder a spec binds, is there. Only a folder under
/// [`LOGIN_ROOT`] is touched.
pub fn ensure_file(host_dir: &str) -> Result<(), String> {
    let root = agentmux_common::data_paths::agentmux_root().map_err(|e| format!("AgentMux's data folder isn't available: {e}"))?;
    ensure_file_under(&root, host_dir)
}

fn ensure_file_under(root: &Path, host_dir: &str) -> Result<(), String> {
    let dir = Path::new(host_dir);
    if !is_login_dir(root, dir) {
        return Ok(());
    }
    make_file(dir).map_err(|e| format!("couldn't make the container's login file: {e}"))
}

/// What the pane says when a container agent has no Claude sign-in: what to do, in plain words.
pub fn sign_in_message() -> String {
    "This agent's container is not signed in to Claude. Open this agent's Shell drawer (it runs inside the container), run \
     `claude auth login`, finish the sign-in in your browser, then send your message again. One sign-in serves every \
     container agent on this Claude account on this computer; the host's own sign-in is separate."
        .to_string()
}

#[cfg(test)]
#[path = "own_login_tests.rs"]
mod tests;
