// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `bundle.export_for_agent` / `bundle.export_for_agent_with_history`: build an
//! ABF from a live agent definition, optionally with its session history under
//! the size budgets defined here.

use super::*;

/// `bundle.export_for_agent` — ABF v0.2 §2.3. The only export path that
/// carries native memory: pulls a bundle's normal components (identical to
/// `bundle.export`) plus a snapshot of ONE agent's
/// `db_agent_native_memory` rows, refreshed from the live filesystem
/// first (see [`native_memory_handlers::refresh_memory_mirror_from_live_fs`]'s
/// doc comment for why that refresh is required, not optional). `bundle.
/// export` stays agent-less and memory-less — bundles are reusable across
/// many agents by design, so memory (inherently per-agent) needs its own,
/// explicitly-scoped entry point rather than an implicit "whichever agent
/// happens to be attached" guess.
#[derive(serde::Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/", rename = "BundleExportForAgentReq")]
pub(super) struct ExportForAgentReq {
    pub(crate) bundle_id: String,
    pub(crate) agent_id: String,
    #[serde(default)]
    #[ts(as = "Option<String>", optional)]
    pub(crate) format: String,
}

/// `bundle.export_for_agent` — ABF v0.2 §2.3. The only export path that
/// carries native memory: pulls a bundle's normal components (identical to
/// `bundle.export`) plus a snapshot of ONE agent's
/// `db_agent_native_memory` rows, refreshed from the live filesystem
/// first (see [`native_memory_handlers::refresh_memory_mirror_from_live_fs`]'s
/// doc comment for why that refresh is required, not optional). `bundle.
/// export` stays agent-less and memory-less — bundles are reusable across
/// many agents by design, so memory (inherently per-agent) needs its own,
/// explicitly-scoped entry point rather than an implicit "whichever agent
/// happens to be attached" guess. Extracted from the RPC closure into a
/// directly-callable, directly-testable function, matching
/// `bundle_import_preview_impl`'s pattern.
/// Shared by `bundle_export_for_agent_impl` and
/// `bundle_export_for_agent_with_history_impl`: resolve the bundle + agent,
/// build the base `BundleExport`, splice in native memory. Returns the
/// export, the resolved agent (the history variant needs its id), combined
/// warnings, and missing skill ids. Everything after this point (whether to
/// zip, whether to also append history files) is caller-specific.
pub(super) async fn build_export_for_agent(
    id_store: &crate::backend::storage::store::Store,
    mstore: &crate::backend::storage::store::Store,
    identity_store: &crate::backend::storage::store::Store,
    bundle_id: &str,
    agent_id: &str,
    err_prefix: &str,
) -> Result<(
    crate::backend::bundle_export::BundleExport,
    crate::backend::storage::store::AgentDefinition,
    Vec<String>,
    Vec<String>,
), String> {
    let bundle = id_store
        .bundle_get_undeleted(bundle_id)
        .map_err(|e| format!("{err_prefix}: {e}"))?
        .ok_or_else(|| format!("{err_prefix}: no instruction set with id {bundle_id}"))?;
    let agent = mstore
        .agent_def_get(agent_id)
        .map_err(|e| format!("{err_prefix}: {e}"))?
        .ok_or_else(|| format!("{err_prefix}: no agent with id {agent_id}"))?;

    // Same resolver as the agent-less path, so the two cannot disagree about
    // what the bundle contains.
    let components = resolve_bundle_components(mstore, identity_store, &bundle.id)
        .map_err(|e| format!("{err_prefix}: {e}"))?;
    let mut handler_warnings: Vec<String> = Vec::new();
    // Always empty now — see the note at the agent-less export path.
    let missing_skill_ids: Vec<String> = Vec::new();

    // The hint names the agent this was exported from: the bundle itself
    // carries no harness (SPEC_AGENT_BUNDLE_FORMAT_V0_3_2026_10_05.md §3.2).
    let mut bundle = bundle;
    let provider = id_store.resolve_effective_provider_id(&agent);
    if !provider.is_empty() {
        bundle.model =
            crate::backend::storage::store::Store::resolve_effective_vendor(&provider, &agent.model_vendor_base_url);
        bundle.provider = provider;
    }

    let mut export = crate::backend::bundle_export::export_bundle(&bundle, &components.skills);
    let memory_files = agent_memory_files(id_store, mstore, &agent, &mut handler_warnings);
    splice_memory_component(&mut export, &memory_files).map_err(|e| format!("{err_prefix}: {e}"))?;

    // Project instructions — carried as a record of what the source agent was
    // reading, not as content to install. The working directory is resolved
    // the same way launch resolves it, so the export describes the directory
    // the agent actually runs in.
    let work_dir = crate::backend::project_instructions::effective_working_dir(
        &agent.working_directory,
        &agent.name,
    );
    let instructions = crate::backend::project_instructions::resolve_project_instructions(
        &agent.provider,
        &work_dir,
    );
    splice_project_instructions_component(&mut export, &instructions)
        .map_err(|e| format!("{err_prefix}: {e}"))?;

    let mut all_warnings = export.warnings.clone();
    all_warnings.append(&mut handler_warnings);

    Ok((export, agent, all_warnings, missing_skill_ids))
}

