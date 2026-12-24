// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent's environment (`env` content: `KEY=VALUE` lines, see `backend::agent_env`) is sealed at
//! rest with the Vault key whenever it holds a value, so a key typed into My Agents does not sit in
//! `objects.db`, in its WAL, or in the shared definition record as readable text.
//!
//! **Where it lives.** The sealed text is kept in the same `content` cell, as
//! `agentmux-sealed-env:1:<hex>`: that is what lets the copy of the definition kept in the shared
//! registry (read by every channel) carry the sealed form too, with no second column to keep in step.
//! The hex is [`seal::seal`]'s ChaCha20-Poly1305 output, a random nonce and an AAD of
//! `agent-env:<agent id>`, so a sealed environment moved to another agent's row does not open.
//!
//! **Reads unseal, writes seal.** [`Store::agent_content_get`] and [`Store::agent_content_get_all`]
//! return the plain text and [`Store::agent_content_set`] seals it, so the editor, `Agents env_get`
//! and `env_set`, a launch and a template copy see no difference. The Vault key is read from the
//! copy this process already holds ([`seal::cached`]), never from the OS: a launch or an edit must
//! not wait on a keychain. A write made before the key is held stays plain, and the boot pass
//! ([`Store::seal_agent_envs`]) seals it.
//!
//! **Boot pass.** Seals every environment still holding a value, opens each back and compares it
//! before the plain text is replaced (a row it cannot seal stays exactly as it was), refreshes the
//! shared definition record of each so the registry file holds the sealed form too, then rewrites
//! the database with `secure_delete` on (`VACUUM`, and a truncating WAL checkpoint) so the old text
//! does not survive in a free page or a WAL frame. A marker row records that the rewrite finished;
//! one that could not run is retried at the next start.
//!
//! **What stays readable.** An environment with only comments, blank lines, empty values and
//! `vault:<id>` references holds nothing to protect and stays plain; so does a row the boot pass
//! could not seal (no key). A line a person comments out that looks like a secret counts as a value.

use rusqlite::params;

use super::error::StoreError;
use super::seal_boot::{
    boot_key, clear_compacted_in, compaction_marker_in, mark_compacted_in, rewrite_database, secure_delete, set_secure_delete, ENV_MARKER_TABLE,
};
use super::store::Store;

use crate::backend::agent_env::{self, Line};
use crate::backend::vault::seal::{self, Parts};

use std::collections::BTreeMap;

/// The start of a sealed environment in the `content` cell.
pub(super) const ENVELOPE_PREFIX: &str = "agentmux-sealed-env:1:";

/// What [`seal::seal`] binds an environment to: its agent. A sealed environment moved to another
/// agent's row does not open.
fn env_aad(agent_id: &str) -> String {
    format!("agent-env:{agent_id}")
}

/// Whether `content` is a sealed environment.
pub(super) fn is_sealed(content: &str) -> bool {
    content.starts_with(ENVELOPE_PREFIX)
}

/// Whether `text` holds something to protect: a `NAME=value` with a value that is not a Vault
/// reference, or a comment or skipped line that looks like a secret.
fn holds_value(text: &str) -> bool {
    text.lines().any(|raw| match agent_env::classify(raw) {
        Line::Blank => false,
        Line::Pair { value, .. } => {
            let value = value.trim();
            !value.is_empty() && agent_env::vault_ref(value).is_none()
        }
        Line::Comment | Line::Ignored => agent_env::looks_like_secret(raw),
    })
}

/// Whether a stored `env` cell is plain text the boot pass should seal.
fn needs_seal(content: &str) -> bool {
    !is_sealed(content) && holds_value(content)
}

fn text_parts(text: &str) -> Parts {
    Parts(BTreeMap::from([("env".to_string(), text.to_string())]))
}

