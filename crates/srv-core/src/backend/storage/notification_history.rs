// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The history of toasts (docs/specs/SPEC_NOTIFICATIONS_STATUS_BAR_ITEM_2026_12_17.md §4): one row per toast the window raised,
//! so one that went by while the person was busy or away can be found again.
//!
//! Plain words by rule (a sender never puts a secret in a toast), so there is no key and no sealing. The rows stay on this
//! computer: nothing here is synced, sent to a phone or an agent. The cap is 200 rows and 30 days, oldest first, and trimming runs
//! when a row is added. A toast raised again under the id of one still kept replaces that row.
//!
//! The table is created on first use with no schema version bump (like `db_jekt_seen`): additive, and an older build ignores it.

use rusqlite::params;
use serde::{Deserialize, Serialize};

use super::error::StoreError;
use super::store::Store;

/// The most rows kept.
pub const MAX_ROWS: i64 = 200;
/// How long a row is kept.
pub const MAX_AGE_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// The longest a field is kept (a longer one is cut at a character boundary, so a sender cannot grow the table).
const MAX_ID: usize = 128;
const MAX_SHORT: usize = 64;
const MAX_TITLE: usize = 200;
const MAX_TEXT: usize = 2000;
const MAX_JSON: usize = 4000;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_notification_history (
        id             TEXT PRIMARY KEY,
        at_ms          INTEGER NOT NULL,
        source         TEXT NOT NULL,
        kind           TEXT NOT NULL,
        icon           TEXT NOT NULL DEFAULT '',
        title          TEXT NOT NULL DEFAULT '',
        text           TEXT NOT NULL DEFAULT '',
        message_key    TEXT NOT NULL DEFAULT '',
        message_params TEXT NOT NULL DEFAULT '',
        action         TEXT NOT NULL DEFAULT '',
        state          TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_db_notification_history_at ON db_notification_history(at_ms, id);";

/// Whether a row has been seen.
pub mod state {
    pub const UNREAD: &str = "unread";
    pub const READ: &str = "read";
}

/// One kept toast. `message_params` and `action` are JSON (`""` is none), kept as text: the window reads them back as it wrote
/// them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    pub id: String,
    pub at_ms: i64,
    pub source: String,
    pub kind: String,
    pub icon: String,
    pub title: String,
    pub text: String,
    pub message_key: String,
    pub message_params: String,
    pub action: String,
    pub state: String,
}

fn cut(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => s[..i].to_string(),
        None => s.to_string(),
    }
}

impl Row {
    /// The row as it is stored: every field within its limit, a state that is one of the two, and a time no later than `now_ms`.
    fn cleaned(&self, now_ms: i64) -> Row {
        Row {
            id: cut(&self.id, MAX_ID),
            at_ms: self.at_ms.clamp(0, now_ms),
            source: cut(&self.source, MAX_SHORT),
            kind: cut(&self.kind, MAX_SHORT),
            icon: cut(&self.icon, MAX_SHORT),
            title: cut(&self.title, MAX_TITLE),
            text: cut(&self.text, MAX_TEXT),
            message_key: cut(&self.message_key, MAX_ID),
            // A field that is cut would no longer be JSON: a too-long one is dropped whole, and the row keeps its words.
            message_params: if self.message_params.chars().count() > MAX_JSON { String::new() } else { self.message_params.clone() },
            action: if self.action.chars().count() > MAX_JSON { String::new() } else { self.action.clone() },
            state: if self.state == state::READ { state::READ.to_string() } else { state::UNREAD.to_string() },
        }
    }
}

const COLS: &str = "id, at_ms, source, kind, icon, title, text, message_key, message_params, action, state";

fn from_row(r: &rusqlite::Row) -> rusqlite::Result<Row> {
    Ok(Row {
        id: r.get(0)?,
        at_ms: r.get(1)?,
        source: r.get(2)?,
        kind: r.get(3)?,
        icon: r.get(4)?,
        title: r.get(5)?,
        text: r.get(6)?,
        message_key: r.get(7)?,
        message_params: r.get(8)?,
        action: r.get(9)?,
        state: r.get(10)?,
    })
}

impl Store {
    /// Keep a toast, or replace the row of a toast raised again under the same id, then trim what is past the cap or the age.
    /// `false` when the row has no id (nothing is kept).
    pub fn notification_record(&self, row: &Row, now_ms: i64) -> Result<bool, StoreError> {
        let row = row.cleaned(now_ms);
        if row.id.trim().is_empty() {
            return Ok(false);
        }
        let mut conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let tx = conn.transaction()?;
        tx.execute(
            &format!("INSERT OR REPLACE INTO db_notification_history ({COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)"),
            params![row.id, row.at_ms, row.source, row.kind, row.icon, row.title, row.text, row.message_key, row.message_params, row.action, row.state],
        )?;
        tx.execute("DELETE FROM db_notification_history WHERE at_ms < ?1", params![now_ms - MAX_AGE_MS])?;
        tx.execute(
            "DELETE FROM db_notification_history WHERE id NOT IN (SELECT id FROM db_notification_history ORDER BY at_ms DESC, id DESC LIMIT ?1)",
            params![MAX_ROWS],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// The kept rows, newest first, at most `limit` (all of them when none).
    pub fn notification_list(&self, limit: Option<usize>) -> Result<Vec<Row>, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM db_notification_history ORDER BY at_ms DESC, id DESC LIMIT ?1"))?;
        let rows = stmt.query_map(params![limit.map_or(MAX_ROWS, |n| n as i64)], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// How many rows have not been seen.
    pub fn notification_unread(&self) -> Result<i64, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        Ok(conn.query_row("SELECT COUNT(*) FROM db_notification_history WHERE state = ?1", params![state::UNREAD], |r| r.get(0))?)
    }

    /// The worst type among the unread rows: `error`, else `warning`, else none (an empty string).
    pub fn notification_worst_unread(&self) -> Result<&'static str, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let rank: Option<i64> = conn.query_row(
            "SELECT MAX(CASE kind WHEN 'error' THEN 2 WHEN 'warning' THEN 1 ELSE 0 END) FROM db_notification_history WHERE state = ?1",
            params![state::UNREAD],
            |r| r.get(0),
        )?;
        Ok(match rank {
            Some(2) => "error",
            Some(1) => "warning",
            _ => "",
        })
    }

    /// Mark the rows with these ids read, or every row when `ids` is none; how many changed.
    pub fn notification_mark_read(&self, ids: Option<&[String]>) -> Result<usize, StoreError> {
        let mut conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let tx = conn.transaction()?;
        let mut changed = 0;
        match ids {
            None => changed += tx.execute("UPDATE db_notification_history SET state = ?1 WHERE state = ?2", params![state::READ, state::UNREAD])?,
            Some(ids) => {
                for id in ids {
                    changed += tx.execute("UPDATE db_notification_history SET state = ?1 WHERE id = ?2 AND state = ?3", params![state::READ, id, state::UNREAD])?;
                }
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Remove one row; whether there was one.
    pub fn notification_remove(&self, id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        Ok(conn.execute("DELETE FROM db_notification_history WHERE id = ?1", params![id])? > 0)
    }

    /// Remove every row; how many there were.
    pub fn notification_clear(&self) -> Result<usize, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        Ok(conn.execute("DELETE FROM db_notification_history", [])?)
    }
}

#[cfg(test)]
#[path = "notification_history_tests.rs"]
mod tests;
