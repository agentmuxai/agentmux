// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0


use std::sync::Arc;

use serde_json::json;

use crate::backend::memory::fleet::local_stamp;
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::{
    RpcContext, COMMAND_LIST_MEMORIES, COMMAND_GET_MEMORY,
    COMMAND_GET_AGENT_BUNDLES, COMMAND_SET_AGENT_BUNDLES,
    AgentBundlesResult, CommandGetAgentBundlesData, CommandSetAgentBundlesData,
    COMMAND_UPSERT_MEMORY, COMMAND_DELETE_MEMORY, COMMAND_REORDER_GLOBAL_BRAIN,
    COMMAND_UPSERT_SYSTEM_MEMORY, COMMAND_DELETE_SYSTEM_MEMORY,
    COMMAND_GET_CLAUDE_GLOBAL_CONFIG,
    COMMAND_GLOBAL_MEMORY_HISTORY, COMMAND_GLOBAL_MEMORY_DIFF, COMMAND_GLOBAL_MEMORY_REVERT,
    COMMAND_GLOBAL_MEMORY_REMOVED, CommandGlobalMemoryRemovedData, GlobalMemoryRemovedResult,
    COMMAND_GLOBAL_MEMORY_REACH_LIST, COMMAND_GLOBAL_MEMORY_SET_REACH, CommandGlobalMemoryReachListData,
    CommandGlobalMemorySetReachData, GlobalMemoryReachListResult,
    COMMAND_GLOBAL_MEMORY_IMPORT_SOURCES, COMMAND_GLOBAL_MEMORY_IMPORT, COMMAND_GLOBAL_MEMORY_SECTIONS,
    CommandGlobalMemoryImportSourcesData, CommandGlobalMemoryImportData, CommandGlobalMemorySectionsData,
    CommandGetBundleData, CommandDeleteBundleData, DeleteBundleResult, CommandReorderGlobalBundlesData,
    CommandListBundlesData, CommandGetClaudeGlobalConfigData, ReorderGlobalBundlesResult,
    CommandUpsertBundleData, CommandGlobalMemoryHistoryData, CommandGlobalMemoryDiffData,
    CommandGlobalMemoryRevertData, GlobalMemoryDiffResult, GlobalMemoryHistoryResult,
    GlobalMemoryRevertResult, GlobalMemoryVersionMeta,
};
use crate::backend::storage::store::{Bundle, Store};
use crate::backend::storage::{BundleVersion, BundleVersionSummary};

use super::super::AppState;

// ---- Bundle CRUD ----

/// `listmemories`.
pub(crate) fn list_memories(state: &AppState) -> Result<Vec<Bundle>, String> {
    let memories = state
        .id_store
        .bundle_list()
        .map_err(|e| format!("listmemories: {e}"))?;
    Ok(memories)
}

/// `getmemory`.
pub(crate) fn get_memory(state: &AppState, cmd: CommandGetBundleData) -> Result<Bundle, String> {
    match state
        .id_store
        .bundle_get_undeleted(&cmd.id)
        .map_err(|e| format!("getmemory: {e}"))?
    {
        Some(m) => Ok(m),
        None => Err(format!("getmemory: not found id={}", cmd.id)),
    }
}

/// When the entry `id` was last written here, or 0 for one not yet stored.
fn stored_stamp(state: &AppState, id: &str, verb: &str) -> Result<i64, String> {
    let stored = state.id_store.bundle_get(id).map_err(|e| format!("{verb}: {e}"))?;
    Ok(stored.map_or(0, |b| b.updated_at))
}

/// `upsertmemory`.
pub(crate) fn upsert_memory(state: &AppState, ctx: &RpcContext, req: CommandUpsertBundleData) -> Result<Bundle, String> {
    let CommandUpsertBundleData { bundle: mut memory, base_sha256 } = req;
    // Guard on BOTH client-supplied is_blank AND id == "blank".
    // Without the id check a caller could send
    // {id:"blank", is_blank:false, name:"evil"} and the
    // ON CONFLICT(id) DO UPDATE path would rename/re-describe
    // the seeded singleton. (reagent P1, 2026-05-08).
    if memory.is_blank || memory.id == "blank" {
        return Err("upsertmemory: cannot mutate the blank singleton".to_string());
    }
    if memory.id.is_empty() {
        memory.id = uuid::Uuid::new_v4().to_string();
    }
    if let Some(deleted) = crate::server::app_api::deleted_since(&state.id_store, &memory.id).map_err(|e| format!("upsertmemory: {e}"))? {
        return Err(deleted);
    }
    let now = agentmux_common::time::now_ms();
    if memory.created_at == 0 {
        memory.created_at = now;
    }
    memory.updated_at = local_stamp(stored_stamp(state, &memory.id, "upsertmemory")?, now);
    // bundle_upsert_with_version, not bundle_upsert — this is
    // the actual Memory → Global save path (frontend's
    // UpsertBundleCommand -> "upsertmemory"; also used by the
    // per-agent Bundle editor, which is fine: versioning only
    // fires when memory.is_global is true either way). Without
    // this, a human edit in Memory → Global was invisible to
    // db_bundle_versions entirely — only agent-originated
    // writes through GlobalMemoryWrite recorded a version, so a
    // future history/diff view would present a false sequence
    // with operator edits silently missing from it (codex P2,
    // PR #3237). "armory-ui" as written_by: a connection that did
    // not register as an agent is the window, which has no
    // per-request trusted AGENT identity the way the REST/MCP
    // path does (see BundleVersion::written_by's own doc
    // comment). No writer UID either (identity M4c-1): the
    // WebSocket is always Unattributed.
    // `base_sha256` (SPEC_MEMORY_FOLLOWS_THE_AGENT_2026_09_24.md
    // §2.4): the Memory editor says which content its draft
    // started from, so a concurrent write (an agent's
    // GlobalMemoryWrite, another window) becomes a `conflict:`
    // refusal instead of being silently overwritten. Absent =
    // the unconditional save every other caller still gets.
    // A write made by a registered agent is recorded as that agent,
    // never as the person at the window.
    let (written_by, source) = writer_of(ctx, "human");
    state
        .id_store
        .bundle_upsert_with_version_based(&memory, written_by, "", source, "{}", base_sha256.as_deref())
        .map_err(|e| match e {
            // Deleted since the check above: the same words for the person.
            crate::backend::storage::error::StoreError::Deleted => e.to_string(),
            e => format!("upsertmemory: {e}"),
        })?;
    state.broker.publish_event::<crate::backend::mps_events::MemoriesChanged>(&(), vec![], 0);
    Ok(memory)
}

/// `deletememory`.
pub(crate) fn delete_memory(state: &AppState, ctx: &RpcContext, cmd: CommandDeleteBundleData) -> Result<DeleteBundleResult, String> {
    let deleted = state
        .id_store
        .bundle_delete_by(&cmd.id, writer_of(ctx, "human").0)
        .map_err(|e| format!("deletememory: {e}"))?;
    if deleted {
        // This is the delete Memory actually calls
        // (`rpc-api/bundle.ts`), so the ref purge has to live here
        // too — fixing only `bundle.delete` left the product path
        // orphaning refs (Codex, PR #3153). Shared helper, not a
        // second copy of the logic.
        crate::server::app_api::bundle::purge_bundle_component_refs(
            &state.mstore,
            &cmd.id,
        );
        state.broker.publish_event::<crate::backend::mps_events::MemoriesChanged>(&(), vec![], 0);
    }
    Ok(DeleteBundleResult { deleted })
}

/// `reorderglobalbrain`.
pub(crate) fn reorder_global_bundles(
    state: &AppState,
    cmd: CommandReorderGlobalBundlesData,
) -> Result<ReorderGlobalBundlesResult, String> {
    let updated = state
        .id_store
        .bundle_reorder(&cmd.ids)
        .map_err(|e| format!("reorderglobalbrain: {e}"))?;
    state.broker.publish_event::<crate::backend::mps_events::MemoriesChanged>(&(), vec![], 0);
    Ok(ReorderGlobalBundlesResult { updated })
}

// ---- System-tier Global Bundle — see
// docs/specs/SPEC_GLOBAL_MEMORY_SYSTEM_TIER_2026_08_24.md. Deliberately
// separate commands from the four above (never wired to any MCP tool)
// so the ordinary Global Bundle editor and every other generic
// bundle-writing surface can never reach an is_system row.

