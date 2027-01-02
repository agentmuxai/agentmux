use super::*;
use crate::server::api_error::ApiError;

/// `memory.list`: the agent whose memory files to list.
#[derive(Debug, serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct MemoryListReq {
    pub agent_id: String,
}

/// `memory.read`: one of the agent's memory files.
#[derive(Debug, serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct MemoryReadReq {
    pub agent_id: String,
    pub filename: String,
}

/// `memory.write`: one of the agent's memory files, and its new content.
#[derive(Debug, serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct MemoryWriteReq {
    pub agent_id: String,
    pub filename: String,
    pub content: String,
}

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    register_memory_list(engine, state);
    register_memory_read(engine, state);
    register_memory_write(engine, state);
}

fn register_memory_list(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_MEMORY_LIST, move |req: MemoryListReq, ctx| {
        let state = state.clone();
        async move {
            check_s1(&state.mstore, &ctx, &req.agent_id)?;
            memory_list_impl(&state, &req.agent_id).map_err(|e| e.to_string())
        }
    });
}

fn register_memory_read(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_MEMORY_READ, move |req: MemoryReadReq, ctx| {
        let state = state.clone();
        async move {
            check_s1(&state.mstore, &ctx, &req.agent_id)?;
            memory_read_impl(&state, &req.agent_id, &req.filename).map_err(|e| e.to_string())
        }
    });
}

fn register_memory_write(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_MEMORY_WRITE, move |req: MemoryWriteReq, ctx| {
        let state = state.clone();
        async move {
            check_s1(&state.mstore, &ctx, &req.agent_id)?;
            memory_write_impl(&state, &req.agent_id, &req.filename, &req.content, None).map_err(|e| e.to_string())
        }
    });
}

/// How [`memory_list_filtered_impl`] narrows the personal files it returns; `None` everywhere keeps every file.
#[derive(Debug, Default)]
pub(crate) struct MemoryListFilter<'a> {
    /// Case-insensitive substring of a file's filename.
    pub query: Option<&'a str>,
    /// Only files modified after this unix time in milliseconds (the unit `modified_at` uses).
    pub changed_since: Option<i64>,
}

pub(crate) fn memory_list_impl<'o>(
    state: &AppState,
    owner: impl Into<SelfOwner<'o>>,
) -> Result<NativeMemoryListResult, ApiError> {
    memory_list_filtered_impl(state, owner, &MemoryListFilter::default())
}

pub(crate) fn memory_list_filtered_impl<'o>(
    state: &AppState,
    owner: impl Into<SelfOwner<'o>>,
    filter: &MemoryListFilter<'_>,
) -> Result<NativeMemoryListResult, ApiError> {
    let owner = owner.into();
    let memory_dir = owner.dir(&state.mstore).map_err(|e| e.under("memory.list"))?;

    let mut files: Vec<NativeMemoryFileMeta> = Vec::new();
    let entries = match std::fs::read_dir(&memory_dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(NativeMemoryListResult { files: Vec::new(), unverified: false });
        }
        Err(e) => return Err(format!("memory.list: read_dir: {e}").into()),
    };
    let needle = filter.query.map(str::to_lowercase);
    for entry in entries {
        let entry = entry.map_err(|e| format!("memory.list: {e}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".md") { continue; }
        if let Some(needle) = &needle {
            if !name.to_lowercase().contains(needle) { continue; }
        }
        let file_type = entry.file_type()
            .map_err(|e| format!("memory.list: file_type {name}: {e}"))?;
        if !file_type.is_file() { continue; }
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("memory.list: metadata {name}: {e}").into()),
        };
        let modified_at = meta.modified().ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        if let Some(since) = filter.changed_since {
            if modified_at <= since { continue; }
        }
        let preview_content = {
            use std::io::Read;
            std::fs::File::open(entry.path())
                .map(|f| {
                    let mut buf = Vec::with_capacity(512);
                    f.take(512).read_to_end(&mut buf).ok();
                    String::from_utf8_lossy(&buf).into_owned()
                })
                .unwrap_or_default()
        };
        // The whole file, for its tokens and lines (memory files are notes,
        // capped like every other memory read).
        let (tokens_est, lines) = {
            use std::io::Read;
            let mut buf = Vec::new();
            match std::fs::File::open(entry.path())
                .and_then(|f| f.take(crate::server::native_memory_handlers::MAX_MEMORY_FILE_BYTES).read_to_end(&mut buf))
            {
                Ok(_) => {
                    let text = String::from_utf8_lossy(&buf);
                    (agentmux_common::tokens::estimate_tokens(&text), agentmux_common::tokens::count_lines(&text))
                }
                Err(_) => (agentmux_common::tokens::tokens_for_chars(meta.len()), 0),
            }
        };
        files.push(NativeMemoryFileMeta {
            is_index: name == "MEMORY.md",
            metadata_type: crate::server::native_memory_handlers::parse_memory_frontmatter_type(&preview_content),
            size_bytes: meta.len(),
            tokens_est,
            lines,
            modified_at,
            filename: name,
        });
    }
    files.sort_by(|a, b| b.is_index.cmp(&a.is_index).then(a.filename.cmp(&b.filename)));
    Ok(NativeMemoryListResult { files, unverified: false })
}

