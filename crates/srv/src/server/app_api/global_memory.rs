// Copyright 2024-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Global Memory MuxAPI bodies, moved out of app_api/mod.rs unchanged
//! (SPEC_LARGE_FILE_MODULE_ANALYSIS_2026_09_30.md item 9).

use super::*;
use crate::backend::memory::fleet::local_stamp;
use crate::server::api_error::ApiError;
use crate::backend::storage::bundle_scope::{SCOPE_FLEET, SCOPE_MACHINE};

/// Caller-supplied provenance for a `globalmemory.write` call — same shape
/// as `MemoryWriteProvenance` above; kept as a distinct type since callers
/// are conceptually different (an agent writing to a workspace-wide list
/// every other agent inherits, not its own private memory) even though the
/// wire shape is identical.
pub(crate) struct GlobalMemoryWriteProvenance<'a> {
    pub source: &'a str,
    pub detail: &'a str,
}

/// What a write through the agent route records as its source and detail. srv names the source: the labels it uses
/// itself for who wrote (`human`, `armory-ui`, `revert`, `jekt`, `agent`) are never taken from the caller, so a caller
/// cannot have its write read as the person's or as a revert. The caller's own label stays what it is for a note
/// (`agent_inferred` when it gives none), and one of those reserved words moves into the detail as `claimed_source`.
fn recorded_provenance<'a>(provenance: Option<&'a GlobalMemoryWriteProvenance<'a>>) -> (&'a str, String) {
    const RESERVED: [&str; 5] = ["human", "armory-ui", "revert", "jekt", "agent"];
    let Some(p) = provenance else { return ("agent_inferred", "{}".to_string()) };
    let detail = if p.detail.is_empty() { "{}" } else { p.detail };
    let label = p.source.trim();
    if !RESERVED.iter().any(|r| r.eq_ignore_ascii_case(label)) {
        // Any other label is a note of the caller's, not a claim about who wrote: kept as given.
        return (label, detail.to_string());
    }
    let mut merged = match serde_json::from_str::<serde_json::Value>(detail) {
        Ok(serde_json::Value::Object(map)) => map,
        Ok(other) => serde_json::Map::from_iter([("detail".to_string(), other)]),
        Err(_) => serde_json::Map::new(),
    };
    merged.entry("claimed_source").or_insert_with(|| serde_json::Value::String(label.to_string()));
    ("agent_inferred", serde_json::Value::Object(merged).to_string())
}

/// Creates a new ordinary Global Memory entry, or updates an existing one
/// by `id`. Backs the `GlobalMemoryWrite` MCP tool.
pub(crate) fn global_memory_write_impl(
    state: &AppState,
    agent_id: &str,
    written_by_uid: &str,
    id: Option<&str>,
    name: &str,
    content: &str,
    provenance: Option<GlobalMemoryWriteProvenance<'_>>,
) -> Result<serde_json::Value, ApiError> {
    global_memory_write_inner(state, agent_id, written_by_uid, id, name, content, provenance, None)
}

/// What a write does with the entry's id once it is known and before the entry is saved.
type BeforeWrite<'a> = Option<&'a dyn Fn(&str) -> Result<(), String>>;

