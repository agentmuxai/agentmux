// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The messages this machine delivered to each agent (`backend::jekt_delivered`), kept so that an agent can still act on one
//! after a restart or an upgrade. Each row is sealed with the Vault key and bound to the agent and the message id, so a row
//! counts only as this install wrote it: one written or moved by hand does not open.
//!
//! The rows are short-lived, so a key restore's check does not count them: a row that does not open is passed over.

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};

use super::WanIdentityStore;
use crate::backend::jekt_delivered::Delivered;
use crate::backend::storage::error::StoreError;
use crate::backend::vault::seal;

/// The id is chosen by the sender of the message, so its length is part of the context: no id and agent read as another pair.
fn context(agent: &str, msg: &str) -> String {
    format!("delivered:{}:{msg}:{agent}", msg.len())
}

fn kept(conn: &Connection, key: &seal::Key, agent: &str, msg: &str) -> Result<Option<Delivered>, StoreError> {
    let sealed: Option<Vec<u8>> = conn.query_row("SELECT sealed FROM agent_delivered WHERE agent = ?1 AND msg = ?2", params![agent, msg], |r| r.get(0)).optional()?;
    let opened = sealed.and_then(|sealed| seal::open_bytes(key, &context(agent, msg), &sealed));
    Ok(opened.and_then(|plain| serde_json::from_slice::<Delivered>(&plain).ok()).filter(|d| d.msg == msg))
}

impl WanIdentityStore {
    /// Keeps `delivered` for `agent` (already in lower case) in place of what was kept under its id, then drops what is more
    /// than `max_age` seconds older than it and all but the newest `per_agent` of this agent. When what was kept is another
    /// message, `delivered` is made a conflict: that is found in the same write, so two processes of one channel can't both
    /// find nothing and write over each other.
    pub(crate) fn delivered_keep(&self, key: &seal::Key, agent: &str, delivered: &mut Delivered, max_age: i64, per_agent: usize) -> Result<(), StoreError> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(earlier) = kept(&tx, key, agent, &delivered.msg)? {
            delivered.conflict |= earlier.conflict || crate::backend::jekt_delivered::differs(&earlier, delivered);
        }
        let plain = serde_json::to_vec(delivered).map_err(|e| StoreError::Other(e.to_string()))?;
        let sealed = seal::seal_bytes(key, &context(agent, &delivered.msg), &plain).map_err(StoreError::Other)?;
        tx.execute("INSERT OR REPLACE INTO agent_delivered (agent, msg, at, sealed) VALUES (?1, ?2, ?3, ?4)", params![agent, delivered.msg, delivered.at, sealed])?;
        tx.execute("DELETE FROM agent_delivered WHERE at < ?1", params![delivered.at - max_age])?;
        tx.execute(
            "DELETE FROM agent_delivered WHERE agent = ?1 AND rowid NOT IN \
             (SELECT rowid FROM agent_delivered WHERE agent = ?1 ORDER BY rowid DESC LIMIT ?2)",
            params![agent, per_agent as i64],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The message kept for `agent` under `msg`, when its row opens with `key`.
    pub(crate) fn delivered_get(&self, key: &seal::Key, agent: &str, msg: &str) -> Result<Option<Delivered>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        kept(&conn, key, agent, msg)
    }

    /// Drops what is kept for `agent` under `msg`, and says how many rows that was.
    pub(crate) fn delivered_drop(&self, agent: &str, msg: &str) -> Result<usize, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(conn.execute("DELETE FROM agent_delivered WHERE agent = ?1 AND msg = ?2", params![agent, msg])?)
    }
}
