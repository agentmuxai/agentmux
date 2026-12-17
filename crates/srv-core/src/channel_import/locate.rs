// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where another channel on this computer keeps its stores.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use agentmux_common::data_paths::owns_legacy_state;

/// The files of a source channel that exist now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceFiles {
    pub channel: String,
    pub store: Option<PathBuf>,
    pub identity: Option<PathBuf>,
    pub objects: Option<PathBuf>,
    /// Its folder of secret files, if it keeps its secrets there.
    pub secrets_dir: Option<PathBuf>,
}

fn safe_name(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn file_in(dir: &Path, name: &str) -> Option<PathBuf> {
    let p = dir.join(name);
    p.is_file().then_some(p)
}

/// A channel's instance folder: `channels/<name>`, or for a `task dev` channel (`dev-<branch>[-<clone>]`) its `dev/...` folder.
fn instance_dir(home: &Path, channel: &str) -> Option<PathBuf> {
    let direct = home.join("channels").join(channel);
    if direct.is_dir() {
        return Some(direct);
    }
    let rest = channel.strip_prefix("dev-")?;
    for branch in std::fs::read_dir(home.join("dev")).ok()?.flatten() {
        let b = branch.file_name().to_string_lossy().into_owned();
        if rest == b {
            return Some(branch.path());
        }
        if let Some(clone) = rest.strip_prefix(&format!("{b}-")) {
            let p = branch.path().join(clone);
            if p.is_dir() {
                return Some(p);
            }
        }
    }
    None
}

/// The newest `objects.db` of the instance: the one in its newest version folder, or a dev build's own `data/db`.
fn newest_objects(instance: &Path) -> Option<PathBuf> {
    let mut found: Vec<(SystemTime, PathBuf)> = Vec::new();
    let mut add = |p: PathBuf| {
        if let Ok(t) = std::fs::metadata(&p).and_then(|m| m.modified()) {
            found.push((t, p));
        }
    };
    add(instance.join("data").join("db").join("objects.db"));
    if let Ok(rd) = std::fs::read_dir(instance.join("versions")) {
        for v in rd.flatten() {
            add(v.path().join("data").join("db").join("objects.db"));
        }
    }
    found.sort_by_key(|(t, _)| std::cmp::Reverse(*t));
    found.into_iter().next().map(|(_, p)| p)
}

/// Find `channel`'s stores under `home` (`~/.agentmux`). `stable` and the headless service keep their user state in
/// `shared/`; any other channel in its own `state` folder (an earlier isolated channel kept it beside its other files).
pub fn locate_source(home: &Path, channel: &str) -> Result<SourceFiles, String> {
    if !safe_name(channel) {
        return Err(format!("{channel:?} is not a channel name"));
    }
    let instance = instance_dir(home, channel);
    let state = if owns_legacy_state(channel) {
        home.join("shared")
    } else {
        let inst = instance.as_ref().ok_or_else(|| format!("this computer has no channel named {channel}"))?;
        if inst.join("state").is_dir() {
            inst.join("state")
        } else {
            inst.clone()
        }
    };
    let found = SourceFiles {
        channel: channel.to_string(),
        store: file_in(&state, "store.db"),
        identity: file_in(&state, "identity-store.db"),
        objects: instance.as_deref().and_then(newest_objects),
        secrets_dir: Some(state.join("secrets")).filter(|d| d.is_dir()),
    };
    if found.store.is_none() && found.identity.is_none() && found.objects.is_none() {
        return Err(format!("channel {channel} has nothing to import: it has no data on this computer"));
    }
    Ok(found)
}
