// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Writes again, before a controller starts an agent, what AgentMux keeps for it outside its folder when that is
//! gone (`backend/agent_outside_files.rs`): an upgrade starts the version's data folder without it. It is rendered
//! as a launch renders it, and nothing of it goes into the agent's folder. The same step has the startup file in that
//! folder renewed for an agent that isn't Claude (`startup_file_at_start.rs`).

use std::sync::Arc;

use crate::backend::obj::{meta_get_string, MetaMapType};
use crate::backend::storage::store::Store;
use crate::backend::{host_agent_files, mcp_config_file};

/// Has every start of an agent of this srv restore what is missing, and renew the startup file of one that isn't
/// Claude (`startup_file_at_start.rs`).
pub(crate) fn install(mstore: Arc<Store>, id_store: Arc<Store>, identity_store: Arc<Store>) {
    crate::backend::agent_outside_files::install(move |meta| {
        match restore(&mstore, &id_store, &identity_store, meta) {
            Ok(true) => tracing::info!("agent files: written again outside the folder for a controller start"),
            Ok(false) => {}
            // An agent must start: it starts without them, as it would have.
            Err(e) => tracing::warn!(error = %e, "agent files: could not be written again outside the folder"),
        }
        if let Err(e) = super::startup_file_at_start::renew(&mstore, &id_store, &identity_store, meta) {
            tracing::warn!(error = %e, "startup file: could not be renewed for a start");
        }
    });
}

/// `Ok(true)` when something was missing and has been written; `Ok(false)` when nothing was, or the pane is of no
/// agent of ours, or its folder keeps its own files.
fn restore(mstore: &Store, id_store: &Store, identity_store: &Store, meta: &MetaMapType) -> Result<bool, String> {
    let agent = mcp_config_file::agent_of(meta);
    let folder = meta_get_string(meta, "cmd:cwd", "");
    if agent.is_empty() || folder.trim().is_empty() {
        return Ok(false);
    }
    let Some(def) = mstore.agent_def_get(&agent).map_err(|e| e.to_string())? else { return Ok(false) };
    let folder = crate::backend::base::expand_home_dir_safe(&folder);
    if !folder.is_dir() {
        return Ok(false);
    }
    let folder = folder.to_string_lossy().into_owned();
    let on_host = !def.runtime().is_container();
    // The folder of its own a host agent has where a container agent can write its working folder.
    let own = if on_host { host_agent_files::dir_of(&folder, &agent) } else { None };
    let config = match &own {
        Some(own) => own.join(agentmux_common::mcp_config_path::RELOCATED_MCP_JSON),
        None => match mcp_config_file::relocated_path(&folder, &agent) {
            Some(config) => config,
            // AgentMux's own folder: the config is in it, and stays.
            None => return Ok(false),
        },
    };
    let settings_missing = own.as_deref().is_some_and(|own| !host_agent_files::settings_path(own).is_file());
    // The Claude settings (AgentMux's hooks among them) kept outside a user's project, which a host agent's turn is
    // given with `--settings`. An agent with a folder of its own has them there.
    let settings = mcp_config_file::relocated_settings_path(&folder, &agent)
        .filter(|path| on_host && own.is_none() && !path.is_file() && !project_has_our_hooks(&folder));
    if config.is_file() && !settings_missing && settings.is_none() {
        return Ok(false);
    }
    let name = meta_get_string(meta, "agentName", "");
    let name = Some(name.as_str()).filter(|name| !name.trim().is_empty());
    let files = super::picker_config::launch_files(mstore, id_store, identity_store, &agent, name, &folder)?;
    if own.is_some() {
        return host_agent_files::write(&folder, &agent, files.iter().map(|f| (f.path.as_str(), f.content.as_str())));
    }
    let rendered = |path: &str| files.iter().find(|f| f.path == path);
    let mut written = false;
    if let Some(file) = rendered(mcp_config_file::MCP_JSON).filter(|_| !config.is_file()) {
        let content = if on_host { mcp_config_file::host_content(&folder, file.content.clone()) } else { file.content.clone() };
        mcp_config_file::write_relocated(&config, &content).map_err(|e| format!("failed to write the agent's MCP config: {e}"))?;
        written = true;
    }
    if let Some((path, file)) = settings.zip(rendered(".claude/settings.json")) {
        mcp_config_file::write_relocated(&path, &file.content).map_err(|e| format!("failed to write the agent's Claude settings: {e}"))?;
        written = true;
    }
    Ok(written)
}