/// [`global_memory_write_impl`], running `before_write` with the entry's id (the existing one, or
/// the new one) just before the entry is saved. If it fails, nothing is saved.
#[allow(clippy::too_many_arguments)]
pub(crate) fn global_memory_write_inner(
    state: &AppState,
    agent_id: &str,
    written_by_uid: &str,
    id: Option<&str>,
    name: &str,
    content: &str,
    provenance: Option<GlobalMemoryWriteProvenance<'_>>,
    before_write: BeforeWrite<'_>,
) -> Result<serde_json::Value, ApiError> {
    let name = name.trim();
    check_write_input(name, content)?;
    let now = agentmux_common::time::now_ms();
    let is_new = id.map(|v| v.is_empty()).unwrap_or(true);
    let bundle = match id {
        Some(existing_id) if !existing_id.is_empty() => edited_entry(state, existing_id, name, content, now)?,
        _ => new_entry(name, content, now),
    };

    // `written_by` is the TRUSTED `agent_id` this function received
    // (agentmux-mcp's own AGENTMUX_AGENT_ID, unforgeable from the agent's
    // PTY — see this section's top-of-block comment) — never taken from
    // caller-supplied `source`/`source_detail`, which stay free-form
    // annotation. bundle_upsert_with_version records both, atomically with
    // the bundle write itself (codex P2, PR #3237 — see that method's own
    // doc comment for why two separate calls here would have been unsafe
    // under concurrent writers). `written_by_uid` is the writer's UID from
    // the request's `Caller` (identity M4c-1, spec §6.5.9) — its token,
    // never a body field; `""` when Unattributed.
    let (source, source_detail) = recorded_provenance(provenance.as_ref());
    let source_detail = source_detail.as_str();
    if let Some(before_write) = before_write {
        before_write(&bundle.id)?;
    }
    state.id_store
        .bundle_upsert_with_version(&bundle, agent_id, written_by_uid, source, source_detail)
        .map_err(|e| format!("globalmemory.write: {e}"))?;

    // New entries sort LAST, matching Memory → Global's own "+ New section"
    // behavior (global-bundle-model.ts's saveEdit) — without this, a fresh
    // bundle_id defaults to sort_order=0 and could land ambiguously
    // interleaved with any other 0-sort_order row instead of visibly
    // appended at the end of the order the operator/agent expects.
    if is_new {
        append_to_order(state, agent_id, &bundle.id, "globalmemory.write")?;
    }

    state.broker.publish_event::<crate::backend::mps_events::MemoriesChanged>(&(), vec![], 0);
    tracing::info!(agent_id, bundle_id = %bundle.id, name = %bundle.name, "globalmemory.write");
    Ok(with_peers_not_in_step(json!({ "id": bundle.id, "name": bundle.name })))
}

/// A write needs a name and content small enough to be read as instructions: Global Memory is
/// parsed and injected at every agent's launch, so its cap is far below `memory.write`'s 10 MB.
fn check_write_input(name: &str, content: &str) -> Result<(), ApiError> {
    const MAX: usize = 1024 * 1024;
    if name.is_empty() {
        return Err(ApiError::bad_request("globalmemory.write: name is required"));
    }
    if content.len() > MAX {
        return Err(ApiError::bad_request(format!("globalmemory.write: content too large ({} bytes, max {MAX})", content.len())));
    }
    Ok(())
}

/// The entry `existing_id` with the new name and content. `id` is caller-supplied and every
/// bundle id is listable by any agent, so the write refuses a system entry, the blank singleton
/// and any bundle that was not already a Global Memory entry: it edits, never adopts.
fn edited_entry(state: &AppState, existing_id: &str, name: &str, content: &str, now: i64) -> Result<Bundle, ApiError> {
    let mut existing = state.id_store.bundle_get(existing_id)
        .map_err(|e| format!("globalmemory.write: {e}"))?
        .ok_or_else(|| ApiError::not_found(format!("globalmemory.write: not found id={existing_id}")))?;
    if existing.is_system {
        return Err(ApiError::refused("globalmemory.write: cannot modify a system Global Memory entry through this API"));
    }
    if existing.is_blank || existing.id == "blank" {
        return Err(ApiError::refused("globalmemory.write: cannot mutate the blank Bundle singleton"));
    }
    if !existing.is_global {
        return Err(ApiError::not_found(format!(
            "globalmemory.write: id={existing_id} is not a Global Memory entry — this API cannot adopt an unrelated bundle, only create a new entry (omit id) or edit an existing Global Memory one"
        )));
    }
    existing.name = name.to_string();
    existing.instructions = content.to_string();
    existing.is_global = true;
    existing.updated_at = local_stamp(existing.updated_at, now);
    Ok(existing)
}

/// A fresh ordinary Global Memory entry; the caller puts it last in the order once it is saved.
fn new_entry(name: &str, content: &str, now: i64) -> Bundle {
    Bundle {
        id: uuid::Uuid::new_v4().to_string(),
        name: name.to_string(),
        description: String::new(),
        is_blank: false,
        is_global: true,
        provider: String::new(),
        model: String::new(),
        instructions: content.to_string(),
        instructions_by_provider: "{}".to_string(),
        context_files: "[]".to_string(),
        mcp_servers: "[]".to_string(),
        skills: "[]".to_string(),
        sort_order: 0,
        is_system: false,
        created_at: now,
        updated_at: now,
    }
}