/// `upsertsystemmemory`.
pub(crate) fn upsert_system_memory(state: &AppState, ctx: &RpcContext, req: CommandUpsertBundleData) -> Result<Bundle, String> {
    let mstore = &state.id_store;
    let CommandUpsertBundleData { bundle: mut memory, base_sha256 } = req;
    if memory.id.is_empty() {
        memory.id = uuid::Uuid::new_v4().to_string();
    }
    let now = agentmux_common::time::now_ms();
    if memory.created_at == 0 {
        memory.created_at = now;
    }
    memory.updated_at = local_stamp(stored_stamp(state, &memory.id, "upsertsystemmemory")?, now);
    // bundle_upsert_system_if_changed atomically compares against
    // the current row and skips recording a version
    // for a byte-identical save (operator opens a seeded entry
    // and hits Save without changing anything — the UI does not
    // suppress this request) — recording one would permanently
    // mark the row as human-owned even though nothing actually
    // changed, so a future Operator Config manifest update would
    // be skipped forever instead of just once. A REAL edit is
    // stamped with its writer ("armory-ui" for the window, the
    // agent's id for a registered agent), so the next startup's
    // reseed correctly leaves it alone. The
    // read-decide-write happens in one transaction, not as a
    // separate bundle_get + conditional call here — an earlier
    // revision raced a concurrent writer (e.g. another AgentMux
    // instance's own reseed) between the read and the write.
    // Codex P1/P2, ReAgent P2, PR #3244.
    // Same optional base check as `upsertmemory` above.
    // A registered agent's save is recorded as that agent, never as the person's.
    let (written_by, source) = writer_of(ctx, "human");
    mstore
        .bundle_upsert_system_if_changed_based(&memory, written_by, source, "{}", base_sha256.as_deref())
        .map_err(|e| format!("upsertsystemmemory: {e}"))?;
    state.broker.publish_event::<crate::backend::mps_events::MemoriesChanged>(&(), vec![], 0);
    // Return the row actually persisted, not the client-supplied
    // struct — bundle_upsert_system hardcodes
    // is_blank/is_global/is_system server-side regardless of
    // what `memory` carried (e.g. the frontend's saveSystemEdit
    // sends only id/name/instructions, so `memory.is_global`/
    // `is_system` deserialize to false via #[serde(default)]).
    // Echoing `memory` back would misreport both to any caller
    // that trusts the response instead of refetching. reagent
    // P2, PR #2782.
    let saved = mstore
        .bundle_get(&memory.id)
        .map_err(|e| format!("upsertsystemmemory: {e}"))?
        .ok_or_else(|| format!("upsertsystemmemory: row {} vanished after upsert", memory.id))?;
    Ok(saved)
}

/// `deletesystemmemory`.
pub(crate) fn delete_system_memory(state: &AppState, cmd: CommandDeleteBundleData) -> Result<DeleteBundleResult, String> {
    let deleted = state
        .id_store
        .bundle_delete_system(&cmd.id)
        .map_err(|e| format!("deletesystemmemory: {e}"))?;
    if deleted {
        state.broker.publish_event::<crate::backend::mps_events::MemoriesChanged>(&(), vec![], 0);
    }
    Ok(DeleteBundleResult { deleted })
}

/// `globalmemory:revert`.
pub(crate) fn global_memory_revert(
    state: &AppState,
    ctx: &RpcContext,
    cmd: CommandGlobalMemoryRevertData,
) -> Result<GlobalMemoryRevertResult, String> {
    let result = global_memory_ui_revert(&state.id_store, &cmd, writer_of(ctx, "revert").0)?;
    state.broker.publish_event::<crate::backend::mps_events::MemoriesChanged>(&(), vec![], 0);
    Ok(result)
}

/// `globalmemory:removed`: the entries taken out of Global Memory, so the pane
/// can offer to restore them: a restore is `globalmemory:revert` to the
/// version listed here.
pub(crate) fn global_memory_removed(state: &AppState) -> Result<GlobalMemoryRemovedResult, String> {
    crate::server::app_api::removed_global_entries(&state.id_store)
        .map(|entries| GlobalMemoryRemovedResult { entries })
        .map_err(|e| format!("globalmemory:removed: {e}"))
}

/// `globalmemory:reach_list`: where each entry goes, for the pane's switch.
pub(crate) fn global_memory_reach_list(state: &AppState) -> Result<GlobalMemoryReachListResult, String> {
    crate::server::app_api::global_memory_reaches(&state.id_store)
        .map(|entries| GlobalMemoryReachListResult { entries })
        .map_err(|e| format!("globalmemory:reach_list: {e}"))
}

/// `globalmemory:set_reach`: the pane's switch. The change is the MCP tool's
/// (`global_memory_reach_impl`: same guards, same event), made by the window;
/// the entry's text is not touched.
pub(crate) fn global_memory_set_reach(
    state: &AppState,
    ctx: &RpcContext,
    cmd: CommandGlobalMemorySetReachData,
) -> Result<crate::backend::rpc_types::GlobalMemoryReachEntry, String> {
    let by = writer_of(ctx, "set_reach").0.to_string();
    let answer = crate::server::app_api::global_memory_reach_impl(state, &by, &cmd.id, &cmd.reach).map_err(|e| e.to_string())?;
    Ok(crate::backend::rpc_types::GlobalMemoryReachEntry {
        id: cmd.id,
        reach: answer["reach"].as_str().unwrap_or_default().to_string(),
    })
}

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    register_global_memory_import(engine, state);
    register_global_memory_sections(engine, state);
    register_agent_bundles(engine, state);
    register_bundle_crud(engine, state);
    register_global_memory_ui(engine, state);
}

fn register_bundle_crud(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let s = state.clone();
    engine.register_typed(COMMAND_LIST_MEMORIES, move |_req: CommandListBundlesData, _ctx| {
        let s = s.clone();
        async move { list_memories(&s) }
    });

    let s = state.clone();
    engine.register_typed(COMMAND_GET_MEMORY, move |cmd: CommandGetBundleData, _ctx| {
        let s = s.clone();
        async move { get_memory(&s, cmd) }
    });

    let s = state.clone();
    engine.register_typed(COMMAND_UPSERT_MEMORY, move |req: CommandUpsertBundleData, ctx| {
        let s = s.clone();
        async move { upsert_memory(&s, &ctx, req) }
    });

    let s = state.clone();
    engine.register_typed(COMMAND_DELETE_MEMORY, move |cmd: CommandDeleteBundleData, ctx| {
        let s = s.clone();
        async move { delete_memory(&s, &ctx, cmd) }
    });

    let s = state.clone();
    engine.register_typed(COMMAND_REORDER_GLOBAL_BRAIN, move |cmd: CommandReorderGlobalBundlesData, _ctx| {
        let s = s.clone();
        async move { reorder_global_bundles(&s, cmd) }
    });

    let s = state.clone();
    engine.register_typed(COMMAND_UPSERT_SYSTEM_MEMORY, move |req: CommandUpsertBundleData, ctx| {
        let s = s.clone();
        async move { upsert_system_memory(&s, &ctx, req) }
    });

    let s = state.clone();
    engine.register_typed(COMMAND_DELETE_SYSTEM_MEMORY, move |cmd: CommandDeleteBundleData, _ctx| {
        let s = s.clone();
        async move { delete_system_memory(&s, cmd) }
    });

    // ---- Read-only: the CLAUDE.md at AgentMux's shared Claude provider
    // config dir — see docs/specs/SPEC_SURFACE_CLAUDE_GLOBAL_CONFIG_2026_08_24.md
    // §5 (post-review revision). No parameters (fixed path, not
    // caller-supplied), no write counterpart.
    engine.register_typed(
        COMMAND_GET_CLAUDE_GLOBAL_CONFIG,
        move |_req: CommandGetClaudeGlobalConfigData, _ctx| async move {
            let claude_dir = resolve_shared_claude_provider_dir();
            read_claude_global_config(&claude_dir)
                .map_err(|e| format!("getclaudeglobalconfig: {e}"))
        },
    );
}

// ---- Global Memory version history for Memory → Global
// (SPEC_MEMORY_FOLLOWS_THE_AGENT_2026_09_24.md §2.3). Same rows, same
// diff, same "revert records a new version" rule as the MCP tools in
// app_api/mod.rs (global_memory_{history,diff,revert}_impl) — the
// difference is the guard: Memory → Global can already edit and delete
// system-tier entries through upsertsystemmemory/deletesystemmemory, so
// their history is not hidden from it the way it is from agents.
fn register_global_memory_ui(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let mstore = state.id_store.clone();
    engine.register_typed(
        COMMAND_GLOBAL_MEMORY_HISTORY,
        move |cmd: CommandGlobalMemoryHistoryData, _ctx| {
            let mstore = mstore.clone();
            async move { global_memory_ui_history(&mstore, &cmd.id) }
        },
    );

    let mstore = state.id_store.clone();
    engine.register_typed(
        COMMAND_GLOBAL_MEMORY_DIFF,
        move |cmd: CommandGlobalMemoryDiffData, _ctx| {
            let mstore = mstore.clone();
            async move { global_memory_ui_diff(&mstore, &cmd) }
        },
    );

    let s = state.clone();
    engine.register_typed(COMMAND_GLOBAL_MEMORY_REVERT, move |cmd: CommandGlobalMemoryRevertData, ctx| {
        let s = s.clone();
        async move { global_memory_revert(&s, &ctx, cmd) }
    });

    let s = state.clone();
    engine.register_typed(COMMAND_GLOBAL_MEMORY_REMOVED, move |_cmd: CommandGlobalMemoryRemovedData, _ctx| {
        let s = s.clone();
        async move { global_memory_removed(&s) }
    });

    let s = state.clone();
    engine.register_typed(COMMAND_GLOBAL_MEMORY_REACH_LIST, move |_cmd: CommandGlobalMemoryReachListData, _ctx| {
        let s = s.clone();
        async move { global_memory_reach_list(&s) }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_GLOBAL_MEMORY_SET_REACH, move |cmd: CommandGlobalMemorySetReachData, ctx| {
        let s = s.clone();
        async move { global_memory_set_reach(&s, &ctx, cmd) }
    });
}

/// `getagentbundles` / `setagentbundles`: an agent's Bundles list, the
/// bundles picked for it in order (`Store::agent_bundle_ids`). Window-scoped, like
/// `setagentcontent`: the new-agent form and the Stash call
/// these before the agent runs.
fn register_agent_bundles(engine: &WshRpcEngine, state: &AppState) {
    let mstore = state.mstore.clone();
    engine.register_typed(COMMAND_GET_AGENT_BUNDLES, move |cmd: CommandGetAgentBundlesData, _ctx| {
        let mstore = mstore.clone();
        async move {
            let bundle_ids = mstore
                .agent_bundle_ids(&cmd.agent_id)
                .map_err(|e| format!("getagentbundles: {e}"))?;
            Ok(AgentBundlesResult { bundle_ids })
        }
    });
    let mstore = state.mstore.clone();
    engine.register_typed(COMMAND_SET_AGENT_BUNDLES, move |cmd: CommandSetAgentBundlesData, _ctx| {
        let mstore = mstore.clone();
        async move {
            let bundle_ids = mstore
                .agent_bundles_set(&cmd.agent_id, &cmd.bundle_ids)
                .map_err(|e| format!("setagentbundles: {e}"))?;
            Ok(AgentBundlesResult { bundle_ids })
        }
    });
}

/// `globalmemory:sections`' `agent_kind`, for a caller with no pane: `host`
/// when absent.
fn requested_agent_kind(agent_kind: Option<&str>) -> Result<&'static str, String> {
    match agent_kind {
        None | Some("host") => Ok("host"),
        Some("container") => Ok("container"),
        Some(other) => Err(format!("globalmemory:sections: agent_kind must be host or container, not {other:?}")),
    }
}

