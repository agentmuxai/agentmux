// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0


use std::sync::Arc;
use chrono::Utc;

use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::{
    COMMAND_LIST_AGENTS, COMMAND_CREATE_AGENT, COMMAND_UPDATE_AGENT,
    COMMAND_DELETE_AGENT, COMMAND_GET_AGENT_CONTENT, COMMAND_SET_AGENT_CONTENT,
    COMMAND_GET_ALL_AGENT_CONTENT,
    COMMAND_IMPORT_AGENT_FROM_CLAW, COMMAND_IMPORT_AGENTS, COMMAND_EXPORT_AGENTS,
    COMMAND_RESEED_AGENTS,
    COMMAND_CONTAINER_RUNTIME_AVAILABLE, COMMAND_CONTAINER_IMAGE_CHECK, COMMAND_UPDATE_CONTAINER,
    CommandUpdateContainerData, UpdateContainerResult,
    COMMAND_CLEAR_CONTAINER_CACHES, COMMAND_GET_CONTAINER_CACHES, COMMAND_GET_CONTAINER_LIMITS, COMMAND_SET_CONTAINER_LIMITS,
    CommandContainerCachesData, CommandGetContainerLimitsData, CommandSetContainerLimitsData,
    CommandContainerImageCheckData, ContainerImageCheckResult,
    CommandListAgentDefinitionsData,
    CommandContainerRuntimeAvailableData, CommandReseedAgentsData, CommandExportAgentsData,
    ContainerRuntimeAvailableResult, ReseedAgentsResult,
    CommandCreateAgentDefinitionData, CommandUpdateAgentDefinitionData, CommandDeleteAgentDefinitionData,
    CommandGetAgentContentData, CommandSetAgentContentData, CommandGetAllAgentContentData,
    CommandImportAgentFromClawData,
    CommandImportAgentDefinitionsData, ImportAgentDefinitionsResult,
    ExportAgentDefinitionsResult, AgentDefinitionExport, AgentSkillExport,
};
use crate::backend::storage::{AgentDefinition, AgentContent, AgentSkill};

use super::super::AppState;

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    register_definition_handlers(engine, state);
    register_container_handlers(engine, state);
    register_content_handlers(engine, state);
    register_import_export_handlers(engine, state);
}

fn register_definition_handlers(engine: &Arc<WshRpcEngine>, state: &AppState) {
    // listagents → return all agent definitions, optionally filtered by
    // `is_seeded`. Filter input is backward-compatible: callers that
    // pass `null` / `{}` (every existing caller) get the full list.
    // The two-tier picker (Phase 1) passes `{ is_seeded: 0 }` for the
    // "My Agents" section and `{ is_seeded: 1 }` for the "Templates"
    // section — see SPEC_AGENT_PICKER_TWO_TIER_2026_05_24.md.
    //
    // Phase 2 (Q2 Decision Y — hide templates): templates with
    // `user_hidden = 1` are filtered out by default. Callers that want
    // them back (the settings panel's "Hidden templates" surface) pass
    // `include_hidden: true`. Hide filter applies ONLY to templates —
    // user-owned definitions are unaffected (their `user_hidden` is
    // always 0 by backend invariant; `agent_def_set_hidden` rejects
    // non-template ids).
    let mstore_lfa = state.mstore.clone();
    // NOT migrated to `register_typed`, deliberately. `register_typed`
    // deserializes the payload strictly and answers Err on failure, but this
    // command tolerates a null/malformed body on purpose: older clients never
    // sent one, and the server defaults a missing `data` field to
    // `Value::Null`, which cannot deserialize into a struct. Typing it would
    // turn "older client asks for the unfiltered list" into an RPC error.
    //
    // Same rule as `bundle.validate` and `widget.health`: a handler that
    // deliberately accepts loose input keeps its `Value` request. Its RESPONSE
    // is still `Vec<AgentDefinition>`, which IS generated -- that is where the
    // drift risk lived.
    engine.register_typed(COMMAND_LIST_AGENTS, move |data: serde_json::Value, _ctx| {
        list_agents(data, mstore_lfa.clone())
    });

    // createagent → insert new agent, broadcast agents:changed
    let mstore_cfa = state.mstore.clone();
    let broker_cfa = state.broker.clone();
    engine.register_typed(COMMAND_CREATE_AGENT, move |cmd: CommandCreateAgentDefinitionData, ctx| {
        create_agent(cmd, mstore_cfa.clone(), broker_cfa.clone(), is_the_window(&ctx))
    });

    // updateagent → update existing agent, broadcast agents:changed
    let mstore_ufa = state.mstore.clone();
    let broker_ufa = state.broker.clone();
    engine.register_typed(COMMAND_UPDATE_AGENT, move |cmd: CommandUpdateAgentDefinitionData, ctx| {
        update_agent(cmd, mstore_ufa.clone(), broker_ufa.clone(), is_the_window(&ctx))
    });

    // deleteagent → delete agent by id, broadcast agents:changed
    let state_dfa = state.clone();
    engine.register_typed(
        COMMAND_DELETE_AGENT,
        move |cmd: CommandDeleteAgentDefinitionData, _ctx| {
            let state = state_dfa.clone();
            async move { delete_agent_definition(&state, &cmd.id, "deleteagent").await }
        },
    );
}

