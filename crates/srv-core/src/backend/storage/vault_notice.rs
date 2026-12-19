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
        host     TEXT NOT NULL DEFAULT '',
        at       INTEGER NOT NULL,
        PRIMARY KEY (agent, entry_id, kind, host)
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

    /// The distinct hosts that used each entry before `since_ms`, for establishing a bounded
    /// baseline when the recent notice window is read.
    pub fn vault_agent_use_hosts_before(&self, since_ms: i64) -> Result<Vec<(String, String)>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let sql = format!(
            "SELECT DISTINCT entry_id, host FROM db_vault_activity WHERE actor_kind = 'agent' AND entry_id != '' \
             AND host != '' AND at < ? AND outcome NOT LIKE 'refused%' AND action IN ({}) ORDER BY entry_id, host",
            marks()
        );
        let mut args: Vec<rusqlite::types::Value> = vec![since_ms.into()];
        args.extend(VALUE_USES.iter().map(|a| rusqlite::types::Value::from(a.to_string())));
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| Ok((r.get(0)?, r.get(1)?)))?;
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
    pub fn vault_notice_fine_set(&self, agent: &str, entry_id: &str, kind: &str, host: &str, at_ms: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute("INSERT OR REPLACE INTO db_vault_notice_fine (agent, entry_id, kind, host, at) VALUES (?1, ?2, ?3, ?4, ?5)", params![agent, entry_id, kind, host, at_ms])?;
        Ok(())
    }

    /// Every "This is fine", as `(agent, entry id, kind, host, at)`.
    pub fn vault_notice_fines(&self) -> Result<Vec<(String, String, String, String, i64)>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT agent, entry_id, kind, host, at FROM db_vault_notice_fine")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

/// Rebuild the fine table once for stores created before host-specific dismissals existed.
pub(super) fn migrate_notice_fines(conn: &rusqlite::Connection) -> Result<(), StoreError> {
    let has_host = conn
        .prepare("PRAGMA table_info(db_vault_notice_fine)")?
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<Result<Vec<_>, _>>()?
        .iter()
        .any(|name| name == "host");
    if has_host {
        return Ok(());
    }
    conn.execute_batch(
        "ALTER TABLE db_vault_notice_fine RENAME TO db_vault_notice_fine_old;
         CREATE TABLE db_vault_notice_fine (
             agent    TEXT NOT NULL,
             entry_id TEXT NOT NULL,
             kind     TEXT NOT NULL,
             host     TEXT NOT NULL DEFAULT '',
             at       INTEGER NOT NULL,
             PRIMARY KEY (agent, entry_id, kind, host)
         );
         INSERT INTO db_vault_notice_fine (agent, entry_id, kind, host, at)
             SELECT agent, entry_id, kind, '', at FROM db_vault_notice_fine_old
             WHERE kind != 'host';
         DROP TABLE db_vault_notice_fine_old;",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::migrate_notice_fines;

    fn fines(conn: &rusqlite::Connection) -> Vec<(String, String, String, String, i64)> {
        let mut stmt = conn
            .prepare("SELECT agent, entry_id, kind, host, at FROM db_vault_notice_fine ORDER BY agent, entry_id, kind, host")
            .unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn migrate_notice_fines_preserves_legacy_fines_and_is_idempotent() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE db_vault_notice_fine (
                 agent    TEXT NOT NULL,
                 entry_id TEXT NOT NULL,
                 kind     TEXT NOT NULL,
                 at       INTEGER NOT NULL,
                 PRIMARY KEY (agent, entry_id, kind)
             );
             INSERT INTO db_vault_notice_fine (agent, entry_id, kind, at) VALUES
                 ('agent-a', 'entry-a', 'first', 10),
                 ('agent-a', 'entry-a', 'burst', 20),
                 ('agent-a', 'entry-a', 'host', 30);",
        )
        .unwrap();

        migrate_notice_fines(&conn).unwrap();
        assert_eq!(
            fines(&conn),
            vec![
                ("agent-a".into(), "entry-a".into(), "burst".into(), "".into(), 20),
                ("agent-a".into(), "entry-a".into(), "first".into(), "".into(), 10),
            ]
        );

        let after_first = fines(&conn);
        migrate_notice_fines(&conn).unwrap();
        assert_eq!(fines(&conn), after_first);
    }
}
