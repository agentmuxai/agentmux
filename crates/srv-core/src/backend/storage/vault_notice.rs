// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the Vault's notices on unusual use read and keep (docs/specs/SPEC_VAULT_AGENTS_USE_SECRETS_WITHOUT_APPROVAL_RECORDED_2026_12_14.md
//! §4.3): the lines an agent's uses wrote, and the person's "This is fine" for one kind of notice about one agent and entry.
//! It holds no secret: ids, labels, hosts and times.

use rusqlite::params;

use super::error::StoreError;
use super::store::Store;
use super::vault::VALUE_USES;

pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_vault_notice_fine (
        agent    TEXT NOT NULL,
        entry_id TEXT NOT NULL,
        kind     TEXT NOT NULL,
        at       INTEGER NOT NULL,
        PRIMARY KEY (agent, entry_id, kind)
    );
";

/// One use of an entry's value by an agent, as its line says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UseLine {
    pub actor: String,
    pub entry_id: String,
    pub label: String,
    pub at: i64,
    pub host: String,
}

fn marks() -> String {
    vec!["?"; VALUE_USES.len()].join(", ")
}

impl Store {
    /// The agents' uses of entries since `since_ms`, oldest first. A use that was refused is not one.
    pub fn vault_agent_use_lines(&self, since_ms: i64) -> Result<Vec<UseLine>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let sql = format!(
            "SELECT actor, entry_id, entry_label, at, host FROM db_vault_activity WHERE actor_kind = 'agent' AND entry_id != '' AND at >= ? \
             AND outcome NOT LIKE 'refused%' AND action IN ({}) ORDER BY at, seq",
            marks()
        );
        let mut args: Vec<rusqlite::types::Value> = vec![since_ms.into()];
        args.extend(VALUE_USES.iter().map(|a| rusqlite::types::Value::from(a.to_string())));
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| Ok(UseLine { actor: r.get(0)?, entry_id: r.get(1)?, label: r.get(2)?, at: r.get(3)?, host: r.get(4)? }))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The first time each agent used each entry, as `(actor, entry id)` to when, for the pairs whose first use is at or after `since_ms`.
    pub fn vault_first_uses(&self, since_ms: i64) -> Result<Vec<UseLine>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let sql = format!(
            "SELECT actor, entry_id, MAX(entry_label), MIN(at), '' FROM db_vault_activity WHERE actor_kind = 'agent' AND entry_id != '' \
             AND outcome NOT LIKE 'refused%' AND action IN ({}) GROUP BY actor, entry_id HAVING MIN(at) >= ? ORDER BY MIN(at)",
            marks()
        );
        let mut args: Vec<rusqlite::types::Value> = VALUE_USES.iter().map(|a| rusqlite::types::Value::from(a.to_string())).collect();
        args.push(since_ms.into());
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| Ok(UseLine { actor: r.get(0)?, entry_id: r.get(1)?, label: r.get(2)?, at: r.get(3)?, host: r.get(4)? }))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The person's "This is fine" for a kind of notice about `agent` and `entry_id`, as of `at_ms`.
    pub fn vault_notice_fine_set(&self, agent: &str, entry_id: &str, kind: &str, at_ms: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute("INSERT OR REPLACE INTO db_vault_notice_fine (agent, entry_id, kind, at) VALUES (?1, ?2, ?3, ?4)", params![agent, entry_id, kind, at_ms])?;
        Ok(())
    }

    /// Every "This is fine", as `(agent, entry id, kind, at)`.
    pub fn vault_notice_fines(&self) -> Result<Vec<(String, String, String, i64)>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT agent, entry_id, kind, at FROM db_vault_notice_fine")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
