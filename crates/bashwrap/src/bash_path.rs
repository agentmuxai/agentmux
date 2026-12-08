// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! PATH for the bash a Bash tool starts.
//!
//! Windows: this wrapper is not a login shell, and Git Bash's PATH has no
//! coreutils directory. Those directories sit beside `bash.exe`, so they go
//! on the front of PATH.
//!
//! Every other system keeps the PATH it already has. Prepending bash's own
//! directory there puts `/usr/bin` ahead of `/usr/local/bin`, and a container's
//! real `gh` then answers "not logged in" before the shim that asks AgentMux
//! for a token (`timeout`, `xargs`, a script).

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// The PATH the child bash should see.
pub(crate) fn child_bash_path(bash: &Path, existing: &OsStr) -> Result<OsString> {
    child_bash_path_for(cfg!(windows), bash, existing)
}

fn child_bash_path_for(msys_prefix: bool, bash: &Path, existing: &OsStr) -> Result<OsString> {
    if !msys_prefix {
        return Ok(existing.to_os_string());
    }
    let Some(usr_bin) = bash.parent() else {
        return Ok(existing.to_os_string());
    };
    let mut prefix_dirs: Vec<PathBuf> = vec![usr_bin.to_path_buf()];
    if let Some(usr) = usr_bin.parent() {
        let local_bin = usr.join("local").join("bin");
        if local_bin.exists() {
            prefix_dirs.push(local_bin);
        }
        if let Some(git_root) = usr.parent() {
            let mingw64_bin = git_root.join("mingw64").join("bin");
            if mingw64_bin.exists() {
                prefix_dirs.push(mingw64_bin);
            }
        }
    }
    let mut all_dirs = prefix_dirs;
    if !existing.is_empty() {
        all_dirs.extend(std::env::split_paths(existing));
    }
    std::env::join_paths(&all_dirs).context("joining PATH entries for child bash")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git_bash_layout() -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("amx-bash-path-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let bash = root.join("usr").join("bin").join("bash.exe");
        std::fs::create_dir_all(bash.parent().unwrap()).unwrap();
        std::fs::write(&bash, b"").unwrap();
        std::fs::create_dir_all(root.join("usr").join("local").join("bin")).unwrap();
        std::fs::create_dir_all(root.join("mingw64").join("bin")).unwrap();
        (root, bash)
    }

    #[test]
    fn a_container_path_is_left_in_its_own_order() {
        let image = std::env::join_paths([
            PathBuf::from("/usr/local/sbin"),
            PathBuf::from("/usr/local/bin"),
            PathBuf::from("/usr/sbin"),
            PathBuf::from("/usr/bin"),
            PathBuf::from("/sbin"),
            PathBuf::from("/bin"),
        ])
        .unwrap();
        let got = child_bash_path_for(false, Path::new("/usr/bin/bash"), &image).unwrap();
        assert_eq!(got, image);
    }

    #[test]
    fn windows_puts_coreutils_in_front_when_they_are_missing() {
        let (root, bash) = git_bash_layout();
        let existing = std::env::join_paths([root.join("Windows").join("system32")]).unwrap();
        let got = child_bash_path_for(true, &bash, &existing).unwrap();
        let dirs: Vec<PathBuf> = std::env::split_paths(&got).collect();
        assert_eq!(
            dirs,
            vec![
                root.join("usr").join("bin"),
                root.join("usr").join("local").join("bin"),
                root.join("mingw64").join("bin"),
                root.join("Windows").join("system32"),
            ]
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
