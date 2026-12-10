// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Pinned files of a Run step (docs/specs/SPEC_DRONE_GENERAL_AUTOMATION_2026_11_11.md §3.6).
//!
//! A step's `pin` is a list of `{ "path": "/work/build.sh", "sha256": "<64 lowercase hex>" }`: files inside the step's
//! `mounts` that must be exactly the bytes the person (or the author) saw when the step was written. When the step runs:
//!
//! 1. the file is opened once and read into memory (at most [`MAX_PIN_BYTES`]);
//! 2. those bytes are hashed and compared with the pinned SHA-256; a difference stops the step before the container exists;
//! 3. the same bytes are written to a private read-only copy, and **that copy is mounted over the pinned path** in the
//!    container, read-only.
//!
//! So the bytes that were checked are the bytes that run: there is no gap in which the file on the host can be swapped
//! between the check and the run, and the command can't change it. The copy is removed when the step ends. The file is
//! looked at as the disk resolves it and must stay inside its mount (a link out of the folder is refused).
//!
//! A program inside the image is the image's: pin it by naming the image by digest (`name@sha256:...`).

use std::io::Read as _;
use std::path::Path;

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::run_mounts::{docker_path, MountSpec};
use crate::backend::container::oneshot::OneShotMount;

/// The most files one step pins.
pub(crate) const MAX_PINS: usize = 8;
/// The largest file that is pinned: it is held in memory.
pub(crate) const MAX_PIN_BYTES: u64 = 4 * 1024 * 1024;

/// One file, as written.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PinSpec {
    pub path: String,
    pub sha256: String,
}

/// The `pin` of a Run block, as written, against the block's `mounts`. `None` and `null` are no pins.
pub(crate) fn parse(value: Option<&Value>, mounts: &[MountSpec]) -> Result<Vec<PinSpec>, String> {
    let items = match value {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(items)) => items,
        Some(_) => return Err("run block: `pin` must be a list of { path, sha256 }".to_string()),
    };
    if items.len() > MAX_PINS {
        return Err(format!("run block: `pin` names at most {MAX_PINS} files"));
    }
    let mut pins: Vec<PinSpec> = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let pin = one(i, item, mounts)?;
        if pins.iter().any(|p| p.path == pin.path) {
            return Err(format!("run block: `pin` names `{}` twice", pin.path));
        }
        pins.push(pin);
    }
    Ok(pins)
}

fn one(i: usize, item: &Value, mounts: &[MountSpec]) -> Result<PinSpec, String> {
    let at = format!("run block: `pin[{i}]`");
    let map = item.as_object().ok_or_else(|| format!("{at} must be an object of path and sha256"))?;
    if let Some(key) = map.keys().find(|k| !["path", "sha256"].contains(&k.as_str())) {
        return Err(format!("{at} has `{key}`; a pinned file is {{ path, sha256 }}"));
    }
    let text = |key: &str| map.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| format!("{at} needs `{key}` as text"));
    let (path, sha256) = (text("path")?.to_string(), text("sha256")?.to_string());
    if path.contains("{{") {
        return Err(format!("{at}: `path` must be written in the graph, not a {{{{reference}}}}"));
    }
    if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Err(format!("{at}: `sha256` must be 64 lowercase hex characters"));
    }
    if path.chars().any(char::is_control) || path.ends_with('/') || path.split('/').any(|part| part == ".." || part == ".") {
        return Err(format!("{at}: `path` must be a plain file path of the container"));
    }
    if !mounts.iter().any(|m| path.starts_with(&format!("{}/", m.to))) {
        return Err(format!("{at}: `path` must be a file inside one of the step's `mounts` (the folder it is read from)"));
    }
    Ok(PinSpec { path, sha256 })
}

/// The read-only copies a step's container is given in place of its pinned files. Keeps them until it is dropped, which is
/// after the step has run.
pub(crate) struct Pinned {
    pub mounts: Vec<OneShotMount>,
    _copies: Option<tempfile::TempDir>,
}

/// Reads, checks and copies each pinned file. `resolved` is `specs` as `run_mounts::resolve` gave them, in the same order.
/// Nothing is run if any file differs from its pin.
pub(crate) fn apply(pins: &[PinSpec], specs: &[MountSpec], resolved: &[OneShotMount]) -> Result<Pinned, String> {
    if pins.is_empty() {
        return Ok(Pinned { mounts: Vec::new(), _copies: None });
    }
    let dir = tempfile::Builder::new().prefix("agentmux-pin-").tempdir().map_err(|e| format!("run block: a pinned file can't be copied: {e}"))?;
    let mut mounts = Vec::with_capacity(pins.len());
    for (i, pin) in pins.iter().enumerate() {
        let Some((spec, root)) = specs.iter().zip(resolved).find(|(s, _)| pin.path.starts_with(&format!("{}/", s.to))) else {
            return Err(format!("run block: the pinned file `{}` is in none of the step's folders", pin.path));
        };
        let relative = &pin.path[spec.to.len() + 1..];
        let bytes = read_inside(Path::new(&root.source), relative).map_err(|e| format!("run block: the pinned file `{}` {e}", pin.path))?;
        let got = hex::encode(Sha256::digest(&bytes));
        if got != pin.sha256 {
            return Err(format!(
                "run block: `{}` is not the file this step was pinned to (pinned sha256 {}…, the file is {}…); the step did not run",
                pin.path,
                &pin.sha256[..12],
                &got[..12]
            ));
        }
        let copy = dir.path().join(format!("pin-{i}"));
        std::fs::write(&copy, &bytes).map_err(|e| format!("run block: the pinned file `{}` can't be copied: {e}", pin.path))?;
        make_read_only(&copy).map_err(|e| format!("run block: the pinned file `{}` can't be made read-only: {e}", pin.path))?;
        mounts.push(OneShotMount { source: docker_path(&copy), target: pin.path.clone(), read_only: true });
    }
    Ok(Pinned { mounts, _copies: Some(dir) })
}

/// The bytes of `relative` inside `root`, read once through one open handle, when the disk resolves it to a file inside `root`.
fn read_inside(root: &Path, relative: &str) -> Result<Vec<u8>, String> {
    let root = root.canonicalize().map_err(|e| format!("folder can't be read ({e})"))?;
    let file = root.join(relative).canonicalize().map_err(|e| format!("can't be read ({e})"))?;
    if !file.starts_with(&root) {
        return Err("leads out of its folder".to_string());
    }
    if !file.is_file() {
        return Err("is not a file".to_string());
    }
    let mut handle = std::fs::File::open(&file).map_err(|e| format!("can't be opened ({e})"))?;
    if !handle.metadata().map_err(|e| format!("can't be read ({e})"))?.is_file() {
        return Err("is not a file".to_string());
    }
    let mut bytes = Vec::new();
    (&mut handle).take(MAX_PIN_BYTES + 1).read_to_end(&mut bytes).map_err(|e| format!("can't be read ({e})"))?;
    if bytes.len() as u64 > MAX_PIN_BYTES {
        return Err(format!("is larger than {} MiB", MAX_PIN_BYTES / (1024 * 1024)));
    }
    Ok(bytes)
}

/// Readable and runnable by anyone, writable by no one.
fn make_read_only(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o555))
    }
    #[cfg(not(unix))]
    {
        let mut perms = std::fs::metadata(path)?.permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(path, perms)
    }
}

#[cfg(test)]
#[path = "run_pin_tests.rs"]
mod tests;