/// This agent's native memory, freshest as of now: the mirror is refreshed from the live filesystem, then
/// every mirrored file is read. A truncated or unreadable file is a warning, not a failure.
fn agent_memory_files(
    id_store: &crate::backend::storage::store::Store,
    mstore: &crate::backend::storage::store::Store,
    agent: &crate::backend::storage::store::AgentDefinition,
    warnings: &mut Vec<String>,
) -> Vec<(String, String)> {
    let mut memory_files: Vec<(String, String)> = Vec::new();
    if let Some(memory_dir) = crate::server::native_memory_handlers::memory_dir_for_agent_by_id(mstore, agent) {
        match crate::server::native_memory_handlers::refresh_memory_mirror_from_live_fs(&agent.id, &memory_dir, id_store) {
            Ok(truncated) => {
                // Surface truncation instead of silently exporting a partial file.
                for filename in truncated {
                    warnings.push(format!(
                        "{filename}: exceeds the native-memory size limit and was truncated; the exported copy is incomplete"
                    ));
                }
            }
            Err(e) => warnings.push(format!("native memory refresh failed (exporting mirror as-is): {e}")),
        }
    }
    match id_store.agent_native_memory_list_meta(&agent.id) {
        Ok(rows) => {
            for row in rows {
                match id_store.agent_native_memory_read(&agent.id, &row.filename) {
                    Ok(Some(content)) => memory_files.push((row.filename, content)),
                    Ok(None) => {} // deleted between list_meta and read — skip, not an error
                    Err(e) => warnings.push(format!("native memory: failed to read {}: {e}", row.filename)),
                }
            }
        }
        Err(e) => warnings.push(format!("native memory: failed to list: {e}")),
    }
    memory_files
}

pub(super) async fn bundle_export_for_agent_impl(
    id_store: &crate::backend::storage::store::Store,
    mstore: &crate::backend::storage::store::Store,
    identity_store: &crate::backend::storage::store::Store,
    req: ExportForAgentReq,
) -> Result<BundleExportResponse, String> {
    let (export, _agent, all_warnings, missing_skill_ids) =
        build_export_for_agent(id_store, mstore, identity_store, &req.bundle_id, &req.agent_id, "bundle.export_for_agent").await?;

    if req.format == "zip" {
        let zip_bytes = crate::backend::bundle_export::zip_bundle_export(&export)
            .map_err(|e| format!("bundle.export_for_agent: {e}"))?;
        use base64::Engine as _;
        let encoded = base64::engine::general_purpose::STANDARD.encode(&zip_bytes);
        return Ok(BundleExportResponse {
            root_slug: export.root_slug,
            files: None,
            skipped_skills: export.skipped_skills,
            warnings: all_warnings,
            missing_skill_ids,
            zip_base64: Some(encoded),
        });
    }

    Ok(BundleExportResponse {
        root_slug: export.root_slug,
        files: Some(export.files),
        skipped_skills: export.skipped_skills,
        warnings: all_warnings,
        missing_skill_ids,
        zip_base64: None,
    })
}