fn register_container_handlers(engine: &Arc<WshRpcEngine>, state: &AppState) {
    // containerruntimeavailable → does the Docker DAEMON answer a ping
    // right now? Returns `{ available: bool }`. The create-from-template
    // modal (via the frontend's shared toolchain-capabilities store) uses
    // this to gate/default the container runtime. Distinct from
    // `resolvecli docker`, which only confirms the CLI binary is on PATH —
    // that false-positives when Docker is installed but the daemon is
    // stopped, steering users into a container agent that can't start
    // (codex P1 on #1576). `ContainerRuntimeHandle::is_available()` retries
    // the connection on demand, so a daemon that came up or went down
    // since launch is reflected without an app restart.
    let container_manager_cra = state.container_manager.clone();
    engine.register_typed(
        COMMAND_CONTAINER_RUNTIME_AVAILABLE,
        move |_cmd: Option<CommandContainerRuntimeAvailableData>, _ctx| {
            let cm = container_manager_cra.clone();
            async move {
                let available = cm.is_available().await;
                let (runtime, detail) = if available {
                    (cm.runtime_label().await, None)
                } else {
                    (None, cm.missing_message())
                };
                Ok(ContainerRuntimeAvailableResult { available, runtime, detail })
            }
        },
    );

    // updatecontainer → remove the container so the next message starts it from the current
    // agent image; refused while a turn runs (`app_api::container_update`).
    let state_uc = state.clone();
    engine.register_typed(COMMAND_UPDATE_CONTAINER, move |cmd: CommandUpdateContainerData, _ctx| {
        let state = state_uc.clone();
        async move {
            let image_version = crate::server::app_api::container_update::update_for_block(&state, &cmd.block_id).await?;
            Ok(UpdateContainerResult { image_version })
        }
    });

    // getcontainerlimits / setcontainerlimits → a container agent's CPU and memory limits
    // (`app_api::container_limits`); the operator's client sets them, an agent uses MuxAPI.
    let state_gl = state.clone();
    engine.register_typed(COMMAND_GET_CONTAINER_LIMITS, move |cmd: CommandGetContainerLimitsData, _ctx| {
        let state = state_gl.clone();
        async move {
            let (uid, _def) = crate::server::app_api::container_limits::container_agent(&state, &cmd.agent_id).map_err(|(_, m)| m)?;
            crate::server::app_api::container_limits::view(&state, &uid, None).await.map_err(|(_, m)| m)
        }
    });
    let state_sl = state.clone();
    engine.register_typed(COMMAND_SET_CONTAINER_LIMITS, move |cmd: CommandSetContainerLimitsData, ctx| {
        let state = state_sl.clone();
        async move {
            ctx.operator_only("only the operator's client changes container limits here; an agent uses Agents set_container_limits")?;
            let (uid, def) = crate::server::app_api::container_limits::container_agent(&state, &cmd.agent_id).map_err(|(_, m)| m)?;
            let (memory, cpus) = (cmd.memory_mb.map(serde_json::Value::String), cmd.cpus.map(serde_json::Value::String));
            crate::server::app_api::container_limits::set(&state, &uid, &def, memory.as_ref(), cpus.as_ref(), "you")
                .await
                .map_err(|(_, m)| m)
        }
    });
    // getcontainercaches / clearcontainercaches → a container agent's cache volumes (`app_api::container_caches`);
    // the operator's client clears them, an agent uses MuxAPI.
    let state_gc = state.clone();
    engine.register_typed(COMMAND_GET_CONTAINER_CACHES, move |cmd: CommandContainerCachesData, _ctx| {
        let state = state_gc.clone();
        async move {
            let (uid, _def) = crate::server::app_api::container_limits::container_agent(&state, &cmd.agent_id).map_err(|(_, m)| m)?;
            crate::server::app_api::container_caches::view(&state, &uid).await.map_err(|(_, m)| m)
        }
    });
    let state_cc = state.clone();
    engine.register_typed(COMMAND_CLEAR_CONTAINER_CACHES, move |cmd: CommandContainerCachesData, ctx| {
        let state = state_cc.clone();
        async move {
            ctx.operator_only("only the operator's client clears a container's caches here; an agent uses Agents container_caches")?;
            let (uid, _def) = crate::server::app_api::container_limits::container_agent(&state, &cmd.agent_id).map_err(|(_, m)| m)?;
            crate::server::app_api::container_caches::clear(&state, &uid).await.map_err(|(_, m)| m)
        }
    });
    // containerimagecheck → can this image be had on this machine? Answers from
    // the daemon's own cache first, then an anonymous registry check, so the
    // create modal does not preselect a container that cannot start.
    let container_manager_cic = state.container_manager.clone();
    engine.register_typed(
        COMMAND_CONTAINER_IMAGE_CHECK,
        move |cmd: Option<CommandContainerImageCheckData>, _ctx| {
            let cm = container_manager_cic.clone();
            async move {
                let image = cmd.unwrap_or_default().image;
                let manager = cm.get().await;
                let status = crate::backend::container::image::check_image_access(manager.as_ref(), &image).await;
                Ok(ContainerImageCheckResult { status })
            }
        },
    );
}

