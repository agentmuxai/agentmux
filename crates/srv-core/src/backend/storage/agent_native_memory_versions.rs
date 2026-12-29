// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Append-only version history for native memory content. See
//! `db_agent_native_memory_versions` in migrations.rs
//! (`SHARED_STORE_SCHEMA_VERSION` v8 / `OBJECT_SCHEMA_VERSION` v24 /
//! `IDENTITY_STORE_SCHEMA_VERSION` v3) and
//! docs/specs/SPEC_MEMORY_VERSION_CONTROL_AND_ARMORY_AUDIT_2026_08_19.md for
//! the full design.
//!
//! Additive to `db_agent_native_memory` (the current-value mirror in
//! `agent_native_memory.rs`) — never read on that module's hot path
//! (`list`/`read_file`), only by the `agent:memory:history`/`diff`/`revert`
//! RPCs. A version row is inserted on every `agent:memory:write_file` call
//! (source-tagged; see the spec's §4.1) and, separately, by
//! `agent:memory:revert` (source `"revert"`, never overwriting or deleting
//! a prior row — a revert is always a new version, git-revert-style).

use rusqlite::params;
use sha2::{Digest, Sha256};

use super::error::StoreError;
use super::store::Store;

/// One version of one memory file's content, including its full body.
#[derive(Debug, Clone, PartialEq)]
pub struct NativeMemoryVersion {
    pub id: String,
    pub agent_id: String,
    pub filename: String,
    pub content: String,
    pub content_hash: String,
    /// The version this one superseded, or `None` for the first version
    /// ever recorded for this `(agent_id, filename)`.
    pub parent_version_id: Option<String>,
    /// `"human"` | `"agent_inferred"` | `"jekt"` | `"external_fs_write"` |
    /// `"revert"` — not a Rust enum: this column is read/written by
    /// forward-compatible callers (new sources can be added without a
    /// schema migration), and validated at the RPC layer instead.
    pub source: String,
    /// JSON blob — jekt marker fields when `source == "jekt"`, detection
    /// method when `source == "external_fs_write"`, `"{}"` otherwise.
    pub source_detail: String,
    pub session_id: String,
    pub created_at: i64,
}

/// A version's metadata without its full content — the list-view shape,
/// mirroring `NativeMemoryMirrorRow`'s own list_meta/read split in
/// `agent_native_memory.rs` (a history view renders many rows at once; a
/// diff/revert call reads exactly one or two full bodies).
#[derive(Debug, Clone, PartialEq)]
pub struct NativeMemoryVersionSummary {
    pub id: String,
    pub content_hash: String,
    pub parent_version_id: Option<String>,
    pub source: String,
    pub source_detail: String,
    pub session_id: String,
    pub created_at: i64,
    /// The version's size and estimated tokens (`agentmux_common::tokens`),
    /// counted from its content, which the summary doesn't carry.
    pub size_bytes: u64,
    pub tokens_est: u64,
}

use agentmux_common::time::now_ms;

/// The `source` labels only srv assigns to a version: a revert, a change found on disk that no AgentMux write made, and
/// a dream's. A caller of a write (an agent's tool, the HTTP route, a window) cannot name one of them for its own write.
pub const SRV_ONLY_SOURCES: [&str; 3] = ["dream", "revert", "external_fs_write"];

/// The `source_detail` key of a version that undid one operation of a dream (or put the text before it back over an edit):
/// the operation's id.
pub const UNDONE_OP: &str = "undone_op";
/// The `source_detail` key of a version written by the revert of a whole dream: the dream's id.
pub const REVERTED_DREAM: &str = "reverted_dream";

/// The `source` a write is recorded under when its caller named `claimed`: the label as given, except that one only srv
/// assigns (`SRV_ONLY_SOURCES`, compared without case or surrounding space) is recorded as `agent_inferred`, the label of
/// a write with no provenance.
pub fn source_for_caller(claimed: &str) -> &str {
    let key = claimed.trim();
    if SRV_ONLY_SOURCES.iter().any(|reserved| key.eq_ignore_ascii_case(reserved)) {
        "agent_inferred"
    } else {
        claimed
    }
}

/// SHA-256 hex digest of a memory file's content — used both to populate
/// `content_hash` on insert and, later, by §4.5 drift detection to compare
/// a live file's current hash against the last recorded version without
/// storing the live content redundantly.
pub fn content_hash(content: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content.as_bytes());
    hex::encode(hasher.finalize())
}

/// The versions of agent `?1` (as `v`) that neither a dream's pass nor the undo of one wrote; `?2` and `?3` are the keys
/// an undo leaves in `source_detail` (`UNDONE_OP`, `REVERTED_DREAM`).
const NOT_A_DREAMS_WRITE: &str = "v.agent_id = ?1 AND v.source != 'dream'
    AND NOT CASE WHEN v.source IN ('revert', 'restore') AND json_valid(v.source_detail)
            THEN json_extract(v.source_detail, '$.' || ?2) IS NOT NULL
              OR json_extract(v.source_detail, '$.' || ?3) IS NOT NULL
            ELSE 0 END";

