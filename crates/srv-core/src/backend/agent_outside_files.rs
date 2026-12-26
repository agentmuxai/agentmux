// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What AgentMux keeps for an agent outside its folder (its MCP config for a user's project; for a folder a
//! container agent can write, also its settings, instructions and plugin) is in this version's data folder. After
//! an upgrade that folder starts without it, and a resume is not a launch, so a controller start writes again
//! what is gone. Rendering an agent's files is srv's, which installs it here once.

use std::sync::OnceLock;

use crate::backend::obj::MetaMapType;

type Restore = Box<dyn Fn(&MetaMapType) -> Result<(), String> + Send + Sync>;

static RESTORE: OnceLock<Restore> = OnceLock::new();

/// Set once, at srv's boot. The first call wins.
pub fn install(restore: impl Fn(&MetaMapType) -> Result<(), String> + Send + Sync + 'static) {
    let _ = RESTORE.set(Box::new(restore));
}

/// Called before a controller starts the agent of a pane with `meta`. Nothing where none is installed. `Err` says why
/// what was gone could not be written.
pub fn before_a_start(meta: &MetaMapType) -> Result<(), String> {
    RESTORE.get().map_or(Ok(()), |restore| restore(meta))
}