/// Memory → Global's "Bring Global Memory from…" step for an isolated channel
/// (SPEC_MEMORY_FOLLOWS_THE_AGENT_2026_09_24.md §2.1.6). Registered with the
/// others below.
/// `globalmemory:sections`: the Global Memory block an agent's startup file
/// carries, from the same store (`id_store`) and formatter the startup-file
/// writers use — so memory reinjection re-delivers it byte for byte,
/// Operator Config included (SPEC_GLOBAL_MEMORY_DELIVERY_2026_09_27.md §7 P1).
pub(crate) fn register_global_memory_sections(engine: &WshRpcEngine, state: &AppState) {
    let id_store = state.id_store.clone();
    let mstore = state.mstore.clone();
    let config_watcher = state.config_watcher.clone();
    engine.register_typed(
        COMMAND_GLOBAL_MEMORY_SECTIONS,
        move |cmd: CommandGlobalMemorySectionsData, _ctx| {
            let store = id_store.clone();
            let mstore = mstore.clone();
            let config_watcher = config_watcher.clone();
            async move {
                let bundles = store.bundle_list_global().map_err(|e| format!("globalmemory:sections: {e}"))?;
                // The same entries the pane's startup file got: Operator
                // Config targeted at another agent kind is left out.
                let agent_mode = match cmd.block_id.as_deref() {
                    Some(b) => crate::backend::operator_config_seed::agent_mode_of_block(&mstore, b),
                    None => requested_agent_kind(cmd.agent_kind.as_deref())?.to_string(),
                };
                // A pane's agent reads what its privacy level allows; a caller with no pane reads it whole.
                let recipient = match cmd.block_id.as_deref() {
                    Some(b) => crate::backend::global_recipient::Recipient::for_block(&mstore, &config_watcher.get_settings().extra, b),
                    None => crate::backend::global_recipient::Recipient::unrestricted(),
                };
                let bundles = crate::backend::operator_config_seed::global_bundles_for_agent(bundles, &agent_mode, &recipient);
                Ok::<Vec<crate::backend::storage::GlobalMemorySection>, String>(
                    crate::backend::storage::global_bundle_sections(&bundles),
                )
            }
        },
    );
}

pub(crate) fn register_global_memory_import(engine: &WshRpcEngine, state: &AppState) {
    let id_store = state.id_store.clone();
    engine.register_typed(
        COMMAND_GLOBAL_MEMORY_IMPORT_SOURCES,
        move |_cmd: CommandGlobalMemoryImportSourcesData, _ctx| {
            let store = id_store.clone();
            async move {
                let fs = crate::backend::agent_session::global_transcript_store()
                    .ok_or_else(|| "globalmemory:import_sources: record store unavailable".to_string())?;
                tokio::task::spawn_blocking(move || crate::backend::memory::global_record::import_sources_checked(fs, &store))
                    .await
                    .map_err(|e| format!("globalmemory:import_sources: {e}"))?
                    .map_err(|e| format!("globalmemory:import_sources: {e}"))
            }
        },
    );
    let id_store = state.id_store.clone();
    let broker = state.broker.clone();
    engine.register_typed(
        COMMAND_GLOBAL_MEMORY_IMPORT,
        move |cmd: CommandGlobalMemoryImportData, _ctx| {
            let store = id_store.clone();
            let broker = broker.clone();
            async move {
                let fs = crate::backend::agent_session::global_transcript_store()
                    .ok_or_else(|| "globalmemory:import: record store unavailable".to_string())?;
                let report = tokio::task::spawn_blocking(move || {
                    crate::backend::memory::global_record::import_checked(fs, &store, &cmd.list_id, cmd.index)
                })
                .await
                .map_err(|e| format!("globalmemory:import: {e}"))?
                .map_err(|e| format!("globalmemory:import: {e}"))?;
                broker.publish_event::<crate::backend::mps_events::MemoriesChanged>(&(), vec![], 0);
                Ok(report)
            }
        },
    );
}

/// Loads a Global Memory entry for Memory → Global's history commands: it must
/// exist, be `is_global` (or removed from Global Memory and not restored since,
/// so it can be inspected and restored), and not be the blank singleton.
/// System-tier rows are allowed (see the comment above the registrations).
fn load_global_bundle_for_ui(store: &Store, id: &str, verb: &str) -> Result<Bundle, String> {
    let bundle = store
        .bundle_get(id)
        .map_err(|e| format!("globalmemory:{verb}: {e}"))?
        .ok_or_else(|| format!("globalmemory:{verb}: not found id={id}"))?;
    if bundle.is_blank || bundle.id == "blank" {
        return Err(format!("globalmemory:{verb}: cannot {verb} the blank Bundle singleton"));
    }
    if !bundle.is_global
        && (bundle.is_system || !store.bundle_is_removed_global(id).map_err(|e| format!("globalmemory:{verb}: store: {e}"))?)
    {
        return Err(format!("globalmemory:{verb}: id={id} is not a Global Memory entry"));
    }
    Ok(bundle)
}

/// A history row as the wire's version metadata. Shared with the
/// `GlobalMemoryHistory` / `GlobalMemoryRevert` MCP tools (`app_api/global_memory.rs`),
/// so both surfaces carry the same fields.
pub(crate) fn version_summary_meta(v: BundleVersionSummary) -> GlobalMemoryVersionMeta {
    GlobalMemoryVersionMeta {
        id: v.id,
        content_hash: v.content_hash,
        parent_version_id: v.parent_version_id,
        source: v.source,
        source_detail: v.source_detail,
        written_by: v.written_by,
        written_by_uid: v.written_by_uid,
        created_at: v.created_at,
        size_bytes: v.size_bytes,
        tokens_est: v.tokens_est,
    }
}

/// A full version as the wire's version metadata, counted from its instructions.
pub(crate) fn version_meta(v: BundleVersion) -> GlobalMemoryVersionMeta {
    GlobalMemoryVersionMeta {
        size_bytes: v.instructions.len() as u64,
        tokens_est: agentmux_common::tokens::estimate_tokens(&v.instructions),
        id: v.id,
        content_hash: v.content_hash,
        parent_version_id: v.parent_version_id,
        source: v.source,
        source_detail: v.source_detail,
        written_by: v.written_by,
        written_by_uid: v.written_by_uid,
        created_at: v.created_at,
    }
}

fn global_memory_ui_history(store: &Store, id: &str) -> Result<GlobalMemoryHistoryResult, String> {
    load_global_bundle_for_ui(store, id, "history")?;
    let versions = store
        .bundle_version_list(id)
        .map_err(|e| format!("globalmemory:history: store: {e}"))?
        .into_iter()
        .map(version_summary_meta)
        .collect();
    Ok(GlobalMemoryHistoryResult { versions })
}

fn global_memory_ui_diff(store: &Store, cmd: &CommandGlobalMemoryDiffData) -> Result<GlobalMemoryDiffResult, String> {
    load_global_bundle_for_ui(store, &cmd.id, "diff")?;
    let get = |vid: &str| {
        store
            .bundle_version_get(vid)
            .map_err(|e| format!("globalmemory:diff: store: {e}"))?
            .ok_or_else(|| format!("globalmemory:diff: version {vid} not found"))
    };
    let from = get(&cmd.from_version_id)?;
    let to = get(&cmd.to_version_id)?;
    // Both versions must belong to this entry — a version id alone does not
    // prove which bundle it came from (same check as the MCP diff).
    if from.bundle_id != cmd.id || to.bundle_id != cmd.id {
        return Err(format!("globalmemory:diff: one or both versions do not belong to {}", cmd.id));
    }
    Ok(GlobalMemoryDiffResult { diff: crate::server::app_api::bundle_version_diff(&from, &to) })
}