impl Store {
    /// Record a new version of `(agent_id, filename)`'s content, chained
    /// onto whatever version was previously latest for this file (`None`
    /// for the first write ever recorded). Always inserts, even when
    /// `content` is byte-identical to the previous version — simplicity
    /// over cleverness; dedup-by-hash is a possible future optimization,
    /// not this one.
    ///
    /// reagent P2 (re-review): the read-latest-then-insert sequence is a
    /// single connection-lock acquisition, not two — an earlier revision
    /// released the lock between reading `parent_version_id` and
    /// inserting, so two truly concurrent calls for the same `(agent_id,
    /// filename)` (e.g. two panes of the same agent identity writing at
    /// once) could both read the same latest id and insert sibling
    /// versions instead of a linear chain.
    ///
    /// reagent P2 (second re-review, PR #2674): an in-process `Mutex` only
    /// serializes callers sharing this one `Store`/`Connection` — it does
    /// nothing for two SEPARATE `srv` processes (e.g. two channels/
    /// instances of AgentMux) each holding their own `Connection` to the
    /// same shared-store SQLite file. Those two connections' SELECT-latest
    /// and INSERT could still interleave across processes, producing
    /// sibling versions with the same `parent_version_id`. Wrapping the
    /// read+insert in a `BEGIN IMMEDIATE` transaction closes that gap at
    /// the SQLite level: it acquires the RESERVED lock up front (before
    /// the SELECT runs), so a second connection's own `BEGIN IMMEDIATE`
    /// blocks (up to `busy_timeout`, already configured at open) until
    /// this one commits — true cross-process mutual exclusion, unlike a
    /// plain deferred transaction (whose lock isn't acquired until the
    /// first write, after the read has already happened).
    pub fn agent_native_memory_version_insert(
        &self,
        agent_id: &str,
        filename: &str,
        content: &str,
        source: &str,
        source_detail: &str,
        session_id: &str,
    ) -> Result<NativeMemoryVersion, StoreError> {
        let id = uuid::Uuid::new_v4().to_string();
        let hash = content_hash(content);
        let created_at = now_ms();

        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let parent_version_id: Option<String> = {
            let mut stmt = tx.prepare(
                "SELECT id FROM db_agent_native_memory_versions
                 WHERE agent_id = ?1 AND filename = ?2
                 ORDER BY created_at DESC, rowid DESC
                 LIMIT 1",
            )?;
            match stmt.query_row(params![agent_id, filename], |row| row.get::<_, String>(0)) {
                Ok(id) => Some(id),
                Err(rusqlite::Error::QueryReturnedNoRows) => None,
                Err(e) => return Err(e.into()),
            }
        };
        tx.execute(
            "INSERT INTO db_agent_native_memory_versions
                 (id, agent_id, filename, content, content_hash, parent_version_id, source, source_detail, session_id, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                id,
                agent_id,
                filename,
                content,
                hash,
                parent_version_id,
                source,
                source_detail,
                session_id,
                created_at,
            ],
        )?;
        tx.commit()?;

        Ok(NativeMemoryVersion {
            id,
            agent_id: agent_id.to_string(),
            filename: filename.to_string(),
            content: content.to_string(),
            content_hash: hash,
            parent_version_id,
            source: source.to_string(),
            source_detail: source_detail.to_string(),
            session_id: session_id.to_string(),
            created_at,
        })
    }

    /// Atomic compare-and-insert: within a SINGLE connection-lock
    /// acquisition, reads the latest version's hash for `(agent_id,
    /// filename)` and inserts a new version only if `content`'s hash
    /// differs (or no version exists yet). Returns `Ok(None)` when nothing
    /// was inserted (content unchanged).
    ///
    /// Exists specifically for `memory/native_drift.rs`'s two concurrent
    /// detectors (fast fs-watch path, slow reconciliation sweep) — reagent
    /// P2 on PR #2675: a separate `agent_native_memory_version_latest`
    /// call followed by a separate `agent_native_memory_version_insert`
    /// call (each independently acquiring and releasing the connection
    /// lock) is NOT atomic as a *compound* operation, even though each
    /// individual call is serialized — two concurrent callers can both
    /// observe the same stale "latest" between their own read and write,
    /// producing duplicate version rows for one actual out-of-band change.
    /// A caller that doesn't need this compare-and-swap guarantee (e.g. an
    /// explicit RPC write, where every call is expected to record a new
    /// version regardless — see `agent_native_memory_version_insert`'s own
    /// doc) should keep using the plain method above instead.
    ///
    /// Same cross-connection hardening as `agent_native_memory_version_
    /// insert` above (reagent P2 on PR #2674, applied here proactively for
    /// the identical read-then-insert shape): the read+insert runs inside
    /// a single `BEGIN IMMEDIATE` transaction, not just a single connection
    /// lock, so two separate `srv` processes/channels racing this same
    /// compare-and-insert can't both observe the same stale "latest" either.
    pub fn agent_native_memory_version_insert_if_changed(
        &self,
        agent_id: &str,
        filename: &str,
        content: &str,
        source: &str,
        source_detail: &str,
        session_id: &str,
    ) -> Result<Option<NativeMemoryVersion>, StoreError> {
        let hash = content_hash(content);
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;

        let latest: Option<(String, String)> = {
            let mut stmt = tx.prepare(
                "SELECT id, content_hash FROM db_agent_native_memory_versions
                 WHERE agent_id = ?1 AND filename = ?2
                 ORDER BY created_at DESC, rowid DESC
                 LIMIT 1",
            )?;
            match stmt.query_row(params![agent_id, filename], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            }) {
                Ok(v) => Some(v),
                Err(rusqlite::Error::QueryReturnedNoRows) => None,
                Err(e) => return Err(e.into()),
            }
        };

        if let Some((_, latest_hash)) = &latest {
            if *latest_hash == hash {
                return Ok(None);
            }
        }

        let id = uuid::Uuid::new_v4().to_string();
        let parent_version_id = latest.map(|(id, _)| id);
        let created_at = now_ms();
        tx.execute(
            "INSERT INTO db_agent_native_memory_versions
                 (id, agent_id, filename, content, content_hash, parent_version_id, source, source_detail, session_id, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                id,
                agent_id,
                filename,
                content,
                hash,
                parent_version_id,
                source,
                source_detail,
                session_id,
                created_at,
            ],
        )?;
        tx.commit()?;