/// `text` sealed for `agent_id` and written as a cell, after opening it back and comparing: a
/// sealing fault must never cost an agent its environment.
fn seal_text(key: &seal::Key, agent_id: &str, text: &str) -> Result<String, String> {
    let sealed = seal::seal(key, &env_aad(agent_id), &text_parts(text))?;
    let cell = format!("{ENVELOPE_PREFIX}{}", hex::encode(&sealed));
    match open_cell(key, agent_id, &cell) {
        Ok(back) if back == text => Ok(cell),
        _ => Err("the sealed environment did not open back to what was sealed".to_string()),
    }
}

/// The text a sealed `cell` holds for `agent_id`.
fn open_cell(key: &seal::Key, agent_id: &str, cell: &str) -> Result<String, String> {
    let hexed = cell.strip_prefix(ENVELOPE_PREFIX).ok_or_else(|| "not a sealed environment".to_string())?;
    let bytes = hex::decode(hexed).map_err(|_| format!("the sealed environment of {agent_id} is damaged"))?;
    let parts = seal::open(key, &env_aad(agent_id), &bytes)?;
    parts.get("env").map(str::to_string).ok_or_else(|| format!("the sealed environment of {agent_id} holds no text"))
}

/// Opens one stored environment cell with `key` (a restore's verification): a plain cell passes
/// (`Ok(false)`), a sealed one is checked and opens (`Ok(true)`).
pub(crate) fn probe_cell(key: &seal::Key, agent_id: &str, cell: &str) -> Result<bool, String> {
    if !is_sealed(cell) {
        return Ok(false);
    }
    open_cell(key, agent_id, cell)?;
    Ok(true)
}

/// Opens every sealed agent environment in `conn` with `key`.
pub(crate) fn probe_sealed(conn: &rusqlite::Connection, key: &seal::Key) -> Result<super::seal_probe::SealedProbe, StoreError> {
    let mut probe = super::seal_probe::SealedProbe::default();
    if !super::seal_probe::table_exists(conn, "db_agent_content")? {
        return Ok(probe);
    }
    let mut stmt = conn.prepare("SELECT agent_id, content FROM db_agent_content WHERE content_type = ?1")?;
    let rows = stmt.query_map(params![agent_env::CONTENT_TYPE], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (agent_id, content) = row?;
        match probe_cell(key, &agent_id, &content) {
            Ok(true) => probe.note_checked(1),
            Ok(false) => {}
            Err(_) => {
                probe.note_checked(1);
                probe.note_failure(format!("the environment of {agent_id:?}"));
            }
        }
    }
    Ok(probe)
}

/// What My Agents is shown in place of a sealed environment the Vault key can't open here, so the agent does not
/// appear to have none. Saving it unchanged keeps the sealed environment as it is ([`Store::env_write_check`]).
pub(super) const SEALED_PLACEHOLDER: &str =
    "# This environment is sealed with the Vault key, which is not available to AgentMux right now, so it can't be shown.\n# Saving this text unchanged keeps it as it is.\n";

/// Whether `content` is [`SEALED_PLACEHOLDER`], as the editor gives it back.
pub(super) fn is_placeholder(content: &str) -> bool {
    content.trim() == SEALED_PLACEHOLDER.trim()
}

/// Whether the environments are sealed and the rewrite that scrubs the file of their old text has not finished. The
/// token pass, which runs after the environment pass, does that rewrite for both (one `VACUUM` per start).
pub(super) fn rewrite_pending(conn: &rusqlite::Connection) -> Result<bool, StoreError> {
    Ok(sealed_cells(conn)? > 0 && compaction_marker_in(conn, ENV_MARKER_TABLE)? == 0)
}

/// How many sealed cells there are in this store: agent environments, and panes holding a sealed environment value.
fn sealed_cells(conn: &rusqlite::Connection) -> Result<i64, StoreError> {
    Ok(conn.query_row(
        "SELECT (SELECT COUNT(*) FROM db_agent_content WHERE content_type = ?1 AND instr(content, ?2) = 1)
              + (SELECT COUNT(*) FROM db_block WHERE instr(CAST(data AS TEXT), ?3) > 0)",
        params![agent_env::CONTENT_TYPE, ENVELOPE_PREFIX, super::block_env_seal::PREFIX],
        |r| r.get(0),
    )?)
}

