// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Renews the startup file (`AGENTS.md` and the like) of an agent that isn't Claude before each start: it holds the
//! rules of the day it was written, and a restart is not a launch. `startup_refresh` keeps Claude's current.

use std::path::Path;

use crate::backend::agent_config::{
    clear_other_earlier_texts, replace_earlier_text, write_claude_md_respecting_ownership, write_startup_instructions_respecting_existing,
};
use crate::backend::global_recipient::Recipient;
use crate::backend::obj::{meta_get_string, Block, MetaMapType};
use crate::backend::remote::ConnTarget;
use crate::backend::rpc_types::AgentConfigFile;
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
    let Some(mut def) = mstore.agent_def_get(&agent).map_err(|e| e.to_string())? else { return Ok(false) };
    def.provider = id_store.resolve_effective_provider_id(&def);
    if providers::resolve_provider_alias(&def.provider) == "claude" {
        return Ok(false);
    }
    let limited = Recipient::for_agent(mstore, &def).is_limited();
    let folder = crate::backend::base::expand_home_dir_safe(folder.trim());
    // On another computer or in WSL, the same path here is some other folder.
    let here = matches!(ConnTarget::parse(&meta_get_string(meta, "connection", "")), Ok(ConnTarget::Local));
    // A host agent is given nothing in a folder a container agent can write.
    if !here || !folder.is_dir() || mcp_folder_rule::folder_of(meta).is_some() {
        if limited {
            tracing::warn!(agent_id = %agent, folder = %folder.display(), "startup file: not a folder it is renewed in; what a limited agent was given there before stays");
        }
        return Ok(false);
    }
    let name = meta_get_string(meta, "agentName", "");
    let name = Some(name.as_str()).filter(|name| !name.trim().is_empty());
    // Rendered for this agent, so one on a limited provider gets only the entries marked for it.
    let mut files = super::picker_config::launch_files(mstore, id_store, identity_store, &agent, name, &folder.to_string_lossy())?;
    files.retain(|f| f.path == "CLAUDE.md" || providers::is_known_startup_instructions_filename(&f.path) || startup_fit::is_startup_overflow_filename(&f.path));
    let stays = |what: &str, why: &str| tracing::warn!(agent_id = %agent, folder = %folder.display(), "startup file: {what} was not cleared of earlier text: {why}");
    // Before the write, which keeps what it takes for a person's lines: a limited agent is to find no text in its
    // folder that was composed for it before.
    for file in files.iter().filter(|_| limited) {
        if let Err(e) = replace_earlier_text(&folder, &file.path, Some(&file.content)) {
            stays(&file.path, &e.to_string());
        }
    }
    let written: Vec<Result<(), String>> = files.iter().map(|file| write(&folder, file)).collect();
    if limited && another_agents_folder(mstore, &agent, &folder) {
        stays("the rest of the folder", "another agent has a pane there");
    } else if limited {
        let current: Vec<(&str, &str)> = files.iter().map(|f| (f.path.as_str(), f.content.as_str())).collect();
        let reads = providers::get_provider(&def.provider).map(|p| p.native_instruction_sources).unwrap_or_default();
        for (what, why) in clear_other_earlier_texts(&folder, &current, reads) {
            stays(&what, &why.to_string());
        }
    }
    written.into_iter().collect::<Result<Vec<()>, String>>()?;
    Ok(!files.is_empty())
}

fn write(folder: &Path, file: &AgentConfigFile) -> Result<(), String> {
    let written = if file.path == "CLAUDE.md" {
        write_claude_md_respecting_ownership(folder, &file.content)
    } else {
        write_startup_instructions_respecting_existing(folder, &file.path, &file.content)
    };
    written.map_err(|e| format!("failed to write {}: {e}", file.path))
}

/// Whether a pane of another agent has `folder`: the files there may be that agent's.
fn another_agents_folder(mstore: &Store, agent: &str, folder: &Path) -> bool {
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let here = real(folder);
    // Not known counts as yes: nothing of another agent's is taken.
    let Ok(blocks) = mstore.get_all::<Block>() else { return true };
    blocks.iter().any(|block| {
        let (other, cwd) = (mcp_config_file::agent_of(&block.meta), meta_get_string(&block.meta, "cmd:cwd", ""));
        !other.is_empty() && other != agent && !cwd.trim().is_empty() && real(&crate::backend::base::expand_home_dir_safe(cwd.trim())) == here
    })
}

#[cfg(test)]
#[path = "startup_file_at_start_tests.rs"]
mod tests;