        Ok(Some(NativeMemoryVersion {
            id,
            agent_id: agent_id.to_string(),
            filename: filename.to_string(),
            content: content.to_string(),
            content_hash: hash,
            parent_version_id,
            source: source.to_string(),
            source_detail: source_detail.to_string(),
            session_id: session_id.to_string(),
            created_at,
        }))
    }

    /// List every version of `(agent_id, filename)`, newest first — no
    /// content (list-view; see [`NativeMemoryVersionSummary`]'s own doc).
    pub fn agent_native_memory_version_list(
        &self,
        agent_id: &str,
        filename: &str,
    ) -> Result<Vec<NativeMemoryVersionSummary>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, content_hash, parent_version_id, source, source_detail, session_id, created_at, content
             FROM db_agent_native_memory_versions
             WHERE agent_id = ?1 AND filename = ?2
             ORDER BY created_at DESC, rowid DESC",
        )?;
        let rows = stmt
            .query_map(params![agent_id, filename], |row| {
                Ok(NativeMemoryVersionSummary {
                    id: row.get(0)?,
                    content_hash: row.get(1)?,
                    parent_version_id: row.get(2)?,
                    source: row.get(3)?,
                    source_detail: row.get(4)?,
                    session_id: row.get(5)?,
                    created_at: row.get(6)?,
                    size_bytes: row.get_ref(7)?.as_str().map_or(0, |c| c.len() as u64),
                    tokens_est: row.get_ref(7)?.as_str().map_or(0, agentmux_common::tokens::estimate_tokens),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// The time of the newest version of any of `agent_id`'s files that was written neither by a dream's pass nor by the undo
    /// of one, `None` when there is none: when the memory last changed, as the Dreams schedule asks it, so a pass is not
    /// queued over its own output. An undo is told by its `source_detail` (`UNDONE_OP`, `REVERTED_DREAM`), not by its
    /// `source`: a person who puts an earlier version of a note back writes a `revert` too, and that is a change.
    pub fn agent_native_memory_last_change_ms(&self, agent_id: &str) -> Result<Option<i64>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let at: Option<i64> = conn.query_row(
            &format!("SELECT MAX(v.created_at) FROM db_agent_native_memory_versions v WHERE {NOT_A_DREAMS_WRITE}"),
            params![agent_id, UNDONE_OP, REVERTED_DREAM],
            |row| row.get(0),
        )?;
        Ok(at)
    }

    /// The versions of `agent_id`'s files written after `since_ms` by something other than a dream, each as the text it
    /// replaced (empty when there was none, or it is no longer kept) and the text it wrote. A write of the text already
    /// there is recorded as a version but is no change.
    pub fn agent_native_memory_changes_since(&self, agent_id: &str, since_ms: i64) -> Result<Vec<(String, String)>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT COALESCE(p.content, ''), v.content FROM db_agent_native_memory_versions v
             LEFT JOIN db_agent_native_memory_versions p ON p.id = v.parent_version_id
             WHERE {NOT_A_DREAMS_WRITE} AND v.created_at > ?4 AND (p.id IS NULL OR p.content_hash != v.content_hash)"
        ))?;
        let rows = stmt
            .query_map(params![agent_id, UNDONE_OP, REVERTED_DREAM, since_ms], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// The most recently recorded version of `(agent_id, filename)`, or
    /// `None` if no version has ever been recorded. Used both to derive a
    /// new write's `parent_version_id` and (§4.5 drift detection, not yet
    /// built) to compare a live file's current hash against the last known
    /// version.
    pub fn agent_native_memory_version_latest(
        &self,
        agent_id: &str,
        filename: &str,
    ) -> Result<Option<NativeMemoryVersion>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, content, content_hash, parent_version_id, source, source_detail, session_id, created_at
             FROM db_agent_native_memory_versions
             WHERE agent_id = ?1 AND filename = ?2
             ORDER BY created_at DESC, rowid DESC
             LIMIT 1",
        )?;
        let agent_id_owned = agent_id.to_string();
        let filename_owned = filename.to_string();
        match stmt.query_row(params![agent_id, filename], |row| {
            Ok(NativeMemoryVersion {
                id: row.get(0)?,
                agent_id: agent_id_owned.clone(),
                filename: filename_owned.clone(),
                content: row.get(1)?,
                content_hash: row.get(2)?,
                parent_version_id: row.get(3)?,
                source: row.get(4)?,
                source_detail: row.get(5)?,
                session_id: row.get(6)?,
                created_at: row.get(7)?,
            })
        }) {
            Ok(v) => Ok(Some(v)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Every version of every file of `agent_id`, with content, oldest
    /// first — the one-time import into the agent's memory record
    /// (SPEC_MEMORY_FOLLOWS_THE_AGENT_2026_09_24.md §2.1.1).
    pub fn agent_native_memory_versions_for_agent(&self, agent_id: &str) -> Result<Vec<NativeMemoryVersion>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, filename, content, content_hash, parent_version_id, source, source_detail, session_id, created_at
             FROM db_agent_native_memory_versions
             WHERE agent_id = ?1
             ORDER BY created_at ASC, rowid ASC",
        )?;
        let rows = stmt
            .query_map(params![agent_id], |row| {
                Ok(NativeMemoryVersion {
                    id: row.get(0)?,
                    agent_id: agent_id.to_string(),
                    filename: row.get(1)?,
                    content: row.get(2)?,
                    content_hash: row.get(3)?,
                    parent_version_id: row.get(4)?,
                    source: row.get(5)?,
                    source_detail: row.get(6)?,
                    session_id: row.get(7)?,
                    created_at: row.get(8)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Every distinct `(agent_id, filename)` pair with at least one recorded
    /// version — the retention sweep's (`memory/native_retention.rs`) work
    /// list, so it doesn't need its own separate source of "which files
    /// have history" (the version table itself is authoritative for that).
    pub fn agent_native_memory_version_list_distinct_files(&self) -> Result<Vec<(String, String)>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT DISTINCT agent_id, filename FROM db_agent_native_memory_versions")?;
        let rows = stmt
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Prune old versions of `(agent_id, filename)` per the hybrid
    /// age + min-count-floor retention policy
    /// (`memory/native_retention.rs`, spec §7.1): a version is deleted only
    /// if it is BOTH older than `max_age_ms` AND ranked beyond the
    /// `min_keep` most-recent versions for this file — so a rarely-touched
    /// file never loses its entire history purely because every version
    /// happens to be old, and a hyperactive file never grows unbounded
    /// purely because every version happens to be recent. Returns the
    /// number of rows deleted.
    /// Repair the mislabeled rollout backfill — see
    /// `migrations::m0024_native_memory_backfill_from_fs` for the full
    /// story. In short: `m0023` was supposed to tag every pre-existing
    /// memory file `agent_inferred`, but it iterated the
    /// `db_agent_native_memory` MIRROR, which is populated lazily and is
    /// empty on a typical install — so it backfilled nothing, and the
    /// drift sweep (which reads the real filesystem) claimed those same
    /// files milliseconds later as `external_fs_write`, i.e. "detected
    /// outside AgentMux — provenance unknown". Innocent files, alarming
    /// label.
    ///
    /// The predicate is deliberately narrow, because relabeling a
    /// provenance claim is not something to do speculatively. All four
    /// must hold:
    ///
    /// - `source = 'external_fs_write'` and `detected_via =
    ///   'reconciliation_sweep'` — the slow path, which is the only one
    ///   that can observe a file it has never seen before at startup;
    /// - `parent_version_id IS NULL` — a FIRST-EVER version for that
    ///   `(agent_id, filename)`, i.e. genuine first sight rather than an
    ///   observed change to something already tracked;
    /// - `created_at` inside a short window starting at `m0023`'s own
    ///   `applied_at` — the load-bearing clause, since a memory file
    ///   created out-of-band next week is also first-sight-via-sweep and
    ///   that one is a real external write whose label must stand.
    ///
    /// ## The limit of the window, stated plainly
    ///
    /// Inside the window this cannot tell the rollout burst from a
    /// genuinely new out-of-band file, and will relabel both (ReAgent P2
    /// on PR #3055 — an earlier revision of this comment claimed an
    /// absolute guarantee it does not deliver). Nothing in the row or the
    /// file distinguishes them: mtime is no help either, since a burst
    /// row's file may have been legitimately edited since.
    ///
    /// What makes the trade acceptable is the shape of the two errors, not
    /// their likelihood alone. Getting it wrong costs one just-created file
    /// a benign "Agent" label instead of "detected outside AgentMux", on an
    /// install where the user is watching a fresh upgrade. Not acting costs
    /// every pre-existing memory file on every affected install a permanent
    /// security-flavored warning it did not earn — which is the bug this
    /// repairs. The window is kept as small as the evidence allows so the
    /// ambiguous region stays tiny.
    ///
    /// `source_detail` keeps the original `detected_via` and records that
    /// the row was relabeled, so the audit trail says what happened rather
    /// than quietly presenting the new claim as if it were the original
    /// observation.
    ///
    /// Returns the number of rows relabeled. A no-op (returns 0) when
    /// `m0023` never ran — nothing to repair on a fresh install.
    pub fn agent_native_memory_version_relabel_rollout_first_sight(
        &self,
    ) -> Result<usize, StoreError> {
        // The sweep's `tokio::time::interval` fires immediately on its
        // first tick, so the burst lands milliseconds after migrations
        // finish — 61ms on the install this was diagnosed from. A minute is
        // three orders of magnitude of slack for a loaded machine's first
        // sweep, while keeping the ambiguous region (see above) short.
        const ROLLOUT_WINDOW_MS: i64 = 60 * 1000;
        let conn = self.conn.lock().unwrap();
        // strftime() parses m0023's ISO-8601 `applied_at` (offset included)
        // to epoch seconds; the version table stores epoch millis.
        let updated = conn.execute(
            "UPDATE db_agent_native_memory_versions
                SET source = 'agent_inferred',
                    source_detail = json_object(
                        'relabeled_from', 'external_fs_write',
                        'detected_via', json_extract(source_detail, '$.detected_via'),
                        'reason', 'rollout_first_sight'
                    )
              WHERE source = 'external_fs_write'
                AND json_extract(source_detail, '$.detected_via') = 'reconciliation_sweep'
                AND parent_version_id IS NULL
                AND created_at >= (
                    SELECT strftime('%s', applied_at) * 1000 FROM db_migrations
                     WHERE id = '0023_native_memory_versions_backfill')
                AND created_at <= (
                    SELECT strftime('%s', applied_at) * 1000 + ?1 FROM db_migrations
                     WHERE id = '0023_native_memory_versions_backfill')",
            params![ROLLOUT_WINDOW_MS],
        )?;
        Ok(updated)
    }

    pub fn agent_native_memory_version_prune(
        &self,
        agent_id: &str,
        filename: &str,
        min_keep: u32,
        max_age_ms: i64,
    ) -> Result<usize, StoreError> {
        let cutoff = now_ms() - max_age_ms;
        let conn = self.conn.lock().unwrap();
        let deleted = conn.execute(
            "DELETE FROM db_agent_native_memory_versions
             WHERE id IN (
                 SELECT id FROM (
                     SELECT id, created_at,
                            ROW_NUMBER() OVER (ORDER BY created_at DESC, rowid DESC) AS rn
                     FROM db_agent_native_memory_versions
                     WHERE agent_id = ?1 AND filename = ?2
                 )
                 WHERE rn > ?3 AND created_at < ?4
             )",
            params![agent_id, filename, min_keep, cutoff],
        )?;
        Ok(deleted)
    }

    /// Read one version's full content by id — for diff/revert, which need
    /// exactly one or two full bodies, not a whole file's history.
    pub fn agent_native_memory_version_get(
        &self,
        version_id: &str,
    ) -> Result<Option<NativeMemoryVersion>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, agent_id, filename, content, content_hash, parent_version_id, source, source_detail, session_id, created_at
             FROM db_agent_native_memory_versions
             WHERE id = ?1",
        )?;
        match stmt.query_row(params![version_id], |row| {
            Ok(NativeMemoryVersion {
                id: row.get(0)?,
                agent_id: row.get(1)?,
                filename: row.get(2)?,
                content: row.get(3)?,
                content_hash: row.get(4)?,
                parent_version_id: row.get(5)?,
                source: row.get(6)?,
                source_detail: row.get(7)?,
                session_id: row.get(8)?,
                created_at: row.get(9)?,
            })
        }) {
            Ok(v) => Ok(Some(v)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_only_srv_assigns_is_not_recorded_for_a_caller() {
        for claimed in ["dream", "Dream", " DREAM ", "revert", "REVERT", "external_fs_write", "External_FS_Write	"] {
            assert_eq!(source_for_caller(claimed), "agent_inferred", "{claimed:?}");
        }
        for claimed in ["human", "jekt", "agent_inferred", "dreamy", "revert_x", "", "a person"] {
            assert_eq!(source_for_caller(claimed), claimed, "{claimed:?}");
        }
    }

    fn shared_store() -> Store {
        Store::open_shared(std::path::Path::new(":memory:")).unwrap()
    }

    #[test]
    fn the_last_change_is_the_newest_version_not_written_by_a_pass() {
        let store = shared_store();
        assert_eq!(store.agent_native_memory_last_change_ms("a1").unwrap(), None, "no memory, no change");
        store.agent_native_memory_version_insert("a1", "one.md", "x", "dream", "{}", "").unwrap();
        assert_eq!(store.agent_native_memory_last_change_ms("a1").unwrap(), None, "a pass's own write is no change");
        let v = store.agent_native_memory_version_insert("a1", "two.md", "y", "agent_inferred", "{}", "").unwrap();
        store.agent_native_memory_version_insert("a1", "one.md", "z", "dream", "{}", "").unwrap();
        store.agent_native_memory_version_insert("a2", "one.md", "w", "agent_inferred", "{}", "").unwrap();
        assert_eq!(store.agent_native_memory_last_change_ms("a1").unwrap(), Some(v.created_at), "another agent's write is not this one's");
    }

    #[test]
    fn the_undo_of_a_pass_is_no_change_and_a_persons_own_revert_is() {
        let store = shared_store();
        for (source, detail) in [
            ("revert", serde_json::json!({ UNDONE_OP: "o1", "dream_id": "d1" }).to_string()),
            ("restore", serde_json::json!({ UNDONE_OP: "o1", "dream_id": "d1" }).to_string()),
            ("revert", serde_json::json!({ REVERTED_DREAM: "d1" }).to_string()),
        ] {
            store.agent_native_memory_version_insert("a1", "one.md", &detail, source, &detail, "").unwrap();
            assert_eq!(store.agent_native_memory_last_change_ms("a1").unwrap(), None, "{source} {detail}");
        }
        for (agent, source, detail) in [
            ("p1", "revert", r#"{"reverted_to":"v1"}"#),
            ("p2", "restore", "{}"),
            ("p3", "revert", "not json"),
            ("p4", "agent_inferred", r#"{"undone_op":"o1"}"#),
        ] {
            let v = store.agent_native_memory_version_insert(agent, "one.md", "x", source, detail, "").unwrap();
            assert_eq!(store.agent_native_memory_last_change_ms(agent).unwrap(), Some(v.created_at), "{source} {detail}");
        }
    }

    /// Record that `m0023` ran at `applied_at` (ISO-8601). The relabel
    /// window is anchored to this row, so it is what makes a version
    /// "part of the rollout burst" or not.
    fn record_m0023(store: &Store, applied_at: &str) {
        store
            .conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO db_migrations (id, applied_at, duration_ms, scope)
                 VALUES ('0023_native_memory_versions_backfill', ?1, 0, 'global')",
                params![applied_at],
            )
            .unwrap();
    }

    /// An ISO-8601 stamp for "now", so versions inserted by a test land
    /// inside the rollout window.
    fn now_iso() -> String {
        let secs = agentmux_common::time::now_secs_u64();
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.query_row(
            "SELECT strftime('%Y-%m-%dT%H:%M:%S+00:00', ?1, 'unixepoch')",
            params![secs as i64],
            |r| r.get::<_, String>(0),
        )
        .unwrap()
    }

    /// The sweep's own row shape for a file it has never seen before.
    fn sweep_first_sight(store: &Store, agent: &str, file: &str) {
        store
            .agent_native_memory_version_insert(
                agent, file, "pre-existing content", "external_fs_write",
                r#"{"detected_via":"reconciliation_sweep"}"#, "",
            )
            .unwrap();
    }

    #[test]
    fn the_version_list_counts_each_version_s_content() {
        let store = shared_store();
        sweep_first_sight(&store, "agent-1", "MEMORY.md");
        let listed = &store.agent_native_memory_version_list("agent-1", "MEMORY.md").unwrap()[0];
        let full = store.agent_native_memory_version_get(&listed.id).unwrap().unwrap();
        assert_eq!(listed.size_bytes, full.content.len() as u64);
        assert_eq!(listed.tokens_est, agentmux_common::tokens::estimate_tokens(&full.content));
    }

    #[test]
    fn relabels_the_rollout_first_sight_burst() {
        // The real-world case: m0023 backfilled nothing (empty mirror), and
        // the sweep claimed the pre-existing files milliseconds later.
        let store = shared_store();
        record_m0023(&store, &now_iso());
        sweep_first_sight(&store, "agent-1", "MEMORY.md");

        assert_eq!(store.agent_native_memory_version_relabel_rollout_first_sight().unwrap(), 1);

        let v = &store.agent_native_memory_version_list("agent-1", "MEMORY.md").unwrap()[0];
        assert_eq!(v.source, "agent_inferred");
        // The audit trail must still say what actually happened.
        assert!(v.source_detail.contains("relabeled_from"), "{}", v.source_detail);
        assert!(v.source_detail.contains("reconciliation_sweep"), "{}", v.source_detail);
    }

    #[test]
    fn leaves_a_genuine_external_write_outside_the_window_alone() {
        // A memory file created out-of-band after the upgrade is also
        // first-sight-via-sweep. Once it is outside the window that one is a
        // real external write and its label must stand — the single most
        // important thing this repair must not get wrong.
        let store = shared_store();
        record_m0023(&store, "2020-01-01T00:00:00+00:00");
        sweep_first_sight(&store, "agent-1", "MEMORY.md");

        assert_eq!(store.agent_native_memory_version_relabel_rollout_first_sight().unwrap(), 0);
        assert_eq!(
            store.agent_native_memory_version_list("agent-1", "MEMORY.md").unwrap()[0].source,
            "external_fs_write"
        );
    }

    #[test]
    fn relabels_a_genuinely_new_file_inside_the_window_too() {
        // Pins a KNOWN, accepted limitation rather than a desired property
        // (ReAgent P2 on PR #3055): inside the window the burst and a
        // genuinely new out-of-band file are indistinguishable, so this one
        // is relabeled too. Documented in the method's own doc comment; the
        // mitigation is that the window is small, not that the case cannot
        // happen. Here so nobody reads the guarantee as absolute, and so
        // narrowing it later is a deliberate change with a failing test
        // rather than a silent one.
        let store = shared_store();
        record_m0023(&store, &now_iso());
        sweep_first_sight(&store, "agent-1", "BRAND-NEW.md");

        assert_eq!(store.agent_native_memory_version_relabel_rollout_first_sight().unwrap(), 1);
    }

    #[test]
    fn leaves_an_observed_change_to_a_tracked_file_alone() {
        // Not first sight: the file was already versioned, so the sweep
        // observed a real out-of-band CHANGE. parent_version_id is set, and
        // the row must keep its label.
        let store = shared_store();
        record_m0023(&store, &now_iso());
        store
            .agent_native_memory_version_insert("agent-1", "MEMORY.md", "v1", "human", "{}", "")
            .unwrap();
        sweep_first_sight(&store, "agent-1", "MEMORY.md");

        assert_eq!(store.agent_native_memory_version_relabel_rollout_first_sight().unwrap(), 0);
    }

    #[test]
    fn leaves_fs_watch_detections_alone() {
        // Only the slow sweep can observe a never-before-seen file at
        // startup; a live fs-watch event means something wrote while we
        // were watching.
        let store = shared_store();
        record_m0023(&store, &now_iso());
        store
            .agent_native_memory_version_insert(
                "agent-1", "MEMORY.md", "c", "external_fs_write",
                r#"{"detected_via":"fs_watch"}"#, "",
            )
            .unwrap();

        assert_eq!(store.agent_native_memory_version_relabel_rollout_first_sight().unwrap(), 0);
    }

    #[test]
    fn is_a_no_op_when_m0023_never_ran() {
        // Fresh install: db_migrations exists but has no m0023 row, so the
        // window subquery is NULL and nothing matches. Must not error.
        let store = shared_store();
        sweep_first_sight(&store, "agent-1", "MEMORY.md");
        assert_eq!(store.agent_native_memory_version_relabel_rollout_first_sight().unwrap(), 0);
    }

    #[test]
    fn is_idempotent() {
        let store = shared_store();
        record_m0023(&store, &now_iso());
        sweep_first_sight(&store, "agent-1", "MEMORY.md");
        assert_eq!(store.agent_native_memory_version_relabel_rollout_first_sight().unwrap(), 1);
        // Second run finds nothing: the rows it would match are no longer
        // external_fs_write.
        assert_eq!(store.agent_native_memory_version_relabel_rollout_first_sight().unwrap(), 0);
    }

    #[test]
    fn first_write_has_no_parent() {
        let store = shared_store();
        let v = store
            .agent_native_memory_version_insert("agent-1", "MEMORY.md", "v1", "human", "{}", "sess-1")
            .unwrap();
        assert_eq!(v.parent_version_id, None);
        assert_eq!(v.content, "v1");
        assert_eq!(v.content_hash, content_hash("v1"));
    }

    #[test]
    fn second_write_chains_onto_the_first() {
        let store = shared_store();
        let v1 = store
            .agent_native_memory_version_insert("agent-1", "MEMORY.md", "v1", "human", "{}", "")
            .unwrap();
        let v2 = store
            .agent_native_memory_version_insert("agent-1", "MEMORY.md", "v2", "agent_inferred", "{}", "")
            .unwrap();
        assert_eq!(v2.parent_version_id, Some(v1.id));
    }

    #[test]
    fn a_no_op_write_still_records_a_new_version() {
        // Simplicity over cleverness (spec §4.1's own test-plan note): two
        // writes with byte-identical content still produce two version rows,
        // chained onto each other — no dedup-by-hash in v1.
        let store = shared_store();
        let v1 = store
            .agent_native_memory_version_insert("agent-1", "MEMORY.md", "same", "human", "{}", "")
            .unwrap();
        let v2 = store
            .agent_native_memory_version_insert("agent-1", "MEMORY.md", "same", "human", "{}", "")
            .unwrap();
        assert_ne!(v1.id, v2.id);
        assert_eq!(v2.parent_version_id, Some(v1.id));
        assert_eq!(v1.content_hash, v2.content_hash);
    }

    #[test]
    fn a_write_of_the_text_already_there_is_no_change_since_a_time() {
        let store = shared_store();
        for text in ["same", "same", "other", "other"] {
            store.agent_native_memory_version_insert("agent-1", "MEMORY.md", text, "human", "{}", "").unwrap();
        }
        let mut changes = store.agent_native_memory_changes_since("agent-1", 0).unwrap();
        changes.sort();
        let change = |old: &str, new: &str| (old.to_string(), new.to_string());
        assert_eq!(changes, [change("", "same"), change("same", "other")]);
    }

    // Regression for reagent P2 on PR #2674 (second re-review): an
    // in-process Mutex only serializes callers sharing one Store/Connection
    // — it does nothing for two SEPARATE connections to the same
    // shared-store sqlite file (the real-world case: two srv processes,
    // e.g. two AgentMux channels/instances, both writing the same agent's
    // same memory file at close to the same moment). Opens the SAME
    // on-disk file via two independent `Store` instances (simulating two
    // processes) and fires one truly-concurrent insert from each — without
    // the `BEGIN IMMEDIATE` fix, both connections' SELECT-latest could read
    // the same pre-existing "latest" and each insert a version with that
    // same parent, instead of one correctly chaining onto the other.
    //
    // Run several rounds rather than one shot — a race that depends on
    // exact timing is more convincing (and less likely to pass by luck on
    // a fast machine) when it holds up repeatedly, not just once.
    #[test]
    fn concurrent_inserts_from_two_separate_connections_form_a_linear_chain() {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        let path = tmp.path().to_path_buf();
        let store_a = std::sync::Arc::new(Store::open_shared(&path).unwrap());
        let store_b = std::sync::Arc::new(Store::open_shared(&path).unwrap());

        for round in 0..8 {
            let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
            let (ba, bb) = (barrier.clone(), barrier.clone());
            let (sa, sb) = (store_a.clone(), store_b.clone());
            let filename = format!("MEMORY-{round}.md");
            let (fa, fb) = (filename.clone(), filename.clone());

            let ha = std::thread::spawn(move || {
                ba.wait();
                sa.agent_native_memory_version_insert("agent-1", &fa, "A", "human", "{}", "").unwrap()
            });
            let hb = std::thread::spawn(move || {
                bb.wait();
                sb.agent_native_memory_version_insert("agent-1", &fb, "B", "human", "{}", "").unwrap()
            });
            let va = ha.join().unwrap();
            let vb = hb.join().unwrap();

            // Exactly one must chain onto the other — never both `None`
            // parents (both saw an empty table) and never two unrelated
            // versions with no parent/child relationship between them.
            let a_onto_b = va.parent_version_id == Some(vb.id.clone());
            let b_onto_a = vb.parent_version_id == Some(va.id.clone());
            assert!(
                a_onto_b != b_onto_a,
                "round {round}: exactly one of A/B must chain onto the other — A.parent={:?} B.parent={:?}",
                va.parent_version_id, vb.parent_version_id,
            );
        }
    }

    #[test]
    fn list_returns_newest_first() {
        let store = shared_store();
        store
            .agent_native_memory_version_insert("agent-1", "MEMORY.md", "v1", "human", "{}", "")
            .unwrap();
        store
            .agent_native_memory_version_insert("agent-1", "MEMORY.md", "v2", "human", "{}", "")
            .unwrap();
        let list = store.agent_native_memory_version_list("agent-1", "MEMORY.md").unwrap();
        assert_eq!(list.len(), 2);
        // Newest (v2, no children) first.
        assert!(list[0].content_hash == content_hash("v2"));
        assert!(list[1].content_hash == content_hash("v1"));
    }

    #[test]
    fn list_scopes_to_the_requested_agent_and_filename_only() {
        let store = shared_store();
        store
            .agent_native_memory_version_insert("agent-1", "a.md", "x", "human", "{}", "")
            .unwrap();
        store
            .agent_native_memory_version_insert("agent-1", "b.md", "y", "human", "{}", "")
            .unwrap();
        store
            .agent_native_memory_version_insert("agent-2", "a.md", "z", "human", "{}", "")
            .unwrap();

        let list = store.agent_native_memory_version_list("agent-1", "a.md").unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].content_hash, content_hash("x"));
    }

    #[test]
    fn list_omits_content_by_design() {
        let store = shared_store();
        store
            .agent_native_memory_version_insert("agent-1", "MEMORY.md", "some content", "human", "{}", "")
            .unwrap();
        // NativeMemoryVersionSummary has no `content` field at all — this
        // test documents that as intentional (compile-time enforced), not
        // just a runtime assertion. If this ever fails to compile because a
        // future refactor added a content field, that regressed the
        // list-view/full-body split agent_native_memory.rs's own docs
        // established as the pattern to follow.
        let list = store.agent_native_memory_version_list("agent-1", "MEMORY.md").unwrap();
        assert_eq!(list.len(), 1);
    }

    #[test]
    fn latest_returns_none_when_no_version_exists() {
        let store = shared_store();
        assert_eq!(
            store.agent_native_memory_version_latest("agent-1", "MEMORY.md").unwrap(),
            None
        );
    }

    #[test]
    fn get_reads_a_specific_version_by_id_with_full_content() {
        let store = shared_store();
        let v1 = store
            .agent_native_memory_version_insert("agent-1", "MEMORY.md", "v1", "human", "{}", "")
            .unwrap();
        store
            .agent_native_memory_version_insert("agent-1", "MEMORY.md", "v2", "human", "{}", "")
            .unwrap();

        // get() must return v1's content even though it's no longer latest.
        let got = store.agent_native_memory_version_get(&v1.id).unwrap();
        assert_eq!(got, Some(v1));
    }

    #[test]
    fn get_returns_none_for_an_unknown_id() {
        let store = shared_store();
        assert_eq!(store.agent_native_memory_version_get("nope").unwrap(), None);
    }

    #[test]
    fn source_and_source_detail_round_trip_exactly() {
        let store = shared_store();
        let detail = r#"{"FROM":"github-consumer","TIER":"sensitive","TRUST":"network-claimed"}"#;
        let v = store
            .agent_native_memory_version_insert("agent-1", "MEMORY.md", "content", "jekt", detail, "sess-42")
            .unwrap();
        assert_eq!(v.source, "jekt");
        assert_eq!(v.source_detail, detail);
        assert_eq!(v.session_id, "sess-42");

        let list = store.agent_native_memory_version_list("agent-1", "MEMORY.md").unwrap();
        assert_eq!(list[0].source, "jekt");
        assert_eq!(list[0].source_detail, detail);
    }

    #[test]
    fn insert_if_changed_inserts_on_first_observation() {
        let store = shared_store();
        let v = store
            .agent_native_memory_version_insert_if_changed("agent-1", "MEMORY.md", "content", "external_fs_write", "{}", "")
            .unwrap();
        assert!(v.is_some());
    }

    #[test]
    fn insert_if_changed_is_a_no_op_for_identical_content() {
        let store = shared_store();
        store
            .agent_native_memory_version_insert("agent-1", "MEMORY.md", "same", "human", "{}", "")
            .unwrap();
        let result = store
            .agent_native_memory_version_insert_if_changed("agent-1", "MEMORY.md", "same", "external_fs_write", "{}", "")
            .unwrap();
        assert_eq!(result, None);
        assert_eq!(store.agent_native_memory_version_list("agent-1", "MEMORY.md").unwrap().len(), 1);
    }

    #[test]
    fn insert_if_changed_inserts_for_different_content() {
        let store = shared_store();
        let v1 = store
            .agent_native_memory_version_insert("agent-1", "MEMORY.md", "v1", "human", "{}", "")
            .unwrap();
        let v2 = store
            .agent_native_memory_version_insert_if_changed("agent-1", "MEMORY.md", "v2", "external_fs_write", "{}", "")
            .unwrap()
            .expect("different content must insert");
        assert_eq!(v2.parent_version_id, Some(v1.id));
    }

    #[test]
    fn insert_if_changed_only_the_first_of_two_racing_identical_calls_inserts() {
        // Regression for reagent P2 on PR #2675: the fast path and slow path
        // can both observe the same drift concurrently. Simulating that
        // race directly (rather than with real concurrency, which SQLite's
        // single-writer-lock would serialize anyway) — the point of this
        // test is the *logical* compare-and-swap: two sequential calls with
        // the SAME new content must produce exactly one version, not two.
        let store = shared_store();
        let first = store
            .agent_native_memory_version_insert_if_changed("agent-1", "MEMORY.md", "drifted content", "external_fs_write", "{}", "")
            .unwrap();
        let second = store
            .agent_native_memory_version_insert_if_changed("agent-1", "MEMORY.md", "drifted content", "external_fs_write", "{}", "")
            .unwrap();
        assert!(first.is_some());
        assert_eq!(second, None, "a second call observing the same already-recorded content must be a no-op");
        assert_eq!(store.agent_native_memory_version_list("agent-1", "MEMORY.md").unwrap().len(), 1);
    }

    const DAY_MS: i64 = 24 * 60 * 60 * 1000;

    /// Test-only helper: backdate a version's `created_at` directly (the
    /// public insert API always stamps `now_ms()` — retention policy can
    /// only be exercised against real elapsed time otherwise, which would
    /// make these tests either slow or flaky).
    fn backdate(store: &Store, version_id: &str, days_ago: i64) {
        let conn = store.conn.lock().unwrap();
        conn.execute(
            "UPDATE db_agent_native_memory_versions SET created_at = ?1 WHERE id = ?2",
            params![now_ms() - days_ago * DAY_MS, version_id],
        )
        .unwrap();
    }

    #[test]
    fn prune_leaves_a_file_with_fewer_versions_than_the_floor_untouched() {
        let store = shared_store();
        for i in 0..5 {
            let v = store
                .agent_native_memory_version_insert("agent-1", "MEMORY.md", &format!("v{i}"), "human", "{}", "")
                .unwrap();
            backdate(&store, &v.id, 1000); // ancient, but under the count floor
        }
        let deleted = store.agent_native_memory_version_prune("agent-1", "MEMORY.md", 50, 90 * DAY_MS).unwrap();
        assert_eq!(deleted, 0);
        assert_eq!(store.agent_native_memory_version_list("agent-1", "MEMORY.md").unwrap().len(), 5);
    }

    #[test]
    fn prune_keeps_the_min_keep_newest_versions_even_when_all_are_old() {
        let store = shared_store();
        for i in 0..8 {
            let v = store
                .agent_native_memory_version_insert("agent-1", "MEMORY.md", &format!("v{i}"), "human", "{}", "")
                .unwrap();
            backdate(&store, &v.id, 1000);
        }
        let deleted = store.agent_native_memory_version_prune("agent-1", "MEMORY.md", 3, 90 * DAY_MS).unwrap();
        assert_eq!(deleted, 5, "floor of 3 must survive out of 8, even though every version is ancient");
        let remaining = store.agent_native_memory_version_list("agent-1", "MEMORY.md").unwrap();
        assert_eq!(remaining.len(), 3);
        // The 3 survivors must be the newest 3 (v5, v6, v7 — insertion order).
        assert_eq!(remaining[0].content_hash, content_hash("v7"));
        assert_eq!(remaining[1].content_hash, content_hash("v6"));
        assert_eq!(remaining[2].content_hash, content_hash("v5"));
    }

    #[test]
    fn prune_leaves_a_version_beyond_the_floor_alone_if_it_is_still_young() {
        let store = shared_store();
        // 5 versions, all inserted "now" (age 0) — none old enough to prune,
        // even with a floor of 1 that would otherwise expose 4 of them.
        for i in 0..5 {
            store
                .agent_native_memory_version_insert("agent-1", "MEMORY.md", &format!("v{i}"), "human", "{}", "")
                .unwrap();
        }
        let deleted = store.agent_native_memory_version_prune("agent-1", "MEMORY.md", 1, 90 * DAY_MS).unwrap();
        assert_eq!(deleted, 0, "young versions must survive regardless of the count floor");
        assert_eq!(store.agent_native_memory_version_list("agent-1", "MEMORY.md").unwrap().len(), 5);
    }

    #[test]
    fn prune_deletes_only_versions_both_beyond_the_floor_and_past_the_age_cutoff() {
        let store = shared_store();
        // 5 old versions (beyond a floor of 2, past the age cutoff) + 2 kept
        // by the floor (also old, but protected by min_keep) — mixing both
        // guards in one file to prove they combine with AND, not OR.
        let mut ids = Vec::new();
        for i in 0..7 {
            let v = store
                .agent_native_memory_version_insert("agent-1", "MEMORY.md", &format!("v{i}"), "human", "{}", "")
                .unwrap();
            backdate(&store, &v.id, 100); // past a 90-day cutoff
            ids.push(v.id);
        }
        let deleted = store.agent_native_memory_version_prune("agent-1", "MEMORY.md", 2, 90 * DAY_MS).unwrap();
        assert_eq!(deleted, 5);
        assert_eq!(store.agent_native_memory_version_list("agent-1", "MEMORY.md").unwrap().len(), 2);
    }

    #[test]
    fn prune_scopes_to_the_requested_agent_and_filename_only() {
        let store = shared_store();
        let v_a = store
            .agent_native_memory_version_insert("agent-1", "MEMORY.md", "a", "human", "{}", "")
            .unwrap();
        backdate(&store, &v_a.id, 200);
        let v_b = store
            .agent_native_memory_version_insert("agent-2", "MEMORY.md", "b", "human", "{}", "")
            .unwrap();
        backdate(&store, &v_b.id, 200);

        let deleted = store.agent_native_memory_version_prune("agent-1", "MEMORY.md", 0, 90 * DAY_MS).unwrap();
        assert_eq!(deleted, 1);
        assert!(store.agent_native_memory_version_list("agent-1", "MEMORY.md").unwrap().is_empty());
        assert_eq!(store.agent_native_memory_version_list("agent-2", "MEMORY.md").unwrap().len(), 1, "a different agent's version must be untouched");
    }

    #[test]
    fn list_distinct_files_returns_each_agent_filename_pair_once() {
        let store = shared_store();
        store.agent_native_memory_version_insert("agent-1", "a.md", "v1", "human", "{}", "").unwrap();
        store.agent_native_memory_version_insert("agent-1", "a.md", "v2", "human", "{}", "").unwrap();
        store.agent_native_memory_version_insert("agent-1", "b.md", "v1", "human", "{}", "").unwrap();
        store.agent_native_memory_version_insert("agent-2", "a.md", "v1", "human", "{}", "").unwrap();

        let mut files = store.agent_native_memory_version_list_distinct_files().unwrap();
        files.sort();
        assert_eq!(
            files,
            vec![
                ("agent-1".to_string(), "a.md".to_string()),
                ("agent-1".to_string(), "b.md".to_string()),
                ("agent-2".to_string(), "a.md".to_string()),
            ]
        );
    }

    #[test]
    fn list_distinct_files_is_empty_when_no_versions_exist() {
        let store = shared_store();
        assert!(store.agent_native_memory_version_list_distinct_files().unwrap().is_empty());
    }
}
