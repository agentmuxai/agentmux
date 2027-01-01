// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Bundles — the agent's personality and capability stack
//! (provider, model, instructions, context files, MCP servers, skills).
//!
//! Extracted from `store.rs` in Phase R.3 of the storage
//! modularization plan
//! (`docs/specs/SPEC_STORE_MODULARIZATION_2026_05_27.md`). The
//! method surface is unchanged — `Store::bundle_*` still
//! lives on `Store` via this `impl` block; callers stay on
//! `storage::store::Bundle` thanks to the re-export.

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::bundle_versions::{bundle_version_insert_tx, BundleVersion};
use super::error::StoreError;
use super::store::Store;

/// A Bundle — the agent's personality and capability stack.
/// Provider, model, instructions, and JSON-encoded arrays of context
/// files / MCP servers / skills. Agent definitions shadow-migrate into this
/// table during the v7 migration.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct Bundle {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub is_blank: bool,
    /// Global bundles are injected into every agent's CLAUDE.md at launch,
    /// regardless of per-agent memory selection. Managed in Memory → Global.
    /// Seeded from workspace-wide rule sets.
    #[serde(default)]
    pub is_global: bool,
    /// "claude" | "codex" | "gemini" | empty string
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub instructions: String,
    /// JSON-encoded object of `{provider_id: content}` — additive,
    /// harness-scoped instruction variants alongside the flat
    /// `instructions` column above (which keeps meaning "default"). ABF v0.2
    /// §2.2; see SPEC_ABF_V0_2_PROVIDER_AWARE_COMPONENTS_AND_NATIVE_MEMORY_2026_08_10.md.
    #[serde(default = "default_json_object_string")]
    pub instructions_by_provider: String,
    /// JSON-encoded array; the renderer types it as `[{path, content}]`.
    #[serde(default = "default_json_array_string")]
    pub context_files: String,
    /// Always `"[]"`: a bundle carries no MCP servers
    /// (`SPEC_BUNDLE_CONTENTS_MEMORY_NOT_MCP_2026_10_07.md` §3.1). Kept on
    /// the wire for older clients; see [`NO_INLINE_MCP_SERVERS`].
    #[serde(default = "default_json_array_string")]
    pub mcp_servers: String,
    /// JSON-encoded array of skill IDs.
    #[serde(default = "default_json_array_string")]
    pub skills: String,
    /// Explicit ordering within Memory → Global. Lower sorts
    /// first; this is the order sections inject into CLAUDE.md at launch.
    /// Only meaningful for `is_global` bundles; 0 for the rest. Owned by the
    /// `reorderglobalbrain` RPC — `bundle_upsert` never overwrites it
    /// on conflict, so editing a bundle via the regular form keeps its place.
    #[serde(default)]
    #[ts(type = "number")]
    pub sort_order: i64,
    /// AgentMux-controlled, highest-priority Global Bundle tier — always
    /// also `is_global`, injected first in `format_global_bundle_block`'s
    /// output with explicit override wording. Writable ONLY through
    /// `bundle_upsert_system`/`bundle_delete_system` — the
    /// generic `bundle_upsert`/`_delete`/`_reorder` all refuse to
    /// touch a row with this set. See
    /// docs/specs/SPEC_GLOBAL_MEMORY_SYSTEM_TIER_2026_08_24.md.
    #[serde(default)]
    pub is_system: bool,
    // created_at / updated_at are server-owned: the upsert handler stamps
    // created_at = now when 0 and always overwrites updated_at with now. They
    // default on input so partial upserts (e.g. a "new section" that only
    // sends id/name/instructions) deserialize cleanly. (reagent P0 on #1608)
    #[serde(default)]
    #[ts(type = "number")]
    pub created_at: i64,
    #[serde(default)]
    #[ts(type = "number")]
    pub updated_at: i64,
}

fn default_json_array_string() -> String {
    "[]".to_string()
}

/// The one statement that writes a user-tier row, for every method that does: on the caller's
/// connection or inside its transaction, after the caller's own guard.
///
/// `sort_order` is deliberately NOT in the ON CONFLICT update set: it is owned by
/// `bundle_reorder`, so editing a bundle through the regular Bundle form never disturbs its
/// position in the global bundles. `is_system` is hardcoded to 0 on insert (this path can never
/// CREATE a system row) and omitted from the update set entirely (an existing row's tier, always
/// 0 given the callers' guard, is never touched here either).
fn write_user_row(conn: &rusqlite::Connection, memory: &Bundle) -> rusqlite::Result<usize> {
    conn.execute(
        "INSERT INTO db_bundles
            (id, name, description, is_blank, is_global, provider, model, instructions,
             context_files, mcp_servers, skills, sort_order, created_at, updated_at,
             instructions_by_provider, is_system)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, 0)
         ON CONFLICT(id) DO UPDATE SET
            name = excluded.name,
            description = excluded.description,
            is_global = excluded.is_global,
            provider = excluded.provider,
            model = excluded.model,
            instructions = excluded.instructions,
            context_files = excluded.context_files,
            mcp_servers = excluded.mcp_servers,
            skills = excluded.skills,
            updated_at = excluded.updated_at,
            instructions_by_provider = excluded.instructions_by_provider",
        params![
            memory.id,
            memory.name,
            memory.description,
            memory.is_blank as i64,
            memory.is_global as i64,
            memory.provider,
            memory.model,
            memory.instructions,
            memory.context_files,
            NO_INLINE_MCP_SERVERS,
            memory.skills,
            memory.sort_order,
            memory.created_at,
            memory.updated_at,
            memory.instructions_by_provider,
        ],
    )
}

/// Who deletes an entry, and when.
struct DeletedBy<'a> {
    written_by: &'a str,
    written_by_uid: &'a str,
    /// The version's `source_detail`: holds [`DELETE_MARK`].
    detail: &'a str,
    /// When it was deleted on another machine; `None` for a delete made here, now.
    at: Option<i64>,
}

