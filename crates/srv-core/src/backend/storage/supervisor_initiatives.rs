// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where the Supervisor keeps initiatives and each agent's look clock
//! (`SPEC_SWARM_SUPERVISOR_INITIATIVES_2026_12_24.md` I1, I6). Both belong to the agent, not to a pane, so they are keyed
//! by the agent's definition id and outlive the pane, a restart and an upgrade. The rows are JSON
//! (`supervisor::initiative` reads them), in tables made on first use without a schema bump, like the decision log:
//! additive, and reversible by dropping the tables.

use rusqlite::{params, OptionalExtension};

use super::error::StoreError;
use super::store::Store;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_supervisor_initiative (
        id       TEXT PRIMARY KEY,
        agent_id TEXT NOT NULL,
        body     TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_supervisor_initiative_agent ON db_supervisor_initiative (agent_id);
    CREATE TABLE IF NOT EXISTS db_supervisor_initiative_look (
        agent_id TEXT PRIMARY KEY,
        body     TEXT NOT NULL
    );";

impl Store {
    /// Add an initiative, or replace the one with this `id`.
    pub fn supervisor_initiative_put(&self, id: &str, agent_id: &str, body: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        conn.execute(
            "INSERT INTO db_supervisor_initiative (id, agent_id, body) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET agent_id = ?2, body = ?3",
            params![id, agent_id, body],
        )?;
        Ok(())
    }

    /// Rewrite the row `id` with what `edit` makes of it, in one step. Nothing for a row that is gone or that `edit` leaves.
    pub fn supervisor_initiative_update(&self, id: &str, edit: impl FnOnce(&str) -> Option<String>) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let body = conn
            .query_row("SELECT body FROM db_supervisor_initiative WHERE id = ?1", params![id], |r| r.get::<_, String>(0))
            .optional()?;
        if let Some(next) = body.and_then(|body| edit(&body)) {
            conn.execute("UPDATE db_supervisor_initiative SET body = ?2 WHERE id = ?1", params![id, next])?;
        }
        Ok(())
    }

    /// The initiatives of one agent, oldest first.
    pub fn supervisor_initiative_list(&self, agent_id: &str) -> Result<Vec<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let mut stmt = conn.prepare("SELECT body FROM db_supervisor_initiative WHERE agent_id = ?1 ORDER BY rowid")?;
        let rows = stmt.query_map(params![agent_id], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// The agents that have any initiative.
    pub fn supervisor_initiative_agents(&self) -> Result<Vec<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let mut stmt = conn.prepare("SELECT DISTINCT agent_id FROM db_supervisor_initiative ORDER BY agent_id")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// The look clock of one agent, when it has one.
    pub fn supervisor_initiative_look(&self, agent_id: &str) -> Result<Option<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let body = conn
            .query_row("SELECT body FROM db_supervisor_initiative_look WHERE agent_id = ?1", params![agent_id], |r| r.get::<_, String>(0))
            .optional()?;
        Ok(body)
    }

    pub fn supervisor_initiative_look_put(&self, agent_id: &str, body: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        conn.execute(
            "INSERT INTO db_supervisor_initiative_look (agent_id, body) VALUES (?1, ?2)
             ON CONFLICT(agent_id) DO UPDATE SET body = ?2",
            params![agent_id, body],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_initiative_is_kept_per_agent_and_replaced_by_its_id() {
        let s = Store::open_in_memory().unwrap();
        assert!(s.supervisor_initiative_agents().unwrap().is_empty());
        s.supervisor_initiative_put("1", "a", "one").unwrap();
        s.supervisor_initiative_put("2", "b", "two").unwrap();
        s.supervisor_initiative_put("3", "a", "three").unwrap();
        s.supervisor_initiative_put("1", "a", "one again").unwrap();
        assert_eq!(s.supervisor_initiative_list("a").unwrap(), ["one again", "three"]);
        assert_eq!(s.supervisor_initiative_agents().unwrap(), ["a", "b"]);
    }

    #[test]
    fn a_look_clock_is_kept_per_agent() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.supervisor_initiative_look("a").unwrap(), None);
        s.supervisor_initiative_look_put("a", "x").unwrap();
        s.supervisor_initiative_look_put("a", "y").unwrap();
        assert_eq!(s.supervisor_initiative_look("a").unwrap().as_deref(), Some("y"));
    }
}