/// Who a websocket Global Memory write is recorded as: the agent when the connection registered as one, the window
/// (`armory-ui`, with `window_source`) only when the connection is the person's proven window, and `unproven` for a
/// connection that holds the instance key and proved nothing more. A write is never recorded as the person's unless their
/// window made it.
pub(crate) fn writer_of<'a>(ctx: &'a RpcContext, window_source: &'a str) -> (&'a str, &'a str) {
    use crate::backend::rpc::actor::{actor_of, Actor};
    match actor_of(ctx) {
        Actor::Agent(_) => (ctx.agent_id.as_str(), "agent"),
        Actor::Operator | Actor::Person(_) => ("armory-ui", window_source),
        Actor::Unproven | Actor::Srv => ("unproven", "unproven"),
    }
}

/// Restores `name` + `instructions` from `target_version_id` as a NEW
/// version (`source: "revert"`, `written_by`: `writer`, which is `armory-ui`
/// for the window), through the same atomic upsert-plus-version primitive
/// each tier's ordinary save uses.
fn global_memory_ui_revert(store: &Store, cmd: &CommandGlobalMemoryRevertData, writer: &str) -> Result<GlobalMemoryRevertResult, String> {
    let mut bundle = load_global_bundle_for_ui(store, &cmd.id, "revert")?;
    let target = store
        .bundle_version_get(&cmd.target_version_id)
        .map_err(|e| format!("globalmemory:revert: store: {e}"))?
        .ok_or_else(|| format!("globalmemory:revert: version {} not found", cmd.target_version_id))?;
    if target.bundle_id != cmd.id {
        return Err(format!(
            "globalmemory:revert: version {} does not belong to {}",
            cmd.target_version_id, cmd.id
        ));
    }
    // An entry removed from Global Memory comes back as Global Memory, last in
    // the order.
    let restoring = !bundle.is_global;
    if let Some(taken) = crate::server::app_api::name_taken(store, &cmd.id, &target.name).map_err(|e| format!("globalmemory:revert: {e}"))? {
        return Err(taken);
    }
    bundle.is_global = true;
    bundle.name = target.name;
    bundle.instructions = target.instructions;
    bundle.updated_at = local_stamp(bundle.updated_at, agentmux_common::time::now_ms());
    let detail = json!({ "reverted_to": cmd.target_version_id }).to_string();
    let version = if bundle.is_system {
        // Reverting to text AgentMux itself seeded hands the entry back to
        // the seeder, so it keeps receiving Operator Config updates;
        // recording it as a human edit would opt it out of them for good
        // (`bundle_reseed_system_if_owned` skips any non-seeder last writer).
        let seeder = crate::backend::operator_config_seed::WRITTEN_BY;
        let written_by = if target.written_by == seeder { seeder } else { writer };
        store.bundle_upsert_system_if_changed(&bundle, written_by, "revert", &detail)
    } else {
        store.bundle_upsert_with_version(&bundle, writer, "", "revert", &detail)
    }
    .map_err(|e| format!("globalmemory:revert: {e}"))?;
    if restoring {
        crate::server::app_api::append_to_global_order(store, writer, &cmd.id, "globalmemory:revert")?;
    }
    tracing::info!(bundle_id = %cmd.id, version_id = %cmd.target_version_id, "globalmemory:revert");
    Ok(GlobalMemoryRevertResult { version: version.map(version_meta) })
}

/// The directory a spawned Claude agent's `CLAUDE_CONFIG_DIR` env var
/// points at by DEFAULT (agents not bound to an account — the common
/// case; an agent bound to an account uses that account's own dir, which
/// this does not cover). Mirrors `agent_open.rs`'s own `auth_dir`
/// resolution exactly — `DataPaths::provider_auth_dir("claude")`, with the
/// identical `~/.agentmux/shared/providers/claude` fallback when
/// `DataPaths::from_env()` fails — so the path shown here is genuinely the
/// one AgentMux itself uses when launching a Claude agent, not a guess.
/// codex P1, PR #2794: the original version read `~/.claude/CLAUDE.md`
/// directly, which `SPEC_PROVIDER_ISOLATION_2026_06_20.md`
/// §5b confirms is NOT what a `CLAUDE_CONFIG_DIR`-redirected spawned agent
/// actually loads as its "user CLAUDE.md" — `CLAUDE_CONFIG_DIR` relocates
/// Claude Code's entire home, `<CLAUDE_CONFIG_DIR>/CLAUDE.md` included.
fn resolve_shared_claude_provider_dir() -> std::path::PathBuf {
    agentmux_common::DataPaths::from_env()
        .map(|p| p.provider_auth_dir("claude"))
        .unwrap_or_else(|| {
            crate::backend::base::get_home_dir()
                .join(".agentmux")
                .join("shared")
                .join("providers")
                .join("claude")
        })
}

/// The resolved shared-provider-dir's `CLAUDE.md` path + content,
/// read-only. `claude_dir` is injected (not resolved internally) so this
/// is testable against a tempdir. `content: None, exists: false` for a
/// genuinely missing file (the common case — no AgentMux-spawned Claude
/// agent on this host has one today, confirmed 2026-08-24) — real I/O
/// errors (permission denied, etc.) still propagate as `Err`, not
/// silently folded into "missing."
#[derive(serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ClaudeGlobalConfig {
    pub path: String,
    /// Genuinely `string | null`, not an optional property: a plain
    /// `Option<String>` with no `skip_serializing_if`, so the key is always
    /// present and carries `null` when the file does not exist. That
    /// distinction is load-bearing here — `exists: false` with
    /// `content: null` is the meaningful "no file" answer, not an absent key.
    pub content: Option<String>,
    pub exists: bool,
}

fn read_claude_global_config(claude_dir: &std::path::Path) -> std::io::Result<ClaudeGlobalConfig> {
    let path = claude_dir.join("CLAUDE.md");
    let (content, exists) = match std::fs::read_to_string(&path) {
        Ok(c) => (Some(c), true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (None, false),
        Err(e) => return Err(e),
    };
    Ok(ClaudeGlobalConfig { path: path.to_string_lossy().into_owned(), content, exists })
}

// Covers getclaudeglobalconfig (resolve_shared_claude_provider_dir).
// The sibling getclaudehostconfig (~/.claude) handler was removed
// 2026-09-01 — SPEC_ARMORY_DROP_HOST_CLI_CONFIG_BLOCK_2026_09_01.md.
// See docs/specs/SPEC_SURFACE_CLAUDE_GLOBAL_CONFIG_2026_08_24.md §5.
#[cfg(test)]
mod global_memory_sections_tests {
    use super::requested_agent_kind;

    #[test]
    fn the_agent_kind_is_host_or_container_and_host_by_default() {
        assert_eq!(requested_agent_kind(None), Ok("host"));
        assert_eq!(requested_agent_kind(Some("host")), Ok("host"));
        assert_eq!(requested_agent_kind(Some("container")), Ok("container"));
        assert!(requested_agent_kind(Some("vm")).is_err());
    }
}

#[cfg(test)]
mod claude_global_config_tests {
    use super::*;

    #[test]
    fn returns_content_and_exists_true_when_the_file_is_present() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("CLAUDE.md"), "# My global rules\n").unwrap();

        let result = read_claude_global_config(dir.path()).unwrap();
        assert!(result.exists);
        assert_eq!(result.content.as_deref(), Some("# My global rules\n"));
        assert_eq!(result.path, dir.path().join("CLAUDE.md").to_string_lossy());
    }

    #[test]
    fn returns_none_content_and_exists_false_when_the_file_is_missing_not_an_error() {
        let dir = tempfile::tempdir().unwrap();
        // Deliberately no CLAUDE.md written — the common case on a host
        // where the user never created one.

        let result = read_claude_global_config(dir.path()).unwrap();
        assert!(!result.exists);
        assert!(result.content.is_none());
        // The path is still reported even when nothing exists there yet —
        // useful information on its own (SPEC_SURFACE_CLAUDE_GLOBAL_CONFIG_2026_08_24.md §2.3).
        assert_eq!(result.path, dir.path().join("CLAUDE.md").to_string_lossy());
    }

    #[test]
    fn returns_content_for_an_empty_file_not_treated_as_missing() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("CLAUDE.md"), "").unwrap();

        let result = read_claude_global_config(dir.path()).unwrap();
        assert!(result.exists);
        assert_eq!(result.content.as_deref(), Some(""));
    }
}

#[cfg(test)]
mod delete_memory_tests {
    use super::*;
    use crate::backend::rpc_types::{RpcMessage, COMMAND_DELETE_MEMORY, COMMAND_DELETE_SYSTEM_MEMORY};
    use crate::server::tests::test_state;

