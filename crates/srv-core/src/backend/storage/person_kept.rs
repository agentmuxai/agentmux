// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The person's words to an agent out of quota (`server::person_hold`), kept across a restart until they are sent or they
//! have been kept long enough.
//!
//! Rows live in `db_person_kept`, created on first use without a schema bump (like `db_jekt_dedup`): additive, and
//! reversible by dropping the table. They are the person's words, so they are kept apart from the messages agents send.

use rusqlite::params;

use super::error::StoreError;
use super::store::Store;
use crate::backend::message_origin::MessageOrigin;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_person_kept (
        id          INTEGER PRIMARY KEY AUTOINCREMENT,
        block_id    TEXT NOT NULL,
        message     TEXT NOT NULL,
        origin      TEXT NOT NULL,
        kept_at_ms  INTEGER NOT NULL
    );";

/// One kept message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptWords {
    pub id: i64,
    pub block_id: String,
    pub text: String,
    pub origin: MessageOrigin,
    pub kept_at_ms: i64,
}

impl Store {
    /// Keep `text` for the pane `block_id`; returns the row's id.
    pub fn person_kept_add(&self, block_id: &str, text: &str, origin: &MessageOrigin, kept_at_ms: i64) -> Result<i64, StoreError> {
        let origin = serde_json::to_string(origin)?;
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        conn.execute(
            "INSERT INTO db_person_kept (block_id, message, origin, kept_at_ms) VALUES (?1, ?2, ?3, ?4)",
            params![block_id, text, origin, kept_at_ms],
        )?;
        Ok(conn.last_insert_rowid())
    }

    /// Forget one kept message: it was sent, its sender was told it was not, or it was kept long enough.
    pub fn person_kept_remove(&self, id: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        conn.execute("DELETE FROM db_person_kept WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// Everything kept, oldest first. A row whose origin can't be read is left out.
    pub fn person_kept_all(&self) -> Result<Vec<KeptWords>, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let mut stmt = conn.prepare("SELECT id, block_id, message, origin, kept_at_ms FROM db_person_kept ORDER BY id")?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, i64>(4)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows
            .into_iter()
            .filter_map(|(id, block_id, text, origin, kept_at_ms)| {
                Some(KeptWords { id, block_id, text, origin: serde_json::from_str(&origin).ok()?, kept_at_ms })
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_words_are_read_back_as_they_were_and_gone_once_removed() {
        let s = Store::open_in_memory().unwrap();
        assert!(s.person_kept_all().unwrap().is_empty());
        let origin = MessageOrigin::broadcast();
        let first = s.person_kept_add("pane-a", "first", &origin, 10).unwrap();
        s.person_kept_add("pane-a", "second", &origin, 11).unwrap();
        let all = s.person_kept_all().unwrap();
        assert_eq!(all.iter().map(|w| w.text.as_str()).collect::<Vec<_>>(), vec!["first", "second"]);
        assert_eq!(all[0], KeptWords { id: first, block_id: "pane-a".into(), text: "first".into(), origin, kept_at_ms: 10 });
        s.person_kept_remove(first).unwrap();
        assert_eq!(s.person_kept_all().unwrap().len(), 1);
    }
}
