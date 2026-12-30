// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The signed jekts this instance has delivered, kept across a restart: a signed message from a sender to a target with a
//! given message id is delivered once, whether or not AgentMux restarted in between.
//!
//! Rows live in `db_jekt_seen`, created on first use without a schema bump (like `db_agent_cli_source`): additive, and
//! reversible by dropping the table. A row lives as long as the signature it guards can still be fresh, and the rows past
//! that are removed whenever one is recorded.

use rusqlite::{params, OptionalExtension};

use super::error::StoreError;
use super::store::Store;

/// The name delivered held messages are recorded under, apart from every sender's: no agent name starts with `!`.
pub const DELIVERED_HELD: &str = "!digest";

/// What became of a held message, by its id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeldFate {
    /// Its row is there, unread.
    Waiting,
    /// Delivered by the replay, or read in the agent's inbox.
    Landed,
    /// Neither: its time ran out, it was refused, or it was given up.
    Gone,
}

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_jekt_seen (
        source     TEXT NOT NULL,
        target     TEXT NOT NULL,
        msg_id     TEXT NOT NULL,
        expires_at INTEGER NOT NULL,
        PRIMARY KEY (source, target, msg_id)
    );";

impl Store {
    /// Whether a signed message from `source` to `target` with `msg_id` was delivered here and its entry is still live at `now`.
    /// `Err` when that can't be read: not the same as a message that was not delivered.
    pub fn jekt_seen_contains(&self, source: &str, target: &str, msg_id: &str, now: i64) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let live: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM db_jekt_seen WHERE source = ?1 AND target = ?2 AND msg_id = ?3 AND expires_at > ?4",
                params![source.to_lowercase(), target.to_lowercase(), msg_id, now],
                |r| r.get(0),
            )
            .optional()?;
        Ok(live.is_some())
    }

    /// [`HeldFate`] of the held message `request_id`, whoever it was held for.
    pub fn jekt_held_fate(&self, request_id: &str, now: i64) -> Result<HeldFate, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let read_at: Option<i64> = conn
            .query_row("SELECT read_at_ms FROM db_jekt_held WHERE request_id = ?1", params![request_id], |r| r.get(0))
            .optional()?;
        if let Some(read_at) = read_at {
            return Ok(if read_at > 0 { HeldFate::Landed } else { HeldFate::Waiting });
        }
        let delivered: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM db_jekt_seen WHERE source = ?1 AND msg_id = ?2 AND expires_at > ?3",
                params![DELIVERED_HELD, request_id, now],
                |r| r.get(0),
            )
            .optional()?;
        Ok(if delivered.is_some() { HeldFate::Landed } else { HeldFate::Gone })
    }

    /// Record a delivered signed message until `expires_at`, and remove the entries that have run out at `now`.
    pub fn jekt_seen_record(&self, source: &str, target: &str, msg_id: &str, expires_at: i64, now: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        conn.execute(
            "INSERT INTO db_jekt_seen (source, target, msg_id, expires_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(source, target, msg_id) DO UPDATE SET expires_at = MAX(expires_at, excluded.expires_at)",
            params![source.to_lowercase(), target.to_lowercase(), msg_id, expires_at],
        )?;
        conn.execute("DELETE FROM db_jekt_seen WHERE expires_at <= ?1", params![now])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        Store::open_in_memory().unwrap()
    }

    #[test]
    fn nothing_is_delivered_before_it_is_recorded() {
        assert!(!store().jekt_seen_contains("agentx", "agenty", "m-1", 1_000).unwrap());
    }

    #[test]
    fn a_record_that_cannot_be_read_is_an_error_and_not_a_message_nobody_delivered() {
        let s = store();
        s.conn.lock().unwrap().execute_batch("CREATE TABLE db_jekt_seen (unrelated TEXT);").unwrap();
        assert!(s.jekt_seen_contains("agentx", "agenty", "m-1", 1_000).is_err());
    }

    #[test]
    fn a_recorded_message_is_delivered_until_its_entry_runs_out() {
        let s = store();
        s.jekt_seen_record("agentx", "agenty", "m-1", 2_260, 1_000).unwrap();
        assert!(s.jekt_seen_contains("agentx", "agenty", "m-1", 1_000).unwrap());
        assert!(s.jekt_seen_contains("agentx", "agenty", "m-1", 2_259).unwrap());
        assert!(!s.jekt_seen_contains("agentx", "agenty", "m-1", 2_260).unwrap(), "an entry ends at its expiry");
    }

    #[test]
    fn an_entry_is_for_one_sender_one_target_and_one_message_id() {
        let s = store();
        s.jekt_seen_record("agentx", "agenty", "m-1", 2_260, 1_000).unwrap();
        assert!(!s.jekt_seen_contains("agentz", "agenty", "m-1", 1_000).unwrap());
        assert!(!s.jekt_seen_contains("agentx", "agentz", "m-1", 1_000).unwrap());
        assert!(!s.jekt_seen_contains("agentx", "agenty", "m-2", 1_000).unwrap());
        assert!(s.jekt_seen_contains("AgentX", "AGENTY", "m-1", 1_000).unwrap(), "names are compared in lower case");
    }

    #[test]
    fn recording_removes_the_entries_that_have_run_out() {
        let s = store();
        s.jekt_seen_record("agentx", "agenty", "old", 1_500, 1_000).unwrap();
        s.jekt_seen_record("agentx", "agenty", "new", 3_000, 2_000).unwrap();
        let rows: i64 = s.conn.lock().unwrap().query_row("SELECT COUNT(*) FROM db_jekt_seen", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 1);
    }

    #[test]
    fn recording_a_message_twice_keeps_the_later_expiry() {
        let s = store();
        s.jekt_seen_record("agentx", "agenty", "m-1", 3_000, 1_000).unwrap();
        s.jekt_seen_record("agentx", "agenty", "m-1", 2_000, 1_001).unwrap();
        assert!(s.jekt_seen_contains("agentx", "agenty", "m-1", 2_500).unwrap());
    }
}