/// A filename that breaks the rules for a memory file is the caller's to correct.
fn check_filename(call: &str, filename: &str) -> Result<(), ApiError> {
    crate::server::native_memory_handlers::validate_memory_filename(filename)
        .map_err(|e| ApiError::bad_request(format!("{call}: {e}")))
}

/// A read the file system refused: the agent has no such file, or the file system failed.
fn read_failure(filename: &str, e: std::io::Error) -> ApiError {
    let words = format!("memory.read: {filename}: {e}");
    if e.kind() == std::io::ErrorKind::NotFound {
        ApiError::not_found(words)
    } else {
        ApiError::internal(words)
    }
}

pub(crate) fn memory_read_impl<'o>(
    state: &AppState,
    owner: impl Into<SelfOwner<'o>>,
    filename: &str,
) -> Result<NativeMemoryReadFileResult, ApiError> {
    let owner = owner.into();
    check_filename("memory.read", filename)?;
    let path = owner.dir(&state.mstore).map_err(|e| e.under("memory.read"))?.join(filename);

    let file_type = std::fs::symlink_metadata(&path).map_err(|e| read_failure(filename, e))?.file_type();
    if !file_type.is_file() {
        return Err(ApiError::bad_request(format!("memory.read: {filename} is not a regular file")));
    }
    const MAX: u64 = 10 * 1024 * 1024;
    let mut buf = Vec::new();
    std::fs::File::open(&path)
        .and_then(|f| { use std::io::Read; f.take(MAX).read_to_end(&mut buf) })
        .map_err(|e| read_failure(filename, e))?;
    let content = String::from_utf8_lossy(&buf).into_owned();
    Ok(NativeMemoryReadFileResult { content })
}

/// Caller-supplied provenance for a `memory.write` call — mirrors
/// `NativeMemoryWriteProvenance` (the WebSocket RPC's own wire shape) but
/// kept as plain `&str`s here rather than importing that type, since this
/// impl fn is also called directly from tests without going through the
/// RPC layer at all. See
/// docs/specs/SPEC_MEMORY_VERSION_CONTROL_AND_ARMORY_AUDIT_2026_08_19.md §4.1.
pub(crate) struct MemoryWriteProvenance<'a> {
    pub source: &'a str,
    pub detail: &'a str,
}

pub(crate) fn memory_write_impl<'o>(
    state: &AppState,
    owner: impl Into<SelfOwner<'o>>,
    filename: &str,
    content: &str,
    provenance: Option<MemoryWriteProvenance<'_>>,
) -> Result<(), ApiError> {
    let owner = owner.into();
    let agent_id = owner.label();
    check_filename("memory.write", filename)?;
    const MAX: usize = 10 * 1024 * 1024;
    if content.len() > MAX {
        return Err(ApiError::bad_request(format!("memory.write: content too large ({} bytes, max {MAX})", content.len())));
    }
    let dir = owner.dir_for_write(&state.mstore).map_err(|e| e.under("memory.write"))?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("memory.write: mkdir: {e}"))?;

    // Keyed by the RESOLVED canonical id, not the raw slug: the WS RPC surface stores versions under
    // `AgentDefinition.id`, so a slug-keyed version would be invisible to its history, diff and revert.
    // A failed resolution fails the write rather than falling back to the slug: it is most likely
    // transient, and a visible, retriable failure is safer than splitting the keyspace.
    let version_agent_id = owner.owner_id(&state.mstore).map_err(|e| e.under("memory.write"))?;
    record_before_write(state, agent_id, &version_agent_id, &dir, filename, content, provenance.as_ref());
    let dest = write_atomically(&dir, filename, content)?;
    mirror_written(state, agent_id, &version_agent_id, filename, content, &dest);

    // Keyed by `version_agent_id`, as the WS RPC surface (native_memory_handlers.rs) keys the same event:
    // a frontend subscriber only has that id, never the App-API slug (SPEC_ARMORY_REACTIVE_UPDATES_2026_09_02.md).
    state.broker.publish_event_for::<crate::backend::mps_events::AgentMemoryChanged>(&version_agent_id, &(), vec![], 0);
    Ok(())
}