    fn seed_memory(state: &AppState, id: &str, is_system: bool) {
        let now = agentmux_common::time::now_ms();
        let memory = Bundle {
            id: id.to_string(),
            name: "Test Bundle".to_string(),
            description: String::new(),
            is_blank: false,
            is_global: false,
            provider: String::new(),
            model: String::new(),
            instructions: String::new(),
            instructions_by_provider: "{}".to_string(),
            context_files: "[]".to_string(),
            mcp_servers: "[]".to_string(),
            skills: "[]".to_string(),
            sort_order: 0,
            created_at: now,
            updated_at: now,
            is_system,
        };
        if is_system {
            state.id_store.bundle_upsert_system(&memory).unwrap();
        } else {
            state.id_store.bundle_upsert(&memory).unwrap();
        }
    }

    async fn send(engine: &Arc<WshRpcEngine>, output_rx: &mut tokio::sync::mpsc::UnboundedReceiver<RpcMessage>, command: &str, id: &str) -> RpcMessage {
        engine.handle_message(RpcMessage {
            command: command.to_string(),
            reqid: format!("req-{command}"),
            data: Some(serde_json::json!({ "id": id })),
            ..Default::default()
        });
        tokio::time::timeout(std::time::Duration::from_secs(2), output_rx.recv())
            .await
            .unwrap()
            .unwrap()
    }

    /// The wire behaviour a caller depends on is unchanged by the migration:
    /// deleting a real row answers `{ deleted: true }`, and the schema now
    /// records the exact type names ts-rs generated bindings from.
    #[tokio::test]
    async fn deletememory_deletes_a_real_row_and_reports_it() {
        let state = test_state();
        seed_memory(&state, "mem-1", false);
        let (engine, mut output_rx) = WshRpcEngine::new();
        register(&engine, &state);

        let resp = send(&engine, &mut output_rx, COMMAND_DELETE_MEMORY, "mem-1").await;
        assert!(resp.error.is_empty(), "unexpected error: {}", resp.error);
        let result: DeleteBundleResult = serde_json::from_value(resp.data.expect("expected result data")).unwrap();
        assert!(result.deleted);

        assert!(state.id_store.bundle_get("mem-1").unwrap().is_none());
    }

    /// Deleting an id that never existed is not an error — it answers
    /// `{ deleted: false }`, same as the pre-migration `json!({"deleted": ..})`
    /// body did.
    #[tokio::test]
    async fn deletememory_reports_false_for_an_unknown_id() {
        let state = test_state();
        let (engine, mut output_rx) = WshRpcEngine::new();
        register(&engine, &state);

        let resp = send(&engine, &mut output_rx, COMMAND_DELETE_MEMORY, "does-not-exist").await;
        assert!(resp.error.is_empty(), "unexpected error: {}", resp.error);
        let result: DeleteBundleResult = serde_json::from_value(resp.data.expect("expected result data")).unwrap();
        assert!(!result.deleted);
    }

    #[tokio::test]
    async fn deletesystemmemory_deletes_a_real_system_row_and_reports_it() {
        let state = test_state();
        seed_memory(&state, "sysmem-1", true);
        let (engine, mut output_rx) = WshRpcEngine::new();
        register(&engine, &state);

        let resp = send(&engine, &mut output_rx, COMMAND_DELETE_SYSTEM_MEMORY, "sysmem-1").await;
        assert!(resp.error.is_empty(), "unexpected error: {}", resp.error);
        let result: DeleteBundleResult = serde_json::from_value(resp.data.expect("expected result data")).unwrap();
        assert!(result.deleted);
    }

    /// Both commands are recorded in the engine's schema with their exact
    /// type names, and share ONE response type (DeleteBundleResult) the
    /// same way they already shared CommandDeleteBundleData as a request.
    #[tokio::test]
    async fn register_typed_records_both_delete_commands_sharing_one_response_type() {
        let state = test_state();
        let (engine, _rx) = WshRpcEngine::new();
        register(&engine, &state);
        let schema = engine.schema_json();
        let rows = schema.as_array().unwrap();
        for cmd in [COMMAND_DELETE_MEMORY, COMMAND_DELETE_SYSTEM_MEMORY] {
            let row = rows
                .iter()
                .find(|r| r["command"] == cmd)
                .unwrap_or_else(|| panic!("{cmd} missing from the schema"));
            assert_eq!(row["requestName"], "CommandDeleteBundleData");
            assert_eq!(row["responseName"], "DeleteBundleResult");
        }
        // The rest of the bundle CRUD surface is now migrated too. This block
        // previously asserted these five were ABSENT from the schema, which was
        // a statement about a temporary state ("not migrated yet"), not an
        // invariant -- so migrating them correctly made it fail. It now asserts
        // what each one actually records, which is the thing worth pinning.
        //
        // `upsertmemory`/`upsertsystemmemory` take `CommandUpsertBundleData`:
        // the storage `Bundle` itself, flattened (the upsert body IS the
        // entity), plus an optional `base_sha256`. Only `id` and `name` are
        // required on the wire (every other field has a serde default), which
        // is what `BundleUpsertInput` expresses on the frontend side.
        for (cmd, req, resp) in [
            (COMMAND_GET_MEMORY, "CommandGetBundleData", "Bundle"),
            (COMMAND_UPSERT_MEMORY, "CommandUpsertBundleData", "Bundle"),
            (COMMAND_UPSERT_SYSTEM_MEMORY, "CommandUpsertBundleData", "Bundle"),
            (COMMAND_GLOBAL_MEMORY_HISTORY, "CommandGlobalMemoryHistoryData", "GlobalMemoryHistoryResult"),
            (COMMAND_GLOBAL_MEMORY_DIFF, "CommandGlobalMemoryDiffData", "GlobalMemoryDiffResult"),
            (COMMAND_GLOBAL_MEMORY_REVERT, "CommandGlobalMemoryRevertData", "GlobalMemoryRevertResult"),
            (COMMAND_GLOBAL_MEMORY_REMOVED, "CommandGlobalMemoryRemovedData", "GlobalMemoryRemovedResult"),
            (COMMAND_GLOBAL_MEMORY_REACH_LIST, "CommandGlobalMemoryReachListData", "GlobalMemoryReachListResult"),
            (COMMAND_GLOBAL_MEMORY_SET_REACH, "CommandGlobalMemorySetReachData", "GlobalMemoryReachEntry"),
            (
                COMMAND_REORDER_GLOBAL_BRAIN,
                "CommandReorderGlobalBundlesData",
                "ReorderGlobalBundlesResult",
            ),
            (
                COMMAND_GET_CLAUDE_GLOBAL_CONFIG,
                "CommandGetClaudeGlobalConfigData",
                "ClaudeGlobalConfig",
            ),
        ] {
            let row = rows
                .iter()
                .find(|r| r["command"] == cmd)
                .unwrap_or_else(|| panic!("{cmd} missing from the schema"));
            assert_eq!(row["requestName"], req, "{cmd} request");
            assert_eq!(row["responseName"], resp, "{cmd} response");
        }

        // `listmemories` answers with `Vec<Bundle>`. `short_name` deliberately
        // leaves a generic whole (truncating `Vec<a::B>` at the last `::`
        // would yield `B>`, which names nothing), so match on the shape rather
        // than pinning the full crate path.
        let list = rows
            .iter()
            .find(|r| r["command"] == COMMAND_LIST_MEMORIES)
            .expect("listmemories missing from the schema");
        assert_eq!(list["requestName"], "CommandListBundlesData");
        let list_resp = list["responseName"].as_str().unwrap_or_default();
        assert!(
            list_resp.starts_with("alloc::vec::Vec<") && list_resp.ends_with("::Bundle>"),
            "listmemories should answer with a Vec of Bundle, got {list_resp}"
        );
    }
}

// Conditional saves (`base_sha256`) and Memory → Global's history
// commands — SPEC_MEMORY_FOLLOWS_THE_AGENT_2026_09_24.md §2.3/§2.4.
#[cfg(test)]
mod global_memory_ui_tests {
    use super::*;
    use crate::backend::rpc_types::RpcMessage;
    use crate::backend::rpc_types::GlobalMemoryReachEntry;
    use crate::server::tests::test_state;

    async fn call(
        engine: &Arc<WshRpcEngine>,
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<RpcMessage>,
        command: &str,
        data: serde_json::Value,
    ) -> RpcMessage {
        let reqid = format!("req-{}", uuid::Uuid::new_v4());
        engine.handle_message(RpcMessage {
            command: command.to_string(),
            reqid: reqid.clone(),
            data: Some(data),
            ..Default::default()
        });
        let resp = tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(resp.resid, reqid);
        resp
    }

    async fn ok<T: serde::de::DeserializeOwned>(
        engine: &Arc<WshRpcEngine>,
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<RpcMessage>,
        command: &str,
        data: serde_json::Value,
    ) -> T {
        let resp = call(engine, rx, command, data).await;
        assert!(resp.error.is_empty(), "{command}: unexpected error: {}", resp.error);
        serde_json::from_value(resp.data.unwrap_or(serde_json::Value::Null)).unwrap()
    }

    fn hash(name: &str, instructions: &str) -> String {
        crate::backend::storage::bundle_versions::content_hash(name, instructions)
    }