/// A write's answer, with the machines the last sync did not bring up to date (one that could not be
/// reached, one that kept an entry back and why): this write may not reach them either. Said here,
/// not only in `list`. Nothing is added when every machine is in step.
fn with_peers_not_in_step(mut answer: serde_json::Value) -> serde_json::Value {
    let behind = crate::server::remote_ops::fleet_sync::status::global().not_in_step();
    if behind.as_object().is_some_and(|peers| !peers.is_empty()) {
        answer["peers_not_in_step"] = behind;
    }
    answer
}

/// Puts `bundle_id` last in the Global Memory order, as Memory → Global's own
/// "+ New section" does for a new entry and a restored one. A failed reorder
/// is logged, not fatal: the entry is saved either way.
fn append_to_order(state: &AppState, agent_id: &str, bundle_id: &str, verb: &str) -> Result<(), String> {
    append_to_global_order(&state.id_store, agent_id, bundle_id, verb)
}

/// [`append_to_order`] on a store, for the window-side restore too.
pub(crate) fn append_to_global_order(store: &Store, agent_id: &str, bundle_id: &str, verb: &str) -> Result<(), String> {
    let ordinary_ids: Vec<String> = store.bundle_list_global()
        .map_err(|e| format!("{verb}: {e}"))?
        .into_iter()
        .filter(|b| !b.is_system && b.id != bundle_id)
        .map(|b| b.id)
        .chain(std::iter::once(bundle_id.to_string()))
        .collect();
    if let Err(e) = store.bundle_reorder(&ordinary_ids) {
        tracing::warn!(agent_id, bundle_id, error = %e, "{verb}: append-to-order failed (non-fatal)");
    }
    Ok(())
}

/// The entries taken out of Global Memory and not restored, most recently
/// removed first, each with the `remove` version that records it: who removed
/// it and when. Shared by `list`'s `removed` and the window's
/// `globalmemory:removed`.
pub(crate) fn removed_global_entries(store: &Store) -> Result<Vec<crate::backend::rpc_types::GlobalMemoryRemovedEntry>, String> {
    let bundles = store.bundle_list_removed_global().map_err(|e| format!("removed Global Memory entries: {e}"))?;
    let mut out = Vec::with_capacity(bundles.len());
    for b in bundles {
        // The query selected on the newest version being a removal, so there is one.
        let Some(v) = store.bundle_version_latest(&b.id).map_err(|e| format!("removed Global Memory entries: {e}"))? else { continue };
        // The name it had: a deleted entry's row holds another, which leaves its own free.
        let held = store.bundle_version_get(&v.id).map_err(|e| format!("removed Global Memory entries: {e}"))?;
        out.push(crate::backend::rpc_types::GlobalMemoryRemovedEntry {
            id: b.id,
            name: held.map_or(b.name, |full| full.name),
            version_id: v.id,
            removed_at: v.created_at,
            removed_by: v.written_by,
        });
    }
    Ok(out)
}

/// Where an entry goes: `fleet` (every proven machine, last write wins) or `machine` (this one only).
/// AgentMux's own system entries never leave the machine.
fn reach_of(b: &Bundle, machine_only: &std::collections::HashSet<String>) -> &'static str {
    if b.is_system || machine_only.contains(&b.id) { SCOPE_MACHINE } else { SCOPE_FLEET }
}

/// How [`global_memory_list_impl`] narrows the entries it returns; `None` everywhere keeps every entry.
#[derive(Debug, Default)]
pub(crate) struct GlobalListFilter<'a> {
    /// Case-insensitive substring of an entry's name or description.
    pub query: Option<&'a str>,
    /// Only entries changed after this unix time in milliseconds (the unit `updated_at` uses in the answer).
    pub since: Option<i64>,
    /// At most this many non-system entries; system rows are always listed and do not spend the limit.
    pub limit: Option<usize>,
    /// Also return `removed` (entries taken out of Global Memory and not restored).
    pub include_removed: bool,
    /// Also return `sync` (what fleet sync did with each peer).
    pub include_sync: bool,
}

