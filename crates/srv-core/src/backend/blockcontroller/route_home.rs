// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A config folder of one agent's own, for a harness that takes its model route from files there: the account's folder
//! is shared by every agent of the account, so one agent's route must not be written where another reads.

use std::path::{Path, PathBuf};

/// `<the account's folder>/agents/<the agent's uid>`; `None` for a uid that leaves nothing to name a folder by.
pub(super) fn of_agent(shared: &str, uid: &str) -> Option<PathBuf> {
    let key: String = uid.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).take(64).collect();
    (!key.is_empty()).then(|| Path::new(shared).join("agents").join(key))
}
