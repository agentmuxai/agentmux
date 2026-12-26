// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What `writeagentconfig` (the window's Launch) writes for an agent, before it is written: the files the
//! window built, with what srv adds to them. The catalog's MCP servers go into `.mcp.json`
//! ([`mcp_launch::add_to_files`]), the launch's agent id and signing keys
//! ([`mcp_json_identity::finish_launch`]), and Global Memory and the agent's picked bundles into the startup
//! file ([`inject_global_bundles`]). Pure, so a test can render a launch without a socket or a disk: the
//! parity test (`agent_config_parity_tests`) compares it with `agent.open`'s.

use std::sync::Arc;

use crate::backend::rpc_types::AgentConfigFile;
use crate::backend::storage::store::Store;

use super::app_api::agent_config_render::render_agent_config_files;
use super::editor_handlers::inject_global_bundles;

/// `files` as the window sent them, with what srv adds for `agent_id` launched as `agent_mode`
/// (`host` or `container`). Keys go only when `hands_out_keys` (the window, proven by its host) and the
/// agent is not a container agent.
pub(crate) fn picker_files(
    mut files: Vec<AgentConfigFile>,
    mstore: &Arc<Store>,
    id_store: &Arc<Store>,
    identity_store: &Arc<Store>,
    agent_id: Option<&str>,
    agent_mode: &str,
    hands_out_keys: bool,
) -> Vec<AgentConfigFile> {
    // The bundles picked for the agent go into its startup file after Global Memory. An older frontend
    // sends no agent id: then there are none.
    let agent_block = agent_id
        .filter(|id| !id.is_empty())
        .map(|id| {
            crate::backend::storage::format_agent_bundle_block(&crate::backend::storage::agent_picked_bundles(
                mstore, id_store, id,
            ))
        })
        .unwrap_or_default();
    // The agent's catalog servers, as `agent.open` gives them.
    let runtime = crate::backend::runtime_adapter::RuntimeKind::of_agent_mode(agent_mode);
    let container = runtime.is_container();
    crate::backend::mcp_launch::add_to_files(&mut files, mstore, identity_store, agent_id, container);
    // The launch's .mcp.json signs as the definition's agent; the window's launch also carries that
    // agent's signing keys, never a container agent's.
    crate::backend::mcp_json_identity::finish_launch(&mut files, mstore, agent_id, hands_out_keys && runtime.adapter().carries_signing_keys());
    // The startup file gets the same Global Memory `agent.open` puts in it. This RPC carries no provider
    // id, so a startup-instructions file is recognized by filename against the provider registry.
    let recipient = agent_id
        .filter(|id| !id.is_empty())
        .map(|id| crate::backend::global_recipient::Recipient::for_agent_id(mstore, id))
        .unwrap_or_default();
    // The factory rules for the agent's seat, between Global Memory and its picks, as `agent.open` puts them.
    let rules = agent_id.filter(|id| !id.is_empty()).map(|id| crate::backend::factory_rules::block_for(mstore, id, !recipient.is_limited()));
    let agent_block = crate::backend::storage::join_startup_blocks(&rules.unwrap_or_default(), &agent_block);
    for file in &mut files {
        if file.path == "CLAUDE.md" || crate::backend::providers::is_known_startup_instructions_filename(&file.path) {
            file.content = inject_global_bundles(&file.content, id_store, agent_mode, &agent_block, &recipient);
        }
    }
    files
}

/// The files the window's Launch writes for `agent_id` into `work_dir`, rendered in Rust exactly as `agent.open`
/// renders them ([`render_agent_config_files`]), so the window sends no file content of its own. `instance_name`
/// is the launch's name for the agent (a modal-supplied one), `None` for the agent's own. The launch's folder is
/// its own (allocated or named by the caller), unless it is recorded as the fallback folder of a name the agent has or
/// had. Whether the agent is a container agent is the definition's (`agent_type`), as in `agent.open`.
pub(crate) fn launch_files(
    mstore: &Store,
    id_store: &Store,
    identity_store: &Store,
    agent_id: &str,
    instance_name: Option<&str>,
    work_dir: &str,
) -> Result<Vec<AgentConfigFile>, String> {
    let mut agent = mstore
        .agent_def_get(agent_id)
        .map_err(|e| format!("failed to read agent {agent_id}: {e}"))?
        .ok_or_else(|| format!("unknown agent {agent_id}"))?;
    // The agent's own provider, or its bundle's when it has none, as `agent.open` settles it (from `id_store`, never
    // `mstore`): the startup file's name depends on it.
    agent.provider = id_store.resolve_effective_provider_id(&agent);
    let display_name = instance_name.map(str::trim).filter(|n| !n.is_empty()).unwrap_or(&agent.name);
    let slug = if agent.slug.is_empty() { agentmux_common::slug::definition_slug(&agent.name) } else { agent.slug.clone() };
    let shared = mstore.is_recorded_fallback_folder(&agent.id, work_dir);
    let files = render_agent_config_files(mstore, id_store, identity_store, &agent, display_name, &slug, work_dir, shared);
    Ok(files.into_iter().map(|f| AgentConfigFile { path: f.filename, content: f.content }).collect())
}