/// Every Global Memory entry Memory → Global shows — id/name/size_bytes/updated_at/system,
/// no content (mirrors `memory_list_impl`'s summary shape), system rows first
/// as `bundle_list_global` orders them. System-tier rows are listed so an empty
/// result means "nothing" and not "nothing you may touch" (the pane lists them
/// too, and their content is already injected into every agent's context); what
/// stays structural is that read, write and remove refuse a system id. `removed`
/// lists the entries taken out of Global Memory and not restored, most recent
/// first, with when and by whom: each one's id works with `history`, `diff` and
/// `revert`; it is returned only when `include_removed` is asked for. `sync` is
/// returned only when `include_sync` is asked for. The `filter` narrows `entries`
/// only (the removed list is kept whole), and `limit` caps the non-system entries
/// so a small limit is never spent on system rows the caller already has in context. Backs the `GlobalMemoryList` MCP tool.
/// docs/specs/SPEC_GLOBAL_MEMORY_LIST_SYSTEM_ROWS_2026_10_02.md
pub(crate) fn global_memory_list_impl(state: &AppState, filter: &GlobalListFilter<'_>) -> Result<serde_json::Value, ApiError> {
    let machine_only = state.id_store.bundle_scope_machine_ids().map_err(|e| format!("globalmemory.list: {e}"))?;
    let mut bundles = state.id_store.bundle_list_global().map_err(|e| format!("globalmemory.list: {e}"))?;
    if let Some(needle) = filter.query.map(str::to_lowercase) {
        bundles.retain(|b| b.name.to_lowercase().contains(&needle) || b.description.to_lowercase().contains(&needle));
    }
    if let Some(since) = filter.since {
        bundles.retain(|b| b.updated_at > since);
    }
    if let Some(limit) = filter.limit {
        let mut ordinary_left = limit;
        bundles.retain(|b| {
            if b.is_system {
                true
            } else if ordinary_left > 0 {
                ordinary_left -= 1;
                true
            } else {
                false
            }
        });
    }
    let entries: Vec<_> = bundles
        .into_iter()
        .map(|b| json!({ "id": b.id, "name": b.name, "size_bytes": b.instructions.len() as u64, "updated_at": b.updated_at, "system": b.is_system, "reach": reach_of(&b, &machine_only) }))
        .collect();
    let mut out = json!({ "entries": entries });
    if filter.include_removed {
        let removed: Vec<_> = removed_global_entries(&state.id_store)
            .map_err(|e| format!("globalmemory.list: {e}"))?
            .into_iter()
            .map(|r| json!({ "id": r.id, "name": r.name, "removed_at": r.removed_at, "removed_by": r.removed_by }))
            .collect();
        out["removed"] = json!(removed);
    }
    if filter.include_sync {
        // What the fleet sync did with each peer, and what a newer write from the fleet replaced here.
        out["sync"] = crate::server::remote_ops::fleet_sync::status::global().snapshot();
    }
    Ok(out)
}

/// Every Global Memory entry's reach, for the Memory pane. Backs `globalmemory:reach_list`.
pub(crate) fn global_memory_reaches(store: &Store) -> Result<Vec<crate::backend::rpc_types::GlobalMemoryReachEntry>, String> {
    let machine_only = store.bundle_scope_machine_ids().map_err(|e| format!("globalmemory.reach: {e}"))?;
    Ok(store
        .bundle_list_global()
        .map_err(|e| format!("globalmemory.reach: {e}"))?
        .into_iter()
        .map(|b| crate::backend::rpc_types::GlobalMemoryReachEntry { reach: reach_of(&b, &machine_only).to_string(), id: b.id })
        .collect())
}

/// Full content of one ordinary Global Memory entry by id. Refuses a
/// system-tier id, same reasoning as write. Backs the `GlobalMemoryRead`
/// MCP tool.
pub(crate) fn global_memory_read_impl(state: &AppState, id: &str) -> Result<serde_json::Value, ApiError> {
    let bundle = state.id_store.bundle_get(id)
        .map_err(|e| format!("globalmemory.read: {e}"))?
        .ok_or_else(|| ApiError::not_found(format!("globalmemory.read: not found id={id}")))?;
    if bundle.is_system {
        return Err(ApiError::refused("globalmemory.read: cannot read a system Global Memory entry through this API"));
    }
    if !bundle.is_global {
        return Err(ApiError::not_found(format!("globalmemory.read: {id} is not a Global Memory entry")));
    }
    let machine_only = state.id_store.bundle_scope_machine_ids().map_err(|e| format!("globalmemory.read: {e}"))?;
    Ok(json!({ "id": bundle.id, "name": bundle.name, "content": bundle.instructions, "reach": reach_of(&bundle, &machine_only) }))
}