    /// Creates an ordinary Global Memory entry through the real save path
    /// and returns its id.
    async fn create_entry(
        engine: &Arc<WshRpcEngine>,
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<RpcMessage>,
        name: &str,
        instructions: &str,
    ) -> String {
        let saved: Bundle = ok(engine, rx, COMMAND_UPSERT_MEMORY, json!({
            "id": "", "name": name, "is_global": true, "instructions": instructions,
        }))
        .await;
        saved.id
    }

    #[tokio::test]
    async fn upsertmemory_with_a_matching_base_saves() {
        let state = test_state();
        let (engine, mut rx) = WshRpcEngine::new();
        register(&engine, &state);
        let id = create_entry(&engine, &mut rx, "Rules", "v1").await;

        let resp = call(&engine, &mut rx, COMMAND_UPSERT_MEMORY, json!({
            "id": id, "name": "Rules", "is_global": true, "instructions": "v2",
            "base_sha256": hash("Rules", "v1"),
        }))
        .await;
        assert!(resp.error.is_empty(), "unexpected error: {}", resp.error);
        assert_eq!(state.id_store.bundle_get(&id).unwrap().unwrap().instructions, "v2");
    }

    #[tokio::test]
    async fn upsertmemory_with_a_stale_base_is_a_conflict_and_changes_nothing() {
        let state = test_state();
        let (engine, mut rx) = WshRpcEngine::new();
        register(&engine, &state);
        let id = create_entry(&engine, &mut rx, "Rules", "v1").await;
        // Someone else saves while the human's draft is still based on v1.
        ok::<Bundle>(&engine, &mut rx, COMMAND_UPSERT_MEMORY, json!({
            "id": id, "name": "Rules", "is_global": true, "instructions": "agent edit",
        }))
        .await;
        let versions_before = state.id_store.bundle_version_list(&id).unwrap().len();

        let resp = call(&engine, &mut rx, COMMAND_UPSERT_MEMORY, json!({
            "id": id, "name": "Rules", "is_global": true, "instructions": "human draft",
            "base_sha256": hash("Rules", "v1"),
        }))
        .await;
        assert!(resp.error.contains("conflict:"), "expected a conflict, got {:?}", resp.error);
        assert_eq!(state.id_store.bundle_get(&id).unwrap().unwrap().instructions, "agent edit");
        assert_eq!(state.id_store.bundle_version_list(&id).unwrap().len(), versions_before);
    }

    #[tokio::test]
    async fn upsertmemory_without_a_base_behaves_as_before() {
        let state = test_state();
        let (engine, mut rx) = WshRpcEngine::new();
        register(&engine, &state);
        let id = create_entry(&engine, &mut rx, "Rules", "v1").await;
        ok::<Bundle>(&engine, &mut rx, COMMAND_UPSERT_MEMORY, json!({
            "id": id, "name": "Rules", "is_global": true, "instructions": "v2",
        }))
        .await;
        assert_eq!(state.id_store.bundle_get(&id).unwrap().unwrap().instructions, "v2");
    }

    #[tokio::test]
    async fn upsertsystemmemory_honours_the_base_too() {
        let state = test_state();
        let (engine, mut rx) = WshRpcEngine::new();
        register(&engine, &state);
        let saved: Bundle = ok(&engine, &mut rx, COMMAND_UPSERT_SYSTEM_MEMORY, json!({
            "id": "sys-base", "name": "Policy", "instructions": "v1",
        }))
        .await;
        let resp = call(&engine, &mut rx, COMMAND_UPSERT_SYSTEM_MEMORY, json!({
            "id": saved.id, "name": "Policy", "instructions": "draft",
            "base_sha256": hash("Policy", "something else"),
        }))
        .await;
        assert!(resp.error.contains("conflict:"), "expected a conflict, got {:?}", resp.error);
        assert_eq!(state.id_store.bundle_get("sys-base").unwrap().unwrap().instructions, "v1");

        ok::<Bundle>(&engine, &mut rx, COMMAND_UPSERT_SYSTEM_MEMORY, json!({
            "id": "sys-base", "name": "Policy", "instructions": "v2",
            "base_sha256": hash("Policy", "v1"),
        }))
        .await;
        assert_eq!(state.id_store.bundle_get("sys-base").unwrap().unwrap().instructions, "v2");
    }

    /// A system-tier save by a registered agent is recorded as that agent, not the window; both are non-seeder writers.
    #[tokio::test]
    async fn upsertsystemmemory_records_an_agent_as_the_agent() {
        use crate::backend::rpc_types::RpcContext;
        let state = test_state();
        let (engine, mut rx) = WshRpcEngine::new();
        register(&engine, &state);
        engine.set_rpc_context(RpcContext { agent_id: "sys-writer".to_string(), ..Default::default() });
        ok::<Bundle>(&engine, &mut rx, COMMAND_UPSERT_SYSTEM_MEMORY, json!({
            "id": "sys-attr", "name": "Policy", "instructions": "v1",
        }))
        .await;
        let versions = state.id_store.bundle_version_list("sys-attr").unwrap();
        assert_eq!((versions[0].written_by.as_str(), versions[0].source.as_str()), ("sys-writer", "agent"));
        engine.set_rpc_context(RpcContext::operator_for_tests());
        ok::<Bundle>(&engine, &mut rx, COMMAND_UPSERT_SYSTEM_MEMORY, json!({
            "id": "sys-attr", "name": "Policy", "instructions": "v2",
        }))
        .await;
        let versions = state.id_store.bundle_version_list("sys-attr").unwrap();
        assert_eq!((versions[0].written_by.as_str(), versions[0].source.as_str()), ("armory-ui", "human"));
    }

    #[tokio::test]
    async fn history_diff_and_revert_round_trip() {
        let state = test_state();
        let (engine, mut rx) = WshRpcEngine::new();
        register(&engine, &state);
        assert!(engine.mark_operator_proven());
        let id = create_entry(&engine, &mut rx, "Rules", "line one\n").await;
        ok::<Bundle>(&engine, &mut rx, COMMAND_UPSERT_MEMORY, json!({
            "id": id, "name": "Rules", "is_global": true, "instructions": "line one\nline two\n",
        }))
        .await;

        let history: GlobalMemoryHistoryResult =
            ok(&engine, &mut rx, COMMAND_GLOBAL_MEMORY_HISTORY, json!({ "id": id })).await;
        assert_eq!(history.versions.len(), 2);
        let (newest, oldest) = (history.versions[0].clone(), history.versions[1].clone());
        assert_eq!(newest.written_by, "armory-ui");
        // The latest version's hash is what the editor sends as its base.
        assert_eq!(newest.content_hash, hash("Rules", "line one\nline two\n"));

        let diff: GlobalMemoryDiffResult = ok(&engine, &mut rx, COMMAND_GLOBAL_MEMORY_DIFF, json!({
            "id": id, "from_version_id": oldest.id, "to_version_id": newest.id,
        }))
        .await;
        assert_eq!(diff.diff, "  line one\n+ line two\n");

        let reverted: GlobalMemoryRevertResult = ok(&engine, &mut rx, COMMAND_GLOBAL_MEMORY_REVERT, json!({
            "id": id, "target_version_id": oldest.id,
        }))
        .await;
        let v = reverted.version.expect("an ordinary revert always records a version");
        assert_eq!(v.source, "revert");
        assert_eq!(v.written_by, "armory-ui");
        assert!(v.source_detail.contains(&oldest.id));
        assert_eq!(state.id_store.bundle_get(&id).unwrap().unwrap().instructions, "line one\n");
        assert_eq!(state.id_store.bundle_version_list(&id).unwrap().len(), 3, "revert appends, never rewrites");
    }

    #[tokio::test]
    async fn diff_refuses_a_version_from_another_entry() {
        let state = test_state();
        let (engine, mut rx) = WshRpcEngine::new();
        register(&engine, &state);
        let a = create_entry(&engine, &mut rx, "A", "a").await;
        let b = create_entry(&engine, &mut rx, "B", "b").await;
        let va = state.id_store.bundle_version_list(&a).unwrap()[0].id.clone();
        let vb = state.id_store.bundle_version_list(&b).unwrap()[0].id.clone();
        let resp = call(&engine, &mut rx, COMMAND_GLOBAL_MEMORY_DIFF, json!({
            "id": a, "from_version_id": va, "to_version_id": vb,
        }))
        .await;
        assert!(resp.error.contains("do not belong"), "got {:?}", resp.error);
        let resp = call(&engine, &mut rx, COMMAND_GLOBAL_MEMORY_REVERT, json!({
            "id": a, "target_version_id": vb,
        }))
        .await;
        assert!(resp.error.contains("does not belong"), "got {:?}", resp.error);
    }

    #[tokio::test]
    async fn history_refuses_a_non_global_bundle() {
        let state = test_state();
        let (engine, mut rx) = WshRpcEngine::new();
        register(&engine, &state);
        let saved: Bundle = ok(&engine, &mut rx, COMMAND_UPSERT_MEMORY, json!({
            "id": "", "name": "Private preset", "is_global": false, "instructions": "x",
        }))
        .await;
        let resp = call(&engine, &mut rx, COMMAND_GLOBAL_MEMORY_HISTORY, json!({ "id": saved.id })).await;
        assert!(resp.error.contains("not a Global Memory entry"), "got {:?}", resp.error);
    }