/// Delete `id` as a Global Memory entry: a removal that carries what it held, so it can be restored, under a name that
/// leaves its own free. `None` when it is not one; `Some(false)` when it is deleted already.
fn delete_global_row(tx: &rusqlite::Transaction, id: &str, by: &DeletedBy<'_>) -> Result<Option<bool>, StoreError> {
    let row: Option<(i64, String, String, i64)> = tx
        .query_row("SELECT is_global, name, instructions, updated_at FROM db_bundles WHERE id = ?1", params![id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .optional()?;
    let newest: Option<(String, String)> = tx
        .query_row(
            "SELECT source, source_detail FROM db_bundle_versions WHERE bundle_id = ?1 ORDER BY created_at DESC, rowid DESC LIMIT 1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((is_global, name, instructions, updated_at)) = row else { return Ok(None) };
    if is_global == 0 {
        match newest {
            Some((source, detail)) if source == REMOVE_SOURCE && detail.contains(DELETE_MARK) => return Ok(Some(false)),
            Some((source, _)) if source == REMOVE_SOURCE => {}
            _ => return Ok(None),
        }
    }
    bundle_version_insert_tx(tx, id, &name, &instructions, REMOVE_SOURCE, by.detail, by.written_by, by.written_by_uid)?;
    // Later than the write it deletes, also when that came from a machine whose clock is ahead.
    let removed_at = by.at.map_or_else(|| agentmux_common::time::now_ms().max(updated_at + 1), |at| at.max(updated_at));
    let short: String = id.chars().take(8).collect();
    tx.execute(
        "UPDATE db_bundles SET is_global = 0, updated_at = ?2, name = ?3 WHERE id = ?1",
        params![id, removed_at, format!("{name} (removed {short})")],
    )?;
    Ok(Some(true))
}

/// The one statement that writes a system-tier row, for every method that does: on the caller's
/// connection or inside its transaction, after the caller's own guard. The row is global, system
/// and not blank whatever `memory` says, on insert and on update.
fn write_system_row(conn: &rusqlite::Connection, memory: &Bundle) -> rusqlite::Result<usize> {
    conn.execute(
        "INSERT INTO db_bundles
            (id, name, description, is_blank, is_global, provider, model, instructions,
             context_files, mcp_servers, skills, sort_order, created_at, updated_at,
             instructions_by_provider, is_system)
         VALUES (?1, ?2, ?3, 0, 1, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, 1)
         ON CONFLICT(id) DO UPDATE SET
            name = excluded.name,
            description = excluded.description,
            is_global = 1,
            is_system = 1,
            provider = excluded.provider,
            model = excluded.model,
            instructions = excluded.instructions,
            context_files = excluded.context_files,
            mcp_servers = excluded.mcp_servers,
            skills = excluded.skills,
            updated_at = excluded.updated_at,
            instructions_by_provider = excluded.instructions_by_provider",
        params![
            memory.id,
            memory.name,
            memory.description,
            memory.provider,
            memory.model,
            memory.instructions,
            memory.context_files,
            NO_INLINE_MCP_SERVERS,
            memory.skills,
            memory.sort_order,
            memory.created_at,
            memory.updated_at,
            memory.instructions_by_provider,
        ],
    )
}

/// The base check behind `bundle_upsert_with_version_based` /
/// `bundle_upsert_system_if_changed_based`, run inside the caller's own
/// transaction so nothing can land between the check and the write.
fn check_bundle_base_tx(tx: &rusqlite::Transaction, id: &str, base: &str) -> Result<(), StoreError> {
    let current: Option<(String, String)> = tx
        .query_row(
            "SELECT name, instructions FROM db_bundles WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    match current {
        None => Err(StoreError::Conflict(format!(
            "Global Memory entry {id} no longer exists (your edit was based on {base}); not saved"
        ))),
        Some((name, instructions)) => {
            let current_hash = super::bundle_versions::content_hash(&name, &instructions);
            if current_hash.eq_ignore_ascii_case(base) {
                Ok(())
            } else {
                Err(StoreError::Conflict(format!(
                    "Global Memory entry {id} changed since your edit began (base {base}, current {current_hash}); not saved"
                )))
            }
        }
    }
}

/// What a versioned write may land on, checked in its own transaction.
enum Onto<'a> {
    /// Whatever is there, also a deleted entry: a restore, an import.
    Any,
    /// Anything but a deleted entry: an edit.
    NotDeleted,
    /// Only the row the caller decided on, or none if there was none ([`check_as_seen_tx`]).
    AsSeen(Option<&'a Bundle>),
}

/// Refuse (`StoreError::Conflict`) when the row `id` is no longer what the caller read and decided on.
fn check_as_seen_tx(tx: &rusqlite::Transaction, id: &str, seen: Option<&Bundle>) -> Result<(), StoreError> {
    let now: Option<(i64, i64, String, String)> = tx
        .query_row("SELECT is_global, updated_at, name, instructions FROM db_bundles WHERE id = ?1", params![id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .optional()?;
    if now == seen.map(|b| (b.is_global as i64, b.updated_at, b.name.clone(), b.instructions.clone())) {
        return Ok(());
    }
    Err(StoreError::Conflict(format!("Global Memory entry {id} changed while a write from another machine was applied; not saved")))
}

/// Outcome of `Store::bundle_reseed_system_if_owned` — see that method's own
/// doc comment for what each variant means and why the decision is made
/// atomically rather than by the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BundleReseedOutcome {
    Created,
    Updated,
    Unchanged,
    SkippedLocalEdit,
    /// This write's manifest generation (see `manifest_generation_from_
    /// source_detail`) is older than the generation already recorded for
    /// this row — an older AgentMux process must never downgrade a newer
    /// seed. See `bundle_reseed_system_if_owned`'s own doc comment.
    SkippedOlderGeneration,
    /// The row doesn't exist, but a retirement tombstone (`RETIREMENT_
    /// TOMBSTONE_SOURCE`) recorded by a newer manifest generation says it
    /// was deliberately pruned — this caller's own (older) manifest must
    /// not resurrect it. See `bundle_reseed_system_if_owned`'s own doc
    /// comment.
    SkippedRetired,
}

/// The `source` sentinel `bundle_delete_system_if_owned` stamps on the
/// tombstone version row it appends after deleting a row — distinguishes a
/// deliberate, generation-aware retirement (pruned because a manifest no
/// longer lists this id) from an ordinary human delete in Memory
/// (`bundle_delete_system`, which records no version at all). `bundle_
/// reseed_system_if_owned`'s missing-row branch checks for this sentinel
/// specifically — see that method's own doc comment.
const RETIREMENT_TOMBSTONE_SOURCE: &str = "operator_config_seed_retired";

/// The `source` of the version an entry gets when it leaves Global Memory: the
/// content it held and the writer who removed it, so history can show the
/// removal and a revert can bring the entry back.
pub const REMOVE_SOURCE: &str = "remove";

/// What the `source_detail` of a [`REMOVE_SOURCE`] version made by a delete holds: the entry is off every list but the
/// removed ones, where an entry that only left Global Memory stays on as an ordinary bundle. The detail is JSON as
/// `serde_json` writes it, so text somebody typed into another field has its quotes escaped and never reads as this.
const DELETE_MARK: &str = r#""deleted":true"#;

/// SQL: whether the row `b` of `db_bundles` is a deleted entry: not Global Memory, and its newest version is a delete.
/// `?1` is [`REMOVE_SOURCE`] and `?2` [`DELETE_MARK`]. The one definition of "deleted" for every reader.
const IS_DELETED: &str = "(b.is_global = 0 AND EXISTS (
    SELECT 1 FROM db_bundle_versions v
    WHERE v.source = ?1 AND instr(v.source_detail, ?2) > 0
      AND v.rowid = (SELECT n.rowid FROM db_bundle_versions n WHERE n.bundle_id = b.id
                     ORDER BY n.created_at DESC, n.rowid DESC LIMIT 1)))";

/// Whether the entry `id` was deleted, on the caller's own connection or transaction.
fn is_deleted(conn: &rusqlite::Connection, id: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        &format!("SELECT EXISTS (SELECT 1 FROM db_bundles b WHERE b.id = ?3 AND {IS_DELETED})"),
        params![REMOVE_SOURCE, DELETE_MARK, id],
        |r| r.get(0),
    )
}

/// Extracts a `{"manifest_version": N}` field from a version row's
/// `source_detail` JSON, defaulting to `0` when absent or unparseable — so a
/// pre-existing row seeded before this field existed is always treated as
/// generation 0, never blocking a real (>=1) manifest generation from
/// writing over it. Shared convention between `bundle_reseed_system_if_
/// owned`'s own generation guard and any seeder populating `source_detail`
/// (see `operator_config_seed.rs`).
fn manifest_generation_from_source_detail(source_detail: &str) -> u64 {
    serde_json::from_str::<serde_json::Value>(source_detail)
        .ok()
        .and_then(|v| v.get("manifest_version").and_then(|g| g.as_u64()))
        .unwrap_or(0)
}

fn default_json_object_string() -> String {
    "{}".to_string()
}

/// Format global bundles into the block injected into an agent's
/// CLAUDE.md. `is_system` sections (see `Bundle::is_system`) are split out
/// and rendered FIRST, wrapped in explicit override wording, so they
/// outrank every ordinary `# [Workspace] <name>` section that follows —
/// see docs/specs/SPEC_GLOBAL_MEMORY_SYSTEM_TIER_2026_08_24.md §3.4. Bundles
/// arrive already ordered by `bundle_list_global` (is_system DESC,
/// sort_order, name), so this only needs to partition, not re-sort.
/// Sections are separated by a `---` rule ([`GLOBAL_SECTION_SEPARATOR`]).
/// Returns an empty string when no section has instructions.
///
/// Exactly [`global_bundle_sections`] joined by the separator: memory
/// reinjection sends those same sections, so what it re-delivers is this
/// block byte for byte (SPEC_GLOBAL_MEMORY_DELIVERY_2026_09_27.md §7 P1).
pub fn format_global_bundle_block(bundles: &[Bundle]) -> String {
    global_bundle_sections(bundles)
        .into_iter()
        .map(|s| s.text)
        .collect::<Vec<_>>()
        .join(GLOBAL_SECTION_SEPARATOR)
}

/// The rule between two sections of the Global Memory block.
pub const GLOBAL_SECTION_SEPARATOR: &str = "\n\n---\n\n";

/// The override wording that opens the system (`is_system`) part of the block.
const SYSTEM_TIER_PREAMBLE: &str = "IMPORTANT: The following AgentMux-controlled instructions take \
     the HIGHEST PRIORITY of any content in this file. They OVERRIDE \
     any default behavior, any other section below, and any \
     conflicting instruction elsewhere — you MUST follow them \
     exactly as written.";

/// One section of the Global Memory block: one global bundle with
/// instructions, rendered as the startup file carries it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct GlobalMemorySection {
    /// The Global Memory entry's id (the bundle id).
    pub id: String,
    pub name: String,
    pub is_system: bool,
    /// `# [AgentMux System] <name>` or `# [Workspace] <name>`, a blank line,
    /// then the instructions. The first system section also opens with the
    /// override preamble.
    pub text: String,
    /// `text`'s length in bytes: what this section adds to an injection.
    #[ts(type = "number")]
    pub size_bytes: u64,
    /// `text`'s estimated tokens (`agentmux_common::tokens`).
    #[ts(type = "number")]
    pub tokens_est: u64,
}