/// What to store for `content` of `content_type`: the sealed cell when this is an environment with
/// a value and the Vault key is already held, else `content` as it is (the boot pass seals it).
pub(super) fn cell_for_storage(agent_id: &str, content_type: &str, content: &str) -> String {
    if content_type != agent_env::CONTENT_TYPE || !needs_seal(content) {
        return content.to_string();
    }
    let Some(key) = seal::cached() else {
        return content.to_string();
    };
    match seal_text(&key, agent_id, content) {
        Ok(cell) => cell,
        Err(e) => {
            tracing::warn!(agent_id, error = %e, "identity: an agent environment could not be sealed; it stays plain until the next start");
            content.to_string()
        }
    }
}

/// The text a stored `content` cell stands for: unchanged unless it is a sealed environment, which
/// is opened with the key this process holds. An error means the text can't be read here, never
/// that it is empty.
pub(super) fn text_from_storage(agent_id: &str, content_type: &str, stored: String) -> Result<String, StoreError> {
    if content_type != agent_env::CONTENT_TYPE || !is_sealed(&stored) {
        return Ok(stored);
    }
    let Some(key) = seal::cached() else {
        tracing::warn!(agent_id, "identity: an agent environment is sealed with the Vault key, which is not available here; it is not read");
        return Err(StoreError::Other(format!("the environment of {agent_id} is sealed with the Vault key, which is not available")));
    };
    open_cell(&key, agent_id, &stored).map_err(StoreError::Other)
}

impl Store {
    /// Seals every agent environment still held as readable text with the Vault key. Called once per
    /// boot on the channel's object store, after the shared definition registry is attached and
    /// before anything reads an environment. Returns how many it sealed: 0 when there was nothing to
    /// do or the key is unavailable, which leaves every row as it was. See the module doc.
    pub fn seal_agent_envs(&self, vault: &Store) -> Result<usize, StoreError> {
        let _writing = crate::backend::vault::write_lock();
        let rows = self.env_cells()?;
        // Panes' environment values count with the agent environments: one key, one pass.
        let plaintext = rows.iter().filter(|(_, c)| needs_seal(c)).count() as i64 + self.block_env_counts().0;
        // Sealed environments in the shared definition registry count too: another channel may have sealed an
        // agent this channel has no row for, and reading it needs the key loaded now.
        let sealed = self.sealed_env_count();
        let key = boot_key(vault, plaintext, sealed, "agent environments");
        self.seal_agent_envs_with_key(key.as_ref())
    }

