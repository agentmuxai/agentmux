// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which new agents have not yet introduced themselves: an agent made from a template is listed here, and leaves the
//! list the first time its introduction is put in front of the person's first message
//! (`SPEC_AGENT_FIRST_REPLY_INTRODUCTION_2026_12_09.md` section 4).
//!
//! Rows live in `db_agent_intro_pending`, created on first use without a schema bump (like `db_agent_cli_source` and
//! `db_jekt_seen`): additive, and reversible by dropping the table. An agent that exists before this table does is not in
//! it, so it never gets an introduction.

use rusqlite::params;

use super::error::StoreError;
use super::store::Store;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_agent_intro_pending (
        agent_id TEXT NOT NULL PRIMARY KEY,
        set_at   INTEGER NOT NULL
    );";

impl Store {
    /// List a newly made agent as not yet introduced. Listing it again changes nothing.
    pub fn agent_intro_set_pending(&self, agent_id: &str, now: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        conn.execute("INSERT OR IGNORE INTO db_agent_intro_pending (agent_id, set_at) VALUES (?1, ?2)", params![agent_id, now])?;
        Ok(())
    }

    /// Take the agent off the list; `true` when it was on it, so the introduction goes once however many callers ask.
    pub fn agent_intro_take(&self, agent_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let removed = conn.execute("DELETE FROM db_agent_intro_pending WHERE agent_id = ?1", params![agent_id])?;
        Ok(removed > 0)
    }

    /// Whether the agent is listed as not yet introduced.
    pub fn agent_intro_is_pending(&self, agent_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let found: Option<i64> =
            conn.query_row("SELECT 1 FROM db_agent_intro_pending WHERE agent_id = ?1", params![agent_id], |r| r.get(0)).ok();
        Ok(found.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        Store::open_in_memory().unwrap()
    }

    #[test]
    fn an_agent_that_was_never_listed_is_not_pending() {
        let s = store();
        assert!(!s.agent_intro_is_pending("agent-old").unwrap());
        assert!(!s.agent_intro_take("agent-old").unwrap(), "an existing agent has nothing to take");
    }

    #[test]
    fn a_new_agent_is_pending_until_its_introduction_is_taken_once() {
        let s = store();
        s.agent_intro_set_pending("agent-new", 1_000).unwrap();
        assert!(s.agent_intro_is_pending("agent-new").unwrap());
        assert!(s.agent_intro_take("agent-new").unwrap());
        assert!(!s.agent_intro_is_pending("agent-new").unwrap());
        assert!(!s.agent_intro_take("agent-new").unwrap(), "the second ask gets nothing");
    }

    #[test]
    fn listing_an_agent_twice_is_one_row() {
        let s = store();
        s.agent_intro_set_pending("agent-new", 1_000).unwrap();
        s.agent_intro_set_pending("agent-new", 2_000).unwrap();
        assert!(s.agent_intro_take("agent-new").unwrap());
        assert!(!s.agent_intro_take("agent-new").unwrap());
    }

    #[test]
    fn one_agent_leaving_the_list_leaves_the_others() {
        let s = store();
        s.agent_intro_set_pending("a", 1).unwrap();
        s.agent_intro_set_pending("b", 1).unwrap();
        assert!(s.agent_intro_take("a").unwrap());
        assert!(s.agent_intro_is_pending("b").unwrap());
    }
}