    // The pane's Remove leaves a record; the removed entry is listed with who
    // removed it, and `globalmemory:revert` to that record restores it as
    // Global Memory, last in the order (it would sort first by name).
    #[tokio::test]
    async fn a_removed_entry_is_listed_and_restored_through_revert() {
        let state = test_state();
        let (engine, mut rx) = WshRpcEngine::new();
        register(&engine, &state);
        assert!(engine.mark_operator_proven());
        let id = create_entry(&engine, &mut rx, "Alpha", "the rules").await;
        let other = create_entry(&engine, &mut rx, "Zed", "other rules").await;
        ok::<Bundle>(&engine, &mut rx, COMMAND_UPSERT_MEMORY, json!({
            "id": id, "name": "Alpha", "is_global": false, "instructions": "the rules",
        }))
        .await;

        let removed: GlobalMemoryRemovedResult = ok(&engine, &mut rx, COMMAND_GLOBAL_MEMORY_REMOVED, json!({})).await;
        assert_eq!(removed.entries.len(), 1);
        let entry = removed.entries[0].clone();
        assert_eq!((entry.id.as_str(), entry.name.as_str(), entry.removed_by.as_str()), (id.as_str(), "Alpha", "armory-ui"));
        assert!(entry.removed_at > 0);

        // Its history is still reachable, and says what happened.
        let history: GlobalMemoryHistoryResult = ok(&engine, &mut rx, COMMAND_GLOBAL_MEMORY_HISTORY, json!({ "id": id })).await;
        assert_eq!((history.versions[0].id.as_str(), history.versions[0].source.as_str()), (entry.version_id.as_str(), "remove"));

        let restored: GlobalMemoryRevertResult = ok(&engine, &mut rx, COMMAND_GLOBAL_MEMORY_REVERT, json!({
            "id": id, "target_version_id": entry.version_id,
        }))
        .await;
        assert_eq!(restored.version.expect("a restore records a version").source, "revert");
        let row = state.id_store.bundle_get(&id).unwrap().unwrap();
        assert!(row.is_global);
        assert_eq!(row.instructions, "the rules");
        let order: Vec<String> = state.id_store.bundle_list_global().unwrap().into_iter().map(|b| b.id).collect();
        assert_eq!(order, [other, id], "restored last");
        let after: GlobalMemoryRemovedResult = ok(&engine, &mut rx, COMMAND_GLOBAL_MEMORY_REMOVED, json!({})).await;
        assert!(after.entries.is_empty());
    }

    // Deleted in Settings > Instruction sets: off that list, and restorable under its own name.
    #[tokio::test]
    async fn an_entry_deleted_as_an_instruction_set_is_listed_as_removed_and_restored() {
        let state = test_state();
        let (engine, mut rx) = WshRpcEngine::new();
        register(&engine, &state);
        assert!(engine.mark_operator_proven());
        let id = create_entry(&engine, &mut rx, "Alpha", "the rules").await;
        let deleted: DeleteBundleResult = ok(&engine, &mut rx, COMMAND_DELETE_MEMORY, json!({ "id": id })).await;
        assert!(deleted.deleted);
        assert!(list_memories(&state).unwrap().iter().all(|b| b.id != id));

        let removed: GlobalMemoryRemovedResult = ok(&engine, &mut rx, COMMAND_GLOBAL_MEMORY_REMOVED, json!({})).await;
        let entry = removed.entries.first().cloned().expect("listed as removed");
        assert_eq!((entry.id.as_str(), entry.name.as_str(), entry.removed_by.as_str()), (id.as_str(), "Alpha", "armory-ui"));

        ok::<GlobalMemoryRevertResult>(&engine, &mut rx, COMMAND_GLOBAL_MEMORY_REVERT, json!({
            "id": id, "target_version_id": entry.version_id,
        }))
        .await;
        let row = list_memories(&state).unwrap().into_iter().find(|b| b.id == id).expect("back on the list");
        assert!(row.is_global);
        assert_eq!((row.name.as_str(), row.instructions.as_str()), ("Alpha", "the rules"));
    }

    async fn assert_not_found_by_id(engine: &Arc<WshRpcEngine>, rx: &mut tokio::sync::mpsc::UnboundedReceiver<RpcMessage>, id: &str) {
        for command in [COMMAND_GET_MEMORY, crate::backend::rpc_types::COMMAND_BUNDLE_GET, crate::backend::rpc_types::COMMAND_BUNDLE_EXPORT] {
            let gone = call(engine, rx, command, json!({ "id": id })).await;
            assert!(gone.error.contains(id) && !format!("{gone:?}").contains("the rules"), "{command}: {gone:?}");
        }
    }

    // The person's second machine, told of the delete by the first: the entry is as gone as where it was deleted.
    #[tokio::test]
    async fn an_entry_deleted_on_another_machine_is_gone_here_for_every_reader() {
        use crate::backend::memory::fleet::{apply_remove, Actor, Applied, FleetRemoval, Outcome};
        let state = test_state();
        state.id_store.bundle_scope_ensure().unwrap();
        let (engine, mut rx) = WshRpcEngine::new();
        register(&engine, &state);
        crate::server::app_api::bundle::register(&engine, &state);
        assert!(engine.mark_operator_proven());
        let id = create_entry(&engine, &mut rx, "Alpha", "the rules").await;
        let mut def = crate::backend::storage::agents::test_agent_def("a1", "Ada", "claude", "agent", 1, "");
        state.mstore.agent_def_insert(&mut def).unwrap();
        state.mstore.agent_bundles_set("a1", std::slice::from_ref(&id)).unwrap();
        let picked = || crate::backend::storage::agent_picked_bundles(&state.mstore, &state.id_store, "a1").len();
        assert_eq!(picked(), 1);

        let removal = FleetRemoval { id: id.clone(), removed_at: agentmux_common::time::now_ms() + 10, edited_by: "armory-ui".into(), deleted: true };
        let outcome = apply_remove(&state.id_store, &removal, Actor { label: "ada@first", uid: "" }).unwrap();
        assert!(matches!(outcome, Outcome::Applied(Applied::Removed)), "{outcome:?}");

        assert!(list_memories(&state).unwrap().iter().all(|b| b.id != id));
        assert_not_found_by_id(&engine, &mut rx, &id).await;
        assert_eq!(picked(), 0);
        let edit = json!({ "id": id, "name": "Alpha", "is_global": true, "instructions": "edited meanwhile" });
        let refused = call(&engine, &mut rx, COMMAND_UPSERT_MEMORY, edit).await.error;
        assert!(refused.starts_with("This entry was deleted"), "{refused}");
        assert_eq!(global_memory_removed(&state).unwrap().entries.remove(0).name, "Alpha", "and it can be restored here");
    }

    // Both saves that take an id: a window that still shows the entry must not bring it back by saving over it.
    #[tokio::test]
    async fn saving_over_a_deleted_entry_is_refused_and_a_restore_makes_it_editable_again() {
        let state = test_state();
        let (engine, mut rx) = WshRpcEngine::new();
        register(&engine, &state);
        crate::server::app_api::bundle::register(&engine, &state);
        assert!(engine.mark_operator_proven());
        let id = create_entry(&engine, &mut rx, "Alpha", "the rules").await;
        ok::<DeleteBundleResult>(&engine, &mut rx, COMMAND_DELETE_MEMORY, json!({ "id": id })).await;
        let kept = state.id_store.bundle_get(&id).unwrap().unwrap();
        let versions = state.id_store.bundle_version_list(&id).unwrap().len();
        assert_not_found_by_id(&engine, &mut rx, &id).await;

        let edit = json!({ "id": id, "name": "Alpha", "is_global": true, "instructions": "edited meanwhile" });
        let mut based = edit.clone();
        based["base_sha256"] = json!(hash("Alpha", "the rules"));
        for (command, body) in [(COMMAND_UPSERT_MEMORY, edit.clone()), (COMMAND_UPSERT_MEMORY, based), (crate::backend::rpc_types::COMMAND_BUNDLE_UPSERT, edit.clone())] {
            let refused = call(&engine, &mut rx, command, body).await.error;
            assert!(refused.starts_with("This entry was deleted, so your change was not saved."), "{command}: {refused}");
        }
        let row = state.id_store.bundle_get(&id).unwrap().unwrap();
        assert_eq!((row.name, row.instructions, row.updated_at), (kept.name, kept.instructions, kept.updated_at));
        assert_eq!(state.id_store.bundle_version_list(&id).unwrap().len(), versions);

        let entry = global_memory_removed(&state).unwrap().entries.remove(0);
        let cmd = CommandGlobalMemoryRevertData { id: id.clone(), target_version_id: entry.version_id };
        global_memory_ui_revert(&state.id_store, &cmd, "armory-ui").expect("restored");
        ok::<Bundle>(&engine, &mut rx, COMMAND_UPSERT_MEMORY, edit).await;
        assert_eq!(state.id_store.bundle_get(&id).unwrap().unwrap().instructions, "edited meanwhile");
    }