/// `reach` as a Global Memory write or the reach action takes it, or why not.
pub(crate) fn check_reach(reach: &str) -> Result<&'static str, ApiError> {
    match reach {
        SCOPE_FLEET => Ok(SCOPE_FLEET),
        SCOPE_MACHINE => Ok(SCOPE_MACHINE),
        other => Err(ApiError::bad_request(format!("globalmemory: reach must be \"fleet\" or \"machine\", not {other:?}"))),
    }
}

/// [`global_memory_write_impl`], with the entry's reach set when the caller gave one. The reach is
/// checked first, so a bad one writes nothing, and it is set **before** the entry is saved: an entry
/// with no reach row counts as `fleet`, so setting it afterwards would leave a `machine` entry
/// visible to the fleet in between, and for good if setting it then failed.
#[allow(clippy::too_many_arguments)]
pub(crate) fn global_memory_write_with_reach_impl(
    state: &AppState,
    agent_id: &str,
    written_by_uid: &str,
    id: Option<&str>,
    name: &str,
    content: &str,
    provenance: Option<GlobalMemoryWriteProvenance<'_>>,
    reach: Option<&str>,
) -> Result<serde_json::Value, ApiError> {
    let Some(reach) = reach.map(check_reach).transpose()? else {
        return global_memory_write_impl(state, agent_id, written_by_uid, id, name, content, provenance);
    };
    // What the entry's reach was, to put back if the save then fails: the text is untouched in that
    // case, so a changed reach would be the only trace of a write that reported an error.
    let undo: std::cell::RefCell<Option<(String, String)>> = std::cell::RefCell::new(None);
    let set_reach = |entry_id: &str| {
        let was = state.id_store.bundle_scope_get(entry_id).map_err(|e| format!("globalmemory.write: reach: {e}"))?;
        state.id_store.bundle_scope_set(entry_id, reach).map_err(|e| format!("globalmemory.write: reach: {e}"))?;
        *undo.borrow_mut() = Some((entry_id.to_string(), was));
        Ok(())
    };
    let mut result = match global_memory_write_inner(state, agent_id, written_by_uid, id, name, content, provenance, Some(&set_reach)) {
        Ok(result) => result,
        Err(e) => {
            if let Some((entry_id, was)) = undo.take() {
                if let Err(undo_err) = state.id_store.bundle_scope_set(&entry_id, &was) {
                    tracing::warn!(bundle_id = %entry_id, error = %undo_err, "globalmemory.write: could not put the reach back after a failed save");
                }
            }
            return Err(e);
        }
    };
    result["reach"] = json!(reach);
    Ok(result)
}

/// Sets where an existing ordinary Global Memory entry goes, without touching its text: `fleet`
/// (pushed to every proven machine, last write wins) or `machine` (stays here; a copy another
/// machine pushes is skipped). Same ownership guards as write and remove. Backs the `reach` action
/// of the Memory tool.
pub(crate) fn global_memory_reach_impl(state: &AppState, agent_id: &str, id: &str, reach: &str) -> Result<serde_json::Value, ApiError> {
    let reach = check_reach(reach)?;
    let bundle = state.id_store.bundle_get(id)
        .map_err(|e| format!("globalmemory.reach: {e}"))?
        .ok_or_else(|| ApiError::not_found(format!("globalmemory.reach: not found id={id}")))?;
    if bundle.is_system {
        return Err(ApiError::refused("globalmemory.reach: a system Global Memory entry stays on this machine and cannot be changed through this API"));
    }
    if bundle.is_blank || bundle.id == "blank" {
        return Err(ApiError::refused("globalmemory.reach: cannot mutate the blank Bundle singleton"));
    }
    if !bundle.is_global {
        return Err(ApiError::not_found(format!("globalmemory.reach: id={id} is not a Global Memory entry")));
    }
    state.id_store.bundle_scope_set(id, reach).map_err(|e| format!("globalmemory.reach: {e}"))?;
    state.broker.publish_event::<crate::backend::mps_events::MemoriesChanged>(&(), vec![], 0);
    tracing::info!(agent_id, bundle_id = %id, reach, "globalmemory.reach");
    Ok(json!({ "id": id, "reach": reach }))
}