fn register_content_handlers(engine: &Arc<WshRpcEngine>, state: &AppState) {
    // getagentcontent → return a single content blob for an agent
    let mstore_gfc = state.mstore.clone();
    engine.register_typed(
        COMMAND_GET_AGENT_CONTENT,
        move |cmd: CommandGetAgentContentData, _ctx| {
            let mstore = mstore_gfc.clone();
            async move {
                let content = mstore.agent_content_get(&cmd.agent_id, &cmd.content_type)
                    .map_err(|e| format!("getagentcontent: {e}"))?;
                // `Option<AgentContent>`, not a hand-serialized Value: the schema
                // registry records the Resp type, so serializing here would have it
                // record `Value` and leave this one endpoint outside the drift net.
                // Serializes identically -- `None` is JSON null, matching the stub's
                // `Promise<AgentContent | null>`.
                Ok(content)
            }
        },
    );

    // setagentcontent → upsert a content blob, broadcast agentcontent:changed
    let state_sfc = state.clone();
    engine.register_typed(
        COMMAND_SET_AGENT_CONTENT,
        move |cmd: CommandSetAgentContentData, _ctx| {
            let state = state_sfc.clone();
            async move {
                crate::server::app_api::agent_spawn::client_may_write_content(&cmd.content_type)
                    .map_err(|e| format!("setagentcontent: {e}"))?;
                let now = agentmux_common::time::now_ms();
                let mut content = AgentContent {
                    agent_id: cmd.agent_id,
                    content_type: cmd.content_type,
                    content: cmd.content,
                    updated_at: now,
                };
                if cmd.only_if_missing.unwrap_or(false) {
                    content.content = state.mstore.agent_content_give(&content).map_err(|e| format!("setagentcontent: {e}"))?;
                } else if content.content_type == crate::backend::agent_env::CONTENT_TYPE {
                    crate::server::app_api::agent_env::save_by_client(&state, &content).map_err(|e| format!("setagentcontent: {e}"))?;
                } else {
                    state.mstore.agent_content_set(&content).map_err(|e| format!("setagentcontent: {e}"))?;
                }
                state.broker.publish_event::<crate::backend::mps_events::AgentContentChanged>(&(), vec![], 0);
                Ok(content)
            }
        },
    );

    // getallagentcontent → return all content blobs for an agent
    let mstore_gafc = state.mstore.clone();
    engine.register_typed(
        COMMAND_GET_ALL_AGENT_CONTENT,
        move |cmd: CommandGetAllAgentContentData, _ctx| {
            let mstore = mstore_gafc.clone();
            async move {
                let contents = mstore.agent_content_get_all(&cmd.agent_id)
                    .map_err(|e| format!("getallagentcontent: {e}"))?;
                Ok(contents)
            }
        },
    );

    // ── Agent Import handler ───────────────────────────────────────────────

    // importagentfromclaw → read claw workspace, create agent + content
    let mstore_ifc = state.mstore.clone();
    let broker_ifc = state.broker.clone();
    engine.register_typed(COMMAND_IMPORT_AGENT_FROM_CLAW, move |cmd: CommandImportAgentFromClawData, _ctx| {
        import_agent_from_claw(cmd, mstore_ifc.clone(), broker_ifc.clone())
    });

    // reseedagents → delete all seeded agents and re-run seed from manifest
    let mstore_rsfa = state.mstore.clone();
    let broker_rsfa = state.broker.clone();
    engine.register_typed(
        COMMAND_RESEED_AGENTS,
        move |_cmd: Option<CommandReseedAgentsData>, _ctx| {
            let mstore = mstore_rsfa.clone();
            let broker = broker_rsfa.clone();
            async move {
                // Delete all previously seeded agents (cascade deletes content, skills, history)
                let deleted = mstore.agent_def_delete_seeded()
                    .map_err(|e| format!("reseedagents: delete seeded: {e}"))?;

                // Re-run seed
                let report = crate::backend::agent_seed::seed_agents(&mstore)
                    .map_err(|e| format!("reseedagents: seed: {e}"))?;

                broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0);
                Ok(ReseedAgentsResult {
                    deleted,
                    created: report.created,
                    skipped: report.skipped,
                })
            }
        },
    );
}

fn register_import_export_handlers(engine: &Arc<WshRpcEngine>, state: &AppState) {
    // importagents — bulk import from JSON export format
    let mstore_ifa = state.mstore.clone();
    let broker_ifa = state.broker.clone();
    engine.register_typed(COMMAND_IMPORT_AGENTS, move |cmd: CommandImportAgentDefinitionsData, _ctx| {
        import_agents(cmd, mstore_ifa.clone(), broker_ifa.clone())
    });

    // exportagents — export all agent definitions with content and skills
    let mstore_efa = state.mstore.clone();
    let id_store_efa = state.id_store.clone();
    engine.register_typed(COMMAND_EXPORT_AGENTS, move |_cmd: Option<CommandExportAgentsData>, _ctx| {
        export_agents(mstore_efa.clone(), id_store_efa.clone())
    });
}

async fn list_agents(
    data: serde_json::Value,
    mstore: Arc<crate::backend::storage::store::Store>,
) -> Result<Vec<AgentDefinition>, String> {
    // unwrap_or_default — both `null` and `{}` deserialize
    // to the default (no filter). Anything malformed falls
    // back to no-filter rather than erroring; older clients
    // never sent a body for this RPC and we can't know
    // which JSON shape they're on.
    let cmd: CommandListAgentDefinitionsData =
        serde_json::from_value(data).unwrap_or_default();
    let agents = mstore.agent_def_list().map_err(|e| format!("listagents: {e}"))?;
    let is_seeded_filter = cmd.is_seeded;
    let include_hidden = cmd.include_hidden;
    let filtered: Vec<_> = agents
        .into_iter()
        .filter(|a| match is_seeded_filter {
            Some(flag) => a.is_seeded == flag,
            None => true,
        })
        // Default behaviour: drop hidden templates. The
        // settings panel opts back in with include_hidden.
        // User-owned rows (is_seeded == 0) are never
        // hideable; the conditional below is a no-op for
        // them.
        .filter(|a| {
            include_hidden || a.is_seeded != 1 || a.user_hidden == 0
        })
        .collect();
    let mut filtered = filtered;
    // A spawned worker with no seat of its own shows its leader
    // as its lead (SPEC_AGENT_SEATS_IN_THE_UI_2026_10_23.md §2).
    crate::backend::agent_seat::apply_effective_seats(&mstore, &mut filtered);
    Ok(filtered)
}

