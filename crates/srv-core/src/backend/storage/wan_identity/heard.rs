// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What this machine's person typed to each agent (`backend::jekt_quotes`), kept so that it can still be quoted after a
//! restart or an upgrade. Each message is sealed with the Vault key and bound to the agent and the second, so a row counts
//! only as this install wrote it: one written or moved by hand does not open.
//!
//! The rows are short-lived, so a key restore's check does not count them: a row that does not open is passed over.

use rusqlite::params;

use super::WanIdentityStore;
use crate::backend::jekt_quotes::Heard;
use crate::backend::storage::error::StoreError;
use crate::backend::vault::seal;

fn context(agent: &str, at: i64) -> String {
    format!("person-typed:{at}:{agent}")
}

impl WanIdentityStore {
    /// Keeps `heard` for `agent` (already in lower case), then drops what is more than `max_age` seconds older than it and
    /// all but the newest `per_agent` of this agent.
    pub(crate) fn person_heard_keep(&self, key: &seal::Key, agent: &str, heard: &Heard, max_age: i64, per_agent: usize) -> Result<(), StoreError> {
        let plain = serde_json::to_vec(heard).map_err(|e| StoreError::Other(e.to_string()))?;
        let sealed = seal::seal_bytes(key, &context(agent, heard.at), &plain).map_err(StoreError::Other)?;
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute("INSERT INTO person_heard (agent, at, sealed) VALUES (?1, ?2, ?3)", params![agent, heard.at, sealed])?;
        conn.execute("DELETE FROM person_heard WHERE at < ?1", params![heard.at - max_age])?;
        conn.execute(
            "DELETE FROM person_heard WHERE agent = ?1 AND rowid NOT IN \
             (SELECT rowid FROM person_heard WHERE agent = ?1 ORDER BY rowid DESC LIMIT ?2)",
            params![agent, per_agent as i64],
        )?;
        Ok(())
    }

    /// Drops what the person typed to `agent` and what was delivered to it, under this one name.
    pub(crate) fn agent_words_delete(&self, agent: &str) -> Result<(), StoreError> {
        let name = agent.to_lowercase();
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute("DELETE FROM person_heard WHERE agent = ?1", params![name])?;
        conn.execute("DELETE FROM agent_delivered WHERE agent = ?1", params![name])?;
        Ok(())
    }

    /// The messages kept for `agent` at second `at` that open with `key`.
    pub(crate) fn person_heard_at(&self, key: &seal::Key, agent: &str, at: i64) -> Result<Vec<Heard>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare("SELECT sealed FROM person_heard WHERE agent = ?1 AND at = ?2")?;
        let rows = stmt.query_map(params![agent, at], |r| r.get::<_, Vec<u8>>(0))?;
        let mut kept = Vec::new();
        for sealed in rows {
            let opened = seal::open_bytes(key, &context(agent, at), &sealed?);
            kept.extend(opened.and_then(|plain| serde_json::from_slice::<Heard>(&plain).ok()).filter(|h| h.at == at));
        }
        Ok(kept)
    }
}
