// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where an entry of a release's archive may be written: the checks both unpackers make (srv's, for the portable and the Headless
//! package, and the Windows service's administrator step, which unpacks a package it has verified into the program folder).

use std::path::{Component, Path, PathBuf};

/// `dest` joined with an archive entry's `name`, or why it may not be
/// written. Both `/` and `\` separate, so a Windows-authored name is checked
/// the same on every platform. A `:` is refused too: on Windows `x:y` writes
/// an NTFS alternate data stream, and no release file has one.
pub fn entry_path(dest: &Path, name: &str) -> Result<PathBuf, String> {
    let normalized = name.replace('\\', "/");
    let mut path = dest.to_path_buf();
    let mut named = false;
    for part in Path::new(&normalized).components() {
        match part {
            Component::Normal(p) if p.to_string_lossy().contains(':') => {
                return Err(format!("refused an entry with a ':' in its name: {name}"));
            }
            Component::Normal(p) => {
                path.push(p);
                named = true;
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("refused an entry outside the folder: {name}"));
            }
        }
    }
    if !named {
        return Err(format!("refused an entry with no name: {name:?}"));
    }
    Ok(path)
}

/// `name` without its first path part, the package's one top folder (`agentmux-headless-<v>-<os>-<arch>/`); `None` for
/// the folder entry itself (or a file at the archive's root, which a package does not have). A name whose first part is
/// empty (an absolute path), `..` or has a `:` is refused here, before the rest is looked at.
pub fn below_top(name: &str) -> Result<Option<String>, String> {
    let normalized = name.replace('\\', "/");
    let trimmed = normalized.trim_start_matches("./");
    let Some((top, rest)) = trimmed.split_once('/') else { return Ok(None) };
    if top.is_empty() || top == ".." || top.contains(':') {
        return Err(format!("refused an entry outside the folder: {name}"));
    }
    Ok((!rest.trim_matches('/').is_empty()).then(|| rest.to_string()))
}