/// Whether the call is the AgentMux window's own. It has no editor for an agent's folders to ask in: a host agent that
/// shares a folder with a container agent is asked about when it is opened (`folder_overlap`), so only a caller that is
/// not the window is refused when it saves one.
fn is_the_window(ctx: &crate::backend::rpc_types::RpcContext) -> bool {
    ctx.operator_only("").is_ok()
}

async fn create_agent(
    cmd: CommandCreateAgentDefinitionData,
    mstore: Arc<crate::backend::storage::store::Store>,
    broker: Arc<crate::backend::mps::Broker>,
    from_window: bool,
) -> Result<AgentDefinition, String> {
    let now = agentmux_common::time::now_ms();
    crate::backend::reserved_names::check_all(&[&cmd.name]).map_err(|e| format!("createagent: {e}"))?;
    // slug is empty here — agent_def_insert auto-derives it
    // from name AND collision-resolves AND mutates the
    // struct so we serialize the resolved value back to
    // the frontend (not "").
    let mut agent = AgentDefinition {
        id: uuid::Uuid::new_v4().to_string(),
        slug: String::new(),
        name: cmd.name,
        icon: cmd.icon,
        provider: cmd.provider,
        description: cmd.description,
        working_directory: cmd.working_directory,
        shell: cmd.shell,
        provider_flags: cmd.provider_flags,
        auto_start: cmd.auto_start,
        restart_on_crash: cmd.restart_on_crash,
        idle_timeout_minutes: cmd.idle_timeout_minutes,
        created_at: now,
        agent_type: cmd.agent_type,
        environment: cmd.environment,
        agent_bus_id: cmd.agent_bus_id,
        is_seeded: 0,
        accounts: String::new(),
        parent_id: String::new(),
        branch_label: String::new(),
        updated_at: now,
        user_hidden: 0,
        container_image: String::new(),
        container_volumes: "[]".to_string(),
        container_name: String::new(),
        // Inert (see the field's doc); always 0.
        use_ambient_login: 0,
        // Not settable via this RPC yet — only `agent.define`
        // (the App-API/MCP path) can set a model vendor override.
        model_vendor_base_url: String::new(),
        memory_id: String::new(),
        seat: None,
        steward: None,
        conversation_visibility: crate::backend::storage::agents::default_conversation_visibility(),
    };
    if !from_window {
        crate::backend::folder_overlap::check(&mstore, &agent, None).map_err(|e| format!("createagent: {e}"))?;
    }
    mstore.agent_def_insert(&mut agent).map_err(|e| format!("createagent: {e}"))?;
    // Assign the agent its display color at creation
    // (SPEC_AGENT_COLOR_2026_08_08.md). Best-effort: a failure
    // here shouldn't fail the create — agent.open assigns a
    // color on first open as the fallback.
    let _ = mstore.agent_content_set(&crate::backend::storage::store::AgentContent {
        agent_id: agent.id.clone(),
        content_type: "ui:color".to_string(),
        content: crate::backend::agent_color::color_for_new_agent(&mstore, &agent.id),
        updated_at: now,
    });
    broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0);
    Ok(agent)
}

async fn update_agent(
    cmd: CommandUpdateAgentDefinitionData,
    mstore: Arc<crate::backend::storage::store::Store>,
    broker: Arc<crate::backend::mps::Broker>,
    from_window: bool,
) -> Result<AgentDefinition, String> {
    // Fetch existing to preserve created_at
    let existing = mstore.agent_def_list().map_err(|e| format!("updateagent: {e}"))?;
    let old = existing.iter().find(|a| a.id == cmd.id)
        .ok_or_else(|| format!("updateagent: agent {} not found", cmd.id))?;
    // An agent that already has a reserved name keeps it; a new one is not given.
    if cmd.name != old.name {
        crate::backend::reserved_names::check_all(&[&cmd.name]).map_err(|e| format!("updateagent: {e}"))?;
    }
    crate::server::app_api::check_provider_unchanged(&old.id, &old.provider, &cmd.provider)
        .and_then(|()| crate::server::app_api::check_volumes(&cmd.container_volumes)).map_err(|e| format!("updateagent: {e}"))?;
    // Model vendor base URL: `None` (omitted) preserves the
    // stored value; `Some(url)` overrides it (including
    // `Some("")` to explicitly clear). Validated against the
    // (possibly also-updated) `cmd.provider` — same check
    // `agent.define` applies.
    let chosen_model_vendor_base_url = match &cmd.model_vendor_base_url {
        Some(url) => {
            crate::server::app_api::validate_vendor_base_url(&cmd.provider, url)
                .map_err(|e| format!("updateagent: {e}"))?;
            url.clone()
        }
        None => old.model_vendor_base_url.clone(),
    };
    let mut agent = updated_definition(cmd, old, chosen_model_vendor_base_url);
    if !from_window && crate::backend::folder_overlap::folders_changed(old, &agent) {
        crate::backend::folder_overlap::check(&mstore, &agent, None).map_err(|e| format!("updateagent: {e}"))?;
    }
    let found = mstore.agent_def_update(&mut agent).map_err(|e| format!("updateagent: {e}"))?;
    if !found {
        return Err(format!("updateagent: agent {} not found", agent.id));
    }
    crate::backend::mcp_folder_rule::mark_when_moved_to_the_host(old, &agent);
    // The seat `listagents` would show.
    agent.seat = crate::backend::agent_seat::effective_seat(&mstore, &agent);
    agent.steward = mstore.agent_steward_get(&agent.id).then_some(true);
    broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0);
    Ok(agent)
}

