// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A server that does not start because of another AgentMux on this computer: the note it leaves for `start`, `setup`, `status`
//! and `doctor`, and the exit code, which is 0, because a service starts a server again after any other exit and these refusals
//! do not clear until the other AgentMux is closed. The next `agentmux start`, or the next login, tries again.

use agentmux_common::DataPaths;

use crate::{state, VERSION};

/// The AgentMux desktop app `owner` runs on this computer, and there is one AgentMux per computer, so this server does not start.
pub fn refused_beside_desktop(paths: &DataPaths, owner: &str) -> i32 {
    note_refusal(paths, &state::Blocked { owner: owner.to_string(), reason: String::new(), version: VERSION.to_string(), since_unix: agentmux_common::time::now_secs_u64(), desktop: true })
}

/// Another AgentMux of a different version holds the shared folder, so this version's data cannot be prepared and the
/// server does not start. Say so, and remember it (`blocked.json`) for `start`, `setup`, `status` and `doctor`. The exit
/// code is 0: a service restarts a server that exits non-zero, and this refusal does not clear until that AgentMux is
/// closed, so restarting would only fill the log every few seconds. The next `agentmux start`, or the next login, tries again.
pub fn refused_beside_another(paths: &DataPaths) -> i32 {
    let held = std::fs::read_to_string(state::log_path(&paths.instance_dir))
        .ok()
        .and_then(|log| state::last_lines(&log, 40).iter().rev().find_map(|l| agentmux_common::srv_stderr::parse_shared_folder_held_line(l)));
    let (owner, reason) = held.unwrap_or_else(|| ("another AgentMux".to_string(), String::new()));
    let blocked = state::Blocked { owner, reason, version: VERSION.to_string(), since_unix: agentmux_common::time::now_secs_u64(), desktop: false };
    note_refusal(paths, &blocked)
}

/// Remember a refusal in `blocked.json` and say it. The exit code is 0.
pub fn note_refusal(paths: &DataPaths, blocked: &state::Blocked) -> i32 {
    if let Err(e) = state::write_blocked(&paths.instance_dir, blocked) {
        warn!("cannot write the note about this ({e})");
    }
    warn!("{}", blocked.sentence());
    0
}