    // The deleted entry's name is free, so another may have it by the time the person restores.
    #[tokio::test]
    async fn restoring_an_entry_whose_name_was_used_again_says_so_and_changes_nothing() {
        let state = test_state();
        let (engine, mut rx) = WshRpcEngine::new();
        register(&engine, &state);
        assert!(engine.mark_operator_proven());
        let first = create_entry(&engine, &mut rx, "Alpha", "the rules").await;
        ok::<DeleteBundleResult>(&engine, &mut rx, COMMAND_DELETE_MEMORY, json!({ "id": first })).await;
        let second = create_entry(&engine, &mut rx, "Alpha", "newer rules").await;

        let entry = global_memory_removed(&state).unwrap().entries.remove(0);
        let cmd = CommandGlobalMemoryRevertData { id: first.clone(), target_version_id: entry.version_id.clone() };
        let refused = global_memory_ui_revert(&state.id_store, &cmd, "armory-ui").err().expect("refused");
        assert_eq!(refused, "Another entry or instruction set is named \"Alpha\". Rename it, then try again.");
        assert_eq!(global_memory_removed(&state).unwrap().entries.remove(0).version_id, entry.version_id);

        let mut live = state.id_store.bundle_get(&second).unwrap().unwrap();
        assert_eq!((live.name.as_str(), live.instructions.as_str()), ("Alpha", "newer rules"));
        live.name = "Beta".into();
        state.id_store.bundle_upsert(&live).unwrap();
        global_memory_ui_revert(&state.id_store, &cmd, "armory-ui").expect("restored once the name is free");
        assert_eq!(state.id_store.bundle_get(&first).unwrap().unwrap().name, "Alpha");
    }

    // The pane's reach switch: an entry that existed before reach stays on this machine, the
    // switch sends it to the fleet and back, and the entry's text and time are left alone.
    #[tokio::test]
    async fn the_pane_lists_and_switches_an_entrys_reach() {
        let state = test_state();
        state.id_store.bundle_scope_ensure().unwrap();
        let (engine, mut rx) = WshRpcEngine::new();
        register(&engine, &state);
        let id = create_entry(&engine, &mut rx, "Alpha", "the rules").await;
        let before = state.id_store.bundle_get(&id).unwrap().unwrap();

        let reach_of = |list: &GlobalMemoryReachListResult, id: &str| {
            list.entries.iter().find(|e| e.id == id).map(|e| e.reach.clone())
        };
        let list: GlobalMemoryReachListResult = ok(&engine, &mut rx, COMMAND_GLOBAL_MEMORY_REACH_LIST, json!({})).await;
        assert_eq!(reach_of(&list, &id).as_deref(), Some("fleet"), "a new entry follows the fleet");

        let set: GlobalMemoryReachEntry = ok(&engine, &mut rx, COMMAND_GLOBAL_MEMORY_SET_REACH, json!({ "id": id, "reach": "machine" })).await;
        assert_eq!((set.id.as_str(), set.reach.as_str()), (id.as_str(), "machine"));
        let list: GlobalMemoryReachListResult = ok(&engine, &mut rx, COMMAND_GLOBAL_MEMORY_REACH_LIST, json!({})).await;
        assert_eq!(reach_of(&list, &id).as_deref(), Some("machine"));
        let after = state.id_store.bundle_get(&id).unwrap().unwrap();
        assert_eq!((after.instructions, after.updated_at), (before.instructions, before.updated_at), "the text and its time are untouched");

        ok::<GlobalMemoryReachEntry>(&engine, &mut rx, COMMAND_GLOBAL_MEMORY_SET_REACH, json!({ "id": id, "reach": "fleet" })).await;
        let list: GlobalMemoryReachListResult = ok(&engine, &mut rx, COMMAND_GLOBAL_MEMORY_REACH_LIST, json!({})).await;
        assert_eq!(reach_of(&list, &id).as_deref(), Some("fleet"));
    }

    // The switch refuses what the MCP tool refuses: a system entry stays on this machine, and
    // a reach is one of two words.
    #[tokio::test]
    async fn the_pane_cannot_send_a_system_entry_away_or_set_a_made_up_reach() {
        let state = test_state();
        state.id_store.bundle_scope_ensure().unwrap();
        let mut sys: Bundle = serde_json::from_value(json!({ "id": "sys-reach", "name": "Sys", "instructions": "x", "is_global": true, "is_system": true })).unwrap();
        sys.is_system = true;
        state.id_store.bundle_upsert_system(&sys).unwrap();
        let (engine, mut rx) = WshRpcEngine::new();
        register(&engine, &state);
        let id = create_entry(&engine, &mut rx, "Alpha", "the rules").await;

        let list: GlobalMemoryReachListResult = ok(&engine, &mut rx, COMMAND_GLOBAL_MEMORY_REACH_LIST, json!({})).await;
        assert!(list.entries.iter().all(|e| e.id != "sys-reach" || e.reach == "machine"));
        let sys = call(&engine, &mut rx, COMMAND_GLOBAL_MEMORY_SET_REACH, json!({ "id": "sys-reach", "reach": "fleet" })).await;
        assert!(sys.error.contains("system"), "a system entry cannot be sent to the fleet");
        let bad = call(&engine, &mut rx, COMMAND_GLOBAL_MEMORY_SET_REACH, json!({ "id": id, "reach": "everywhere" })).await;
        assert!(bad.error.contains("reach must be"), "a reach is fleet or machine");
    }

    // Unlike the MCP tools, Memory → Global sees system-tier history — it can
    // already edit those entries. A no-op revert of one records nothing.
    #[tokio::test]
    async fn system_entries_have_history_and_a_no_op_revert_records_nothing() {
        let state = test_state();
        let (engine, mut rx) = WshRpcEngine::new();
        register(&engine, &state);
        for body in ["v1", "v2"] {
            ok::<Bundle>(&engine, &mut rx, COMMAND_UPSERT_SYSTEM_MEMORY, json!({
                "id": "sys-hist", "name": "Policy", "instructions": body,
            }))
            .await;
        }
        let history: GlobalMemoryHistoryResult =
            ok(&engine, &mut rx, COMMAND_GLOBAL_MEMORY_HISTORY, json!({ "id": "sys-hist" })).await;
        assert_eq!(history.versions.len(), 2);

        let latest = history.versions[0].id.clone();
        let reverted: GlobalMemoryRevertResult = ok(&engine, &mut rx, COMMAND_GLOBAL_MEMORY_REVERT, json!({
            "id": "sys-hist", "target_version_id": latest,
        }))
        .await;
        assert!(reverted.version.is_none());

        let oldest = history.versions[1].id.clone();
        let reverted: GlobalMemoryRevertResult = ok(&engine, &mut rx, COMMAND_GLOBAL_MEMORY_REVERT, json!({
            "id": "sys-hist", "target_version_id": oldest,
        }))
        .await;
        assert_eq!(reverted.version.expect("a real revert records a version").source, "revert");
        let row = state.id_store.bundle_get("sys-hist").unwrap().unwrap();
        assert_eq!(row.instructions, "v1");
        assert!(row.is_system, "reverting must not demote a system entry");
    }

    // Reverting a system entry to the text AgentMux seeded hands it back to
    // the seeder: later Operator Config updates apply again.
    #[tokio::test]
    async fn reverting_a_system_entry_to_seeded_text_restores_seeder_ownership() {
        use crate::backend::operator_config_seed::WRITTEN_BY;
        let state = test_state();
        let (engine, mut rx) = WshRpcEngine::new();
        register(&engine, &state);
        let mut seeded = Bundle {
            id: "sys-own".into(),
            name: "Policy".into(),
            description: String::new(),
            is_blank: false,
            is_global: true,
            provider: String::new(),
            model: String::new(),
            instructions: "seeded v1".into(),
            instructions_by_provider: "{}".into(),
            context_files: "[]".into(),
            mcp_servers: "[]".into(),
            skills: "[]".into(),
            sort_order: 0,
            created_at: 1,
            updated_at: 1,
            is_system: true,
        };
        state.id_store.bundle_reseed_system_if_owned(&seeded, WRITTEN_BY, "test_seed", "{}").unwrap();
        ok::<Bundle>(&engine, &mut rx, COMMAND_UPSERT_SYSTEM_MEMORY, json!({
            "id": "sys-own", "name": "Policy", "instructions": "local edit",
        }))
        .await;

        let history: GlobalMemoryHistoryResult =
            ok(&engine, &mut rx, COMMAND_GLOBAL_MEMORY_HISTORY, json!({ "id": "sys-own" })).await;
        let seeded_version = history.versions.iter().find(|v| v.written_by == WRITTEN_BY).unwrap().id.clone();
        let reverted: GlobalMemoryRevertResult = ok(&engine, &mut rx, COMMAND_GLOBAL_MEMORY_REVERT, json!({
            "id": "sys-own", "target_version_id": seeded_version,
        }))
        .await;
        assert_eq!(reverted.version.unwrap().written_by, WRITTEN_BY);

        seeded.instructions = "seeded v2".into();
        let outcome = state.id_store.bundle_reseed_system_if_owned(&seeded, WRITTEN_BY, "test_seed", "{}").unwrap();
        assert!(!matches!(outcome, crate::backend::storage::BundleReseedOutcome::SkippedLocalEdit), "{outcome:?}");
        assert_eq!(state.id_store.bundle_get("sys-own").unwrap().unwrap().instructions, "seeded v2");
    }
}

#[cfg(test)]
#[path = "bundle_handler_tests.rs"]
mod bundle_handler_tests;