/// The files `writeagentconfig` writes into `work_dir`: rendered from the agent's definition when the window asks
/// (`render_from_agent`; after the folder is allocated, so the files name the folder they are in), otherwise the
/// ones the caller sent with what srv adds to them ([`picker_files`]).
pub(crate) fn files_to_write(
    sent: Vec<AgentConfigFile>,
    mstore: &Arc<Store>,
    id_store: &Arc<Store>,
    identity_store: &Arc<Store>,
    cmd: &crate::backend::rpc_types::CommandWriteAgentConfigData,
    agent_mode: &str,
    hands_out_keys: bool,
    work_dir: &str,
) -> Result<Vec<AgentConfigFile>, String> {
    if !cmd.render_from_agent {
        return Ok(picker_files(sent, mstore, id_store, identity_store, cmd.agent_id.as_deref(), agent_mode, hands_out_keys));
    }
    let agent_id = render_request_agent(mstore, cmd, hands_out_keys)?;
    // An agent that has run and has no folder on record goes on in the default one of its name. The launch saves it next.
    if !cmd.auto_allocate {
        mstore.note_default_folder(&agent_id, work_dir).map_err(|e| format!("failed to record the folder of agent {agent_id}: {e}"))?;
    }
    launch_files(mstore, id_store, identity_store, &agent_id, cmd.instance_name.as_deref(), work_dir)
}

/// A request without `render_from_agent` is not checked here. Otherwise, as [`render_request_agent`].
pub(crate) fn check_render_request(
    mstore: &Store,
    cmd: &crate::backend::rpc_types::CommandWriteAgentConfigData,
    hands_out_keys: bool,
) -> Result<(), String> {
    if cmd.render_from_agent {
        render_request_agent(mstore, cmd, hands_out_keys)?;
    }
    Ok(())
}

