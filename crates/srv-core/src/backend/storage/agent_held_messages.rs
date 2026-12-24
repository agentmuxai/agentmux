// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The messages a pane holds while its agent works (`agent.held-messages`), kept with the agent until srv takes them,
//! so a reload of the window, an update or a restart doesn't lose them. One row per message, by its id; in the channel
//! store beside `db_agents`, so it is carried by an upgrade and deleted with the agent (`agents/purge.rs`). Local only.

use rusqlite::{params, OptionalExtension};

use super::error::StoreError;
use super::store::Store;

/// Created on every open of the channel store (`migrations::run_object_schema`); additive, as the input history is.
pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS db_agent_held_messages (
    message_id   TEXT PRIMARY KEY,
    agent_id     TEXT NOT NULL,
    text         TEXT NOT NULL,
    attachments  TEXT NOT NULL,
    resend       INTEGER NOT NULL DEFAULT 0,
    queued_at_ms INTEGER NOT NULL,
    block_id     TEXT NOT NULL DEFAULT '',
    unsent       INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_agent_held_messages_agent ON db_agent_held_messages (agent_id);
";

/// One kept message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldMessage {
    pub message_id: String,
    pub text: String,
    /// JSON of the composer's attachment list.
    pub attachments: String,
    /// A Retry: the conversation already holds it, so its delivery records no second copy.
    pub resend: bool,
    /// When it was last kept, in ms since 1970. Read only: `held_message_add` takes the time itself.
    pub queued_at_ms: i64,
    /// The pane holding it.
    pub block_id: String,
    /// It couldn't be sent: it waits for the person, and never goes by itself.
    pub unsent: bool,
}

impl Store {
    /// Keep a held message. One already kept stays as it is but for its time, pane and whether it could be sent. `false`
    /// when there is no such agent.
    pub fn held_message_add(&self, agent_id: &str, message: &HeldMessage, now_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let known: Option<i64> =
            conn.query_row("SELECT 1 FROM db_agents WHERE id = ?1", params![agent_id], |r| r.get(0)).optional()?;
        if known.is_none() {
            return Ok(false);
        }
        conn.execute(
            "INSERT INTO db_agent_held_messages (message_id, agent_id, text, attachments, resend, queued_at_ms, block_id, unsent) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
             ON CONFLICT(message_id) DO UPDATE SET queued_at_ms = excluded.queued_at_ms, block_id = excluded.block_id, \
             unsent = excluded.unsent",
            params![message.message_id, agent_id, message.text, message.attachments, message.resend, now_ms, message.block_id, message.unsent],
        )?;
        Ok(true)
    }

    /// The agent's kept messages, oldest first.
    pub fn held_messages(&self, agent_id: &str) -> Result<Vec<HeldMessage>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT message_id, text, attachments, resend, queued_at_ms, block_id, unsent FROM db_agent_held_messages \
             WHERE agent_id = ?1 ORDER BY queued_at_ms, rowid",
        )?;
        let rows = stmt.query_map(params![agent_id], |r| {
            Ok(HeldMessage {
                message_id: r.get(0)?,
                text: r.get(1)?,
                attachments: r.get(2)?,
                resend: r.get(3)?,
                queued_at_ms: r.get(4)?,
                block_id: r.get(5)?,
                unsent: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Give a kept message to the pane `block_id`: the one holding it is gone.
    pub fn held_message_move(&self, message_id: &str, from: &str, to: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let moved = conn.execute(
            "UPDATE db_agent_held_messages SET block_id = ?3 WHERE message_id = ?1 AND block_id = ?2",
            params![message_id, from, to],
        )?;
        Ok(moved > 0)
    }

    /// The message couldn't be sent: it stays for the person. `false` when none was kept under the id.
    pub fn held_message_mark_unsent(&self, message_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let marked = conn.execute("UPDATE db_agent_held_messages SET unsent = 1 WHERE message_id = ?1", params![message_id])?;
        Ok(marked > 0)
    }

    /// Forget a kept message: srv took it, or it left the pane's queue. `false` when none was kept under the id.
    pub fn held_message_remove(&self, message_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let removed = conn.execute("DELETE FROM db_agent_held_messages WHERE message_id = ?1", params![message_id])?;
        Ok(removed > 0)
    }

    /// Whether a message is still kept under the id: then it has not gone to the agent.
    pub fn held_message_kept(&self, message_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let found: Option<i64> = conn
            .query_row("SELECT 1 FROM db_agent_held_messages WHERE message_id = ?1", params![message_id], |r| r.get(0))
            .optional()?;
        Ok(found.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store_with(agents: &[&str]) -> Store {
        let store = Store::open_in_memory().unwrap();
        for id in agents {
            store
                .conn()
                .lock()
                .unwrap()
                .execute("INSERT INTO db_agents (id, name, provider) VALUES (?1, 'A', 'claude')", params![id])
                .unwrap();
        }
        store
    }

    fn message(id: &str, text: &str) -> HeldMessage {
        HeldMessage { message_id: id.into(), text: text.into(), attachments: "[]".into(), resend: false, queued_at_ms: 0, block_id: String::new(), unsent: false }
    }

    #[test]
    fn deleting_an_agent_or_its_conversation_deletes_its_saved_messages() {
        let store = store_with(&["a", "b", "c"]);
        for (agent, id) in [("a", "m1"), ("b", "m2"), ("c", "m3")] {
            store.held_message_add(agent, &message(id, "hi"), 1).unwrap();
            store.held_message_mark_unsent(id).unwrap();
        }
        store.agent_def_delete("a").unwrap();
        store.instance_delete("b").unwrap();
        assert!(!store.held_message_kept("m1").unwrap() && !store.held_message_kept("m2").unwrap());
        assert!(store.held_messages("c").unwrap()[0].unsent, "another agent's stays, still unsent");
    }

    #[test]
    fn held_messages_are_kept_per_agent_oldest_first_until_removed() {
        let store = store_with(&["a", "b"]);
        assert!(store.held_message_add("a", &message("m1", "first"), 1).unwrap());
        assert!(store.held_message_add("a", &message("m2", "second"), 2).unwrap());
        assert!(store.held_message_add("b", &message("m3", "other"), 3).unwrap());
        // The same id again keeps its text and goes to the back, as in the pane it was sent from again; the same text
        // under another id is its own message.
        store.held_message_add("a", &message("m1", "changed"), 4).unwrap();
        store.held_message_add("a", &message("m4", "first"), 5).unwrap();
        let texts: Vec<String> = store.held_messages("a").unwrap().into_iter().map(|m| m.text).collect();
        assert_eq!(texts, ["second", "first", "first"]);
        store.held_message_remove("m1").unwrap();
        store.held_message_remove("unknown").unwrap();
        assert_eq!(store.held_messages("a").unwrap().len(), 2);
        assert_eq!(store.held_messages("b").unwrap().len(), 1);
    }

    #[test]
    fn a_kept_message_says_when_it_was_last_queued() {
        let store = store_with(&["a"]);
        store.held_message_add("a", &message("m1", "first"), 1_000).unwrap();
        assert_eq!(store.held_messages("a").unwrap()[0].queued_at_ms, 1_000);
        store.held_message_add("a", &message("m1", "first"), 9_000).unwrap();
        assert_eq!(store.held_messages("a").unwrap()[0].queued_at_ms, 9_000);
    }

    #[test]
    fn a_pane_with_no_defined_agent_keeps_nothing() {
        let store = store_with(&[]);
        assert!(!store.held_message_add("claude", &message("m1", "quick launch"), 1).unwrap());
        assert!(store.held_messages("claude").unwrap().is_empty());
    }
}