/// The definition an `updateagent` writes: the caller's fields over the stored row, keeping what the call does not carry.
fn updated_definition(
    cmd: CommandUpdateAgentDefinitionData,
    old: &AgentDefinition,
    chosen_model_vendor_base_url: String,
) -> AgentDefinition {
        // slug is preserved from the existing row — it's
        // immutable after creation. The update path never
        // accepts a new slug from the client.
        AgentDefinition {
            id: cmd.id,
            slug: old.slug.clone(),
            name: cmd.name,
            icon: cmd.icon,
            provider: cmd.provider,
            description: cmd.description,
            working_directory: cmd.working_directory,
            shell: cmd.shell,
            provider_flags: cmd.provider_flags,
            auto_start: cmd.auto_start,
            restart_on_crash: cmd.restart_on_crash,
            idle_timeout_minutes: cmd.idle_timeout_minutes,
            created_at: old.created_at,
            agent_type: cmd.agent_type,
            environment: cmd.environment,
            agent_bus_id: cmd.agent_bus_id,
            is_seeded: old.is_seeded,
            // Preserve existing accounts when the caller omits the field
            // (cmd.accounts defaults to "" via #[serde(default)]). Callers
            // that only update name/icon/etc. (AgentDefForm, AgentPicker rename)
            // don't carry accounts, so falling back to old.accounts prevents
            // silently wiping saved assignments.
            accounts: if cmd.accounts.is_empty() { old.accounts.clone() } else { cmd.accounts },
            // parent_id + branch_label describe provenance and
            // are immutable post-insert (forks are separate rows,
            // not in-place edits).
            parent_id: old.parent_id.clone(),
            branch_label: old.branch_label.clone(),
            // Placeholder — agent_def_update self-stamps the real
            // timestamp and writes it back into `agent` below, so
            // the response body carries the fresh value.
            updated_at: old.updated_at,
            // Preserve user_hidden — updateagent edits the
            // definition payload, not the per-user view-state
            // flag. Hide/unhide go through their dedicated RPCs
            // (`agentdefhide` / `agentdefunhide`). Phase 2 of
            // SPEC_AGENT_PICKER_TWO_TIER_2026_05_24.md.
            user_hidden: old.user_hidden,
            // Preserve existing container config when the caller omits the field
            // (cmd.container_image defaults to "" via #[serde(default)]). Callers
            // that only update name/icon/etc. (AgentDefForm) don't carry container
            // fields, so falling back to old values prevents silently wiping a
            // container agent's image and volumes — same guard as `accounts` above.
            container_image: if cmd.container_image.is_empty() { old.container_image.clone() } else { cmd.container_image },
            container_volumes: if cmd.container_volumes == "[]" { old.container_volumes.clone() } else { cmd.container_volumes },
            // container_name is server-managed; preserve the existing value.
            container_name: old.container_name.clone(),
            // Inert; carried over unchanged (see the field's doc).
            use_ambient_login: old.use_ambient_login,
            model_vendor_base_url: chosen_model_vendor_base_url,
            // Immutable post-insert, same as slug/parent_id/branch_label
            // above — agent_def_update's SET clause doesn't even
            // touch this column, but the in-memory struct still
            // needs the real value: it's what gets serialized back
            // to the frontend as the "updated" agent.
            memory_id: old.memory_id.clone(),
            // Not this RPC's: a seat is set only by `agent.setSeat`, and
            // the mirror write keeps the stored one whatever this says.
            seat: old.seat.clone(),
            steward: old.steward,
            // Not yet exposed by this RPC's own command schema
            // (CommandUpdateAgentData has no conversation_visibility
            // field) — preserve the existing value, same as
            // memory_id just above, rather than silently resetting
            // a configured agent back to the default on an
            // unrelated name/icon/accounts edit.
            conversation_visibility: old.conversation_visibility.clone(),
        }
}

async fn import_agent_from_claw(
    cmd: CommandImportAgentFromClawData,
    mstore: Arc<crate::backend::storage::store::Store>,
    broker: Arc<crate::backend::mps::Broker>,
) -> Result<AgentDefinition, String> {
    let workspace_path = std::path::Path::new(&cmd.workspace_path);
    if !workspace_path.exists() {
        return Err(format!("importagentfromclaw: path does not exist: {}", cmd.workspace_path));
    }
    crate::backend::reserved_names::check_all(&[&cmd.agent_name]).map_err(|e| format!("importagentfromclaw: {e}"))?;

    let now = agentmux_common::time::now_ms();

    // Detect provider from .claude/settings.json if present
    let mut provider = "claude".to_string();
    let settings_path = workspace_path.join(".claude").join("settings.json");
    if settings_path.exists() {
        if let Ok(settings_str) = std::fs::read_to_string(&settings_path) {
            if let Ok(settings) = serde_json::from_str::<serde_json::Value>(&settings_str) {
                if let Some(p) = settings.get("provider").and_then(|v| v.as_str()) {
                    provider = p.to_string();
                }
            }
        }
    }

    // Create the agent — slug is empty, agent_def_insert will
    // auto-derive from agent_name and mutate the struct
    // so the resolved slug is returned to the frontend.
    let mut agent = AgentDefinition {
        id: uuid::Uuid::new_v4().to_string(),
        slug: String::new(),
        name: cmd.agent_name.clone(),
        icon: "\u{2726}".to_string(),
        provider,
        description: format!("Imported from {}", cmd.workspace_path),
        working_directory: cmd.workspace_path.clone(),
        shell: String::new(),
        provider_flags: String::new(),
        auto_start: 0,
        restart_on_crash: 0,
        idle_timeout_minutes: 0,
        created_at: now,
        agent_type: "standalone".to_string(),
        environment: String::new(),
        agent_bus_id: String::new(),
        is_seeded: 0,
        accounts: String::new(),
        parent_id: String::new(),
        branch_label: String::new(),
        updated_at: now,
        user_hidden: 0,
        container_image: String::new(),
        container_volumes: "[]".to_string(),
        container_name: String::new(),
        use_ambient_login: 0,
        model_vendor_base_url: String::new(),
        memory_id: String::new(),
        seat: None,
        steward: None,
        conversation_visibility: crate::backend::storage::agents::default_conversation_visibility(),
    };
    mstore.agent_def_insert(&mut agent).map_err(|e| format!("importagentfromclaw: {e}"))?;

    // Read CLAUDE.md → agentmd content
    let claude_md_path = workspace_path.join("CLAUDE.md");
    if claude_md_path.exists() {
        if let Ok(content) = std::fs::read_to_string(&claude_md_path) {
            let fc = AgentContent {
                agent_id: agent.id.clone(),
                content_type: "agentmd".to_string(),
                content,
                updated_at: now,
            };
            let _ = mstore.agent_content_set(&fc);
        }
    }

    // Read .mcp.json → mcp content. Not from a folder a container agent can write: the host agent
    // imported gets the servers set in AgentMux, and its pane names the rest (`mcp_folder_rule`).
    if let Some(content) = crate::backend::mcp_folder_rule::config_to_import(workspace_path) {
        let fc = AgentContent {
            agent_id: agent.id.clone(),
            content_type: "mcp".to_string(),
            content,
            updated_at: now,
        };
        let _ = mstore.agent_content_set(&fc);
    }

    broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0);
    Ok(agent)
}

