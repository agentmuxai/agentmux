// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Messages handed to the cloud relay and not yet confirmed picked up, kept across a restart
//! (`muxbus::relay_watch`): the row is the watch entry as JSON; the columns beside it are what a
//! lookup by either id (the relay's injection id, or the origin message id) and the ended-row
//! sweep ask by. Created on first use without a schema bump, like `db_jekt_outbox`. An ended row
//! is kept for a day so its state can still be asked for, then removed.

use rusqlite::params;

use super::error::StoreError;
use super::store::Store;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_relay_watch (
        injection_id TEXT NOT NULL PRIMARY KEY,
        msgid        TEXT,
        ended_at     INTEGER,
        row_json     TEXT NOT NULL
    );";

/// How long an ended entry is kept so that its state can still be asked for.
pub const KEEP_ENDED_SECS: i64 = 24 * 60 * 60;

impl Store {
    /// Keep the watch entry `injection_id` as `row_json` (`msgid` is the origin message id beside
    /// it, for lookup by either id; `ended_at` is set once the relay window passed unconfirmed).
    /// Ended rows past [`KEEP_ENDED_SECS`] are removed at `now`.
    pub fn relay_watch_put(&self, injection_id: &str, msgid: Option<&str>, ended_at: Option<i64>, row_json: &str, now: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        conn.execute(
            "INSERT OR REPLACE INTO db_relay_watch (injection_id, msgid, ended_at, row_json) VALUES (?1, ?2, ?3, ?4)",
            params![injection_id, msgid, ended_at, row_json],
        )?;
        conn.execute("DELETE FROM db_relay_watch WHERE ended_at IS NOT NULL AND ended_at < ?1", params![now - KEEP_ENDED_SECS])?;
        Ok(())
    }

    /// The entry kept under the relay's `injection_id`.
    pub fn relay_watch_get(&self, injection_id: &str) -> Result<Option<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        match conn.query_row("SELECT row_json FROM db_relay_watch WHERE injection_id = ?1", params![injection_id], |r| r.get::<_, String>(0)) {
            Ok(row) => Ok(Some(row)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// The entry kept under the origin `msgid`.
    pub fn relay_watch_by_msgid(&self, msgid: &str) -> Result<Option<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        match conn.query_row("SELECT row_json FROM db_relay_watch WHERE msgid = ?1", params![msgid], |r| r.get::<_, String>(0)) {
            Ok(row) => Ok(Some(row)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Forget the entry kept under `injection_id` (the target wrote back: it is reachable).
    pub fn relay_watch_delete(&self, injection_id: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        conn.execute("DELETE FROM db_relay_watch WHERE injection_id = ?1", params![injection_id])?;
        Ok(())
    }

    /// Every row kept, live and ended, for the watch to take back after a restart.
    pub fn relay_watch_all(&self) -> Result<Vec<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let mut stmt = conn.prepare("SELECT row_json FROM db_relay_watch")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.filter_map(Result::ok).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_comes_back_by_either_id_and_goes_when_deleted() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.relay_watch_get("inj-1").unwrap(), None);
        s.relay_watch_put("inj-1", Some("msg-1"), None, "{\"a\":1}", 1_000).unwrap();
        assert_eq!(s.relay_watch_get("inj-1").unwrap().as_deref(), Some("{\"a\":1}"));
        assert_eq!(s.relay_watch_by_msgid("msg-1").unwrap().as_deref(), Some("{\"a\":1}"));
        assert_eq!(s.relay_watch_by_msgid("msg-other").unwrap(), None);
        s.relay_watch_delete("inj-1").unwrap();
        assert_eq!(s.relay_watch_get("inj-1").unwrap(), None);
        assert_eq!(s.relay_watch_by_msgid("msg-1").unwrap(), None);
    }

    #[test]
    fn an_ended_entry_is_kept_for_a_day_for_asking_and_then_goes() {
        let s = Store::open_in_memory().unwrap();
        s.relay_watch_put("inj-ended", Some("msg-ended"), Some(1_000), "{}", 1_000).unwrap();
        s.relay_watch_put("inj-live", None, None, "{}", 1_000 + KEEP_ENDED_SECS).unwrap();
        assert!(s.relay_watch_get("inj-ended").unwrap().is_some(), "a day exactly is not past it");
        s.relay_watch_put("inj-next", None, None, "{}", 1_001 + KEEP_ENDED_SECS).unwrap();
        assert_eq!(s.relay_watch_get("inj-ended").unwrap(), None);
        assert_eq!(s.relay_watch_all().unwrap().len(), 2, "live rows are not swept");
    }
}
