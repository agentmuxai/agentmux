// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A container agent's own Claude sign-in: one login per Claude account on this computer, shared by its containers.
//!
//! A container never receives the host's Claude login. The host's `.credentials.json` holds a refresh token, and a
//! refresh token is spent when it is used: a container that held a copy of it refreshed it and left the host's file
//! with a token the provider had already replaced, so the host's CLI was refused and blanked its own file
//! (`token_warmup`'s note on a second CLI that "presents the token the first just spent").
//!
//! A container signs in with Claude's own flow instead (`claude auth login` in the agent's Shell drawer, which runs in the
//! container). The login lives in one folder per account on this computer, under [`LOGIN_ROOT`] in the channel's state folder
//! ([`logins_home`]), which every version of the channel shares, so it outlives an upgrade. That folder is bind-mounted
//! at [`CONTAINER_LOGIN_DIR`] in every container of the account, and [`STORAGE_DIR_ENV`] points the CLI's secure storage
//! there. Claude Code keeps both its credentials file and its refresh lock (`.oauth_refresh.lock`) in that storage folder, so
//! every container of the account shares one login and one lock: a container that wants to renew waits for the one that is
//! renewing, then finds the new token in the file and uses it. The CLI also saves a renewed token only over the token it
//! renewed, and clears a refused one only if the file still holds it, so a container that loses a race never blanks the login.
//!
//! The folder is writable by the container's agent user whoever owns it on the host, and out of reach of every other user of
//! the computer (see [`ACCOUNT_MODE`]). AgentMux only makes the folder exist and mounts it. It never opens, reads, copies, writes into or syncs anything in it:
//! the CLI in the container signs in and refreshes, as it does anywhere. The host's own login is not touched by any of this.

use std::path::{Path, PathBuf};

/// Folder under [`logins_home`] that holds one folder per account, each with that account's container login.
pub(crate) const LOGIN_ROOT: &str = "container-logins";

/// Where the account's login folder is mounted in a container. Outside `~/.claude`, which is the agent's own volume.
pub const CONTAINER_LOGIN_DIR: &str = "/home/agent/.claude-login";

/// The variable that tells Claude Code where its secure storage (credentials file and refresh lock) is.
pub const STORAGE_DIR_ENV: &str = "CLAUDE_SECURESTORAGE_CONFIG_DIR";

/// Where [`LOGIN_ROOT`] is kept: the channel's state folder, or an isolated instance's own under its own root. Never
/// `agentmux_root()`, which inside srv is this version's data folder. `None` when no root is known.
pub fn logins_home() -> Option<PathBuf> {
    crate::registry::state_root_ignoring_deferral()
}

/// The folder of the container login for the account whose host config dir is `config_dir`, under `root`.
/// It is named by the account, so an agent bound to another account mounts another folder.
pub(crate) fn login_dir(root: &Path, config_dir: &str) -> PathBuf {
    use sha2::{Digest, Sha256};
    let account = hex::encode(&Sha256::digest(config_dir.as_bytes())[..6]);
    root.join(LOGIN_ROOT).join(account)
}

/// [`login_dir`] under [`logins_home`], as the string a mount takes; `None` when that is not known.
pub fn login_dir_for(config_dir: &str) -> Option<String> {
    let root = logins_home()?;
    Some(login_dir(&root, config_dir).to_string_lossy().into_owned())
}

/// Whether `dir` is a folder of this module under `root`, so a start makes it when it is missing (Docker refuses a bind
/// whose source is not there).
fn is_login_dir(root: &Path, dir: &Path) -> bool {
    dir.starts_with(root.join(LOGIN_ROOT))
}

/// Whether a folder bound into a container (`bound`: the host side of every other bind) is the folder that holds the
/// logins, or one above it: the container would then see every account's login, not its own.
pub fn is_exposed(root: &Path, bound: &[String]) -> bool {
    let logins = root.join(LOGIN_ROOT);
    bound.iter().filter(|dir| !dir.is_empty()).any(|dir| logins.starts_with(Path::new(dir)))
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}
#[cfg(not(unix))]
fn set_mode(_: &Path, _: u32) -> std::io::Result<()> {
    Ok(())
}

/// The mode of the shared folder above the accounts' folders: the user's alone.
pub(crate) const SHARED_MODE: u32 = 0o700;
/// The mode of an account's folder: writable by whoever the container's agent user maps to, and sticky so no one can remove
/// another's files in it. On a Linux host whose user is not uid 1000 (or under a user namespace) that agent user is "other"
/// to the folder, and a folder the host user alone could write would leave the container without a login. The folder is
/// still reachable only through [`SHARED_MODE`]'s folder above it, so no other user of the computer can open it by its
/// path; the login file the CLI writes inside is `0600` to the agent user.
pub(crate) const ACCOUNT_MODE: u32 = 0o1777;

/// Makes the folder `dir` and the shared folder above it, with the modes above. Nothing in them is opened.
fn make_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    if let Some(shared) = dir.parent() {
        set_mode(shared, SHARED_MODE)?;
    }
    set_mode(dir, ACCOUNT_MODE)
}

/// Before a container is made: the login folder `host_dir` that a spec binds is there. Only a folder under [`LOGIN_ROOT`]
/// is touched, and only to make it.
pub fn ensure_dir(host_dir: &str) -> Result<(), String> {
    let root = logins_home().ok_or("AgentMux's data folder isn't available")?;
    ensure_dir_under(&root, host_dir)
}

fn ensure_dir_under(root: &Path, host_dir: &str) -> Result<(), String> {
    let dir = Path::new(host_dir);
    if !is_login_dir(root, dir) {
        return Ok(());
    }
    make_dir(dir).map_err(|e| format!("couldn't make the container's login folder: {e}"))
}

/// The folder the earlier copy-and-sync design kept each container's copy of the host's login in.
const OLD_STAGING: &str = "container-credentials";

/// Removes what the earlier design left in this data folder. Nothing reads it any more, and it holds a copy of a host login's
/// refresh token, which must never be used or renewed again. Only this version's own data folder: an older version's folder is
/// left to its own cleanup.
pub fn remove_old_staging() {
    let Ok(root) = agentmux_common::data_paths::agentmux_root() else { return };
    remove_old_staging_under(&root);
}

fn remove_old_staging_under(root: &Path) {
    let dir = root.join(OLD_STAGING);
    if dir.is_dir() && std::fs::remove_dir_all(&dir).is_err() {
        tracing::warn!("container logins: couldn't remove the staged copies of the host's login an earlier version left");
    }
}

/// What the pane says when a container agent has no Claude sign-in: what to do, in plain words.
pub fn sign_in_message() -> String {
    "This agent's container is not signed in to Claude. Open this agent's Shell drawer (it runs inside the container), run \
     `claude auth login` and finish the sign-in in your browser. Your message is kept and is sent once you are signed in. \
     One sign-in serves every \
     container agent on this Claude account on this computer, including ones made later; the host's own sign-in is separate."
        .to_string()
}

#[cfg(test)]
#[path = "own_login_tests.rs"]
mod tests;
