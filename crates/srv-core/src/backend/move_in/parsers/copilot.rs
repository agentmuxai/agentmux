// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! GitHub Copilot CLI's session data: `~/.copilot/session-state/<session>/`, one directory per session.
//! The format is documented but versioned, so a directory this build does not recognise is listed with
//! its reason rather than guessed at (§6.3).

use std::path::{Path, PathBuf};

use crate::backend::move_in::session::Session;

pub fn session_dirs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.push(path);
        }
    }
}

pub fn parse(_dir: &Path) -> Result<Vec<Session>, String> {
    Err("the session format is not pinned for this build".to_string())
}