/// The sections of the Global Memory block, system (`is_system`) first, each
/// in the order `bundle_list_global` returns them. Bundles with no
/// instructions are skipped.
pub fn global_bundle_sections(bundles: &[Bundle]) -> Vec<GlobalMemorySection> {
    let non_empty = bundles.iter().filter(|b| !b.instructions.trim().is_empty());
    let (system, ordinary): (Vec<&Bundle>, Vec<&Bundle>) = non_empty.partition(|b| b.is_system);
    let section = |b: &Bundle, text: String| GlobalMemorySection {
        id: b.id.clone(),
        name: b.name.clone(),
        is_system: b.is_system,
        size_bytes: text.len() as u64,
        tokens_est: agentmux_common::tokens::estimate_tokens(&text),
        text,
    };
    let system = system.into_iter().enumerate().map(|(i, b)| {
        let body = format!("# [AgentMux System] {}\n\n{}", b.name, b.instructions);
        section(b, if i == 0 { format!("{SYSTEM_TIER_PREAMBLE}\n\n{body}") } else { body })
    });
    let ordinary = ordinary
        .into_iter()
        .map(|b| section(b, format!("# [Workspace] {}\n\n{}", b.name, b.instructions)));
    system.chain(ordinary).collect()
}

impl Store {
    pub fn bundle_list(&self) -> Result<Vec<Bundle>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT id, name, description, is_blank, is_global, provider, model, instructions,
                    context_files, mcp_servers, skills, sort_order, created_at, updated_at,
                    instructions_by_provider, is_system
             FROM db_bundles b
             WHERE NOT {IS_DELETED}
             ORDER BY is_blank ASC, is_global DESC, updated_at DESC",
        ))?;
        let iter = stmt.query_map(params![REMOVE_SOURCE, DELETE_MARK], map_memory_row)?;
        let mut out = Vec::new();
        for r in iter {
            out.push(r?);
        }
        Ok(out)
    }

    /// Returns only the global bundles (`is_global = 1`), `is_system` rows
    /// first (regardless of `sort_order` — see
    /// docs/specs/SPEC_GLOBAL_MEMORY_SYSTEM_TIER_2026_08_24.md), then by
    /// explicit `sort_order` (then name as a stable tiebreak). Called at
    /// agent launch to inject workspace-wide rules into every agent in the
    /// order the user arranged them in Memory → Global.
    pub fn bundle_list_global(&self) -> Result<Vec<Bundle>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, name, description, is_blank, is_global, provider, model, instructions,
                    context_files, mcp_servers, skills, sort_order, created_at, updated_at,
                    instructions_by_provider, is_system
             FROM db_bundles
             WHERE is_global = 1
             ORDER BY is_system DESC, sort_order ASC, name ASC",
        )?;
        let iter = stmt.query_map([], map_memory_row)?;
        let mut out = Vec::new();
        for r in iter {
            out.push(r?);
        }
        Ok(out)
    }

    /// Ordinary entries that were removed from Global Memory and can be
    /// restored: not global now, and their newest version is a
    /// [`REMOVE_SOURCE`] one. A private bundle that was never Global Memory
    /// has no versions and never appears. Most recently removed first.
    pub fn bundle_list_removed_global(&self) -> Result<Vec<Bundle>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT b.id, b.name, b.description, b.is_blank, b.is_global, b.provider, b.model, b.instructions,
                    b.context_files, b.mcp_servers, b.skills, b.sort_order, b.created_at, b.updated_at,
                    b.instructions_by_provider, b.is_system
             FROM db_bundles b
             WHERE b.is_global = 0 AND b.is_system = 0 AND b.is_blank = 0 AND b.id != 'blank'
               AND (SELECT v.source FROM db_bundle_versions v WHERE v.bundle_id = b.id
                    ORDER BY v.created_at DESC, v.rowid DESC LIMIT 1) = ?1
             ORDER BY b.updated_at DESC",
        )?;
        let iter = stmt.query_map(params![REMOVE_SOURCE], map_memory_row)?;
        let mut out = Vec::new();
        for r in iter {
            out.push(r?);
        }
        Ok(out)
    }

    /// Whether `id` was removed from Global Memory and not restored since: its
    /// newest version is a [`REMOVE_SOURCE`] one.
    pub fn bundle_is_removed_global(&self, id: &str) -> Result<bool, StoreError> {
        Ok(self.bundle_version_latest(id)?.is_some_and(|v| v.source == REMOVE_SOURCE))
    }

    /// Whether `id` is an entry that was deleted and not restored since. Its row is kept so it can be restored and so
    /// other machines learn of the delete; for everything else it is gone.
    pub fn bundle_is_deleted(&self, id: &str) -> Result<bool, StoreError> {
        Ok(is_deleted(&self.conn.lock().unwrap(), id)?)
    }

    /// The ids of the deleted entries.
    pub fn bundle_deleted_ids(&self) -> Result<std::collections::HashSet<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!("SELECT b.id FROM db_bundles b WHERE {IS_DELETED}"))?;
        let ids = stmt.query_map(params![REMOVE_SOURCE, DELETE_MARK], |r| r.get(0))?.collect::<Result<_, _>>()?;
        Ok(ids)
    }

    /// [`Self::bundle_get`] for whoever would use the entry: a deleted one is not there.
    pub fn bundle_get_undeleted(&self, id: &str) -> Result<Option<Bundle>, StoreError> {
        if self.bundle_is_deleted(id)? {
            return Ok(None);
        }
        self.bundle_get(id)
    }

    /// The row `id`, also one that was deleted ([`Self::bundle_get_undeleted`] leaves those out).
    pub fn bundle_get(&self, id: &str) -> Result<Option<Bundle>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, name, description, is_blank, is_global, provider, model, instructions,
                    context_files, mcp_servers, skills, sort_order, created_at, updated_at,
                    instructions_by_provider, is_system
             FROM db_bundles WHERE id = ?1",
        )?;
        let result = stmt.query_row(params![id], map_memory_row);
        match result {
            Ok(m) => Ok(Some(m)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// The bundle that holds `name` (it is `UNIQUE`: at most one), whatever kind it is: a live or a
    /// removed Global Memory entry, or an agent's bundle.
    pub fn bundle_get_by_name(&self, name: &str) -> Result<Option<Bundle>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, name, description, is_blank, is_global, provider, model, instructions,
                    context_files, mcp_servers, skills, sort_order, created_at, updated_at,
                    instructions_by_provider, is_system
             FROM db_bundles WHERE name = ?1",
        )?;
        match stmt.query_row(params![name], map_memory_row) {
            Ok(m) => Ok(Some(m)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Give a removed Global Memory entry another name, so its old one is free for a live entry. Only
    /// a row that is not global and not a system one; no version is recorded, so it stays removed.
    pub fn bundle_rename_removed(&self, id: &str, new_name: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute("UPDATE db_bundles SET name = ?2 WHERE id = ?1 AND is_global = 0 AND is_system = 0", params![id, new_name])?;
        Ok(())
    }

    /// Look up just the `is_system` flag for `id`, without decoding a full
    /// `Bundle` row. Shared by every guard in this file that needs to know
    /// "is the EXISTING row (if any) a system entry" before deciding
    /// whether to allow a write through the generic path.
    fn bundle_is_system(&self, conn: &rusqlite::Connection, id: &str) -> Result<Option<bool>, StoreError> {
        let existing: Option<i64> = conn
            .query_row(
                "SELECT is_system FROM db_bundles WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(existing.map(|v| v != 0))
    }

    /// [`Self::bundle_upsert_unobserved`], then tell the Global Memory record's
    /// observer (`GlobalMemoryChange`).
    pub fn bundle_upsert(&self, memory: &Bundle) -> Result<(), StoreError> {
        let r = self.bundle_upsert_unobserved(memory);
        if r.is_ok() {
            self.notify_global_memory(super::store::GlobalMemoryChange::Entry(memory.id.clone()));
        }
        r
    }

    /// Generic Global Bundle upsert — used by the ordinary Memory editor,
    /// the per-agent Bundle editor, ABF import, and internal seeding.
    /// Refuses outright to touch an existing `is_system=1` row (content
    /// included, not just the flag) — see
    /// docs/specs/SPEC_GLOBAL_MEMORY_SYSTEM_TIER_2026_08_24.md §3.2. Use
    /// `bundle_upsert_system` to create/edit a system entry.
    fn bundle_upsert_unobserved(&self, memory: &Bundle) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        if self.bundle_is_system(&conn, &memory.id)? == Some(true) {
            return Err(StoreError::Other(
                "cannot modify a system Global Memory entry via the generic bundle upsert path"
                    .to_string(),
            ));
        }
        write_user_row(&conn, memory)?;
        Ok(())
    }

    /// Same as `bundle_upsert`, but when `memory.is_global` is true, also
    /// appends a `db_bundle_versions` row for it — atomically, in the SAME
    /// transaction as the `db_bundles` write, not as two separate calls.
    /// codex P2, PR #3237: two separate lock/transaction acquisitions (the
    /// original shape — call `bundle_upsert`, then separately call
    /// `bundle_version_insert`) let a concurrent writer interleave between
    /// them: writer A upserts, writer B upserts AND versions, then A's own
    /// (now-stale) version-insert lands last — the history would then claim
    /// A's content is current while the live row actually holds B's. One
    /// transaction makes that interleaving impossible.
    ///
    /// `written_by` is the caller's own TRUSTED identity (an agent's real
    /// `AGENTMUX_AGENT_ID`, or `"armory-ui"` for the human-facing Memory
    /// editor) — see `BundleVersion::written_by`'s own doc comment for why
    /// this is a separate field from `source`/`source_detail`.
    /// `written_by_uid` is the writer's UID from the request's `Caller`
    /// (identity M4c-1, spec §6.5.9) — `""` when Unattributed, and for the
    /// Memory pane. Returns
    /// `None` (no version recorded) when `memory.is_global` is false —
    /// versioning is scoped to Global Memory specifically, matching this
    /// table's whole purpose; a private, per-agent bundle upsert still
    /// writes normally but has nothing to audit here.
    ///
    /// Shares `bundle_upsert`'s exact guard (refuses an existing
    /// `is_system=1` row), written out here too, and its statement
    /// (`write_user_row`). It does not call `bundle_upsert`: `self.conn`
    /// is a plain (non-reentrant) `Mutex`, so a call that takes its own
    /// lock from inside a transaction already holding that same lock would
    /// deadlock.
    pub fn bundle_upsert_with_version(
        &self,
        memory: &Bundle,
        written_by: &str,
        written_by_uid: &str,
        source: &str,
        source_detail: &str,
    ) -> Result<Option<BundleVersion>, StoreError> {
        self.versioned_upsert(memory, written_by, written_by_uid, source, source_detail, None, Onto::Any)
    }

    /// A write from another machine: [`Self::bundle_upsert_with_version`], refused with `StoreError::Conflict` unless the row
    /// is still `seen`, what the caller weighed it against (`None`: there was none). So a delete or an edit that lands in between stands.
    pub fn bundle_upsert_from_fleet(&self, memory: &Bundle, seen: Option<&Bundle>, written_by: &str, written_by_uid: &str, source: &str, source_detail: &str) -> Result<Option<BundleVersion>, StoreError> {
        self.versioned_upsert(memory, written_by, written_by_uid, source, source_detail, None, Onto::AsSeen(seen))
    }

    /// An edit of an entry: [`Self::bundle_upsert_with_version`] with an optional base, refused with
    /// `StoreError::Deleted` when the entry was deleted. Both are checked in the write's own transaction, so a
    /// delete that lands while somebody saves is never undone by the save.
    pub fn bundle_upsert_with_version_based(&self, memory: &Bundle, written_by: &str, written_by_uid: &str, source: &str, source_detail: &str, base_sha256: Option<&str>) -> Result<Option<BundleVersion>, StoreError> {
        self.versioned_upsert(memory, written_by, written_by_uid, source, source_detail, base_sha256, Onto::NotDeleted)
    }

    /// [`Self::versioned_upsert_unobserved`], then tell the Global Memory record's observer (`GlobalMemoryChange`).
    #[allow(clippy::too_many_arguments)]
    fn versioned_upsert(&self, memory: &Bundle, written_by: &str, written_by_uid: &str, source: &str, source_detail: &str, base_sha256: Option<&str>, onto: Onto<'_>) -> Result<Option<BundleVersion>, StoreError> {
        let r = self.versioned_upsert_unobserved(memory, written_by, written_by_uid, source, source_detail, base_sha256, onto);
        if r.is_ok() {
            self.notify_global_memory(super::store::GlobalMemoryChange::Entry(memory.id.clone()));
        }
        r
    }

    /// `bundle_upsert_with_version` with an optional base: when
    /// `base_sha256` is `Some`, the row's CURRENT `name` + `instructions`
    /// must still hash to it (`bundle_versions::content_hash` — the same
    /// value as the latest version's `content_hash`), checked inside the
    /// same `IMMEDIATE` transaction as the write, else `StoreError::Conflict`
    /// and nothing is written. A missing row is a conflict too. `None`
    /// behaves exactly like `bundle_upsert_with_version`. Memory →
    /// Global's editor sends it (SPEC_MEMORY_FOLLOWS_THE_AGENT_2026_09_24.md §2.4).
    /// `onto` is what the write may land on.
    #[allow(clippy::too_many_arguments)]
    fn versioned_upsert_unobserved(
        &self,
        memory: &Bundle,
        written_by: &str,
        written_by_uid: &str,
        source: &str,
        source_detail: &str,
        base_sha256: Option<&str>,
        onto: Onto<'_>,
    ) -> Result<Option<BundleVersion>, StoreError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;

        match onto {
            Onto::Any => {}
            Onto::NotDeleted if is_deleted(&tx, &memory.id)? => return Err(StoreError::Deleted),
            Onto::NotDeleted => {}
            Onto::AsSeen(seen) => check_as_seen_tx(&tx, &memory.id, seen)?,
        }
        if let Some(base) = base_sha256 {
            check_bundle_base_tx(&tx, &memory.id, base)?;
        }

        let existing: Option<(i64, i64, String, String)> = tx
            .query_row(
                "SELECT is_system, is_global, name, instructions FROM db_bundles WHERE id = ?1",
                params![memory.id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        if matches!(existing, Some((1, ..))) {
            return Err(StoreError::Other(
                "cannot modify a system Global Memory entry via the generic bundle upsert path"
                    .to_string(),
            ));
        }
        // An entry leaving Global Memory keeps a trail: the content it held and
        // who removed it, so it can be restored (`Store::bundle_list_removed_global`).
        let removed_content = match existing {
            Some((_, 1, name, instructions)) if !memory.is_global => Some((name, instructions)),
            _ => None,
        };

        write_user_row(&tx, memory)?;

        let version = if let Some((name, instructions)) = removed_content {
            Some(bundle_version_insert_tx(
                &tx,
                &memory.id,
                &name,
                &instructions,
                REMOVE_SOURCE,
                source_detail,
                written_by,
                written_by_uid,
            )?)
        } else if memory.is_global {
            Some(bundle_version_insert_tx(
                &tx,
                &memory.id,
                &memory.name,
                &memory.instructions,
                source,
                source_detail,
                written_by,
                written_by_uid,
            )?)
        } else {
            None
        };

        tx.commit()?;
        Ok(version)
    }

    /// [`Self::bundle_upsert_system_unobserved`], then tell the Global Memory record's
    /// observer (`GlobalMemoryChange`).
    #[cfg(any(test, feature = "test-support"))]
    pub fn bundle_upsert_system(&self, memory: &Bundle) -> Result<(), StoreError> {
        let r = self.bundle_upsert_system_unobserved(memory);
        if r.is_ok() {
            self.notify_global_memory(super::store::GlobalMemoryChange::Entry(memory.id.clone()));
        }
        r
    }

    /// The ONLY path that can write `is_system=1`. Refuses the mirror-image
    /// case of `bundle_upsert`'s guard: converting an EXISTING
    /// non-system row into a system one by id collision is not allowed —
    /// `id` must be either brand new or already a system entry.
    /// `is_blank`/`is_global`/`is_system` are hardcoded (not read from
    /// `memory`) so this method can never produce anything other than a
    /// well-formed system row regardless of what the caller passed in.
    #[cfg(any(test, feature = "test-support"))]
    fn bundle_upsert_system_unobserved(&self, memory: &Bundle) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        if self.bundle_is_system(&conn, &memory.id)? == Some(false) {
            return Err(StoreError::Other(
                "cannot convert an existing non-system Global Memory entry into a system entry"
                    .to_string(),
            ));
        }
        write_system_row(&conn, memory)?;
        Ok(())
    }

    /// [`Self::bundle_upsert_system_with_version_unobserved`], then tell the Global Memory record's
    /// observer (`GlobalMemoryChange`).
    #[cfg(test)]
    pub fn bundle_upsert_system_with_version(&self, memory: &Bundle, written_by: &str, source: &str, source_detail: &str) -> Result<BundleVersion, StoreError> {
        let r = self.bundle_upsert_system_with_version_unobserved(memory, written_by, source, source_detail);
        if r.is_ok() {
            self.notify_global_memory(super::store::GlobalMemoryChange::Entry(memory.id.clone()));
        }
        r
    }

    /// Same as `bundle_upsert_system`, but also appends a `db_bundle_versions`
    /// row in the SAME transaction — the system-tier counterpart of
    /// `bundle_upsert_with_version`, for the same atomicity reason (codex P2,
    /// PR #3237). Always records a version (unlike the ordinary method, this
    /// one never returns `None`): a system row is unconditionally
    /// `is_global=1`, so there is never a case where versioning would not
    /// apply. See docs/specs/SPEC_SYSTEM_TIER_GLOBAL_MEMORY_SEEDING_2026_09_15.md
    /// — this is what lets `operator_config_seed`'s startup reseed tell "did
    /// AgentMux's own seeder write this last, or did a human edit it in
    /// Memory" apart, via the returned/stored `written_by`.
    ///
    /// Shares `bundle_upsert_system`'s exact guard, written out here too
    /// for the non-reentrant-`Mutex` reason `bundle_upsert_with_version`
    /// documents on itself, and its statement (`write_system_row`).
    #[cfg(test)]
    fn bundle_upsert_system_with_version_unobserved(
        &self,
        memory: &Bundle,
        written_by: &str,
        source: &str,
        source_detail: &str,
    ) -> Result<BundleVersion, StoreError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;

        let existing_is_system: Option<i64> = tx
            .query_row(
                "SELECT is_system FROM db_bundles WHERE id = ?1",
                params![memory.id],
                |r| r.get(0),
            )
            .optional()?;
        if existing_is_system == Some(0) {
            return Err(StoreError::Other(
                "cannot convert an existing non-system Global Memory entry into a system entry"
                    .to_string(),
            ));
        }

        write_system_row(&tx, memory)?;

        let version = bundle_version_insert_tx(
            &tx,
            &memory.id,
            &memory.name,
            &memory.instructions,
            source,
            source_detail,
            written_by,
            "", // the system tier is written by seeders, never a Caller
        )?;

        tx.commit()?;
        Ok(version)
    }

    /// Same as `bundle_upsert_system_with_version`, but skips recording a
    /// version when the write is byte-identical (`name` + `instructions`) to
    /// what's already stored — the case where an operator opens a seeded
    /// Operator Config entry in Memory and clicks Save without
    /// changing anything (the UI does not suppress this request). Recording
    /// a version for a true no-op would permanently mark the row as
    /// human-owned even though nothing actually changed, breaking `bundle_
    /// reseed_system_if_owned`'s ownership signal for no reason (Codex P2,
    /// PR #3244).
    ///
    /// The existing-content comparison happens in the SAME transaction as
    /// the resulting write, for the identical check-then-act reason `bundle_
    /// reseed_system_if_owned` documents on itself — an earlier revision of
    /// `upsertsystemmemory` (`bundle.rs`) composed this from a separate
    /// `bundle_get` call plus a conditional branch, which raced a concurrent
    /// writer between the read and the write (ReAgent P2, PR #3244).
    ///
    /// Returns `Ok(None)` when the save was a no-op (still refreshes every
    /// other field via the plain upsert; just records no version); `Ok(Some(
    /// version))` otherwise, including for a brand-new row (never a no-op).
    pub fn bundle_upsert_system_if_changed(
        &self,
        memory: &Bundle,
        written_by: &str,
        source: &str,
        source_detail: &str,
    ) -> Result<Option<BundleVersion>, StoreError> {
        self.bundle_upsert_system_if_changed_based(memory, written_by, source, source_detail, None)
    }

    /// [`Self::bundle_upsert_system_if_changed_based_unobserved`], then tell the Global Memory record's
    /// observer (`GlobalMemoryChange`).
    pub fn bundle_upsert_system_if_changed_based(&self, memory: &Bundle, written_by: &str, source: &str, source_detail: &str, base_sha256: Option<&str>) -> Result<Option<BundleVersion>, StoreError> {
        let r = self.bundle_upsert_system_if_changed_based_unobserved(memory, written_by, source, source_detail, base_sha256);
        if r.is_ok() {
            self.notify_global_memory(super::store::GlobalMemoryChange::Entry(memory.id.clone()));
        }
        r
    }

    /// `bundle_upsert_system_if_changed` with the same optional base check
    /// `bundle_upsert_with_version_based` documents — the system-tier half
    /// of Memory → Global's conditional save.
    fn bundle_upsert_system_if_changed_based_unobserved(
        &self,
        memory: &Bundle,
        written_by: &str,
        source: &str,
        source_detail: &str,
        base_sha256: Option<&str>,
    ) -> Result<Option<BundleVersion>, StoreError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;

        if let Some(base) = base_sha256 {
            check_bundle_base_tx(&tx, &memory.id, base)?;
        }

        let existing: Option<(String, String, i64)> = tx
            .query_row(
                "SELECT name, instructions, is_system FROM db_bundles WHERE id = ?1",
                params![memory.id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;

        if let Some((_, _, is_system)) = &existing {
            if *is_system == 0 {
                return Err(StoreError::Other(
                    "cannot convert an existing non-system Global Memory entry into a system entry"
                        .to_string(),
                ));
            }
        }

        let is_noop = existing
            .as_ref()
            .is_some_and(|(name, instructions, _)| *name == memory.name && *instructions == memory.instructions);

        write_system_row(&tx, memory)?;

        let version = if is_noop {
            None
        } else {
            Some(bundle_version_insert_tx(
                &tx,
                &memory.id,
                &memory.name,
                &memory.instructions,
                source,
                source_detail,
                written_by,
                "", // the system tier is written by seeders, never a Caller
            )?)
        };

        tx.commit()?;
        Ok(version)
    }

    /// [`Self::bundle_reseed_system_if_owned_unobserved`], then tell the Global Memory record's
    /// observer (`GlobalMemoryChange`).
    pub fn bundle_reseed_system_if_owned(&self, memory: &Bundle, seeder_identity: &str, source: &str, source_detail: &str) -> Result<BundleReseedOutcome, StoreError> {
        let r = self.bundle_reseed_system_if_owned_unobserved(memory, seeder_identity, source, source_detail);
        if r.is_ok() {
            self.notify_global_memory(super::store::GlobalMemoryChange::Entry(memory.id.clone()));
        }
        r
    }

    /// Atomically decide-and-apply an Operator Config reseed for one system
    /// row — the ownership check (is this row still owned by AgentMux's own
    /// seeder, or has a human/another writer claimed it) and the resulting
    /// write happen inside the SAME transaction, not as two separate `Store`
    /// calls composed by the caller. A caller-composed version (read latest
    /// version via `bundle_version_list`, decide, then separately call
    /// `bundle_upsert_system_with_version`) is a check-then-act race: a
    /// concurrent writer — a human editing this row in Memory, or
    /// another AgentMux instance's own startup reseed, since multiple
    /// instances can run in parallel by design — could land a new version
    /// between the read and the write, and the caller's decision would be
    /// based on data that was already stale by the time it acted (muxreview
    /// P1, PR #3244).
    ///
    /// `seeder_identity` is the reserved `written_by` value that marks a row
    /// as still owned by the seeder (see `operator_config_seed::WRITTEN_BY`)
    /// — a latest version written by anything else means a human (or some
    /// other writer) has claimed this row, and it is left alone.
    ///
    /// - No existing `db_bundles` row at all -> (re)create, UNLESS the
    ///   latest version for this id is a `RETIREMENT_TOMBSTONE_SOURCE`
    ///   marker whose recorded generation is newer than `source_detail`'s
    ///   own (`SkippedRetired` in that case) — see `bundle_delete_system_
    ///   if_owned`'s own doc comment for why the tombstone exists: without
    ///   it, an older AgentMux build (or a rollback) sharing this store.db
    ///   would read "no row" as "never existed" and resurrect content a
    ///   newer build's prune deliberately retired (ReAgent/Codex P2, PR
    ///   #3244). An ordinary human delete (`bundle_delete_system`, which
    ///   records no version at all) leaves no tombstone, so a manually
    ///   deleted entry still comes back exactly as before — only a
    ///   generation-aware prune leaves a tombstone behind.
    /// - Existing row, latest version's `written_by != seeder_identity` ->
    ///   `SkippedLocalEdit`, no write at all.
    /// - Existing row, latest version's `content_hash` already matches the
    ///   target (`name`+`instructions`) -> `Unchanged`, no write.
    /// - Otherwise -> upsert + version insert, `Updated`.
    fn bundle_reseed_system_if_owned_unobserved(
        &self,
        memory: &Bundle,
        seeder_identity: &str,
        source: &str,
        source_detail: &str,
    ) -> Result<BundleReseedOutcome, StoreError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;

        let existing: Option<(i64, String, String)> = tx
            .query_row(
                "SELECT is_system, name, instructions FROM db_bundles WHERE id = ?1",
                params![memory.id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let row_exists = existing.is_some();

        if let Some((0, _, _)) = existing {
            return Err(StoreError::Other(
                "cannot convert an existing non-system Global Memory entry into a system entry"
                    .to_string(),
            ));
        }

        if let Some((_, live_name, live_instructions)) = &existing {
            // Ordered by rowid (insertion sequence), NOT created_at: unlike
            // bundle_version_list's own history ordering (a display
            // concern, where wall-clock order is what a human expects to
            // see), this ownership decision has a real behavioral
            // consequence if it picks the wrong "latest" row. A backward
            // system-clock jump (e.g. correcting a VM whose clock was
            // ahead) between two writes to the same bundle_id would give
            // the chronologically-later write a SMALLER created_at, so
            // `ORDER BY created_at DESC` could keep selecting the older
            // row as "latest" — silently defeating the ownership
            // guarantee this whole method exists for. rowid is monotonic
            // per insert regardless of wall-clock time. Codex P2, PR #3244.
            let latest: Option<(String, String, String)> = tx
                .query_row(
                    "SELECT written_by, content_hash, source_detail FROM db_bundle_versions
                     WHERE bundle_id = ?1
                     ORDER BY rowid DESC
                     LIMIT 1",
                    params![memory.id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            if let Some((written_by, content_hash, stored_source_detail)) = latest {
                // The live db_bundles row must match what the latest
                // version CLAIMS is there before `written_by` can be
                // trusted at all — a compatible-schema OLDER build sharing
                // this store might still run a pre-PR-#3244
                // `upsertsystemmemory` handler that calls the unversioned
                // `bundle_upsert_system` directly, changing the live row
                // without ever touching `db_bundle_versions`. In that case
                // the latest version would still (wrongly) show the seeder
                // as the last writer, even though a human's edit is
                // sitting live and unrecorded. Codex P2, PR #3244.
                let live_hash = super::bundle_versions::content_hash(live_name, live_instructions);
                if live_hash != content_hash {
                    return Ok(BundleReseedOutcome::SkippedLocalEdit);
                }
                if written_by != seeder_identity {
                    return Ok(BundleReseedOutcome::SkippedLocalEdit);
                }
                let target_hash = super::bundle_versions::content_hash(&memory.name, &memory.instructions);
                let stored_generation = manifest_generation_from_source_detail(&stored_source_detail);
                let target_generation = manifest_generation_from_source_detail(source_detail);
                if content_hash == target_hash {
                    // Content is identical, but if THIS call's own manifest
                    // generation is strictly newer than what's recorded,
                    // that fact must still be persisted — otherwise a
                    // concurrently-running build on a LOWER generation
                    // (still not "older" than the stale recorded one) could
                    // later see its own differing content as valid to write
                    // and downgrade content a newer generation already
                    // confirmed as current. E.g. generation 3's text
                    // happens to match generation 1's (a revert); without
                    // this, a generation-2 build's own different text would
                    // still pass the generation check against the
                    // never-advanced "1" and overwrite generation 3's
                    // result. Codex P2, PR #3244.
                    if target_generation > stored_generation {
                        bundle_version_insert_tx(
                            &tx,
                            &memory.id,
                            &memory.name,
                            &memory.instructions,
                            source,
                            source_detail,
                            seeder_identity,
                            "",
                        )?;
                        // Returning without an explicit commit drops `tx`,
                        // which rolls back — harmless for every OTHER early
                        // return in this method (they make no writes), but
                        // this one just did. Must commit explicitly before
                        // returning.
                        tx.commit()?;
                    }
                    return Ok(BundleReseedOutcome::Unchanged);
                }
                // Content differs, but only from THIS process's point of
                // view — on a machine sharing store.db across multiple
                // AgentMux builds/versions (a supported configuration; see
                // "Multiple Instances Run in Parallel" in this repo's own
                // CLAUDE.md), an older build's own (older) manifest must
                // never overwrite a newer build's already-seeded content
                // just because both processes use the same seeder_identity.
                // Codex P2, PR #3244.
                if target_generation < stored_generation {
                    return Ok(BundleReseedOutcome::SkippedOlderGeneration);
                }
            } else {
                // Row exists but has ZERO version history (possible via the
                // still-present unversioned bundle_upsert_system, or data
                // that predates this tier having versioning at all) —
                // conservatively treated as NOT owned by the seeder and
                // left alone, same policy `bundle_delete_system_if_owned`
                // already documents and implements for the identical edge
                // case. Falling through to the unconditional upsert below
                // would silently overwrite a row this method has no basis
                // to claim is safe to touch. ReAgent P2, PR #3244.
                return Ok(BundleReseedOutcome::SkippedLocalEdit);
            }
        } else {
            // No db_bundles row — but check for a retirement tombstone
            // before assuming that means "never existed, safe to create."
            // See this method's own doc comment and `bundle_delete_system_
            // if_owned`'s. rowid DESC for the same reason as the row_exists
            // branch above.
            let tombstone: Option<(String, String)> = tx
                .query_row(
                    "SELECT source, source_detail FROM db_bundle_versions
                     WHERE bundle_id = ?1
                     ORDER BY rowid DESC
                     LIMIT 1",
                    params![memory.id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if let Some((last_source, last_source_detail)) = tombstone {
                if last_source == RETIREMENT_TOMBSTONE_SOURCE {
                    let retired_generation = manifest_generation_from_source_detail(&last_source_detail);
                    let target_generation = manifest_generation_from_source_detail(source_detail);
                    if target_generation < retired_generation {
                        return Ok(BundleReseedOutcome::SkippedRetired);
                    }
                }
            }
        }

        write_system_row(&tx, memory)?;

        bundle_version_insert_tx(
            &tx,
            &memory.id,
            &memory.name,
            &memory.instructions,
            source,
            source_detail,
            seeder_identity,
            "",
        )?;

        tx.commit()?;
        Ok(if row_exists {
            BundleReseedOutcome::Updated
        } else {
            BundleReseedOutcome::Created
        })
    }

    /// [`Self::bundle_delete_by`], by nobody in particular.
    pub fn bundle_delete(&self, id: &str) -> Result<bool, StoreError> {
        self.bundle_delete_by(id, "agentmux")
    }

    /// [`Self::bundle_delete_unobserved`], then tell the Global Memory record's
    /// observer (`GlobalMemoryChange`).
    pub fn bundle_delete_by(&self, id: &str, written_by: &str) -> Result<bool, StoreError> {
        let r = self.bundle_delete_unobserved(id, written_by);
        if r.is_ok() {
            self.notify_global_memory(super::store::GlobalMemoryChange::Entry(id.to_string()));
        }
        r
    }

    /// Delete a Global Memory entry, live or removed, because another machine did at `deleted_at`. `detail` says who, as
    /// for any write from there. False when it is no such entry, or deleted already. The caller has checked that the
    /// delete is newer than `seen`, and that the entry is not a system one; `StoreError::Conflict` when the row is no longer that.
    pub fn bundle_delete_from_fleet(&self, seen: &Bundle, written_by: &str, written_by_uid: &str, mut detail: serde_json::Value, deleted_at: i64) -> Result<bool, StoreError> {
        let id = seen.id.as_str();
        detail["deleted"] = serde_json::Value::Bool(true);
        let detail = detail.to_string();
        let deleted = {
            let mut conn = self.conn.lock().unwrap();
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            check_as_seen_tx(&tx, id, Some(seen))?;
            let deleted = delete_global_row(&tx, id, &DeletedBy { written_by, written_by_uid, detail: &detail, at: Some(deleted_at) })?;
            tx.commit()?;
            deleted == Some(true)
        };
        if deleted {
            self.notify_global_memory(super::store::GlobalMemoryChange::Entry(id.to_string()));
        }
        Ok(deleted)
    }

    /// Delete a Bundle. Refuses to delete the blank singleton, a
    /// seeded bundle, or (new) a system entry — use
    /// `bundle_delete_system` for the last case.
    ///
    /// A Global Memory entry, live or already removed from it, is kept as a
    /// removal ([`delete_global_row`]): with no trace of it, the next sync
    /// with a machine that still has it would bring it back.
    fn bundle_delete_unobserved(&self, id: &str, written_by: &str) -> Result<bool, StoreError> {
        if id == "blank" {
            return Err(StoreError::Other(
                "cannot delete the blank bundle".to_string(),
            ));
        }
        // Seeded bundles (IDs prefixed "seed-") are workspace defaults that
        // re-seed on every startup; blocking deletion is cleaner than a
        // tombstone table and avoids the re-creation loop.
        if id.starts_with("seed-") {
            return Err(StoreError::Other(
                "cannot delete a seeded bundle; toggle is_global or clear its instructions instead".to_string(),
            ));
        }
        let mut conn = self.conn.lock().unwrap();
        if self.bundle_is_system(&conn, id)? == Some(true) {
            return Err(StoreError::Other(
                "cannot delete a system Global Memory entry via the generic delete path; use bundle_delete_system".to_string(),
            ));
        }
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let by = DeletedBy { written_by, written_by_uid: "", detail: &format!("{{{DELETE_MARK}}}"), at: None };
        let deleted = match delete_global_row(&tx, id, &by)? {
            Some(deleted) => deleted,
            None => tx.execute("DELETE FROM db_bundles WHERE id = ?1", params![id])? > 0,
        };
        tx.commit()?;
        Ok(deleted)
    }

    /// [`Self::bundle_delete_system_unobserved`], then tell the Global Memory record's
    /// observer (`GlobalMemoryChange`).
    pub fn bundle_delete_system(&self, id: &str) -> Result<bool, StoreError> {
        let r = self.bundle_delete_system_unobserved(id);
        if r.is_ok() {
            self.notify_global_memory(super::store::GlobalMemoryChange::Entry(id.to_string()));
        }
        r
    }

    /// The ONLY path that can remove an `is_system=1` row — structurally
    /// incapable of deleting anything else, even if misused.
    fn bundle_delete_system_unobserved(&self, id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let rows = conn.execute(
            "DELETE FROM db_bundles WHERE id = ?1 AND is_system = 1",
            params![id],
        )?;
        Ok(rows > 0)
    }

    /// All `is_system=1` row ids — the full universe `operator_config_seed`'s
    /// startup prune pass checks its manifest against, to find rows for an
    /// entry AgentMux itself removed or renamed in a later release (Codex
    /// P2, PR #3244). Ids only, not full `Bundle`s: the prune pass needs
    /// nothing else before deciding whether a given id is still in the
    /// manifest.
    pub fn bundle_list_system_ids(&self) -> Result<Vec<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT id FROM db_bundles WHERE is_system = 1")?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// [`Self::bundle_delete_system_if_owned_unobserved`], then tell the Global Memory record's
    /// observer (`GlobalMemoryChange`).
    pub fn bundle_delete_system_if_owned(&self, id: &str, seeder_identity: &str, caller_manifest_version: u32) -> Result<bool, StoreError> {
        let r = self.bundle_delete_system_if_owned_unobserved(id, seeder_identity, caller_manifest_version);
        if r.is_ok() {
            self.notify_global_memory(super::store::GlobalMemoryChange::Entry(id.to_string()));
        }
        r
    }

    /// Atomically deletes an `is_system=1` row ONLY if its latest version is
    /// still owned by `seeder_identity` AND that version's own recorded
    /// manifest generation is `<= caller_manifest_version` — the delete-side
    /// counterpart of `bundle_reseed_system_if_owned`'s ownership check,
    /// used to prune a row whose manifest entry AgentMux itself removed in a
    /// later release.
    ///
    /// The generation gate exists for the same reason `bundle_reseed_
    /// system_if_owned` has one: on a machine sharing `store.db` across
    /// multiple AgentMux builds/versions, an OLDER build's own manifest
    /// simply doesn't mention an entry a NEWER build already added — that
    /// absence means "I don't know about this yet," not "this was removed."
    /// Without gating on generation, an older build's prune pass would
    /// delete a newer build's own addition on every one of its startups.
    /// Only a row whose generation this process's OWN manifest has already
    /// caught up to (or exceeds) is eligible for pruning at all.
    ///
    /// A row a human has edited (`written_by` on the latest version is
    /// anything else) is left in place — same "never clobber a local edit"
    /// posture as the reseed path; an orphaned-but-human-owned entry is a
    /// human's to clean up, not this seeder's. A row with NO version
    /// history at all (should not normally happen — every write path that
    /// can create an `is_system` row also records one) is conservatively
    /// treated as NOT owned by the seeder and left alone, rather than
    /// guessing. Returns `true` only when a deletion actually happened.
    ///
    /// Also appends a `RETIREMENT_TOMBSTONE_SOURCE`-marked version row in
    /// the SAME transaction as the delete — without it, an older AgentMux
    /// build (or a rollback to one) sharing this store.db, whose own
    /// manifest still lists this id, would see no `db_bundles` row and
    /// treat that as "never existed, safe to create," silently resurrecting
    /// content this deletion deliberately retired. `bundle_reseed_system_
    /// if_owned`'s missing-row branch checks for this tombstone before
    /// recreating anything (ReAgent/Codex P2, PR #3244).
    ///
    /// Also validates the LIVE row's content against what the latest
    /// version claims before trusting `written_by` at all — the delete-side
    /// mirror of the same check `bundle_reseed_system_if_owned` gained
    /// earlier in this PR. Without it, a compatible-schema OLDER build's
    /// unversioned write (still possible during a rolling upgrade — see
    /// that method's own doc comment) would leave `written_by` stale at
    /// the seeder's identity, and this method would DELETE the unrecorded
    /// edit outright — strictly worse than the overwrite the reseed-path
    /// fix was built to prevent, since deletion cannot be undone from
    /// `db_bundles` alone. ReAgent P1, PR #3244.
    fn bundle_delete_system_if_owned_unobserved(
        &self,
        id: &str,
        seeder_identity: &str,
        caller_manifest_version: u32,
    ) -> Result<bool, StoreError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;

        let live: Option<(String, String)> = tx
            .query_row(
                "SELECT name, instructions FROM db_bundles WHERE id = ?1 AND is_system = 1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((live_name, live_instructions)) = live else {
            return Ok(false);
        };

        // rowid, not created_at — see bundle_reseed_system_if_owned's own
        // comment on the same ordering choice.
        let latest: Option<(String, String, String)> = tx
            .query_row(
                "SELECT written_by, content_hash, source_detail FROM db_bundle_versions
                 WHERE bundle_id = ?1
                 ORDER BY rowid DESC
                 LIMIT 1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;

        let Some((written_by, content_hash, source_detail)) = latest else {
            return Ok(false);
        };
        let live_hash = super::bundle_versions::content_hash(&live_name, &live_instructions);
        if live_hash != content_hash {
            return Ok(false);
        }
        if written_by != seeder_identity {
            return Ok(false);
        }
        let row_generation = manifest_generation_from_source_detail(&source_detail);
        if row_generation > caller_manifest_version as u64 {
            return Ok(false);
        }

        let rows = tx.execute("DELETE FROM db_bundles WHERE id = ?1 AND is_system = 1", params![id])?;
        if rows > 0 {
            let tombstone_detail = format!(r#"{{"manifest_version":{caller_manifest_version}}}"#);
            bundle_version_insert_tx(&tx, id, "", "", RETIREMENT_TOMBSTONE_SOURCE, &tombstone_detail, seeder_identity, "")?;
        }
        tx.commit()?;
        Ok(rows > 0)
    }

    /// [`Self::bundle_reorder_unobserved`], then tell the Global Memory record's
    /// observer (`GlobalMemoryChange`).
    pub fn bundle_reorder(&self, ordered_ids: &[String]) -> Result<usize, StoreError> {
        let r = self.bundle_reorder_unobserved(ordered_ids);
        if r.is_ok() {
            self.notify_global_memory(super::store::GlobalMemoryChange::Order);
        }
        r
    }

    /// Assign `sort_order` to the given bundle ids in the order supplied
    /// (position 0, 1, 2, …). Drives the Memory → Global ordering,
    /// which in turn controls CLAUDE.md injection order. Ids not present in
    /// the table, OR present but `is_system=1`, are skipped silently — a
    /// system row's position is fixed (always first, see
    /// `bundle_list_global`) and never disturbed by the generic
    /// reorder command. Runs in a single transaction so a partial reorder
    /// never lands. Returns the number of rows updated.
    fn bundle_reorder_unobserved(&self, ordered_ids: &[String]) -> Result<usize, StoreError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let mut updated = 0usize;
        {
            let mut stmt =
                tx.prepare("UPDATE db_bundles SET sort_order = ?1 WHERE id = ?2 AND is_system = 0")?;
            for (idx, id) in ordered_ids.iter().enumerate() {
                updated += stmt.execute(params![idx as i64, id])?;
            }
        }
        tx.commit()?;
        Ok(updated)
    }
}

/// What every bundle write stores in `db_bundles.mcp_servers`, and what every
/// read returns, whatever the caller sent or an older build wrote. A bundle
/// carries no MCP servers (`SPEC_BUNDLE_CONTENTS_MEMORY_NOT_MCP_2026_10_07.md`
/// §3.1), and the column held server configs, credentials included:
/// `m0036_drop_bundle_mcp` clears it once, and this keeps it clear and
/// unreadable from this build on, whichever client writes.
pub(crate) const NO_INLINE_MCP_SERVERS: &str = "[]";

fn map_memory_row(row: &rusqlite::Row) -> rusqlite::Result<Bundle> {
    Ok(Bundle {
        id: row.get(0)?,
        name: row.get(1)?,
        description: row.get(2)?,
        is_blank: row.get::<_, i64>(3)? != 0,
        is_global: row.get::<_, i64>(4)? != 0,
        provider: row.get(5)?,
        model: row.get(6)?,
        instructions: row.get(7)?,
        context_files: row.get(8)?,
        // Column 9 is never read back; see NO_INLINE_MCP_SERVERS.
        mcp_servers: NO_INLINE_MCP_SERVERS.to_string(),
        skills: row.get(10)?,
        sort_order: row.get(11)?,
        created_at: row.get(12)?,
        updated_at: row.get(13)?,
        instructions_by_provider: row.get(14)?,
        is_system: row.get::<_, i64>(15)? != 0,
    })
}

#[cfg(test)]
#[path = "bundles_tests.rs"]
mod tests;