#[derive(serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/", rename = "BundleExportForAgentWithHistoryReq")]
pub(super) struct ExportForAgentWithHistoryReq {
    pub(crate) bundle_id: String,
    pub(crate) agent_id: String,
}

/// Response for `bundle.export_for_agent_with_history`, which always zips.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub(crate) struct BundleExportWithHistoryResponse {
    pub(crate) root_slug: String,
    pub(crate) skipped_skills: Vec<String>,
    pub(crate) warnings: Vec<String>,
    pub(crate) missing_skill_ids: Vec<String>,
    pub(crate) history_session_count: u32,
    pub(crate) zip_base64: String,
}

/// Per-transcript size ceiling for `bundle.export_for_agent_with_history`.
/// reagentx P1 on PR #2613: reading every session fully into a `String`
/// with no bound could exhaust server memory for the multi-GB histories
/// this feature exists to migrate. Unlike `MAX_ABF_FILE_SIZE_BYTES`
/// (context files, truncated with a warning when oversized — fine, since
/// a partial context file is still useful), a transcript is skipped
/// ENTIRELY rather than truncated: JSONL requires whole lines, and a
/// truncated mid-record file could fail to parse (or silently misparse)
/// on the receiving end, which is worse than the session being visibly
/// absent with a warning explaining why.
pub(super) const MAX_HISTORY_SESSION_FILE_SIZE_BYTES: u64 = 200 * 1024 * 1024;

/// Aggregate ceiling across every session included in one
/// `bundle.export_for_agent_with_history` call. reagentx P1, third review
/// round: a per-file cap alone doesn't bound an agent with many sessions
/// each just under it — this is the analogous total cap the sibling
/// import path already enforces (`MAX_TOTAL_UNCOMPRESSED_BYTES`,
/// `bundle_import.rs`), sized larger since export's job is specifically
/// to carry as much real history as reasonably fits, not to validate a
/// small hand-authored bundle. Sessions are processed in
/// `sessions_for_agent`'s existing `modified_at desc` order, so hitting
/// this cap keeps the most recent conversations and cuts off the oldest
/// — the same priority a human moving "my history" to a new machine would
/// want. Unlike import's reject-the-whole-thing-on-overflow behavior,
/// export keeps its existing best-effort philosophy: stop including
/// further sessions and say so in a warning, never fail the call outright.
pub(super) const MAX_TOTAL_HISTORY_BYTES: u64 = 500 * 1024 * 1024;

/// Given per-session sizes already in priority order (most-recent-first,
/// matching `sessions_for_agent`'s `modified_at desc` sort), decide how
/// many fit within `total_cap`. Returns `(count_included, stopped_at_cap)`.
/// Pure — no I/O — deliberately extracted so this decision is testable
/// with tiny numbers instead of needing real `MAX_TOTAL_HISTORY_BYTES`-
/// scale files on disk.
pub(super) fn sessions_within_total_budget(sizes: &[u64], total_cap: u64) -> (usize, bool) {
    let mut total = 0u64;
    for (i, &size) in sizes.iter().enumerate() {
        if total + size > total_cap {
            return (i, true);
        }
        total += size;
    }
    (sizes.len(), false)
}