/// The version history and the agent's memory record, written BEFORE the live file so the fs watch
/// can't see the file change first (as in native_memory_handlers.rs's write_file). Non-fatal on
/// failure: a durability and review layer on top of the write, not the write itself.
fn record_before_write(
    state: &AppState,
    agent_id: &str,
    version_agent_id: &str,
    dir: &std::path::Path,
    filename: &str,
    content: &str,
    provenance: Option<&MemoryWriteProvenance<'_>>,
) {
    let (source, detail) = match provenance {
        Some(p) => (crate::backend::storage::agent_native_memory_versions::source_for_caller(p.source), p.detail),
        None => ("agent_inferred", "{}"),
    };
    if let Err(e) = state.id_store.agent_native_memory_version_insert(version_agent_id, filename, content, source, detail, "") {
        tracing::warn!(agent_id, filename, error = %e, "memory.write: version insert failed (non-fatal)");
    }
    // SPEC_MEMORY_FOLLOWS_THE_AGENT_2026_09_24.md §2.1.1.
    crate::backend::memory::reconcile::record_agentmux_write(version_agent_id, dir, filename, content.as_bytes(), source, detail);
}

/// `content` in `dir/filename` by a temp file and a rename, so a reader never sees half of it.
fn write_atomically(dir: &std::path::Path, filename: &str, content: &str) -> Result<std::path::PathBuf, ApiError> {
    let dest = dir.join(filename);
    let tmp = dir.join(format!(".{}.{}.tmp", filename, uuid::Uuid::new_v4()));
    if let Err(e) = std::fs::write(&tmp, content) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("memory.write: write tmp: {e}").into());
    }
    if let Err(e) = std::fs::rename(&tmp, &dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("memory.write: rename: {e}").into());
    }
    Ok(dest)
}

/// The `db_agent_native_memory` mirror row, as the WS RPC `agent:memory:write_file` updates it: a
/// channel with no live copy of the file falls back to the mirror and treats a stale row as permanent.
/// Non-fatal on failure.
fn mirror_written(state: &AppState, agent_id: &str, version_agent_id: &str, filename: &str, content: &str, dest: &std::path::Path) {
    let metadata_type = crate::server::native_memory_handlers::parse_memory_frontmatter_type(content);
    let dest_meta = std::fs::metadata(dest).ok();
    let size_bytes = dest_meta.as_ref().map(|m| m.len() as i64).unwrap_or(content.len() as i64);
    let mtime_ms = dest_meta
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    if let Err(e) = state.id_store.agent_native_memory_upsert(
        version_agent_id,
        filename,
        content,
        metadata_type.as_deref(),
        &dest.to_string_lossy(),
        size_bytes,
        mtime_ms,
    ) {
        tracing::warn!(agent_id, filename, error = %e, "memory.write: mirror upsert failed (non-fatal)");
    }
}

// ---- Global Memory (agent-facing) — SPEC_AGENT_FACING_GLOBAL_MEMORY_API_
// 2026_09_15.md Phase 1. Unlike native memory above (per-agent, filesystem-
// backed), Global Memory is a pure `db_bundles` row an agent can read/write
// through here for the FIRST time — previously only reachable via the
// authenticated WebSocket RPC channel the frontend uses
// (`agent_handlers/bundle.rs`'s `upsertmemory`), which `agentmux-mcp`
// cannot reach at all. Every function here calls the SAME
// `Store::bundle_upsert`/`bundle_get`/`bundle_list_global` the human-facing
// Memory editor already uses — no new storage-layer write path, no new way
// to touch a row this app didn't already know how to touch.
//
// The one invariant every function below shares: NONE of them ever read or
// set `is_system` from caller input, and none of them accept/return a
// system-tier row. This is enforced twice, independently, on purpose:
// `Store::bundle_upsert` itself already refuses to touch an existing
// `is_system=1` row (SPEC_GLOBAL_MEMORY_SYSTEM_TIER_2026_08_24.md), and
// separately, the code below never even constructs a request/response that
// could carry `is_system=true` in the first place. A future refactor would
// have to break BOTH independently to let an agent reach the system tier
// through this surface.