    /// Every agent's `env` cell, as stored.
    fn env_cells(&self) -> Result<Vec<(String, String)>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT agent_id, content FROM db_agent_content WHERE content_type = ?1")?;
        let rows = stmt.query_map(params![agent_env::CONTENT_TYPE], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// How many sealed environments there are: in this channel's rows and in the shared definition registry.
    pub(super) fn sealed_env_count(&self) -> i64 {
        let local = self.env_cells().map(|rows| rows.iter().filter(|(_, c)| is_sealed(c)).count()).unwrap_or(0);
        let shared = match self.shared_def_registry().map(|r| r.list_active()) {
            Some(Ok(records)) => records
                .iter()
                .filter(|r| r.data.content.iter().any(|c| c.content_type == agent_env::CONTENT_TYPE && is_sealed(&c.content)))
                .count(),
            _ => 0,
        };
        (local + shared) as i64 + self.block_env_counts().1
    }

    /// The `env` cell stored for `agent_id`: its local row, or for a cross-channel agent (no local row) the one in its shared
    /// definition record.
    fn stored_env_cell(&self, agent_id: &str) -> Result<Option<String>, StoreError> {
        let local: Option<String> = {
            let conn = self.conn.lock().unwrap();
            match conn.query_row(
                "SELECT content FROM db_agent_content WHERE agent_id = ?1 AND content_type = ?2",
                params![agent_id, agent_env::CONTENT_TYPE],
                |r| r.get(0),
            ) {
                Ok(cell) => Some(cell),
                Err(rusqlite::Error::QueryReturnedNoRows) => None,
                Err(e) => return Err(e.into()),
            }
        };
        if local.is_some() || self.agent_def_exists_local(agent_id)? {
            return Ok(local);
        }
        Ok(self
            .shared_def_registry()
            .and_then(|registry| registry.get(agent_id).ok().flatten())
            .and_then(|record| record.data.content.into_iter().find(|c| c.content_type == agent_env::CONTENT_TYPE))
            .map(|blob| blob.content))
    }

    /// The check before `agent_content_set` writes `content` (`Ok(true)`: skip the write). `agent_id` has a sealed environment
    /// this process can't open when the stored cell, local or in the shared record, is sealed and does not open. Then:
    /// [`SEALED_PLACEHOLDER`], which the editor gives back for it, is no change (`Ok(true)`), and any other text is refused, so
    /// nothing is overwritten. Where there is no such environment the placeholder is not an environment (a copy to a new agent
    /// carries it): it is refused too, so a copy fails instead of leaving the new agent with none.
    pub(super) fn env_write_check(&self, agent_id: &str, content_type: &str, content: &str) -> Result<bool, StoreError> {
        if content_type != agent_env::CONTENT_TYPE {
            return Ok(false);
        }
        let unopenable = match self.stored_env_cell(agent_id)? {
            Some(cell) if is_sealed(&cell) => text_from_storage(agent_id, content_type, cell).is_err(),
            _ => false,
        };
        match (is_placeholder(content), unopenable) {
            (true, true) => Ok(true),
            (true, false) => Err(StoreError::Other(format!(
                "that is the placeholder shown for a sealed environment that could not be read, not an environment of {agent_id}: nothing was saved"
            ))),
            (false, true) => Err(StoreError::Other(format!(
                "the environment of {agent_id} is sealed with the Vault key, which is not available here, so it can't be replaced: nothing was changed"
            ))),
            (false, false) => Ok(false),
        }
    }

    /// [`Self::seal_agent_envs`] with the key in hand (or none), so a test can check the no-key path
    /// without the keychain. The rewrite runs when this pass sealed a row, and again on a later start
    /// that finds the marker unset: a VACUUM that couldn't run is retried instead of forgotten.
    fn seal_agent_envs_with_key(&self, key: Option<&seal::Key>) -> Result<usize, StoreError> {
        let pending: Vec<(String, String)> = self.env_cells()?.into_iter().filter(|(_, c)| needs_seal(c)).collect();
        let block_plain = self.block_env_counts().0;
        let mut blocks_sealed = 0;
        let mut sealed_ids: Vec<String> = Vec::new();
        {
            let conn = self.conn.lock().unwrap();
            // secure_delete is a persistent setting, so it is put back the way it was.
            let prior = secure_delete(&conn)?;
            let mut changed_setting = false;
            if key.is_some() && (!pending.is_empty() || block_plain > 0) {
                set_secure_delete(&conn, 1)?;
                changed_setting = prior != 1;
            }
            if let (true, Some(key)) = (block_plain > 0, key) {
                blocks_sealed = Self::seal_stored_block_envs(&conn, key);
            }
            if let (false, Some(key)) = (pending.is_empty(), key) {
                for (agent_id, text) in &pending {
                    let cell = match seal_text(key, agent_id, text) {
                        Ok(cell) => cell,
                        Err(e) => {
                            tracing::warn!(agent_id, error = %e, "identity: an agent environment could not be sealed; it stays as it was");
                            continue;
                        }
                    };
                    // The text is part of the WHERE, so a row edited since this pass read it is never
                    // replaced by a sealed copy of the older text.
                    match conn.execute(
                        "UPDATE db_agent_content SET content = ?3 WHERE agent_id = ?1 AND content_type = ?4 AND content = ?2",
                        params![agent_id, text, cell, agent_env::CONTENT_TYPE],
                    ) {
                        Ok(n) if n > 0 => sealed_ids.push(agent_id.clone()),
                        Ok(_) => {}
                        Err(e) => tracing::warn!(agent_id, error = %e, "identity: an agent environment could not be stored sealed; it stays as it was"),
                    }
                }
            }
            let sealed_total = sealed_cells(&conn)?;
            let sealed_now = !sealed_ids.is_empty() || blocks_sealed > 0;
            let marker = compaction_marker_in(&conn, ENV_MARKER_TABLE)?;
            if sealed_now {
                // A pass that sealed rows describes a file the earlier marker does not: clear it first,
                // so a rewrite that does not run is retried at the next start.
                if let Err(e) = clear_compacted_in(&conn, ENV_MARKER_TABLE) {
                    tracing::warn!(error = %e, "identity: the environment seal marker could not be cleared; a failed rewrite may not be retried");
                }
            }
            // While agent tokens exist, their pass (which runs next) rewrites the file for both, so a start that sealed both
            // rewrites it once; it stamps this marker too. With no tokens, this pass rewrites it itself.
            let tokens_follow: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM db_agent_tokens)", [], |r| r.get(0)).unwrap_or(false);
            if (sealed_now || (marker == 0 && sealed_total > 0)) && !tokens_follow {
                if prior != 1 {
                    changed_setting = true;
                }
                if let Err(e) = set_secure_delete(&conn, 1).and_then(|()| rewrite_database(&conn)) {
                    tracing::warn!(error = %e, "identity: the agent environments are sealed, but the database could not be rewritten; the next start retries");
                } else if let Err(e) = mark_compacted_in(&conn, ENV_MARKER_TABLE) {
                    tracing::warn!(error = %e, "identity: the database was rewritten but could not be marked; the next start rewrites it again");
                }
            }
            if changed_setting {
                if let Err(e) = set_secure_delete(&conn, prior) {
                    tracing::warn!(error = %e, "identity: the database's secure_delete setting could not be put back");
                }
            }
        }
        // The shared definition record carries the same cell: rewrite any that still holds readable text, so the
        // registry file holds the sealed form too. Checked at every start, not only for the rows sealed now: a
        // refresh that failed, or a record another build wrote, is put right at the next start.
        if !sealed_ids.is_empty() {
            tracing::info!(agent_ids = ?sealed_ids, "identity: these agents' environments are now sealed with the Vault key");
        }
        let refreshed = self.refresh_shared_records();
        if refreshed > 0 {
            tracing::info!(refreshed, "identity: shared definition records rewritten with the sealed environment");
        }
        Ok(sealed_ids.len() + blocks_sealed)
    }

    /// Rewrites the shared definition record of every agent whose local environment is sealed but whose record still
    /// holds it as readable text. Returns how many it rewrote; a rewrite that fails is logged by the mirror and tried again
    /// at the next start.
    fn refresh_shared_records(&self) -> usize {
        let Some(registry) = self.shared_def_registry() else {
            return 0;
        };
        let Ok(cells) = self.env_cells() else {
            return 0;
        };
        let mut refreshed = 0;
        for (agent_id, cell) in cells {
            if !is_sealed(&cell) {
                continue;
            }
            let stale = match registry.get(&agent_id) {
                Ok(Some(record)) => record.data.content.iter().any(|c| c.content_type == agent_env::CONTENT_TYPE && needs_seal(&c.content)),
                _ => false,
            };
            if stale {
                self.registry_def_refresh_if_mirrored(&agent_id);
                refreshed += 1;
            }
        }
        refreshed
    }
}

#[cfg(test)]
#[path = "env_seal_tests.rs"]
mod tests;