/// The agent a `render_from_agent` request names, or why it is refused: only the window may ask, and it must name an
/// agent that exists. Checked before the working folder is allocated, so a refused request leaves no folder behind.
pub(crate) fn render_request_agent(
    mstore: &Store,
    cmd: &crate::backend::rpc_types::CommandWriteAgentConfigData,
    hands_out_keys: bool,
) -> Result<String, String> {
    if !hands_out_keys {
        return Err("FORBIDDEN: only the AgentMux window renders an agent's launch files".to_string());
    }
    let id = cmd.agent_id.as_deref().map(str::trim).filter(|id| !id.is_empty()).ok_or("render_from_agent needs an agent_id")?;
    match mstore.agent_def_get(id) {
        Ok(Some(_)) => Ok(id.to_string()),
        Ok(None) => Err(format!("unknown agent {id}")),
        Err(e) => Err(format!("failed to read agent {id}: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(agent_id: &str) -> crate::backend::rpc_types::CommandWriteAgentConfigData {
        serde_json::from_value(serde_json::json!({
            "working_dir": "w", "files": [], "auto_allocate": false, "agent_id": agent_id, "render_from_agent": true
        }))
        .unwrap()
    }

    #[test]
    fn only_the_window_renders_an_agents_launch_files() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let refused = files_to_write(Vec::new(), &store, &store, &store, &cmd("someone"), "host", false, "w");
        assert!(refused.unwrap_err().starts_with("FORBIDDEN"), "an agent connection must not render launch files");
    }

    #[test]
    fn rendering_without_an_agent_id_fails_instead_of_writing_nothing() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let err = files_to_write(Vec::new(), &store, &store, &store, &cmd(""), "host", true, "w").unwrap_err();
        assert!(err.contains("needs an agent_id"), "{err}");
    }

    #[test]
    fn rendering_an_unknown_agent_fails_instead_of_writing_nothing() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let err = files_to_write(Vec::new(), &store, &store, &store, &cmd("no-such-agent"), "host", true, "w").unwrap_err();
        assert!(err.contains("unknown agent"), "{err}");
    }

    #[test]
    fn a_launch_into_the_fallback_folder_a_rename_recorded_turns_automatic_memory_off() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let mut agent = crate::backend::storage::agents::test_agent_def("a1", "Winny", "claude", "host", 1, "");
        // What a rename stores: the name's fallback folder written out.
        agent.working_directory = "~/.agentmux/agents/winny".into();
        store.agent_def_insert(&mut agent).unwrap();
        let record = crate::backend::storage::store::AgentContent {
            agent_id: "a1".into(),
            content_type: crate::backend::storage::agents::FALLBACK_FOLDER_CONTENT.into(),
            content: agent.working_directory.clone(),
            updated_at: 1,
        };
        let root = tempfile::tempdir().unwrap();
        let memory_off = |folder: &str| {
            let dir = root.path().join("agents").join(folder);
            let files = launch_files(&store, &store, &store, "a1", None, &dir.to_string_lossy()).unwrap();
            files.iter().any(|f| f.path.contains("settings") && f.content.contains("autoMemoryEnabled"))
        };
        assert!(!memory_off("winny"), "the same folder without a rename's record is the agent's own");
        store.agent_content_set(&record).unwrap();
        assert!(memory_off("winny"), "every launch under the name writes here");
        assert!(!memory_off("winny-2"), "a folder a launch allocated is its own");
    }

    /// An agent of an earlier version ran in the default folder and has none on record. Opened from My Agents it goes on there,
    /// and the launch saves that folder: it still is the one that every agent of the name shares.
    #[test]
    fn the_default_folder_the_window_opens_an_agent_in_is_known_as_the_default_one() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let folder = crate::backend::base::expand_home_dir_safe("~/.agentmux/agents/winny").to_string_lossy().to_string();
        let stored = |id: &str, own: &str| {
            let mut agent = crate::backend::storage::agents::test_agent_def(id, "Winny", "claude", "host", 1, "");
            agent.working_directory = own.to_string();
            store.agent_def_insert(&mut agent).unwrap();
        };
        stored("has-run", "");
        stored("first-open", "");
        stored("own-folder", &folder);
        let memory_off = |id: &str, allocated: bool| {
            let mut c = cmd(id);
            c.auto_allocate = allocated;
            let files = files_to_write(Vec::new(), &store, &store, &store, &c, "host", true, &folder).unwrap();
            files.iter().any(|f| f.path.contains("settings") && f.content.contains("autoMemoryEnabled"))
        };

        assert!(memory_off("has-run", false), "the launch that saves the folder");
        assert!(store.instance_record_launch("has-run", "block-1", 1, &folder).unwrap());
        assert_eq!(store.agent_def_get("has-run").unwrap().unwrap().working_directory, folder);
        assert!(memory_off("has-run", false), "and the ones after it");
        assert!(!memory_off("first-open", true), "a folder allocated for the launch is the agent's own");
        assert!(!memory_off("own-folder", false), "so is one the agent already had on record");
    }

    #[test]
    fn without_the_flag_the_sent_files_are_written_as_before() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let mut c = cmd("someone");
        c.render_from_agent = false;
        let sent = vec![AgentConfigFile { path: "notes.txt".into(), content: "x".into() }];
        let files = files_to_write(sent, &store, &store, &store, &c, "host", true, "w").unwrap();
        assert!(files.iter().any(|f| f.path == "notes.txt" && f.content == "x"));
    }

    #[test]
    fn an_agent_with_no_provider_of_its_own_gets_its_bundles_startup_file() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store
            .bundle_upsert(&crate::backend::storage::bundles::Bundle {
                id: "b1".into(),
                name: "b1".into(),
                description: String::new(),
                is_blank: false,
                is_global: false,
                provider: "gemini".into(),
                model: String::new(),
                instructions: String::new(),
                instructions_by_provider: "{}".into(),
                context_files: "[]".into(),
                mcp_servers: "[]".into(),
                skills: "[]".into(),
                sort_order: 0,
                created_at: 0,
                updated_at: 0,
                is_system: false,
            })
            .unwrap();
        let mut def = crate::backend::storage::agents::test_agent_def("pf", "Provider Fallback", "", "host", 1, "");
        def.memory_id = "b1".into();
        store.agent_def_insert(&mut def).unwrap();
        let files = launch_files(&store, &store, &store, "pf", None, "w").unwrap();
        assert!(files.iter().any(|f| f.path == "GEMINI.md"), "the window launched the bundle's provider: {:?}", files.iter().map(|f| &f.path).collect::<Vec<_>>());
    }
}
