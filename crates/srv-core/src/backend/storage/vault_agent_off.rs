// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The person's switch that stops an agent from using the Vault: for every entry (`entry_id` empty) or for one entry
//! (docs/specs/SPEC_VAULT_AGENTS_USE_SECRETS_WITHOUT_APPROVAL_RECORDED_2026_12_14.md §5.4). A row is the switch being off;
//! no row is on. It holds no secret: the agent's id, the entry's id and when.
//!
//! It also keeps when earlier "Always" answers stopped counting: for an agent, the last time it was turned off (kept after
//! it is turned on again). When the person puts the `person-only` or `master` tag on an entry, or takes it off, the entry's
//! grants and remembered sign-in are removed as the tags are written, however they are written.

use rusqlite::params;

use super::error::StoreError;
use super::store::Store;

pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_vault_agent_off (
        agent    TEXT NOT NULL,
        entry_id TEXT NOT NULL DEFAULT '',
        at       INTEGER NOT NULL,
        PRIMARY KEY (agent, entry_id)
    );
    CREATE TABLE IF NOT EXISTS db_vault_yes_ended (
        agent    TEXT NOT NULL,
        entry_id TEXT NOT NULL DEFAULT '',
        at       INTEGER NOT NULL,
        PRIMARY KEY (agent, entry_id)
    );
    INSERT OR IGNORE INTO db_vault_yes_ended (agent, entry_id, at) SELECT agent, entry_id, at FROM db_vault_agent_off;
    CREATE TRIGGER IF NOT EXISTS trg_vault_kept_ends_yes AFTER UPDATE OF tags ON db_vault_entries
    WHEN EXISTS (SELECT 1 FROM json_each(CASE WHEN json_valid(NEW.tags) THEN NEW.tags ELSE '[]' END) WHERE lower(trim(value)) IN ('person-only', 'master'))
      OR EXISTS (SELECT 1 FROM json_each(CASE WHEN json_valid(OLD.tags) THEN OLD.tags ELSE '[]' END) WHERE lower(trim(value)) IN ('person-only', 'master'))
    BEGIN
        DELETE FROM db_vault_grants WHERE entry_id = NEW.id AND origin NOT LIKE 'setting:%';
        UPDATE db_vault_entries SET tags = (SELECT json_group_array(value) FROM json_each(NEW.tags) WHERE value <> 'approved for this sign-in box')
            WHERE id = NEW.id AND instr(NEW.tags, '\"approved for this sign-in box\"') > 0;
    END;
";

/// What an agent's lines in the Vault's record add up to over a window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentLines {
    /// The actor as the row keeps it (`agent:<id>`).
    pub actor: String,
    pub lines: i64,
    pub last_at: i64,
    pub entries: i64,
}

impl Store {
    /// Turns `agent` off for `entry_id` (empty: for every entry). False when it already was.
    pub fn vault_agent_off_set(&self, agent: &str, entry_id: &str, at_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO db_vault_yes_ended (agent, entry_id, at) VALUES (?1, ?2, ?3) ON CONFLICT (agent, entry_id) DO UPDATE SET at = MAX(at, excluded.at)",
            params![agent, entry_id, at_ms],
        )?;
        Ok(conn.execute("INSERT OR IGNORE INTO db_vault_agent_off (agent, entry_id, at) VALUES (?1, ?2, ?3)", params![agent, entry_id, at_ms])? > 0)
    }

    /// Whether entry `entry_id` has a grant under `key` given after `agent` was last turned off for it (or for every entry).
    pub fn vault_grant_given_since_off(&self, entry_id: &str, key: &str, agent: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM db_vault_grants g WHERE g.entry_id = ?1 AND g.origin = ?2 AND NOT EXISTS \
             (SELECT 1 FROM db_vault_yes_ended e WHERE e.agent = ?3 AND (e.entry_id = '' OR e.entry_id = ?1) AND e.at >= g.granted_at)",
            params![entry_id, key, agent],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }

    /// Turns `agent` back on for `entry_id` (empty: the switch for every entry). False when it was not off there.
    pub fn vault_agent_off_clear(&self, agent: &str, entry_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute("DELETE FROM db_vault_agent_off WHERE agent = ?1 AND entry_id = ?2", params![agent, entry_id])? > 0)
    }

    /// Whether `agent` is off for `entry_id`: off for every entry, or for that one.
    pub fn vault_agent_is_off(&self, agent: &str, entry_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM db_vault_agent_off WHERE agent = ?1 AND (entry_id = '' OR entry_id = ?2)", params![agent, entry_id], |r| r.get(0))?;
        Ok(n > 0)
    }

    /// Every switch that is off, as `(agent, entry id, at)`.
    pub fn vault_agent_off_rows(&self) -> Result<Vec<(String, String, i64)>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT agent, entry_id, at FROM db_vault_agent_off ORDER BY agent, entry_id")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The agents that wrote lines about entries since `since_ms`, with how many, the latest and how many entries: the
    /// list the person switches from. Newest first.
    pub fn vault_agent_lines(&self, since_ms: i64) -> Result<Vec<AgentLines>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT actor, COUNT(*), MAX(at), COUNT(DISTINCT entry_id) FROM db_vault_activity \
             WHERE actor_kind = 'agent' AND at >= ?1 AND entry_id != '' GROUP BY actor ORDER BY MAX(at) DESC",
        )?;
        let rows = stmt.query_map(params![since_ms], |r| Ok(AgentLines { actor: r.get(0)?, lines: r.get(1)?, last_at: r.get(2)?, entries: r.get(3)? }))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
