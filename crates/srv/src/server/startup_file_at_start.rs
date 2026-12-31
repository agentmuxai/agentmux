// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Renews the startup file (`AGENTS.md` and the like) of an agent that isn't Claude before each start: it holds the
//! rules of the day it was written, and a restart is not a launch. `startup_refresh` keeps Claude's current.

use crate::backend::agent_config::{write_claude_md_respecting_ownership, write_startup_instructions_respecting_existing};
use crate::backend::obj::{meta_get_string, MetaMapType};
use crate::backend::storage::store::Store;
use crate::backend::{mcp_config_file, mcp_folder_rule, providers, startup_fit};

/// Writes the startup file of the agent of a pane with `meta` as a launch does: a person's own file, and their lines
/// in ours, stay. `Ok(false)` when the pane has none of ours to renew.
pub(super) fn renew(mstore: &Store, id_store: &Store, identity_store: &Store, meta: &MetaMapType) -> Result<bool, String> {
    let agent = mcp_config_file::agent_of(meta);
    let folder = meta_get_string(meta, "cmd:cwd", "");
    if agent.is_empty() || folder.trim().is_empty() {
        return Ok(false);
    }
    let Some(def) = mstore.agent_def_get(&agent).map_err(|e| e.to_string())? else { return Ok(false) };
    if providers::resolve_provider_alias(&id_store.resolve_effective_provider_id(&def)) == "claude" {
        return Ok(false);
    }
    let folder = crate::backend::base::expand_home_dir_safe(folder.trim());
    // A host agent is given nothing in a folder a container agent can write.
    if !folder.is_dir() || mcp_folder_rule::folder_of(meta).is_some() {
        return Ok(false);
    }
    let name = meta_get_string(meta, "agentName", "");
    let name = Some(name.as_str()).filter(|name| !name.trim().is_empty());
    let files = super::picker_config::launch_files(mstore, id_store, identity_store, &agent, name, &folder.to_string_lossy())?;
    let mut any = false;
    for file in &files {
        let written = if file.path == "CLAUDE.md" {
            write_claude_md_respecting_ownership(&folder, &file.content)
        } else if providers::is_known_startup_instructions_filename(&file.path) || startup_fit::is_startup_overflow_filename(&file.path) {
            write_startup_instructions_respecting_existing(&folder, &file.path, &file.content)
        } else {
            continue;
        };
        written.map_err(|e| format!("failed to write {}: {e}", file.path))?;
        any = true;
    }
    Ok(any)
}

#[cfg(test)]
#[path = "startup_file_at_start_tests.rs"]
mod tests;