async fn import_agents(
    cmd: CommandImportAgentDefinitionsData,
    mstore: Arc<crate::backend::storage::store::Store>,
    broker: Arc<crate::backend::mps::Broker>,
) -> Result<ImportAgentDefinitionsResult, String> {
    let now = agentmux_common::time::now_ms();

    let mut imported: Vec<String> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    let mut failed: Vec<String> = Vec::new();

    for agent_import in cmd.agents {
            // Check for existing agent by slug (id field from export)
            let existing = mstore.agent_def_list()
                .unwrap_or_default()
                .into_iter()
                .any(|a| a.slug == agent_import.id);

            if existing {
                skipped.push(agent_import.name.clone());
                continue;
            }

        if let Err(e) = crate::backend::reserved_names::check_all(&[&agent_import.name, &agent_import.id]) {
            failed.push(format!("{}: {e}", agent_import.name));
            continue;
        }
        let mut agent = agent_from_import(&agent_import, now);

        if let Err(e) = mstore.agent_def_insert(&mut agent) {
            failed.push(format!("{}: {e}", agent_import.name));
            continue;
        }

        if import_content_and_skills(&mstore, &agent, &agent_import, now) {
            imported.push(agent_import.name.clone());
        } else {
            failed.push(agent_import.name.clone());
        }
    }

    broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0);

    let result = ImportAgentDefinitionsResult { imported, skipped, failed };
    Ok(result)
}

/// The new user-owned definition for one row of an `importagents` payload (its id becomes the slug).
fn agent_from_import(agent_import: &crate::backend::rpc_types::AgentDefinitionImport, now: i64) -> AgentDefinition {
            AgentDefinition {
                id: uuid::Uuid::new_v4().to_string(),
                slug: agent_import.id.clone(),
                name: agent_import.name.clone(),
                icon: agent_import.icon.clone(),
                provider: agent_import.provider.clone(),
                description: agent_import.description.clone(),
                working_directory: agent_import.working_directory.clone(),
                shell: agent_import.shell.clone(),
                provider_flags: String::new(),
                auto_start: 0,
                restart_on_crash: if agent_import.restart_on_crash { 1 } else { 0 },
                idle_timeout_minutes: 0,
                created_at: now,
                agent_type: agent_import.agent_type.clone(),
                environment: agent_import.environment.clone(),
                agent_bus_id: agent_import.agent_bus_id.clone(),
                is_seeded: 0,
                accounts: String::new(),
                parent_id: String::new(),
                branch_label: String::new(),
                updated_at: now,
                user_hidden: 0,
                container_image: String::new(),
                container_volumes: "[]".to_string(),
                container_name: String::new(),
                use_ambient_login: 0,
                model_vendor_base_url: String::new(),
                memory_id: String::new(),
                seat: None,
                steward: None,
                conversation_visibility: crate::backend::storage::agents::default_conversation_visibility(),
            }
}

/// Insert an imported agent's content blobs and skills; false when any of them failed (all are tried).
fn import_content_and_skills(
    mstore: &Arc<crate::backend::storage::store::Store>,
    agent: &AgentDefinition,
    agent_import: &crate::backend::rpc_types::AgentDefinitionImport,
    now: i64,
) -> bool {
            // Insert content types
            let mut content_ok = true;
            for (content_type, content) in &agent_import.content {
                let fc = AgentContent {
                    agent_id: agent.id.clone(),
                    content_type: content_type.clone(),
                    content: content.clone(),
                    updated_at: now,
                };
                if let Err(e) = mstore.agent_content_set(&fc) {
                    tracing::warn!("import: failed to set content for agent {}: {e}", agent.id);
                    content_ok = false;
                }
            }

            // Insert skills
            let mut skills_ok = true;
            for skill_import in &agent_import.skills {
                let skill = AgentSkill {
                    id: uuid::Uuid::new_v4().to_string(),
                    agent_id: agent.id.clone(),
                    name: skill_import.name.clone(),
                    trigger: skill_import.trigger.clone(),
                    skill_type: skill_import.skill_type.clone(),
                    description: skill_import.description.clone(),
                    content: skill_import.content.clone(),
                    created_at: now,
                };
                if let Err(e) = mstore.agent_skill_insert(&skill) {
                    tracing::warn!("import: failed to insert skill '{}' for agent {}: {e}", skill.name, agent.id);
                    skills_ok = false;
                }
            }
    content_ok && skills_ok
}

