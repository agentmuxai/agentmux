// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How a message held for another computer's agent ended. The held row goes when the message does, and its sender may
//! not be running then, so the ending is kept here until the sender has been told, and for `Message` `receipt` to
//! answer from.

use rusqlite::{params, OptionalExtension};

use super::error::StoreError;
use super::store::Store;

pub(super) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_jekt_peer_ends (
        request_id TEXT NOT NULL PRIMARY KEY,
        from_agent TEXT NOT NULL,
        to_agent   TEXT NOT NULL,
        state      TEXT NOT NULL,
        at_ms      INTEGER NOT NULL,
        told       INTEGER NOT NULL DEFAULT 0
    );";

/// The state of a row that waits for the outbox to settle its message.
const AWAITED: &str = "sending";

/// How long an ending is kept: to tell a sender that is away, and to be asked about.
const KEEP_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// How one held message ended, for the agent that sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerEnd {
    pub request_id: String,
    pub from: String,
    pub to: String,
    pub state: String,
    pub at_ms: i64,
}

impl Store {
    /// Another person's agent (`peer:person|`) has an ending here only when the message arrived: of any other, its sender is told by
    /// the replay's own notice.
    ///
    /// The held message `request_id` ended as `state`. Called while its row is still there; only a message held for another
    /// computer's agent is recorded, and the first ending stands.
    pub fn jekt_peer_end_record(&self, request_id: &str, state: &str, now_ms: i64) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        conn.execute(
            "INSERT OR IGNORE INTO db_jekt_peer_ends (request_id, from_agent, to_agent, state, at_ms)
             SELECT request_id, lower(source_agent), target_agent, ?2, ?3 FROM db_jekt_held
              WHERE request_id = ?1 AND target_uid LIKE 'peer:%' AND (target_uid NOT LIKE 'peer:person|%' OR ?2 = 'delivered') AND source_agent <> ''",
            params![request_id, state, now_ms],
        )?;
        // The hold can run out while the send is still waiting for its answer: an arrival, or a hand-over, replaces that
        // "expired", so its sender doesn't send the same thing again.
        if matches!(state, "delivered" | "passed on") {
            conn.execute("UPDATE db_jekt_peer_ends SET state = ?2, at_ms = ?3, told = 0 WHERE request_id = ?1 AND state = 'expired'", params![request_id, state, now_ms])?;
        }
        conn.execute("DELETE FROM db_jekt_peer_ends WHERE at_ms < ?1", params![now_ms - KEEP_MS])?;
        Ok(())
    }

    /// `from` was told that its message `request_id` to `to` is still being sent by the outbox, so it is owed the word that it
    /// arrived. Nothing is owed yet, and `jekt_peer_message` doesn't answer from this.
    pub fn jekt_peer_end_awaited(&self, request_id: &str, from: &str, to: &str, now_ms: i64) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        conn.execute(
            "INSERT OR IGNORE INTO db_jekt_peer_ends (request_id, from_agent, to_agent, state, at_ms, told) VALUES (?1, lower(?2), ?3, ?4, ?5, 1)",
            params![request_id, from, to, AWAITED, now_ms],
        )?;
        Ok(())
    }

    /// The messages whose arrival is awaited.
    pub fn jekt_peer_ends_awaited(&self) -> Result<Vec<String>, StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let mut stmt = conn.prepare("SELECT request_id FROM db_jekt_peer_ends WHERE state = ?1")?;
        let rows = stmt.query_map(params![AWAITED], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The awaited message `request_id` arrived, so its sender is owed that; or (`arrived` false) it ended some other way, which the
    /// outbox's own note tells.
    pub fn jekt_peer_end_awaited_over(&self, request_id: &str, arrived: bool, now_ms: i64) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        if arrived {
            conn.execute("UPDATE db_jekt_peer_ends SET state = 'delivered', at_ms = ?2, told = 0 WHERE request_id = ?1 AND state = ?3", params![request_id, now_ms, AWAITED])?;
        } else {
            conn.execute("DELETE FROM db_jekt_peer_ends WHERE request_id = ?1 AND state = ?2", params![request_id, AWAITED])?;
        }
        Ok(())
    }

    /// Endings whose sender has not been told, the oldest first, at most `per_sender` of each sender's: a sender that never takes
    /// another turn hides no other sender's.
    pub fn jekt_peer_ends_untold(&self, per_sender: usize) -> Result<Vec<PeerEnd>, StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let mut stmt = conn.prepare(
            "SELECT request_id, from_agent, to_agent, state, at_ms FROM
                (SELECT *, ROW_NUMBER() OVER (PARTITION BY from_agent ORDER BY at_ms) AS nth FROM db_jekt_peer_ends WHERE told = 0)
              WHERE nth <= ?1 ORDER BY at_ms",
        )?;
        let rows = stmt.query_map(params![i64::try_from(per_sender).unwrap_or(i64::MAX)], |r| {
            Ok(PeerEnd { request_id: r.get(0)?, from: r.get(1)?, to: r.get(2)?, state: r.get(3)?, at_ms: r.get(4)? })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The sender has been told that `request_id` ended as `state`. An ending that has changed since is still owed.
    pub fn jekt_peer_end_told(&self, request_id: &str, state: &str) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        conn.execute("UPDATE db_jekt_peer_ends SET told = 1 WHERE request_id = ?1 AND state = ?2", params![request_id, state])?;
        Ok(())
    }

    /// Where the message `request_id` that `from` sent stands, if it was held for another computer's agent: how it ended, or
    /// `held` with no time while it still waits. `None` for any other message, and for anyone but its sender.
    pub fn jekt_peer_message(&self, from: &str, request_id: &str) -> Result<Option<(String, String, Option<i64>)>, StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let ended: Option<(String, String, Option<i64>)> = conn
            .query_row("SELECT to_agent, state, at_ms FROM db_jekt_peer_ends WHERE request_id = ?1 AND from_agent = lower(?2) AND state <> ?3", params![request_id, from, AWAITED], |r| {
                Ok((r.get(0)?, r.get(1)?, Some(r.get(2)?)))
            })
            .optional()?;
        if ended.is_some() {
            return Ok(ended);
        }
        Ok(conn
            .query_row(
                "SELECT target_agent FROM db_jekt_held WHERE request_id = ?1 AND lower(source_agent) = lower(?2) AND target_uid LIKE 'peer:%' AND last_error NOT LIKE 'to tell|%'",
                params![request_id, from],
                |r| Ok((r.get(0)?, "held".to_string(), None)),
            )
            .optional()?)
    }
}
