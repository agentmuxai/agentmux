// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Agent-content blobs — per-agent key/value content storage (e.g.
//! the "instructions" panel content).
//!
//! Extracted from `store.rs` in Phase R.4 of the storage
//! modularization plan
//! (`docs/specs/SPEC_STORE_MODULARIZATION_2026_05_27.md`). The
//! method surface is unchanged — `Store::agent_content_*` still
//! lives on `Store` via this `impl` block; callers stay on
//! `storage::store::AgentContent` thanks to the re-export.

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::registry::DefContentBlob;

use super::env_seal;
use super::error::StoreError;
use super::store::Store;

/// A content blob attached to a agent definition (e.g. "instructions").
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentContent {
    pub agent_id: String,
    pub content_type: String,
    pub content: String,
    #[ts(type = "number")]
    pub updated_at: i64,
}

impl AgentContent {
    /// Whether this is the placeholder shown for a sealed environment that could not be read (`env_seal`), not an environment.
    pub fn is_unreadable_env_placeholder(&self) -> bool {
        self.content_type == crate::backend::agent_env::CONTENT_TYPE && env_seal::is_placeholder(&self.content)
    }
}

/// `content` with a sealed environment opened (see `env_seal`): any other blob is returned as it is.
/// An error means the text can't be read here, never that it is empty.
fn opened(mut content: AgentContent) -> Result<AgentContent, StoreError> {
    content.content = env_seal::text_from_storage(&content.agent_id, &content.content_type, std::mem::take(&mut content.content))?;
    Ok(content)
}

/// Every blob of `contents` opened. A sealed environment that can't be opened is returned as the placeholder
/// `env_seal::SEALED_PLACEHOLDER` and logged, so one unreadable blob does not hide the agent's instructions and the rest.
fn opened_all(contents: Vec<AgentContent>) -> Vec<AgentContent> {
    contents
        .into_iter()
        .filter_map(|c| {
            let (agent_id, content_type, updated_at) = (c.agent_id.clone(), c.content_type.clone(), c.updated_at);
            match opened(c) {
                Ok(c) => Some(c),
                Err(e) => {
                    tracing::warn!(agent_id, content_type, error = %e, "content: a sealed blob can't be opened here");
                    // Shown as sealed, not left out: an agent whose environment is missing from the editor would look as if it had none.
                    Some(AgentContent { agent_id, content_type, content: env_seal::SEALED_PLACEHOLDER.to_string(), updated_at })
                }
            }
        })
        .collect()
}