async fn export_agents(
    mstore: Arc<crate::backend::storage::store::Store>,
    id_store: Arc<crate::backend::storage::store::Store>,
) -> Result<ExportAgentDefinitionsResult, String> {
    let agents = mstore.agent_def_list()
        .map_err(|e| format!("exportagents: list: {e}"))?;

    let mut agent_exports: Vec<AgentDefinitionExport> = Vec::new();

    for agent in agents {
        let contents = mstore.agent_content_get_all(&agent.id).unwrap_or_default();
        // A sealed environment that can't be opened would be exported as the editor's placeholder, and an import would skip it:
        // the bundle would look complete with no environment. Fail the export and say which agent.
        if contents.iter().any(|c| c.is_unreadable_env_placeholder()) {
            return Err(format!(
                "exportagents: the environment of {} is sealed with the Vault key, which is not available here, so it can't be exported; nothing was exported",
                agent.name
            ));
        }
        let content_map = contents
            .into_iter()
            .map(|fc| (fc.content_type, fc.content))
            .collect::<std::collections::HashMap<String, String>>();

        let skills = mstore.agent_skill_list(&agent.id)
            .unwrap_or_default()
            .into_iter()
            .map(|s| AgentSkillExport {
                name: s.name,
                trigger: s.trigger,
                skill_type: s.skill_type,
                description: s.description,
                content: s.content,
            })
            .collect::<Vec<_>>();

        // The provider the agent runs, from the shared resolver
        // (#2594; SPEC_AGENT_BUNDLE_FORMAT_V0_3_2026_10_05.md §3.1): `importagents` gives it to the new
        // agent, so the import runs the same CLI.
        let effective_provider = id_store.resolve_effective_provider_id(&agent);
        agent_exports.push(AgentDefinitionExport {
            id: agent.slug.clone(),
            name: agent.name,
            icon: agent.icon,
            description: agent.description,
            provider: effective_provider,
            shell: agent.shell,
            working_directory: agent.working_directory,
            agent_bus_id: agent.agent_bus_id,
            agent_type: agent.agent_type,
            environment: agent.environment,
            restart_on_crash: agent.restart_on_crash != 0,
            content: content_map,
            skills,
        });
    }

    let exported_at = Utc::now().to_rfc3339();

    let result = ExportAgentDefinitionsResult {
        version: 4,
        exported_at,
        source: "agentmux-export".to_string(),
        agents: agent_exports,
    };
    Ok(result)
}

