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

/// Remember a refusal in `blocked.json` and say it. The exit code is 0.
pub fn note_refusal(paths: &DataPaths, blocked: &state::Blocked) -> i32 {
    if let Err(e) = state::write_blocked(&paths.instance_dir, blocked) {
        warn!("cannot write the note about this ({e})");
    }
    warn!("{}", blocked.sentence());
    0
}
