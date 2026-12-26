// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The agents' requests for a new Vault entry that wait for the person, and the answers their agents haven't heard yet
//! (`backend::vault::requests`, which holds the rules). They are kept beside the Vault's entries, in the store every version
//! of AgentMux on this computer opens, so a restart or an upgrade loses none and finds none twice. A row holds what the
//! person is shown, as the entries and their history do: plain details, never a value.
//!
//! A row is here for as long as somebody still has to act on it. It goes once its agent knows how it ended.

use rusqlite::{params, Row};

use super::error::StoreError;
use super::store::Store;

/// Created on every open, with no schema version bump: an older AgentMux doesn't know the table and leaves it alone.
pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_vault_requests (
        id           TEXT PRIMARY KEY,
        channel      TEXT NOT NULL,
        uid          TEXT NOT NULL,
        agent        TEXT NOT NULL,
        kind         TEXT NOT NULL,
        label        TEXT NOT NULL,
        why          TEXT NOT NULL,
        requested_ms INTEGER NOT NULL,
        vault_id     TEXT NOT NULL DEFAULT '',
        fields       TEXT NOT NULL DEFAULT '{}',
        state        TEXT NOT NULL DEFAULT 'open',
        entry_id     TEXT NOT NULL DEFAULT '',
        ended_ms     INTEGER NOT NULL DEFAULT 0
    );
";

/// The state of a request nobody has answered.
pub const OPEN: &str = "open";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultRequestRow {
    pub id: String,
    /// The AgentMux channel it was asked in: the store is shared, and a request is shown only where its agent runs.
    pub channel: String,
    /// The asking agent's permanent id.
    pub uid: String,
    /// Its name when it asked, as the person is shown it.
    pub agent: String,
    pub kind: String,
    pub label: String,
    pub why: String,
    pub requested_ms: i64,
    pub vault_id: String,
    /// The plain details, a JSON object.
    pub fields: String,
    /// [`OPEN`], or how it ended while its agent hasn't been told.
    pub state: String,
    /// The entry the person made for it.
    pub entry_id: String,
    pub ended_ms: i64,
}

const COLUMNS: &str = "id, channel, uid, agent, kind, label, why, requested_ms, vault_id, fields, state, entry_id, ended_ms";

fn row_of(r: &Row<'_>) -> rusqlite::Result<VaultRequestRow> {
    Ok(VaultRequestRow {
        id: r.get(0)?,
        channel: r.get(1)?,
        uid: r.get(2)?,
        agent: r.get(3)?,
        kind: r.get(4)?,
        label: r.get(5)?,
        why: r.get(6)?,
        requested_ms: r.get(7)?,
        vault_id: r.get(8)?,
        fields: r.get(9)?,
        state: r.get(10)?,
        entry_id: r.get(11)?,
        ended_ms: r.get(12)?,
    })
}

impl Store {
    pub fn vault_request_add(&self, r: &VaultRequestRow) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            &format!("INSERT INTO db_vault_requests ({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)"),
            params![r.id, r.channel, r.uid, r.agent, r.kind, r.label, r.why, r.requested_ms, r.vault_id, r.fields, r.state, r.entry_id, r.ended_ms],
        )?;
        Ok(())
    }

    /// The requests asked in `channel`, open or with an answer its agent hasn't heard, oldest first.
    pub fn vault_requests(&self, channel: &str) -> Result<Vec<VaultRequestRow>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!("SELECT {COLUMNS} FROM db_vault_requests WHERE channel = ?1 ORDER BY requested_ms, id"))?;
        let rows = stmt.query_map(params![channel], row_of)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The request `id` ended as `state`, and its agent has to be told. False when it wasn't open any more: it ends once.
    pub fn vault_request_end(&self, id: &str, state: &str, entry_id: &str, ended_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let changed = conn.execute(
            "UPDATE db_vault_requests SET state = ?2, entry_id = ?3, ended_ms = ?4 WHERE id = ?1 AND state = 'open'",
            params![id, state, entry_id, ended_ms],
        )?;
        Ok(changed == 1)
    }

    /// Nobody has to act on the request `id` any more: its agent knows how it ended, or there is no such agent.
    pub fn vault_request_remove(&self, id: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM db_vault_requests WHERE id = ?1", params![id])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, channel: &str, requested_ms: i64) -> VaultRequestRow {
        VaultRequestRow {
            id: id.into(),
            channel: channel.into(),
            uid: "uid-1".into(),
            agent: "Agent1".into(),
            kind: "login".into(),
            label: "Example \"staging\"".into(),
            why: "sign in".into(),
            requested_ms,
            vault_id: String::new(),
            fields: r#"{"site":"https://example.com"}"#.into(),
            state: OPEN.into(),
            entry_id: String::new(),
            ended_ms: 0,
        }
    }

    fn store() -> Store {
        let s = Store::open_in_memory().unwrap();
        s.apply_identity_schema_for_tests().unwrap();
        s
    }

    #[test]
    fn a_channel_reads_its_own_requests_back_whole_and_oldest_first() {
        let store = store();
        for r in [row("b", "stable", 20), row("a", "stable", 10), row("c", "dev", 5)] {
            store.vault_request_add(&r).unwrap();
        }
        assert_eq!(store.vault_requests("stable").unwrap(), [row("a", "stable", 10), row("b", "stable", 20)]);
        assert!(store.vault_requests("other").unwrap().is_empty());
        assert!(store.vault_request_add(&row("a", "dev", 1)).is_err(), "an id is used once");
    }

    #[test]
    fn a_request_ends_once_and_goes_when_its_agent_knows() {
        let store = store();
        store.vault_request_add(&row("a", "stable", 10)).unwrap();
        assert!(store.vault_request_end("a", "created", "login-example", 30).unwrap());
        assert!(!store.vault_request_end("a", "dismissed", "", 40).unwrap(), "a second answer changes nothing");
        let kept = store.vault_requests("stable").unwrap();
        assert_eq!((kept[0].state.as_str(), kept[0].entry_id.as_str(), kept[0].ended_ms), ("created", "login-example", 30));
        store.vault_request_remove("a").unwrap();
        assert!(store.vault_requests("stable").unwrap().is_empty());
        assert!(!store.vault_request_end("a", "created", "x", 50).unwrap(), "nor does an answer to one that is gone");
    }
}
