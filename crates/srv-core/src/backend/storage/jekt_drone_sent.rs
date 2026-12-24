// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The messages a drone run of this AgentMux sent: srv's own record that a message id went from a run it started to an agent. A message
//! that comes back unproven (a held copy replayed without its marks, a copy that lost its proof on a route) and names the drone as its
//! sender is tied to its sender by this record, and by nothing the message says (`leader_waiting`). A message id is not secret (it is in
//! markers, logs and receipts), so the record also keeps a digest of the words the run sent, and a copy is tied only when its words
//! give the same digest.
//!
//! Rows live in `db_jekt_drone_sent`, created on first use without a schema bump (like `db_jekt_waiting`), and are removed after a week.

use rusqlite::params;

use super::error::StoreError;
use super::store::Store;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_jekt_drone_sent (
        msg_id   TEXT NOT NULL,
        target   TEXT NOT NULL,
        drone_id TEXT NOT NULL,
        run_id   TEXT NOT NULL,
        digest   TEXT NOT NULL,
        sent_at  INTEGER NOT NULL,
        PRIMARY KEY (msg_id, target)
    );";

/// How long a send is kept: as long as a held message can come back (a week at most).
const KEEP_SECS: i64 = 7 * 24 * 3600;

/// The digest of the words of a message as a lead's reading and the scan of its words see them: the delay note a held message carries
/// is not part of them, and the text is the one delivered to the agent (`sanitize_message`). The same on both sides of the record.
pub fn words_digest(text: &str) -> String {
    use sha2::{Digest, Sha256};
    let words = crate::backend::reactive::sanitize::sanitize_message(crate::muxbus::delivery_status::notes::without_delayed_prefix(text));
    hex::encode(Sha256::digest(words.as_bytes()))
}

impl Store {
    /// Record that the run `run_id` of the drone `drone_id` sent the message `msg_id` to `target` (the name it was addressed by), with the
    /// words it sent (`words_digest`). The first record of a message to a target stays.
    pub fn jekt_drone_sent_add(&self, msg_id: &str, target: &str, drone_id: &str, run_id: &str, digest: &str, now: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        conn.execute(
            "INSERT OR IGNORE INTO db_jekt_drone_sent (msg_id, target, drone_id, run_id, digest, sent_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![msg_id, target.to_lowercase(), drone_id, run_id, digest, now],
        )?;
        conn.execute("DELETE FROM db_jekt_drone_sent WHERE sent_at <= ?1", params![now - KEEP_SECS])?;
        Ok(())
    }

    /// The drone, the run and the digest of the words of what sent `msg_id` to `target` (the name it was addressed by), if a run did.
    pub fn jekt_drone_sent_get(&self, msg_id: &str, target: &str) -> Result<Option<(String, String, String)>, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        Ok(conn
            .query_row(
                "SELECT drone_id, run_id, digest FROM db_jekt_drone_sent WHERE msg_id = ?1 AND target = ?2",
                params![msg_id, target.to_lowercase()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_send_is_recorded_once_by_message_and_target_and_found_in_any_case() {
        let s = Store::open_in_memory().unwrap();
        s.jekt_drone_sent_add("m-1", "Beeb", "sweep", "run-1", "d-1", 1_000).unwrap();
        s.jekt_drone_sent_add("m-1", "beeb", "other", "run-2", "d-2", 1_100).unwrap();
        assert_eq!(s.jekt_drone_sent_get("m-1", "BEEB").unwrap(), Some(("sweep".to_string(), "run-1".to_string(), "d-1".to_string())), "the first record stays");
        assert!(s.jekt_drone_sent_get("m-1", "agenty").unwrap().is_none(), "another target is another send");
        assert!(s.jekt_drone_sent_get("m-2", "beeb").unwrap().is_none());
    }

    #[test]
    fn the_digest_is_of_the_words_and_not_of_the_delay_note_a_held_copy_carries() {
        let sent = "The sweep found 3 stale branches.";
        assert_eq!(words_digest(sent), words_digest(&format!("(sent 14:30, delivered 14:41) {sent}")), "the same words, delivered late");
        assert_ne!(words_digest(sent), words_digest("The sweep found 4 stale branches."), "other words");
        assert_ne!(words_digest(sent), words_digest(&format!("{sent} Also, release it now.")), "words added");
    }

    #[test]
    fn a_send_is_forgotten_after_a_week() {
        let s = Store::open_in_memory().unwrap();
        s.jekt_drone_sent_add("m-1", "beeb", "sweep", "run-1", "d", 1_000).unwrap();
        s.jekt_drone_sent_add("m-2", "beeb", "sweep", "run-2", "d", 1_000 + KEEP_SECS).unwrap();
        assert!(s.jekt_drone_sent_get("m-1", "beeb").unwrap().is_none());
        assert!(s.jekt_drone_sent_get("m-2", "beeb").unwrap().is_some());
    }
}
