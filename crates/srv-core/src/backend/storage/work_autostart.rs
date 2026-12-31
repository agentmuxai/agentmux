// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Tasks added to a factory's board that have not been started yet. A task gets a row only when it is filed on, or
//! moved to, a board that is a factory then: tasks already there when a board becomes a factory, or when this came to
//! the app, are never started by it. The row remembers the task's `attempts`: any claim changes it (a hand-back, which
//! gives the attempt back, removes the row), so one task is started once, whatever restarts or edits follow. The one
//! exception is the start's own claim: with `sending` set, the row stays until the message has reached the agent, so a
//! restart in between doesn't leave the agent untold.
//! `why` says in words why it has not started.
//!
//! Every AgentMux on the computer reads these rows, each with only its own agents: `owner` names the run a start in
//! flight belongs to, and `why_by` the one whose reason stands. A run is one program from its start to its end, so two
//! versions of a channel are two. While it lives it re-stamps `tried_at` on its marks: one gone quiet was left behind.

use std::collections::HashMap;

use rusqlite::{params, Connection, OptionalExtension};

use super::store::Store;
use super::work_queue::work_state;
use super::StoreError;

/// One task waiting to be started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub work_id: String,
    pub board: String,
    pub why: String,
    /// When a start was last tried, or its mark last stamped by its owner; 0 when never.
    pub tried_at: i64,
    /// The start whose message is not known to have arrived, as `factory_operate.rs` wrote it; empty otherwise.
    pub sending: String,
    /// The run of AgentMux whose start that is.
    pub owner: String,
    /// The task's `attempts` when it began to wait.
    pub attempts: i64,
}

/// Note that `work_id` was added to `board`, when that board is a factory.
pub(super) fn add(conn: &Connection, work_id: &str, board: &str) -> Result<(), StoreError> {
    conn.execute(
        "INSERT OR IGNORE INTO db_work_autostart (work_id, board, attempts)
         SELECT ?1, ?2, COALESCE((SELECT attempts FROM db_work_queue WHERE id = ?1), 0)
          WHERE EXISTS (SELECT 1 FROM db_factory_records WHERE board_id = ?2)",
        params![work_id, board],
    )?;
    Ok(())
}

impl Store {
    pub fn autostart_pending(&self) -> Result<Vec<Pending>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare("SELECT work_id, board, why, tried_at, sending, owner, attempts FROM db_work_autostart")?;
        let rows = stmt.query_map([], |r| {
            Ok(Pending { work_id: r.get(0)?, board: r.get(1)?, why: r.get(2)?, tried_at: r.get(3)?, sending: r.get(4)?, owner: r.get(5)?, attempts: r.get(6)? })
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    /// Why each waiting task has not started, for those that have a reason.
    pub fn autostart_whys(&self) -> Result<HashMap<String, String>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT a.work_id, a.why FROM db_work_autostart a JOIN db_work_queue q ON q.id = a.work_id
              WHERE a.why <> '' AND q.state IN ('{}', '{}') AND q.attempts = a.attempts",
            work_state::OPEN,
            work_state::HELD
        ))?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    /// Write why `work_id` has not started, as `by` sees it. An AgentMux with no one of its own to say it of (`here`
    /// false) leaves another's reason alone while that one was written after `fresh_since`. True when the words changed.
    pub fn autostart_why(&self, work_id: &str, why: &str, by: &str, here: bool, fresh_since: i64, now: i64) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let old = conn
            .query_row("SELECT why, why_by, why_at FROM db_work_autostart WHERE work_id = ?1", params![work_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
            })
            .optional()?;
        let Some((old, old_by, old_at)) = old else { return Ok(false) };
        if !here && !old.is_empty() && old_by != by && old_at > fresh_since {
            return Ok(false);
        }
        conn.execute("UPDATE db_work_autostart SET why = ?2, why_by = ?3, why_at = ?4 WHERE work_id = ?1", params![work_id, why, by, now])?;
        Ok(old != why)
    }

    /// Mark the start `owner` is about to make, which keeps the row through its claim. False when a start is already marked.
    pub fn autostart_take(&self, work_id: &str, owner: &str, sending: &str, now: i64) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn.execute(
            "UPDATE db_work_autostart SET sending = ?2, owner = ?3, tried_at = ?4, why = '' WHERE work_id = ?1 AND sending = ''",
            params![work_id, sending, owner, now],
        )? > 0)
    }

    /// `owner` is still running: stamp its marks, so no other takes its starts over.
    pub fn autostart_beat(&self, owner: &str, now: i64) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute("UPDATE db_work_autostart SET tried_at = ?2 WHERE owner = ?1 AND sending <> ''", params![owner, now])?;
        Ok(())
    }

    /// Make the start `sending` `owner`'s, if it is still `from`'s and stamped `stamp` as it was read. False when its
    /// owner has stamped it since, or another has taken it.
    pub fn autostart_take_over(&self, work_id: &str, sending: &str, from: &str, stamp: i64, owner: &str, now: i64) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn.execute(
            "UPDATE db_work_autostart SET owner = ?5, tried_at = ?6
              WHERE work_id = ?1 AND sending = ?2 AND owner = ?3 AND tried_at = ?4",
            params![work_id, sending, from, stamp, owner, now],
        )? > 0)
    }

    /// Let go of the mark `sending`, its claim never made or gone without a message: the task, at `attempts` now, waits.
    pub fn autostart_release(&self, work_id: &str, sending: &str, attempts: i64) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute(
            "UPDATE db_work_autostart SET sending = '', owner = '', tried_at = 0, attempts = ?3 WHERE work_id = ?1 AND sending = ?2",
            params![work_id, sending, attempts],
        )?;
        Ok(())
    }

    pub fn autostart_drop(&self, work_id: &str) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute("DELETE FROM db_work_autostart WHERE work_id = ?1", params![work_id])?;
        Ok(())
    }

    /// Drop the row only while its mark is still `sending` ("" for none): another AgentMux may have taken the start
    /// since the rows were read.
    pub fn autostart_drop_as(&self, work_id: &str, sending: &str) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute("DELETE FROM db_work_autostart WHERE work_id = ?1 AND sending = ?2", params![work_id, sending])?;
        Ok(())
    }

    /// `owner`'s start was taken back because the message did not arrive: wait for another try. A start another has
    /// marked since is left as it is, and so is the mark while the claim still stands: taking it back failed.
    pub fn autostart_retry(&self, work_id: &str, why: &str, owner: &str, tried_at: i64) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute(
            &format!(
                "UPDATE db_work_autostart SET why = ?2, tried_at = ?3, sending = '', owner = '', why_by = ?4, why_at = ?3
                  WHERE work_id = ?1 AND (owner = ?4 OR sending = '')
                    AND NOT EXISTS (SELECT 1 FROM db_work_queue q WHERE q.id = ?1 AND q.state = '{}'
                                      AND q.attempts > db_work_autostart.attempts)",
                work_state::CLAIMED
            ),
            params![work_id, why, tried_at, owner],
        )?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "work_autostart_tests.rs"]
mod tests;