/// Add the agent's conversations to `export` as `history/*.jsonl`, within the per-session and total size
/// limits, and say in `warnings` what was left out and why. Gives how many were included and their paths.
fn add_history(
    store: &crate::backend::storage::filestore::FileStore,
    definition_id: &str,
    export: &mut crate::backend::bundle_export::BundleExport,
    warnings: &mut Vec<String>,
) -> (u32, Vec<String>) {
    let mut included = 0u32;
    let mut history_paths: Vec<String> = Vec::new();
    let found = crate::backend::bundle_conversation::conversations(store, definition_id).unwrap_or_else(|e| {
        warnings.push(format!("history: failed to list the conversations: {e}"));
        Vec::new()
    });
    let known = found.len();

    // Pass 1: drop per-session-oversized ones. No reads yet — just the sizes the store
    // reports, so the pure budget decision below can be tested with tiny numbers.
    let mut sized = Vec::new();
    for conversation in found {
        if conversation.size.max(0) as u64 > MAX_HISTORY_SESSION_FILE_SIZE_BYTES {
            warnings.push(format!(
                "history: skipped {} — {} bytes exceeds the {} byte per-session limit",
                conversation.path, conversation.size, MAX_HISTORY_SESSION_FILE_SIZE_BYTES
            ));
        } else {
            sized.push(conversation);
        }
    }

    // Pass 2: how many of the (already newest-first) remaining sessions fit within the aggregate cap.
    let sizes: Vec<u64> = sized.iter().map(|c| c.size.max(0) as u64).collect();
    let sized_count = sized.len();
    let (fit_count, stopped_at_total_cap) = sessions_within_total_budget(&sizes, MAX_TOTAL_HISTORY_BYTES);
    if stopped_at_total_cap {
        let total: u64 = sizes[..fit_count].iter().sum();
        warnings.push(format!(
            "history: stopped after {total} bytes (limit {MAX_TOTAL_HISTORY_BYTES}) — {} additional session(s) omitted, oldest first",
            sized_count - fit_count
        ));
    }

    // Pass 3: render and include only what fit.
    for conversation in sized.into_iter().take(fit_count) {
        if crate::backend::transcript::damage::is_damaged(&conversation.zone) {
            warnings.push(format!("history: skipped {} — the store found it damaged", conversation.path));
            continue;
        }
        match crate::backend::bundle_conversation::render(store, &conversation.zone) {
            Ok(content) => {
                export.files.push(crate::backend::bundle_export::BundleExportFile { path: conversation.path.clone(), content });
                history_paths.push(conversation.path);
                included += 1;
            }
            Err(e) => warnings.push(format!("history: failed to read {}: {e}", conversation.path)),
        }
    }
    warnings.push(format!("history: included {included} of {known} known session(s)"));
    (included, history_paths)
}

