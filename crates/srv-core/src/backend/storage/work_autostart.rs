// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Tasks added to a factory's board that have not been started yet. A task gets a row only when it is filed on, or
//! moved to, a board that is a factory then: tasks already there when a board becomes a factory, or when this came to
//! the app, are never started by it. A claim by anyone removes the row (a trigger in `work_schema.rs`), so one task is
//! started once, whatever restarts or edits follow. The one exception is the start's own claim: its row stays, with
//! `sending` set, until the message has reached the agent, so a restart in between doesn't leave the agent untold.
//! `why` says in words why it has not started.

use std::collections::HashMap;

use rusqlite::{params, Connection};

use super::store::Store;
use super::StoreError;

/// One task waiting to be started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub work_id: String,
    pub board: String,
    pub why: String,
    /// When a start was last tried; 0 when never.
    pub tried_at: i64,
    /// The start whose message is not known to have arrived, as `factory_operate.rs` wrote it; empty otherwise.
    pub sending: String,
}

/// Note that `work_id` was added to `board`, when that board is a factory.
pub(super) fn add(conn: &Connection, work_id: &str, board: &str) -> Result<(), StoreError> {
    conn.execute(
        "INSERT OR IGNORE INTO db_work_autostart (work_id, board)
         SELECT ?1, ?2 WHERE EXISTS (SELECT 1 FROM db_factory_records WHERE board_id = ?2)",
        params![work_id, board],
    )?;
    Ok(())
}

impl Store {
    pub fn autostart_pending(&self) -> Result<Vec<Pending>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare("SELECT work_id, board, why, tried_at, sending FROM db_work_autostart")?;
        let rows = stmt.query_map([], |r| {
            Ok(Pending { work_id: r.get(0)?, board: r.get(1)?, why: r.get(2)?, tried_at: r.get(3)?, sending: r.get(4)? })
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    /// Why each waiting task has not started, for those that have a reason.
    pub fn autostart_whys(&self) -> Result<HashMap<String, String>, StoreError> {
        Ok(self.autostart_pending()?.into_iter().filter(|p| !p.why.is_empty()).map(|p| (p.work_id, p.why)).collect())
    }

    /// Write why `work_id` has not started. True when that changed what was written.
    pub fn autostart_why(&self, work_id: &str, why: &str) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn.execute("UPDATE db_work_autostart SET why = ?2 WHERE work_id = ?1 AND why <> ?2", params![work_id, why])? > 0)
    }

    /// Keep `work_id`'s row through the claim about to be made (`sending` empty: no longer).
    pub fn autostart_sending(&self, work_id: &str, sending: &str, tried_at: i64) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute("UPDATE db_work_autostart SET sending = ?2, tried_at = ?3, why = '' WHERE work_id = ?1", params![work_id, sending, tried_at])?;
        Ok(())
    }

    pub fn autostart_drop(&self, work_id: &str) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute("DELETE FROM db_work_autostart WHERE work_id = ?1", params![work_id])?;
        Ok(())
    }

    /// Put `work_id` back after its start was taken back because the message did not arrive.
    pub fn autostart_retry(&self, work_id: &str, board: &str, why: &str, tried_at: i64) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute(
            "INSERT INTO db_work_autostart (work_id, board, why, tried_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (work_id) DO UPDATE SET why = excluded.why, tried_at = excluded.tried_at, sending = ''",
            params![work_id, board, why, tried_at],
        )?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "work_autostart_tests.rs"]
mod tests;
