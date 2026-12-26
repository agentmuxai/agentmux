// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The conversation an agent had on each account it was moved off, for a provider that keeps conversations in the account's
//! own folder (`server/account_episodes/conversations.rs`): an agent with no open pane has no other place to keep it. The
//! table is created on first use with no schema version bump (like `db_notice_state`): additive, an older build ignores it.

use rusqlite::params;

use super::error::StoreError;
use super::store::Store;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_agent_conversations (
        definition_id TEXT NOT NULL,
        account_id    TEXT NOT NULL,
        session_id    TEXT NOT NULL,
        PRIMARY KEY (definition_id, account_id)
    );";

impl Store {
    /// `session_id` is `definition_id`'s conversation on `account_id`, which it is leaving.
    pub fn conversation_left(&self, definition_id: &str, account_id: &str, session_id: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        conn.execute(
            "INSERT INTO db_agent_conversations (definition_id, account_id, session_id) VALUES (?1, ?2, ?3)
             ON CONFLICT(definition_id, account_id) DO UPDATE SET session_id = excluded.session_id",
            params![definition_id, account_id, session_id],
        )?;
        Ok(())
    }

    /// `(account id, session id)` for each account `definition_id` has left a conversation on.
    pub fn conversations_left(&self, definition_id: &str) -> Result<Vec<(String, String)>, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let mut stmt = conn.prepare("SELECT account_id, session_id FROM db_agent_conversations WHERE definition_id = ?1 ORDER BY account_id")?;
        let rows = stmt.query_map(params![definition_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_conversation_is_kept_per_agent_and_account() {
        let store = Store::open_in_memory().unwrap();
        store.conversation_left("a", "one", "s1").unwrap();
        store.conversation_left("a", "two", "s2").unwrap();
        store.conversation_left("a", "one", "s3").unwrap();
        store.conversation_left("b", "one", "s4").unwrap();
        assert_eq!(store.conversations_left("a").unwrap(), vec![("one".to_string(), "s3".to_string()), ("two".to_string(), "s2".to_string())]);
    }
}