impl Store {
    pub fn agent_content_get(
        &self,
        agent_id: &str,
        content_type: &str,
    ) -> Result<Option<AgentContent>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT agent_id, content_type, content, updated_at
             FROM db_agent_content WHERE agent_id=?1 AND content_type=?2",
        )?;
        let local = {
            let result = stmt.query_row(params![agent_id, content_type], |row| {
                Ok(AgentContent {
                    agent_id: row.get(0)?,
                    content_type: row.get(1)?,
                    content: row.get(2)?,
                    updated_at: row.get(3)?,
                })
            });
            match result {
                Ok(content) => Some(content),
                Err(rusqlite::Error::QueryReturnedNoRows) => None,
                Err(e) => return Err(StoreError::Sqlite(e)),
            }
        };
        drop(stmt);
        drop(conn);
        if let Some(local) = local {
            return opened(local).map(Some);
        }
        // Cross-channel fallback (same gate as agent_content_get_all): only for
        // an agent absent from local SQLite. Launch reads `env` via this single
        // path, so without it a cross-channel agent would launch missing its
        // env vars. (codex P2 on #1385.)
        if self.agent_def_exists_local(agent_id)? {
            return Ok(None);
        }
        if let Some(reg) = self.shared_def_registry() {
            if let Ok(Some(rec)) = reg.get(agent_id) {
                if let Some(c) = rec
                    .data
                    .content
                    .iter()
                    .find(|c| c.content_type == content_type)
                {
                    return opened(AgentContent {
                        agent_id: agent_id.to_string(),
                        content_type: c.content_type.clone(),
                        content: c.content.clone(),
                        updated_at: rec.data.updated_at,
                    })
                    .map(Some);
                }
            }
        }
        Ok(None)
    }

    /// Upsert a content blob for an agent.
    pub fn agent_content_set(&self, content: &AgentContent) -> Result<(), StoreError> {
        let _writing = crate::backend::vault::write_lock();
        // An environment that holds a value is stored sealed with the Vault key when this process holds
        // it (`env_seal`); every other blob is stored as given.
        // Saving the placeholder back is no change, and typing over a sealed environment this process can't open is refused.
        if self.env_write_check(&content.agent_id, &content.content_type, &content.content)? {
            return Ok(());
        }
        let stored = env_seal::cell_for_storage(&content.agent_id, &content.content_type, &content.content);
        // Cross-channel agents have no local `db_agents` row; the FK
        // constraint on `db_agent_content` would reject the INSERT. Route those
        // writes directly to the global registry instead so content (e.g. ui:zoom)
        // persists and is readable via the cross-channel fallback in
        // `agent_content_get`. (#1700 zoom persistence P0.)
        //
        // `db_agent_content`'s FK targets `db_agents`, not
        // `db_agent_definitions`, as of Phase 3c (#3088) — checking the
        // latter here would misclassify any agent that exists ONLY as a
        // `db_agents` row (a template launch) as "not local" and silently
        // reroute its content writes to the global registry instead of the
        // local table the FK actually requires.
        if !self.has_agent_row(&content.agent_id) {
            return self.registry_def_update_content_field(
                &content.agent_id,
                &content.content_type,
                Some(&stored),
            );
        }
        self.agent_content_put_local(content, &stored)?;
        // conn dropped — re-mirror the definition so the global cross-channel
        // record carries the updated content, but only if one already
        // exists (no-op for a seeded template, and — as of the definition
        // flip, reagent P1 on #3092 — no-op for a bare template-launch row
        // too, which must never be mirrored for the first time by a
        // routine content write; see registry_def_refresh_if_mirrored's
        // doc comment). (P0.2b.)
        self.registry_def_refresh_if_mirrored(&content.agent_id);
        Ok(())
    }

    /// Whether this data folder has the agent's row, which its content rows hang from.
    fn has_agent_row(&self, agent_id: &str) -> bool {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM db_agents WHERE id = ?1)",
            params![agent_id],
            |row| row.get::<_, bool>(0),
        )
        .unwrap_or(false)
    }

    /// Writes this data folder's content row, and nothing else.
    fn agent_content_put_local(&self, content: &AgentContent, stored: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO db_agent_content (agent_id, content_type, content, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(agent_id, content_type) DO UPDATE SET content=?3, updated_at=?4",
            params![content.agent_id, content.content_type, stored, content.updated_at],
        )?;
        Ok(())
    }

    /// Saves a blob that may be added to the agent's shared record but never put over it: a default the app gives on its
    /// own. The record gets the one blob, only where it has none of that type, and this data folder's row gets what is
    /// then in force, which is returned. [`Self::agent_content_set`] rewrites the whole record from this data folder's
    /// rows, which can be older than the record (two installs sharing it, or an earlier version run again). The sealed
    /// environment is refused.
    pub fn agent_content_give(&self, content: &AgentContent) -> Result<String, StoreError> {
        if content.content_type == crate::backend::agent_env::CONTENT_TYPE {
            return Err(StoreError::Other("an environment is not given as a default".to_string()));
        }
        let _writing = crate::backend::vault::write_lock();
        let shared = self.shared_def_registry().filter(|reg| reg.exists(&content.agent_id));
        let in_force = match &shared {
            Some(reg) => reg
                .with_record_locked(&content.agent_id, |locked| {
                    let Some(mut rec) = locked.get()? else { return Ok(content.content.clone()) };
                    let kept = rec.data.content.iter().find(|b| b.content_type == content.content_type);
                    if let Some(kept) = kept.map(|b| b.content.trim()).filter(|c| !c.is_empty()) {
                        return Ok(kept.to_string());
                    }
                    rec.data.content.retain(|b| b.content_type != content.content_type);
                    rec.data.content.push(DefContentBlob { content_type: content.content_type.clone(), content: content.content.clone() });
                    locked.upsert(&rec).map(|()| content.content.clone())
                })
                .map_err(|e| StoreError::Other(format!("shared definition of {}: {e}", content.agent_id)))?,
            None => content.content.clone(),
        };
        if self.has_agent_row(&content.agent_id) {
            self.agent_content_put_local(content, &in_force)?;
        } else if shared.is_none() {
            return Err(StoreError::NotFound);
        }
        Ok(in_force)
    }

    /// Get all content blobs for an agent.
    /// LOCAL channel's content blobs only — NO cross-channel fallback. Used
    /// by the def-registry mirror (which always operates on a local agent, so
    /// must never read the global record) and by `agent_content_get_all`.
    pub(super) fn agent_content_get_all_local(
        &self,
        agent_id: &str,
    ) -> Result<Vec<AgentContent>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT agent_id, content_type, content, updated_at
             FROM db_agent_content WHERE agent_id=?1 ORDER BY content_type ASC",
        )?;
        let rows = stmt.query_map(params![agent_id], |row| {
            Ok(AgentContent {
                agent_id: row.get(0)?,
                content_type: row.get(1)?,
                content: row.get(2)?,
                updated_at: row.get(3)?,
            })
        })?;
        let mut contents = Vec::new();
        for row in rows {
            contents.push(row?);
        }
        Ok(contents)
    }

    pub fn agent_content_get_all(
        &self,
        agent_id: &str,
    ) -> Result<Vec<AgentContent>, StoreError> {
        let local = self.agent_content_get_all_local(agent_id)?;
        if !local.is_empty() {
            return Ok(opened_all(local));
        }
        // Local is empty. Fall back to the global record ONLY for a
        // cross-channel agent (one absent from local SQLite). A locally-known
        // agent with genuinely empty content must return empty — otherwise
        // deleting its content would resurrect it from the global record.
        // (reagent P1 on #1385.)
        if self.agent_def_exists_local(agent_id)? {
            return Ok(local);
        }
        if let Some(reg) = self.shared_def_registry() {
            if let Ok(Some(rec)) = reg.get(agent_id) {
                return Ok(opened_all(
                    rec.data
                        .content
                        .iter()
                        .map(|c| AgentContent {
                            agent_id: agent_id.to_string(),
                            content_type: c.content_type.clone(),
                            content: c.content.clone(),
                            updated_at: rec.data.updated_at,
                        })
                        .collect(),
                ));
            }
        }
        Ok(local)
    }

    /// Delete a specific content blob. Returns true if a row was deleted.
    pub fn agent_content_delete(
        &self,
        agent_id: &str,
        content_type: &str,
    ) -> Result<bool, StoreError> {
        // Cross-channel agents: remove the field from the global registry
        // record directly; there is no local SQLite row to delete. (#1700.)
        // Checks `db_agents` — see `agent_content_set`'s comment above.
        let is_local = {
            let conn = self.conn.lock().unwrap();
            conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM db_agents WHERE id = ?1)",
                params![agent_id],
                |row| row.get::<_, bool>(0),
            )
            .unwrap_or(false)
        };
        if !is_local {
            return self
                .registry_def_update_content_field(agent_id, content_type, None)
                .map(|_| true)
                .or_else(|e| {
                    tracing::debug!(
                        agent_id, content_type, error = %e,
                        "[content] cross-channel delete: field absent or registry unavailable"
                    );
                    Ok(false)
                });
        }
        let rows = {
            let conn = self.conn.lock().unwrap();
            conn.execute(
                "DELETE FROM db_agent_content WHERE agent_id=?1 AND content_type=?2",
                params![agent_id, content_type],
            )?
        };
        // conn dropped — re-mirror the definition so the global cross-channel
        // record drops the just-deleted content key too. Symmetric with
        // `agent_content_set`: without this a reset-to-default (e.g. ui:zoom)
        // clears the local row but leaves the stale value in the shared
        // def-registry, which a cross-channel/other-instance reopen would
        // resurrect via the `agent_content_get` registry fallback. Only
        // refreshes an EXISTING mirror — see `agent_content_set`'s call
        // just above for why. (P0.2b.)
        self.registry_def_refresh_if_mirrored(agent_id);
        Ok(rows > 0)
    }
}