pub(crate) fn memory_history_impl<'o>(
    state: &AppState,
    owner: impl Into<SelfOwner<'o>>,
    filename: &str,
) -> Result<serde_json::Value, ApiError> {
    let owner = owner.into();
    check_filename("memory.history", filename)?;
    // See memory_write_impl's own comment — must key by the same resolved
    // canonical id that write used, not the raw slug.
    let version_agent_id = owner.owner_id(&state.mstore)
        .map_err(|e| e.under("memory.history"))?;
    let versions: Vec<crate::backend::rpc_types::NativeMemoryVersionMeta> = state
        .id_store
        .agent_native_memory_version_list(&version_agent_id, filename)
        .map_err(|e| format!("memory.history: store: {e}"))?
        .into_iter()
        .map(crate::server::native_memory_versions::version_summary_to_meta)
        .collect();
    Ok(serde_json::to_value(crate::backend::rpc_types::NativeMemoryHistoryResult { versions }).map_err(|e| e.to_string())?)
}

/// `memory.history_search`: the caller's own history layer (SPEC_DREAMS_V2 §5.7), found by the
/// token's resolved owner id, never the name in the request. `agent_id` is only the actor name the
/// HTTP handler counts; the store is queried for the caller's row, so a name that selects another
/// agent cannot select that agent's layer.
pub(crate) fn memory_history_search_impl<'o>(
    state: &AppState,
    owner: impl Into<SelfOwner<'o>>,
    query: &str,
    kind: Option<&str>,
    topic: Option<&str>,
    limit: usize,
) -> Result<serde_json::Value, ApiError> {
    let owner = owner.into();
    let agent_id = owner.owner_id(&state.mstore).map_err(|e| e.under("memory.history_search"))?;
    let found = state
        .id_store
        .history_search(&agent_id, query, kind, topic, limit)
        .map_err(|e| format!("memory.history_search: store: {e}"))?;
    Ok(serde_json::to_value(found).map_err(|e| e.to_string())?)
}

/// `memory.score`: the caller's own memory score, with its reasons and the notes behind each
/// (SPEC_MEMORY_SCORE §7). It reads only the caller's folder.
pub(crate) fn memory_score_impl<'o>(state: &AppState, owner: impl Into<SelfOwner<'o>>) -> Result<serde_json::Value, ApiError> {
    let owner = owner.into();
    let dir = owner.dir(&state.mstore).map_err(|e| e.under("memory.score"))?;
    let report = crate::backend::memory::dream_score::report(&super::dream_metrics::read_notes(&dir));
    Ok(serde_json::to_value(report).map_err(|e| e.to_string())?)
}

pub(crate) fn memory_diff_impl<'o>(
    state: &AppState,
    owner: impl Into<SelfOwner<'o>>,
    from_version_id: &str,
    to_version_id: &str,
) -> Result<serde_json::Value, ApiError> {
    let owner = owner.into();
    let agent_id = owner.label();
    // See memory_write_impl's own comment — must compare against the same
    // resolved canonical id that write used, not the raw slug.
    let version_agent_id = owner.owner_id(&state.mstore)
        .map_err(|e| e.under("memory.diff"))?;
    let from = state
        .id_store
        .agent_native_memory_version_get(from_version_id)
        .map_err(|e| format!("memory.diff: store: {e}"))?
        .ok_or_else(|| ApiError::not_found(format!("memory.diff: version {from_version_id} not found")))?;
    let to = state
        .id_store
        .agent_native_memory_version_get(to_version_id)
        .map_err(|e| format!("memory.diff: store: {e}"))?
        .ok_or_else(|| ApiError::not_found(format!("memory.diff: version {to_version_id} not found")))?;
    // reagent P1 — see the identical check in native_memory_handlers.rs's
    // WS RPC handler for the full rationale.
    if from.agent_id != version_agent_id || to.agent_id != version_agent_id {
        return Err(ApiError::refused(format!("memory.diff: one or both versions do not belong to {agent_id}")));
    }
    // reagent P2 — see the identical check in native_memory_handlers.rs's
    // WS RPC handler for the full rationale.
    if from.filename != to.filename {
        return Err(ApiError::bad_request(format!(
            "memory.diff: from_version_id and to_version_id are versions of different files ({} vs {})",
            from.filename, to.filename
        )));
    }
    let diff = crate::server::native_memory_handlers::line_diff(&from.content, &to.content);
    Ok(serde_json::to_value(crate::backend::rpc_types::NativeMemoryDiffResult { diff }).map_err(|e| e.to_string())?)
}

