// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The outbox of the Jekt v2 messages this machine sent and is still answerable for (Jekt 2.1, section 4.1), kept across a restart.
//!
//! Rows live in `db_jekt_outbox`, created on first use without a schema bump (like `db_jekt_seen`): additive, and reversible by
//! dropping the table. A row holds the message as it was sent and what is known of how it stands as one JSON text
//! (`backend::jekt_outbox::Row`); the columns beside it are what the scheduler asks by: when the next attempt or the end is due,
//! and whether the message has ended. An ended row is kept for a day so its state can still be asked for, and then removed.

use rusqlite::params;

use super::error::StoreError;
use super::store::Store;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_jekt_outbox (
        msg_id   TEXT NOT NULL PRIMARY KEY,
        due_at   INTEGER,
        ended_at INTEGER,
        row_json TEXT NOT NULL
    );";

/// How long an ended entry is kept so that its state can still be asked for.
pub const KEEP_ENDED_SECS: i64 = 24 * 60 * 60;

impl Store {
    /// Keep the message `msg_id` as `row_json`: due at `due_at` (none once it has ended), ended at `ended_at` (none while it is
    /// live). The ended rows past [`KEEP_ENDED_SECS`] are removed at `now`.
    pub fn jekt_outbox_put(&self, msg_id: &str, due_at: Option<i64>, ended_at: Option<i64>, row_json: &str, now: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        conn.execute(
            "INSERT OR REPLACE INTO db_jekt_outbox (msg_id, due_at, ended_at, row_json) VALUES (?1, ?2, ?3, ?4)",
            params![msg_id, due_at, ended_at, row_json],
        )?;
        conn.execute("DELETE FROM db_jekt_outbox WHERE ended_at IS NOT NULL AND ended_at < ?1", params![now - KEEP_ENDED_SECS])?;
        Ok(())
    }

    /// The row kept for `msg_id`.
    pub fn jekt_outbox_get(&self, msg_id: &str) -> Result<Option<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        match conn.query_row("SELECT row_json FROM db_jekt_outbox WHERE msg_id = ?1", params![msg_id], |r| r.get::<_, String>(0)) {
            Ok(row) => Ok(Some(row)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// The live rows whose next attempt or end is due at `now`, the most overdue first, at most `limit`.
    pub fn jekt_outbox_due(&self, now: i64, limit: usize) -> Result<Vec<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let mut stmt = conn.prepare("SELECT row_json FROM db_jekt_outbox WHERE ended_at IS NULL AND due_at IS NOT NULL AND due_at <= ?1 ORDER BY due_at LIMIT ?2")?;
        let rows = stmt.query_map(params![now, i64::try_from(limit).unwrap_or(i64::MAX)], |r| r.get::<_, String>(0))?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    /// Every row kept, live and ended, for the ledger to take back after a restart.
    pub fn jekt_outbox_all(&self) -> Result<Vec<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let mut stmt = conn.prepare("SELECT row_json FROM db_jekt_outbox")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    /// Whether `msg_id` has a live row: kept, and not ended. An ended row is still kept for a day (so its state can be
    /// asked for), but it occupies no live slot and reusing it would put register past the live limit.
    pub fn jekt_outbox_has_live(&self, msg_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM db_jekt_outbox WHERE msg_id = ?1 AND ended_at IS NULL", params![msg_id], |r| r.get(0))?;
        Ok(n > 0)
    }

    /// How many live rows there are.
    pub fn jekt_outbox_live(&self) -> Result<usize, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM db_jekt_outbox WHERE ended_at IS NULL", [], |r| r.get(0))?;
        Ok(usize::try_from(n).unwrap_or(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_comes_back_and_is_due_when_its_time_has_come_and_only_while_live() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.jekt_outbox_get("m-1").unwrap(), None);
        s.jekt_outbox_put("m-1", Some(1_005), None, "{\"a\":1}", 1_000).unwrap();
        s.jekt_outbox_put("m-2", Some(1_050), None, "{\"a\":2}", 1_000).unwrap();
        assert_eq!(s.jekt_outbox_get("m-1").unwrap().as_deref(), Some("{\"a\":1}"));
        assert!(s.jekt_outbox_due(1_004, 10).unwrap().is_empty());
        assert_eq!(s.jekt_outbox_due(1_005, 10).unwrap(), vec!["{\"a\":1}".to_string()]);
        assert_eq!(s.jekt_outbox_due(1_100, 10).unwrap().len(), 2);
        assert_eq!(s.jekt_outbox_due(1_100, 1).unwrap().len(), 1, "at most the limit, the most overdue first");
        s.jekt_outbox_put("m-1", None, Some(1_010), "{\"a\":1,\"ended\":true}", 1_010).unwrap();
        assert_eq!(s.jekt_outbox_live().unwrap(), 1);
        assert_eq!(s.jekt_outbox_due(1_100, 10).unwrap(), vec!["{\"a\":2}".to_string()], "an ended row is never due");
    }

    #[test]
    fn only_a_live_row_of_the_same_id_counts_as_having_an_entry() {
        let s = Store::open_in_memory().unwrap();
        assert!(!s.jekt_outbox_has_live("m-1").unwrap(), "no row at all");
        s.jekt_outbox_put("m-1", Some(1_005), None, "{}", 1_000).unwrap();
        assert!(s.jekt_outbox_has_live("m-1").unwrap(), "a live row");
        s.jekt_outbox_put("m-1", None, Some(1_010), "{}", 1_010).unwrap();
        assert!(!s.jekt_outbox_has_live("m-1").unwrap(), "the same row ended: kept, but no longer live");
        assert!(s.jekt_outbox_get("m-1").unwrap().is_some(), "the ended row is still there to be asked for");
    }

    #[test]
    fn an_ended_row_is_kept_for_a_day_and_then_goes() {
        let s = Store::open_in_memory().unwrap();
        s.jekt_outbox_put("m-1", None, Some(1_000), "{}", 1_000).unwrap();
        s.jekt_outbox_put("m-2", Some(2_000), None, "{}", 1_000 + KEEP_ENDED_SECS).unwrap();
        assert_eq!(s.jekt_outbox_get("m-1").unwrap(), Some("{}".to_string()), "a day exactly is not past it");
        s.jekt_outbox_put("m-3", Some(2_000), None, "{}", 1_001 + KEEP_ENDED_SECS).unwrap();
        assert_eq!(s.jekt_outbox_get("m-1").unwrap(), None);
        assert_eq!(s.jekt_outbox_all().unwrap().len(), 2, "a live row is not removed with it");
    }
}