/// `bundle.export_for_agent_with_history` —
/// `docs/specs/SPEC_AGENT_IDENTITY_HISTORY_PERSISTENCE_PROTOCOL_2026_08_16.md`
/// §3.3. Deliberately a SEPARATE, explicit, opt-in action from
/// `bundle.export_for_agent` — see `COMMAND_BUNDLE_EXPORT_FOR_AGENT_WITH_HISTORY`'s
/// doc comment for why conversation transcripts must never ride along in
/// the default (shareable, reusable-across-agents) bundle export. Builds
/// the identical base export, then appends the agent's conversation as the
/// history store holds it (`bundle_conversation`): one `history/*.jsonl` file
/// for the current session and one for each archived one, in the compact form.
/// A provider's own session file is never read or included
/// (`SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md` §3, the bundle export row):
/// it is a second raw copy of the conversation, removed by session id when a
/// session ends. Always returns a zip — a multi-file, potentially large archive
/// has no sensible inline-JSON shape, unlike the plain export's optional
/// format. The archive is returned to the caller and AgentMux keeps no copy of
/// it; the warnings say that it holds the conversation. A session that fails to
/// render (damaged, or over `MAX_HISTORY_SESSION_FILE_SIZE_BYTES`) is warned
/// about and skipped, never fails the whole export — same best-effort
/// philosophy as the memory-splicing step above.
///
/// - the reads, the rendering, the zip and the base64 encode run inside their
///   own `spawn_blocking` — synchronous, potentially slow I/O and CPU work
///   that must not block the async RPC worker thread.
/// - `MAX_TOTAL_HISTORY_BYTES` — a per-session cap alone doesn't bound an
///   agent with MANY sessions each just under it; the sibling import path
///   enforces an analogous total cap (`MAX_TOTAL_UNCOMPRESSED_BYTES`). The
///   current session comes first, then the archives newest first, so the cap
///   cuts the oldest. See `sessions_within_total_budget`.
pub(super) async fn bundle_export_for_agent_with_history_impl(
    id_store: Arc<crate::backend::storage::store::Store>,
    identity_store: Arc<crate::backend::storage::store::Store>,
    mstore: &crate::backend::storage::store::Store,
    transcripts: Option<Arc<crate::backend::storage::filestore::FileStore>>,
    req: ExportForAgentWithHistoryReq,
) -> Result<BundleExportWithHistoryResponse, String> {
    let (export, agent, all_warnings, missing_skill_ids) = build_export_for_agent(
        &id_store,
        mstore,
        &identity_store,
        &req.bundle_id,
        &req.agent_id,
        "bundle.export_for_agent_with_history",
    )
    .await?;
    let definition_id = agent.id.clone();

    tokio::task::spawn_blocking(move || {
        let mut export = export;
        let mut all_warnings = all_warnings;
        let (included, history_paths) = match transcripts {
            None => {
                all_warnings.push("history: the history store is not available, so no conversation was included".to_string());
                (0, Vec::new())
            }
            Some(store) => add_history(&store, &definition_id, &mut export, &mut all_warnings),
        };
        if included > 0 {
            all_warnings.push(
                "history: this archive contains the agent's conversation, in the history store's compact form; keep it as private as the store itself"
                    .to_string(),
            );
        }

        // §3.5: the files above are in the archive; say so in the manifest too.
        // Must happen before zipping — the manifest (bundle.json) is zipped from export.files.
        splice_history_component(&mut export, history_paths)
            .map_err(|e| format!("bundle.export_for_agent_with_history: {e}"))?;

        let zip_bytes = crate::backend::bundle_export::zip_bundle_export(&export)
            .map_err(|e| format!("bundle.export_for_agent_with_history: {e}"))?;
        use base64::Engine as _;
        let encoded = base64::engine::general_purpose::STANDARD.encode(&zip_bytes);
        Ok(BundleExportWithHistoryResponse {
            root_slug: export.root_slug,
            skipped_skills: export.skipped_skills,
            warnings: all_warnings,
            missing_skill_ids,
            history_session_count: included,
            zip_base64: encoded,
        })
    })
    .await
    .map_err(|e| format!("bundle.export_for_agent_with_history: blocking task panicked: {e}"))?
}

pub(super) fn register_bundle_export_for_agent(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let id_store = state.id_store.clone();
    let mstore = state.mstore.clone();
    let identity_store = state.identity_store.clone();
    engine.register_typed(
        COMMAND_BUNDLE_EXPORT_FOR_AGENT,
        move |req: ExportForAgentReq, _ctx| {
            let id_store = id_store.clone();
            let mstore = mstore.clone();
            let identity_store = identity_store.clone();
            async move {
                crate::backend::bundle_use::note("export_for_agent");
                bundle_export_for_agent_impl(&id_store, &mstore, &identity_store, req).await
            }
        },
    );
}

pub(super) fn register_bundle_export_for_agent_with_history(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let id_store = state.id_store.clone();
    let identity_store = state.identity_store.clone();
    let mstore = state.mstore.clone();
    let transcripts = state.global_transcript_store.clone();
    engine.register_typed(
        COMMAND_BUNDLE_EXPORT_FOR_AGENT_WITH_HISTORY,
        move |req: ExportForAgentWithHistoryReq, _ctx| {
            let id_store = id_store.clone();
            let identity_store = identity_store.clone();
            let mstore = mstore.clone();
            let transcripts = transcripts.clone();
            async move {
                crate::backend::bundle_use::note("export_for_agent_with_history");
                bundle_export_for_agent_with_history_impl(id_store, identity_store, &mstore, transcripts, req).await
            }
        },
    );
}