pub(crate) fn memory_revert_impl<'o>(
    state: &AppState,
    owner: impl Into<SelfOwner<'o>>,
    filename: &str,
    target_version_id: &str,
) -> Result<serde_json::Value, ApiError> {
    let owner = owner.into();
    let agent_id = owner.label();
    check_filename("memory.revert", filename)?;

    // See memory_write_impl's own comment — must key/compare against the
    // same resolved canonical id that write used, not the raw slug.
    let version_agent_id = owner.owner_id(&state.mstore)
        .map_err(|e| e.under("memory.revert"))?;

    let target = state
        .id_store
        .agent_native_memory_version_get(target_version_id)
        .map_err(|e| format!("memory.revert: store: {e}"))?
        .ok_or_else(|| ApiError::not_found(format!("memory.revert: version {target_version_id} not found")))?;
    if target.agent_id != version_agent_id || target.filename != filename {
        return Err(ApiError::refused(format!(
            "memory.revert: version {target_version_id} does not belong to {agent_id}/{filename}"
        )));
    }

    let dir = owner.dir_for_write(&state.mstore).map_err(|e| e.under("memory.revert"))?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("memory.revert: mkdir: {e}"))?;

    crate::server::native_memory_handlers::keep_unrecorded_edit(&state.id_store, &version_agent_id, &dir, filename, "revert", "memory.revert")?;

    // Version recorded BEFORE the live-file write below — same fs-watch-race
    // rationale as memory_write_impl above (reagent P1). Fatal on failure,
    // same reasoning as the WS RPC revert handler: silently reverting the
    // file but failing to record what it was reverted to would leave the
    // caller with no way to know.
    let detail = json!({ "reverted_to": target_version_id }).to_string();
    let new_version = state
        .id_store
        .agent_native_memory_version_insert(&version_agent_id, filename, &target.content, "revert", &detail, "")
        .map_err(|e| format!("memory.revert: version insert: {e}"))?;

    let dest = dir.join(filename);
    let tmp = dir.join(format!(".{}.{}.tmp", filename, uuid::Uuid::new_v4()));
    if let Err(e) = std::fs::write(&tmp, &target.content) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("memory.revert: write tmp: {e}").into());
    }
    if let Err(e) = std::fs::rename(&tmp, &dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("memory.revert: rename: {e}").into());
    }

    // reagent P1 on PR #2674: this App-API path backing the `MemoryRevert`
    // MCP tool reverted the live file but never updated the
    // `db_agent_native_memory` mirror row, unlike its WS-RPC sibling
    // `agent:memory:revert` in native_memory_handlers.rs. Per `read_file`'s
    // own fallback logic, a channel with no live copy of the file falls
    // back to the mirror and treats a stale mirror row as permanent, not
    // briefly stale — so a revert issued through the actual `MemoryRevert`
    // tool silently failed to propagate cross-channel, leaving other
    // channels still showing the pre-revert (fabricated) content
    // indefinitely.
    let metadata_type = crate::server::native_memory_handlers::parse_memory_frontmatter_type(&target.content);
    let dest_meta = std::fs::metadata(&dest).ok();
    let size_bytes = dest_meta.as_ref().map(|m| m.len() as i64).unwrap_or(target.content.len() as i64);
    let mtime_ms = dest_meta
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    if let Err(e) = state.id_store.agent_native_memory_upsert(
        &version_agent_id,
        filename,
        &target.content,
        metadata_type.as_deref(),
        &dest.to_string_lossy(),
        size_bytes,
        mtime_ms,
    ) {
        tracing::warn!(agent_id, filename, error = %e, "memory.revert: mirror upsert failed (non-fatal)");
    }

    // See memory_write_impl's own comment on why this is version_agent_id
    // (canonical UUID), not the raw agent_id slug parameter.
    state.broker.publish_event_for::<crate::backend::mps_events::AgentMemoryChanged>(&version_agent_id, &(), vec![], 0);

    Ok(serde_json::to_value(crate::backend::rpc_types::NativeMemoryRevertResult {
        version: crate::server::native_memory_versions::version_to_meta(&new_version),
    })
    .map_err(|e| e.to_string())?)
}
