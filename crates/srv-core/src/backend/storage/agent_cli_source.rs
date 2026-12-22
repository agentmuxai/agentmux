// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which copy of its harness's CLI an agent runs: AgentMux's own managed copy (the default for every agent), or the
//! copy already on this computer (an agent made from the picker's "On this computer (Omarchy)" group).
//!
//! Rows live in `db_agent_cli_source`, beside the agent definitions, created on first use without a schema bump (like
//! `db_skill_optout`): additive, and reversible by dropping the table, which makes every agent run the managed copy
//! again. An agent with no row, which is every agent that existed before this table, runs the managed copy.

use rusqlite::params;

use super::error::StoreError;
use super::store::Store;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_agent_cli_source (
        agent_id TEXT NOT NULL PRIMARY KEY,
        source TEXT NOT NULL
    );";

/// The wire and stored word for [`AgentCliSource::System`].
pub const CLI_SOURCE_SYSTEM: &str = "system";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AgentCliSource {
    /// AgentMux's own installed, pinned copy.
    #[default]
    Managed,
    /// The copy on this computer's PATH, which AgentMux reads and never changes or installs.
    System,
}

impl AgentCliSource {
    /// The request word for a source: `None` or `"managed"` is the default; `"system"` is the computer's own copy.
    pub fn parse(word: Option<&str>) -> Result<Self, String> {
        match word.map(str::trim) {
            None | Some("") | Some("managed") => Ok(AgentCliSource::Managed),
            Some(CLI_SOURCE_SYSTEM) => Ok(AgentCliSource::System),
            Some(other) => Err(format!("cli_source must be \"managed\" or \"system\", not {other:?}")),
        }
    }
}

impl Store {
    /// The CLI source of an agent: the managed copy unless a row says `system`. A read that fails is the managed copy too, so
    /// an agent never runs a copy it was not given.
    pub fn agent_cli_source_get(&self, agent_id: &str) -> AgentCliSource {
        let conn = self.conn.lock().unwrap();
        if conn.execute_batch(SCHEMA).is_err() {
            return AgentCliSource::Managed;
        }
        let source: Option<String> = conn
            .query_row("SELECT source FROM db_agent_cli_source WHERE agent_id = ?1", params![agent_id], |r| r.get(0))
            .ok();
        match source.as_deref() {
            Some(CLI_SOURCE_SYSTEM) => AgentCliSource::System,
            _ => AgentCliSource::Managed,
        }
    }

    /// Set an agent's CLI source. The managed copy, the default, is no row.
    pub fn agent_cli_source_set(&self, agent_id: &str, source: AgentCliSource) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        match source {
            AgentCliSource::Managed => {
                conn.execute("DELETE FROM db_agent_cli_source WHERE agent_id = ?1", params![agent_id])?;
            }
            AgentCliSource::System => {
                conn.execute(
                    "INSERT INTO db_agent_cli_source (agent_id, source) VALUES (?1, ?2)
                     ON CONFLICT(agent_id) DO UPDATE SET source = excluded.source",
                    params![agent_id, CLI_SOURCE_SYSTEM],
                )?;
            }
        }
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
    fn an_agent_with_no_row_runs_the_managed_copy() {
        let store = store();
        assert_eq!(store.agent_cli_source_get("anyone"), AgentCliSource::Managed);
    }

    #[test]
    fn existing_agents_keep_the_managed_copy_when_another_agent_is_set_to_system() {
        let store = store();
        let mut old = crate::backend::storage::agents::test_agent_def("old-agent", "Old", "claude", "host", 1, "");
        store.agent_def_insert(&mut old).unwrap();
        store.agent_cli_source_set("new-agent", AgentCliSource::System).unwrap();
        assert_eq!(store.agent_cli_source_get("new-agent"), AgentCliSource::System);
        assert_eq!(store.agent_cli_source_get(&old.id), AgentCliSource::Managed);
    }

    #[test]
    fn setting_it_back_to_managed_removes_the_row() {
        let store = store();
        store.agent_cli_source_set("a", AgentCliSource::System).unwrap();
        store.agent_cli_source_set("a", AgentCliSource::System).unwrap();
        store.agent_cli_source_set("a", AgentCliSource::Managed).unwrap();
        assert_eq!(store.agent_cli_source_get("a"), AgentCliSource::Managed);
        let rows: i64 = store.conn.lock().unwrap().query_row("SELECT COUNT(*) FROM db_agent_cli_source", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 0);
    }

    #[test]
    fn dropping_the_table_puts_every_agent_back_on_the_managed_copy() {
        let store = store();
        store.agent_cli_source_set("a", AgentCliSource::System).unwrap();
        store.conn.lock().unwrap().execute_batch("DROP TABLE db_agent_cli_source;").unwrap();
        assert_eq!(store.agent_cli_source_get("a"), AgentCliSource::Managed);
    }

    #[test]
    fn deleting_an_agent_takes_its_row_so_a_later_agent_of_the_same_id_starts_on_the_managed_copy() {
        let store = store();
        let mut def = crate::backend::storage::agents::test_agent_def("moved-agent", "Mover", "claude", "host", 1, "");
        store.agent_def_insert(&mut def).unwrap();
        store.agent_cli_source_set(&def.id, AgentCliSource::System).unwrap();
        store.agent_def_delete(&def.id).unwrap();
        assert_eq!(store.agent_cli_source_get(&def.id), AgentCliSource::Managed);
    }

    #[test]
    fn the_request_word_is_managed_or_system_and_nothing_else() {
        assert_eq!(AgentCliSource::parse(None), Ok(AgentCliSource::Managed));
        assert_eq!(AgentCliSource::parse(Some("")), Ok(AgentCliSource::Managed));
        assert_eq!(AgentCliSource::parse(Some("managed")), Ok(AgentCliSource::Managed));
        assert_eq!(AgentCliSource::parse(Some(" system ")), Ok(AgentCliSource::System));
        assert!(AgentCliSource::parse(Some("/usr/bin/claude")).is_err(), "a path is not a source");
    }
}