/// Demotes a Global Memory entry (clears `is_global`) — matches Memory →
/// Global's own "Remove" semantics: the bundle row itself survives (still
/// available in Memory → Bundles), only its Global Memory membership is
/// cleared. Refuses a system-tier id, the blank singleton, or any id that
/// wasn't ALREADY a Global Memory entry before this call — same ownership
/// guards as `global_memory_write_impl`, for the identical reason: bundle
/// ids are enumerable via `PresetList` regardless of `is_global`.
///
/// The removal is a version too: the store records a `remove` version holding
/// the content the entry had, written by `agent_id` (the agent its token names,
/// proven by the handler) with `written_by_uid`, in the same transaction as the
/// flag. `history`, `diff` and `revert` still reach the entry afterwards, and a
/// revert restores it. Backs the `GlobalMemoryRemove` MCP tool.
pub(crate) fn global_memory_remove_impl(
    state: &AppState,
    agent_id: &str,
    written_by_uid: &str,
    id: &str,
) -> Result<serde_json::Value, ApiError> {
    let mut bundle = state.id_store.bundle_get(id)
        .map_err(|e| format!("globalmemory.remove: {e}"))?
        .ok_or_else(|| ApiError::not_found(format!("globalmemory.remove: not found id={id}")))?;
    if bundle.is_system {
        return Err(ApiError::refused("globalmemory.remove: cannot remove a system Global Memory entry through this API"));
    }
    // reagent P1, PR #3237 (re-review): same missing-ownership-check bug
    // already fixed for write above, left unfixed here. Bundle ids for
    // every bundle are enumerable via PresetList (unfiltered), so without
    // this an agent could call GlobalMemoryRemove with another agent's
    // private preset id (or 'blank') — is_global is already false so the
    // flag write is a no-op, but bundle_upsert still rewrites the row and
    // bumps updated_at on a bundle this API has no business touching at
    // all. This API may only ever act on an entry that was already Global
    // Memory before the call.
    if bundle.is_blank || bundle.id == "blank" {
        return Err(ApiError::refused("globalmemory.remove: cannot mutate the blank Bundle singleton"));
    }
    if !bundle.is_global {
        return Err(ApiError::not_found(format!("globalmemory.remove: id={id} is not a Global Memory entry")));
    }
    bundle.is_global = false;
    bundle.updated_at = local_stamp(bundle.updated_at, agentmux_common::time::now_ms());
    let tombstone = state.id_store
        .bundle_upsert_with_version(&bundle, agent_id, written_by_uid, crate::backend::storage::bundles::REMOVE_SOURCE, "{}")
        .map_err(|e| format!("globalmemory.remove: {e}"))?
        // Only `None` when the entry stopped being Global Memory between the
        // read above and the write (another remove got there first).
        .ok_or_else(|| ApiError::not_found(format!("globalmemory.remove: id={id} is not a Global Memory entry")))?;
    state.broker.publish_event::<crate::backend::mps_events::MemoriesChanged>(&(), vec![], 0);
    tracing::info!(agent_id, bundle_id = %id, "globalmemory.remove");
    Ok(json!({
        "ok": true,
        "version": version_meta_json(crate::server::agent_handlers::bundle::version_meta(tombstone)),
    }))
}

/// A version's metadata as JSON: `GlobalMemoryVersionMeta`, the same shape
/// `globalmemory:history` sends the pane, with no `name`/`instructions`.
fn version_meta_json(meta: crate::backend::rpc_types::GlobalMemoryVersionMeta) -> serde_json::Value {
    serde_json::to_value(meta).unwrap_or_default()
}

/// Loads `id`'s bundle and refuses it unless it is (a) not the blank
/// singleton, (b) not a system-tier entry, and (c) a Global Memory entry
/// (`is_global`) or one removed from Global Memory and not restored since (its
/// newest version is a `remove` one, which only a removal writes) — the guard
/// `global_memory_write_impl`/`global_memory_remove_impl` apply, plus the
/// removed case so a removal can be inspected and undone. Bundle
/// ids for EVERY bundle in the system (not just global ones) are enumerable
/// via `PresetList` (reagent P0/P1, PR #3237) — without this, an agent could
/// point any of these three new routes at another agent's private preset, or
/// at AgentMux's own system-tier entries, and read/restore content that was
/// never meant to be reachable through this API.
fn load_ordinary_global_bundle(state: &AppState, id: &str, verb: &str) -> Result<Bundle, ApiError> {
    let bundle = state.id_store.bundle_get(id)
        .map_err(|e| format!("globalmemory.{verb}: {e}"))?
        .ok_or_else(|| ApiError::not_found(format!("globalmemory.{verb}: not found id={id}")))?;
    if bundle.is_system {
        return Err(ApiError::refused(format!("globalmemory.{verb}: cannot {verb} a system Global Memory entry through this API")));
    }
    if bundle.is_blank || bundle.id == "blank" {
        return Err(ApiError::refused(format!("globalmemory.{verb}: cannot {verb} the blank Bundle singleton")));
    }
    if !bundle.is_global
        && !state.id_store.bundle_is_removed_global(id).map_err(|e| format!("globalmemory.{verb}: store: {e}"))?
    {
        return Err(ApiError::not_found(format!("globalmemory.{verb}: id={id} is not a Global Memory entry")));
    }
    Ok(bundle)
}

