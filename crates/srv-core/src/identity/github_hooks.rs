// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The git hooks directory of an agent whose GitHub access goes through AgentMux.
//!
//! srv writes a script for every client-side hook and points the agent's `core.hooksPath` at the
//! directory (`identity::github_tokens::apply_agent_git_in`). Git looks for each hook there and
//! nowhere else, so the directory has to stand in for the repository's own (husky, the
//! pre-commit framework, commitlint, git-lfs): every script only starts `agentmux-bashwrap
//! git-hook`, which runs the repository's own hook of the same name and, for `pre-push` (the
//! secret scan) and `prepare-commit-msg` (the `Agent:` and owner trailers), does AgentMux's part.
//! The logic is Rust (`crates/bashwrap/src/git_hooks.rs`), so the scripts never need to change.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The hooks AgentMux installs: the client-side ones git runs, each forwarded to the repository's own.
pub const HOOK_NAMES: &[&str] = &[
    "applypatch-msg",
    "pre-applypatch",
    "post-applypatch",
    "pre-commit",
    "pre-merge-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
    "pre-rebase",
    "post-checkout",
    "post-merge",
    "pre-push",
    "pre-auto-gc",
    "post-rewrite",
    "reference-transaction",
    "post-index-change",
    "sendemail-validate",
];

/// What the directory is called under the AgentMux root.
const DIR_NAME: &str = "github-hooks";

/// A hook's script: git runs hooks through sh, on Windows too.
pub fn hook_script(name: &str) -> String {
    format!("#!/bin/sh\n# Written by AgentMux for agents whose GitHub access goes through it.\nexec agentmux-bashwrap git-hook {name} \"$@\"\n")
}

/// Write the hooks under `root` and return their directory: what is already right is left alone, and what was
/// changed is put back. The files are left read-only (on macOS and Linux the directory too), so a repository's
/// hook installer, which asks git where the hooks are, does not replace them.
pub fn ensure_hooks_dir(root: &Path) -> std::io::Result<PathBuf> {
    // Two agents starting at once must not lock the directory under each other's write.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _held = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    let dir = root.join(DIR_NAME);
    std::fs::create_dir_all(&dir)?;
    for name in HOOK_NAMES {
        let path = dir.join(name);
        let script = hook_script(name);
        let right = std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file())
            && std::fs::read_to_string(&path).ok().as_deref() == Some(script.as_str());
        if !right {
            put_back(&dir, &path, &script)?;
        }
        lock_file(&path)?;
    }
    lock_dir(&dir)?;
    Ok(dir)
}

/// Replace `path` with `script` in one step, so a git that is starting the hook never reads half of it.
fn put_back(dir: &Path, path: &Path, script: &str) -> std::io::Result<()> {
    open_dir(dir)?;
    let new = path.with_extension("new");
    unlock_file(&new);
    std::fs::write(&new, script)?;
    // Windows refuses a rename over a read-only file.
    unlock_file(path);
    std::fs::rename(&new, path)
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

#[cfg(unix)]
fn lock_file(path: &Path) -> std::io::Result<()> {
    set_mode(path, 0o555)
}

#[cfg(unix)]
fn unlock_file(_path: &Path) {}

#[cfg(unix)]
fn lock_dir(dir: &Path) -> std::io::Result<()> {
    set_mode(dir, 0o555)
}

#[cfg(unix)]
fn open_dir(dir: &Path) -> std::io::Result<()> {
    set_mode(dir, 0o755)
}

#[cfg(windows)]
fn lock_file(path: &Path) -> std::io::Result<()> {
    let mut permissions = std::fs::metadata(path)?.permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(path, permissions)
}

/// Best-effort: a file that stays read-only makes the write or rename after this fail, and say so.
#[cfg(windows)]
#[allow(clippy::permissions_set_readonly_false)]
fn unlock_file(path: &Path) {
    if let Ok(metadata) = std::fs::metadata(path) {
        let mut permissions = metadata.permissions();
        permissions.set_readonly(false);
        let _ = std::fs::set_permissions(path, permissions);
    }
}

/// Windows has no read-only directory.
#[cfg(windows)]
fn lock_dir(_dir: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(windows)]
fn open_dir(_dir: &Path) -> std::io::Result<()> {
    Ok(())
}

/// The hooks directory, checked and put right each time it is asked for: at every agent start. Under the root every version
/// shares: containers mount it, and a path that changed with the version would have them made again at each upgrade.
pub fn hooks_dir() -> Option<PathBuf> {
    let root = crate::srv_info::agentmux_root()?;
    match ensure_hooks_dir(&root) {
        Ok(dir) => Some(dir),
        Err(e) => {
            tracing::warn!(target: "identity", error = %e, "identity.github: couldn't write the agents' git hooks; pushes won't be scanned");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hooks_are_written_once_and_start_bashwrap_with_their_own_name() {
        // The ones a repository's tooling relies on are there, not only the two AgentMux has work in.
        for name in ["pre-commit", "commit-msg", "post-checkout", "post-merge", "post-commit", "pre-push", "prepare-commit-msg"] {
            assert!(HOOK_NAMES.contains(&name), "{name}");
        }
        let root = tempfile::tempdir().unwrap();
        let dir = ensure_hooks_dir(root.path()).unwrap();
        for name in HOOK_NAMES {
            let text = std::fs::read_to_string(dir.join(name)).unwrap();
            assert!(text.starts_with("#!/bin/sh\n"));
            assert!(text.contains(&format!("exec agentmux-bashwrap git-hook {name} \"$@\"")), "{name}");
        }
        // A second call finds them right and leaves them.
        let before = std::fs::metadata(dir.join("pre-push")).unwrap().modified().unwrap();
        ensure_hooks_dir(root.path()).unwrap();
        assert_eq!(std::fs::metadata(dir.join("pre-push")).unwrap().modified().unwrap(), before);
        // Read-only as left.
        assert!(std::fs::metadata(dir.join("pre-push")).unwrap().permissions().readonly());
        #[cfg(unix)]
        assert!(std::fs::metadata(&dir).unwrap().permissions().readonly());
        // One that was replaced all the same, the way an installer does it (the old one moved aside), is put back.
        open_dir(&dir).unwrap();
        std::fs::rename(dir.join("pre-push"), dir.join("pre-push.old")).unwrap();
        std::fs::write(dir.join("pre-push"), "#!/bin/sh\nexit 0\n").unwrap();
        ensure_hooks_dir(root.path()).unwrap();
        assert!(std::fs::read_to_string(dir.join("pre-push")).unwrap().contains("git-hook pre-push"));
        // So that the temporary folder can be removed.
        open_dir(&dir).unwrap();
        for entry in std::fs::read_dir(&dir).unwrap() {
            unlock_file(&entry.unwrap().path());
        }
    }
}
