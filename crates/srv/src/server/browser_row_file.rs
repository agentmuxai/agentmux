// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The person's permission rows as a file (`browser_standing`, `browser_site_permissions`). Every running copy of
//! the channel shares the file, so a change is made to what the file holds at that moment, under a lock on a file
//! beside it, and a reader takes the file as it is now: a row one copy removed is not used or written back by another.
//!
//! A row names its agent by slug and, when the agent is known, by uid: a later agent with the same name is not it.

use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::server::AppState;

/// The rows of one file. `path` None keeps them in memory (tests).
pub(crate) struct RowFile<T> {
    path: Option<PathBuf>,
    kept: Vec<T>,
}

impl<T: Clone + PartialEq + Serialize + DeserializeOwned> RowFile<T> {
    #[cfg_attr(test, allow(dead_code))]
    pub(crate) fn at(path: PathBuf) -> Self {
        RowFile { path: Some(path), kept: Vec::new() }
    }

    #[cfg(test)]
    pub(crate) fn in_memory() -> Self {
        RowFile { path: None, kept: Vec::new() }
    }

    /// Whether another running copy can change the rows.
    pub(crate) fn shared(&self) -> bool {
        self.path.is_some()
    }

    /// The rows now. A file that can't be read, or understood, gives none: nothing is allowed by it.
    pub(crate) fn rows(&self) -> Vec<T> {
        let Some(path) = &self.path else { return self.kept.clone() };
        read(path).unwrap_or_else(|e| {
            tracing::warn!(path = %path.display(), error = %e, "[browser-rows] the file could not be read; none of its rows are in force");
            Vec::new()
        })
    }

    /// Make `change` to the rows as they are now. Written to the file before it counts, so a failed write leaves
    /// the person's view and the file the same.
    pub(crate) fn change<R>(&mut self, change: impl FnOnce(&mut Vec<T>) -> Result<R, String>) -> Result<R, String> {
        let Some(path) = &self.path else {
            let mut next = self.kept.clone();
            let out = change(&mut next)?;
            self.kept = next;
            return Ok(out);
        };
        let failed = |e: std::io::Error| format!("couldn't save {}: {e}; nothing was changed", path.display());
        let _held = lock(path).map_err(failed)?;
        let before: Vec<T> = read(path).map_err(failed)?;
        let mut next = before.clone();
        let out = change(&mut next)?;
        if next != before {
            crate::server::browser_standing::write_rows(Some(path), &next)?;
        }
        Ok(out)
    }
}

fn read<T: DeserializeOwned>(path: &Path) -> std::io::Result<Vec<T>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    Ok(serde_json::from_slice(&bytes).unwrap_or_else(|e| {
        tracing::warn!(path = %path.display(), error = %e, "[browser-rows] the file is not rows; none are in force");
        Vec::new()
    }))
}

/// The lock every writer of `path` takes, held until the handle is dropped. It is on a file of its own, which stays:
/// the rows file is replaced at each write.
fn lock(path: &Path) -> std::io::Result<std::fs::File> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut name = path.as_os_str().to_owned();
    name.push(".lock");
    let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(PathBuf::from(name))?;
    file.lock()?;
    Ok(file)
}

/// The uid of the one agent `agent` names now.
pub(crate) fn uid_of(state: &AppState, agent: &str) -> Option<String> {
    match state.mstore.agent_defs_for_target(agent).as_deref() {
        Ok([only]) => Some(only.id.clone()),
        _ => None,
    }
}

/// Whether a row made for `row_uid` is for the agent `uid`. A row that records no uid is read by name alone.
pub(crate) fn same_agent(row_uid: Option<&str>, uid: Option<&str>) -> bool {
    row_uid.is_none_or(|row| uid == Some(row))
}