/// Version history for one Global Memory entry, newest first — metadata
/// only, no `name`/`instructions` (mirrors `memory_history_impl`'s summary
/// shape and `global_memory_list_impl`'s "no content" posture). Refuses a
/// system-tier, blank, or non-global id via `load_ordinary_global_bundle` —
/// structurally the same exclusion `list`/`read`/`remove` already apply, so
/// there is no path here that can ever surface a system-tier row's history.
/// Backs the `GlobalMemoryHistory` MCP tool.
pub(crate) fn global_memory_history_impl(state: &AppState, id: &str) -> Result<serde_json::Value, ApiError> {
    load_ordinary_global_bundle(state, id, "history")?;
    let versions: Vec<_> = state.id_store.bundle_version_list(id)
        .map_err(|e| format!("globalmemory.history: store: {e}"))?
        .into_iter()
        .map(|v| version_meta_json(crate::server::agent_handlers::bundle::version_summary_meta(v)))
        .collect();
    Ok(json!({ "versions": versions }))
}

/// A line-based diff between two recorded versions of one Global Memory
/// entry (mirrors `memory_diff_impl`). Both versions must belong to `id` —
/// reagent P1 in `memory_diff_impl` fixed the identical "diff across two
/// unrelated owners" gap for native memory; the same check applies here
/// since a `version_id` alone does not otherwise prove which bundle (and
/// therefore whether a system-tier one) it came from. A name change is
/// surfaced as its own two-line entry ahead of the instructions diff, since
/// `content_hash` is computed over `name` + `instructions` together
/// (`bundle_versions.rs`'s own `content_hash` doc comment) — a rename with
/// unchanged body would otherwise produce a "no differences" instructions
/// diff that silently hid the one thing that actually changed. Backs the
/// `GlobalMemoryDiff` MCP tool.
pub(crate) fn global_memory_diff_impl(
    state: &AppState,
    id: &str,
    from_version_id: &str,
    to_version_id: &str,
) -> Result<serde_json::Value, ApiError> {
    load_ordinary_global_bundle(state, id, "diff")?;
    let from = state.id_store.bundle_version_get(from_version_id)
        .map_err(|e| format!("globalmemory.diff: store: {e}"))?
        .ok_or_else(|| ApiError::not_found(format!("globalmemory.diff: version {from_version_id} not found")))?;
    let to = state.id_store.bundle_version_get(to_version_id)
        .map_err(|e| format!("globalmemory.diff: store: {e}"))?
        .ok_or_else(|| ApiError::not_found(format!("globalmemory.diff: version {to_version_id} not found")))?;
    if from.bundle_id != id || to.bundle_id != id {
        return Err(ApiError::bad_request(format!("globalmemory.diff: one or both versions do not belong to {id}")));
    }
    Ok(json!({ "diff": bundle_version_diff(&from, &to) }))
}

/// The diff text `global_memory_diff_impl` returns — a `- name:`/`+ name:`
/// pair when the name changed (see that function's doc comment for why),
/// then `line_diff` over the instructions. Shared with Memory → Global's
/// `globalmemory:diff` WebSocket command (`agent_handlers/bundle.rs`) so the
/// MCP tool and the UI can never render the same pair of versions two ways.
pub(crate) fn bundle_version_diff(
    from: &crate::backend::storage::BundleVersion,
    to: &crate::backend::storage::BundleVersion,
) -> String {
    let mut diff = String::new();
    if from.name != to.name {
        diff.push_str(&format!("- name: {}\n+ name: {}\n", from.name, to.name));
    }
    diff.push_str(&crate::server::native_memory_handlers::line_diff(&from.instructions, &to.instructions));
    diff
}