/// Whether the project's own Claude settings still hold the hooks an earlier AgentMux wrote there (an agent last
/// launched before they moved out). Its settings are not written beside then: the hooks would run twice.
fn project_has_our_hooks(folder: &str) -> bool {
    std::fs::read_to_string(std::path::Path::new(folder).join(".claude").join("settings.json"))
        .is_ok_and(|text| crate::backend::claude_project_settings::without_our_hooks(&text).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn store_with_agent(id: &str) -> Store {
        let store = Store::open_in_memory().unwrap();
        let mut def = crate::backend::storage::agents::test_agent_def(id, id, "claude", "host", 1, "");
        store.agent_def_insert(&mut def).unwrap();
        store
    }

    fn pane(agent: &str, folder: &str) -> MetaMapType {
        [("agentId", json!(agent)), ("cmd:cwd", json!(folder))].into_iter().map(|(k, v)| (k.to_string(), v)).collect()
    }

    /// The version's data folder is empty, as after an upgrade.
    #[test]
    fn a_start_writes_the_config_an_upgrade_left_behind_and_nothing_into_the_project() {
        let (data, project) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let store = store_with_agent("of-1");
        let dir = project.path().to_string_lossy().into_owned();
        let meta = pane("of-1", &dir);
        mcp_config_file::with_data_home(data.path(), || {
            assert_eq!(restore(&store, &store, &store, &meta), Ok(true));
            let config = mcp_config_file::relocated_path(&dir, "of-1").unwrap();
            assert!(std::fs::read_to_string(&config).unwrap().contains("agentmux"));
            let settings = mcp_config_file::relocated_settings_path(&dir, "of-1").unwrap();
            let hooks = std::fs::read_to_string(&settings).unwrap();
            assert!(hooks.contains("agentmux-bashwrap hook"), "{hooks}");
            assert_eq!(std::fs::read_dir(project.path()).unwrap().count(), 0, "nothing is written into the project");
            // The settings alone gone: written again, and the config left as it is.
            std::fs::remove_file(&settings).unwrap();
            assert_eq!(restore(&store, &store, &store, &meta), Ok(true));
            assert!(settings.is_file());
            // What is there is left alone.
            std::fs::write(&config, "as the start left it").unwrap();
            assert_eq!(restore(&store, &store, &store, &meta), Ok(false));
            assert_eq!(std::fs::read_to_string(&config).unwrap(), "as the start left it");
            // A project that still holds the earlier hooks runs them itself: none are added beside.
            std::fs::create_dir_all(project.path().join(".claude")).unwrap();
            std::fs::write(project.path().join(".claude").join("settings.json"), &hooks).unwrap();
            std::fs::remove_file(&settings).unwrap();
            assert_eq!(restore(&store, &store, &store, &meta), Ok(false));
            assert!(!settings.is_file());
        });
    }

    #[test]
    fn a_start_in_a_folder_a_container_agent_can_write_brings_back_the_settings_too() {
        let (data, project) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let store = store_with_agent("of-2");
        let dir = project.path().to_string_lossy().into_owned();
        let meta = pane("of-2", &dir);
        mcp_config_file::with_data_home(data.path(), || {
            crate::backend::mcp_folder_rule::mark(&dir);
            assert_eq!(restore(&store, &store, &store, &meta), Ok(true));
            let own = host_agent_files::dir_of(&dir, "of-2").unwrap();
            assert!(host_agent_files::settings_path(&own).is_file());
            assert!(mcp_config_file::host_config_path(&dir, "of-2").is_file());
            assert_eq!(std::fs::read_dir(project.path()).unwrap().count(), 0, "nothing is written into the folder");
            assert_eq!(restore(&store, &store, &store, &meta), Ok(false));
        });
    }

    #[test]
    fn a_pane_of_no_agent_or_of_one_in_agentmuxs_own_folder_gets_nothing() {
        let data = tempfile::tempdir().unwrap();
        let store = store_with_agent("of-3");
        let own_folder = data.path().join("agents").join("of-3");
        std::fs::create_dir_all(&own_folder).unwrap();
        mcp_config_file::with_data_home(data.path(), || {
            let dir = own_folder.to_string_lossy().into_owned();
            assert_eq!(restore(&store, &store, &store, &pane("of-3", &dir)), Ok(false));
            assert_eq!(restore(&store, &store, &store, &pane("no-such-agent", &dir)), Ok(false));
            assert_eq!(restore(&store, &store, &store, &MetaMapType::new()), Ok(false));
        });
    }
}
