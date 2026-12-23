// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The time zone the person's page last said (`backend::person_zone`): one row. The table is created on first use with no
//! schema version bump (like `db_notice_state`): additive, and an older build ignores it.

use rusqlite::{params, OptionalExtension};

use super::error::StoreError;
use super::store::Store;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_person_zone (
        id         INTEGER PRIMARY KEY CHECK (id = 1),
        zone       TEXT NOT NULL,
        updated_ms INTEGER NOT NULL
    );";

impl Store {
    /// The IANA name of the zone the person's page last said.
    pub fn person_zone_get(&self) -> Result<Option<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        Ok(conn.query_row("SELECT zone FROM db_person_zone WHERE id = 1", [], |r| r.get(0)).optional()?)
    }

    pub fn person_zone_set(&self, zone: &str, now_ms: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        conn.execute("INSERT OR REPLACE INTO db_person_zone (id, zone, updated_ms) VALUES (1, ?1, ?2)", params![zone, now_ms])?;
        Ok(())
    }
}