/// Deletes the agent definition `id` with everything that belongs to it: its panes and parked block (which stop it),
/// its identity rows, and a container agent's container and volumes. The `deleteagent` RPC and `Agents delete` both
/// come here; `via` names the caller in the log.
pub(crate) async fn delete_agent_definition(state: &AppState, id: &str, via: &'static str) -> Result<(), String> {
    let def = state.mstore.agent_def_get(id).ok().flatten();
    let slug = def.as_ref().map(|d| d.slug.clone()).unwrap_or_default();
    let name = def.as_ref().map(|d| d.name.clone()).unwrap_or_default();
    // Deleting an agent closes every block of it (visible panes and parked blocks), then removes its registrations.
    crate::sagas::park_agents::delete_blocks_of_agent(state, id).await?;
    state.mstore.agent_def_delete(id).map_err(|e| format!("{via}: {e}"))?;
    crate::sagas::park_agents::forget_agent_names(
        state,
        &[slug.clone(), name]
            .into_iter()
            .filter(|n| !n.trim().is_empty())
            .collect::<Vec<_>>(),
    );
    // Its scheduled jobs are paused once it is gone, not before: a failed delete leaves the agent and its jobs as they were.
    // A job outliving its agent would keep starting turns nobody wants, and nobody but the dead creator could stop it
    // (wish #139). The jobs' own rows name it, so they are found after the definition is removed.
    crate::server::cron_authority::pause_jobs_of(state, id, &slug, "owner deleted");
    // One copied here from another channel has the original's id: what the machine keeps under that id is the
    // original's too.
    let imported_copy = state.mstore.agent_def_was_imported(id);
    // What the person chose for a pair this agent was in is not kept for the pair it was.
    if !imported_copy {
        crate::backend::folder_overlap::forget_agent(id);
    }
    crate::server::app_api::folder_overlap::forget_asks_of(state, id);
    // A key account's gateway token ends with the agent, before the container's own cleanup (which also ends it) runs.
    crate::backend::model_gateway::token::revoke(id, crate::backend::model_gateway::catalog::KEY_ROUTE_ID);
    super::purge_identity_store_rows(&state.identity_store, &state.id_store, id, via);
    // A container agent's container and volumes (a developer agent's build output is gigabytes) go with it.
    // The container is named by the definition's id, a UUID that no later agent is given, so a new agent
    // created meanwhile cannot meet this cleanup; it runs detached so the delete does not wait out a stop.
    // An imported copy's are the original's, and stay.
    if imported_copy {
        tracing::info!(agent = id, "deleted an agent imported from another channel: its container and volumes are left to the original");
    } else if let Some(cm) = state.container_manager.get().await {
        let name = crate::backend::container::container_name_for_slug(id);
        tokio::spawn(async move { cm.remove_agent_storage(&name).await });
    }
    state.broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::rpc_types::RpcMessage;
    use crate::backend::storage::bundles::Bundle;
    use crate::server::tests::test_state;

    /// A stand-in container daemon that keeps the first line of each request and has nothing there.
    async fn recording_daemon() -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let kept = seen.clone();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let kept = kept.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let Ok(n) = sock.read(&mut buf).await else { return };
                    let line = String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or_default().to_string();
                    kept.lock().unwrap().push(line);
                    let body = r#"{"message":"not found"}"#;
                    let head = "HTTP/1.1 404 Not Found\r\ncontent-type: application/json\r\nconnection: close";
                    let answer = format!("{head}\r\ncontent-length: {}\r\n\r\n{body}", body.len());
                    let _ = sock.write_all(answer.as_bytes()).await;
                });
            }
        });
        (url, seen)
    }

    /// An agent copied here from another channel keeps the original's id, and one machine has one set of containers and
    /// volumes: deleting the copy must not remove them. An agent made here still takes its own with it.
    #[tokio::test]
    async fn deleting_an_imported_copy_leaves_the_originals_container_and_volumes() {
        let (url, seen) = recording_daemon().await;
        let mut state = test_state();
        state.container_manager = std::sync::Arc::new(crate::backend::container::ContainerRuntimeHandle::for_test_daemon(&url));
        state.mstore.agent_def_note_imported("copied-agent", "stable");

        delete_agent_definition(&state, "copied-agent", "test").await.unwrap();
        delete_agent_definition(&state, "own-agent", "test").await.unwrap();

        // The removal runs on its own task: wait for the own agent's volumes to be asked for, then a moment more.
        let asked_for = |id: &str| seen.lock().unwrap().iter().any(|l| l.starts_with("DELETE") && l.contains("/volumes/") && l.contains(id));
        for _ in 0..200 {
            if asked_for("own-agent") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert!(asked_for("own-agent"), "an agent made here takes its volumes with it: {:?}", seen.lock().unwrap());
        let copies: Vec<String> = seen.lock().unwrap().iter().filter(|l| l.contains("copied-agent")).cloned().collect();
        assert!(copies.is_empty(), "nothing of the original's is touched: {copies:?}");
    }

    fn seed_bundle(state: &AppState, id: &str, provider: &str) {
        let bundle = Bundle {
            id: id.to_string(),
            name: "Bundle".to_string(),
            description: String::new(),
            is_blank: false,
            is_global: false,
            provider: provider.to_string(),
            model: String::new(),
            instructions: String::new(),
            instructions_by_provider: "{}".to_string(),
            context_files: "[]".to_string(),
            mcp_servers: "[]".to_string(),
            skills: "[]".to_string(),
            sort_order: 0,
            created_at: 0,
            updated_at: 0,
            is_system: false,
        };
        state.id_store.bundle_upsert(&bundle).unwrap();
    }

    // The agent says "codex"; its bound bundle, from before bundles stopped
    // carrying a harness, says "claude". The agent owns its harness
    // (SPEC_AGENT_BUNDLE_FORMAT_V0_3_2026_10_05.md §3.1), so the export
    // carries "codex", which `importagents` gives the imported agent.
    fn seed_drifted_agent(state: &AppState, def_id: &str, bundle_id: &str) {
        let mut def = AgentDefinition {
            memory_id: bundle_id.to_string(),
            ..crate::backend::storage::agents::test_agent_def(def_id, "Drifted Agent", "codex", "host", 0, "")
        };
        state.mstore.agent_def_insert(&mut def).unwrap();
    }

    #[tokio::test]
    async fn exportagents_carries_the_agents_own_provider_not_its_bundles() {
        let state = test_state();
        seed_bundle(&state, "bundle-claude", "claude");
        seed_drifted_agent(&state, "agent-drift", "bundle-claude");

        let (engine, mut output_rx) = WshRpcEngine::new();
        register(&engine, &state);

        engine.handle_message(RpcMessage {
            command: COMMAND_EXPORT_AGENTS.to_string(),
            reqid: "req-1".to_string(),
            data: Some(serde_json::json!({})),
            ..Default::default()
        });
        let resp = tokio::time::timeout(std::time::Duration::from_secs(2), output_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(resp.error.is_empty(), "unexpected error: {}", resp.error);
        let result: ExportAgentDefinitionsResult =
            serde_json::from_value(resp.data.expect("expected result data")).unwrap();

        let exported = result
            .agents
            .iter()
            .find(|a| a.id == "agent-drift")
            .expect("exported agent should be present");
        assert_eq!(
            exported.provider, "codex",
            "the agent owns its harness; the bundle's provider is a hint (SPEC_AGENT_BUNDLE_FORMAT_V0_3_2026_10_05.md §3.1)"
        );
    }

    #[tokio::test]
    async fn deleting_an_agent_ends_its_api_key_token() {
        use crate::backend::model_gateway::{catalog::KEY_ROUTE_ID, token};
        let state = test_state();
        seed_drifted_agent(&state, "agent-del-key", "bundle-none");
        let on_key = token::renew_for_account("agent-del-key", "agent-del-key", KEY_ROUTE_ID, "acct", None);
        let other = token::renew_for_account("agent-keep-key", "agent-keep-key", KEY_ROUTE_ID, "acct", None);
        delete_agent_definition(&state, "agent-del-key", "test").await.unwrap();
        assert_eq!(token::grant_for(&on_key), None);
        assert!(token::grant_for(&other).is_some(), "another agent's token stays");
        token::revoke("agent-keep-key", KEY_ROUTE_ID);
    }
}

#[cfg(test)]
#[path = "core_tests.rs"]
mod core_tests;
