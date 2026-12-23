// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Claims still to be given back to the relay (`muxbus::cloud_subscriber`): a release that got no answer is kept here, across a
//! restart, until it is taken or has been kept long enough.
//!
//! Rows live in `db_relay_release`, created on first use without a schema bump (like `db_person_kept`): additive, and
//! reversible by dropping the table. They hold ids and a time, no words.

use rusqlite::params;

use super::error::StoreError;
use super::store::Store;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_relay_release (
        injection_id  TEXT PRIMARY KEY,
        agent_id      TEXT NOT NULL,
        delivered_at  TEXT NOT NULL,
        kept_at_ms    INTEGER NOT NULL
    );";

/// One claim to give back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptRelease {
    pub injection_id: String,
    pub delivered_at: String,
    pub kept_at_ms: i64,
}

impl Store {
    /// Keep the release of `injection_id`, claimed for `agent_id` at `delivered_at`. One already kept stays as it is.
    pub fn relay_release_keep(&self, agent_id: &str, injection_id: &str, delivered_at: &str, kept_at_ms: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        conn.execute(
            "INSERT OR IGNORE INTO db_relay_release (injection_id, agent_id, delivered_at, kept_at_ms) VALUES (?1, ?2, ?3, ?4)",
            params![injection_id, agent_id, delivered_at, kept_at_ms],
        )?;
        Ok(())
    }

    /// The releases kept for `agent_id`, oldest first.
    pub fn relay_releases_for(&self, agent_id: &str) -> Result<Vec<KeptRelease>, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let mut stmt = conn.prepare(
            "SELECT injection_id, delivered_at, kept_at_ms FROM db_relay_release WHERE agent_id = ?1 ORDER BY kept_at_ms, injection_id",
        )?;
        let rows = stmt.query_map(params![agent_id], |r| Ok(KeptRelease { injection_id: r.get(0)?, delivered_at: r.get(1)?, kept_at_ms: r.get(2)? }))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Forget the release of `injection_id`.
    pub fn relay_release_drop(&self, injection_id: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        conn.execute("DELETE FROM db_relay_release WHERE injection_id = ?1", params![injection_id])?;
        Ok(())
    }
}