/// Why a save over `id` is refused, in words for the person: the entry was deleted while they edited it. Only a restore, or a
/// newer write from another machine, brings a deleted entry back; saved over, it would come back without anyone asking for it.
pub(crate) fn deleted_since(store: &Store, id: &str) -> Result<Option<String>, crate::backend::storage::error::StoreError> {
    Ok(store.bundle_is_deleted(id)?.then(|| "This entry was deleted, so your change was not saved. Restore it in Memory, or save your text as a new entry.".to_string()))
}

/// Why `id` can't have `name` back, in words for the person: names are unique, and another entry has it by now.
pub(crate) fn name_taken(store: &Store, id: &str, name: &str) -> Result<Option<String>, crate::backend::storage::error::StoreError> {
    let holder = store.bundle_get_by_name(name)?.filter(|b| b.id != id);
    Ok(holder.map(|_| format!("Another entry or instruction set is named \"{name}\". Rename it, then try again.")))
}

/// Restores a Global Memory entry's live `name`/`instructions` to a prior
/// recorded version — same "revert never rewrites history, it records a new
/// version" semantics as `memory_revert_impl` (`source: "revert"`, chained
/// onto whatever the current latest version is). Reuses
/// `Store::bundle_upsert_with_version` — the SAME primitive
/// `global_memory_write_impl` already uses — so the live row and its new
/// version are written atomically, in one transaction, exactly as that
/// method's own doc comment requires (codex P2, PR #3237). `agent_id` is the
/// TRUSTED caller identity (an agent's real `AGENTMUX_AGENT_ID`, resolved by
/// `agentmux-mcp` from its own env, never caller-suppliable) recorded as
/// `written_by` — never inferred from anything in the request body.
/// `written_by_uid` is recorded beside it: the request's `Caller` UID
/// (identity M4c-1), `""` when Unattributed. Backs the `GlobalMemoryRevert`
/// MCP tool.
pub(crate) fn global_memory_revert_impl(
    state: &AppState,
    agent_id: &str,
    written_by_uid: &str,
    id: &str,
    version_id: &str,
) -> Result<serde_json::Value, ApiError> {
    let mut bundle = load_ordinary_global_bundle(state, id, "revert")?;
    let target = state.id_store.bundle_version_get(version_id)
        .map_err(|e| format!("globalmemory.revert: store: {e}"))?
        .ok_or_else(|| ApiError::not_found(format!("globalmemory.revert: version {version_id} not found")))?;
    if target.bundle_id != id {
        return Err(ApiError::bad_request(format!("globalmemory.revert: version {version_id} does not belong to {id}")));
    }

    // A removed entry comes back as Global Memory, last in the order.
    let restoring = !bundle.is_global;
    if let Some(taken) = name_taken(&state.id_store, id, &target.name).map_err(|e| format!("globalmemory.revert: {e}"))? {
        return Err(ApiError::conflict(taken));
    }
    bundle.is_global = true;
    bundle.name = target.name.clone();
    bundle.instructions = target.instructions.clone();
    bundle.updated_at = local_stamp(bundle.updated_at, agentmux_common::time::now_ms());

    let detail = json!({ "reverted_to": version_id }).to_string();
    let new_version = state.id_store
        .bundle_upsert_with_version(&bundle, agent_id, written_by_uid, "revert", &detail)
        .map_err(|e| format!("globalmemory.revert: {e}"))?
        // `bundle.is_global` is set true above, and `bundle_upsert_with_version`
        // returns `None` only for a row that stays non-global — so this branch is
        // unreachable in practice, but
        // failing loudly beats silently reporting success with no new version.
        .ok_or_else(|| ApiError::internal("globalmemory.revert: no version was recorded (unexpected: entry is not global)"))?;
    if restoring {
        append_to_order(state, agent_id, id, "globalmemory.revert")?;
    }

    state.broker.publish_event::<crate::backend::mps_events::MemoriesChanged>(&(), vec![], 0);
    tracing::info!(agent_id, bundle_id = %id, version_id, "globalmemory.revert");
    Ok(json!({ "version": version_meta_json(crate::server::agent_handlers::bundle::version_meta(new_version)) }))
}
