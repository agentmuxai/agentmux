// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Supervisor's decision log: one row per decision it takes about an agent, kept for 14 days. A pane's own
//! `supervisor:state` keeps the last ten for its chip; this is the record Swarm and an agent read for more than that.
//!
//! Rows live in `db_supervisor_log`, created on first use without a schema bump (like `db_agent_intro_pending`):
//! additive, and reversible by dropping the table. Reasons and next steps are the judge's one-line words about the
//! agent's work, already clipped; the digest it read is never stored.

use rusqlite::params;

use super::error::StoreError;
use super::store::Store;

/// How long a decision is kept.
pub const RETENTION_MS: i64 = 14 * 24 * 60 * 60 * 1000;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_supervisor_log (
        id         INTEGER PRIMARY KEY AUTOINCREMENT,
        at_ms      INTEGER NOT NULL,
        agent_id   TEXT NOT NULL,
        block_id   TEXT NOT NULL,
        turn_id    INTEGER NOT NULL DEFAULT 0,
        mode       TEXT NOT NULL,
        outcome    TEXT NOT NULL,
        verdict    TEXT NOT NULL DEFAULT '',
        reason     TEXT NOT NULL DEFAULT '',
        next_step  TEXT NOT NULL DEFAULT '',
        runner     TEXT NOT NULL DEFAULT '',
        model      TEXT NOT NULL DEFAULT '',
        tokens_in  INTEGER NOT NULL DEFAULT 0,
        tokens_out INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX IF NOT EXISTS idx_supervisor_log_agent ON db_supervisor_log (agent_id, at_ms);
    CREATE INDEX IF NOT EXISTS idx_supervisor_log_at ON db_supervisor_log (at_ms);";

/// One decision.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SupervisorLogRow {
    /// Set by the store; ignored on add.
    pub id: i64,
    pub at_ms: i64,
    /// The agent's definition id (`agentId`): the same across its panes and restarts.
    pub agent_id: String,
    pub block_id: String,
    /// The turn the decision was about; 0 when it was about none (a mode change).
    pub turn_id: i64,
    /// `steady` or `drive`, or `off` for the change that turned it off.
    pub mode: String,
    /// What came of it: `sent`, `blocked`, `waited`, `done`, `no_verdict`, `stopped` or `mode_set`.
    pub outcome: String,
    /// The judge's verdict, empty when none was asked.
    pub verdict: String,
    /// The reason, or for a block why it did not go on.
    pub reason: String,
    pub next_step: String,
    /// What ran the judge and on which model; empty when none did.
    pub runner: String,
    pub model: String,
    pub tokens_in: i64,
    pub tokens_out: i64,
}

const COLS: &str = "id, at_ms, agent_id, block_id, turn_id, mode, outcome, verdict, reason, next_step, runner, model, tokens_in, tokens_out";

fn row_of(r: &rusqlite::Row<'_>) -> rusqlite::Result<SupervisorLogRow> {
    Ok(SupervisorLogRow {
        id: r.get(0)?,
        at_ms: r.get(1)?,
        agent_id: r.get(2)?,
        block_id: r.get(3)?,
        turn_id: r.get(4)?,
        mode: r.get(5)?,
        outcome: r.get(6)?,
        verdict: r.get(7)?,
        reason: r.get(8)?,
        next_step: r.get(9)?,
        runner: r.get(10)?,
        model: r.get(11)?,
        tokens_in: r.get(12)?,
        tokens_out: r.get(13)?,
    })
}

impl Store {
    /// Record a decision, and drop the ones older than [`RETENTION_MS`].
    pub fn supervisor_log_add(&self, row: &SupervisorLogRow) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        conn.execute(
            "INSERT INTO db_supervisor_log (at_ms, agent_id, block_id, turn_id, mode, outcome, verdict, reason, next_step, runner, model, tokens_in, tokens_out)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                row.at_ms, row.agent_id, row.block_id, row.turn_id, row.mode, row.outcome, row.verdict, row.reason, row.next_step, row.runner, row.model,
                row.tokens_in, row.tokens_out
            ],
        )?;
        conn.execute("DELETE FROM db_supervisor_log WHERE at_ms < ?1", params![row.at_ms.saturating_sub(RETENTION_MS)])?;
        Ok(())
    }

    /// The decisions about `agent_id` (every agent's when `None`) at or after `since_ms`, newest first, at most `limit`.
    pub fn supervisor_log_list(&self, agent_id: Option<&str>, since_ms: i64, limit: usize) -> Result<Vec<SupervisorLogRow>, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let limit = limit.clamp(1, 500) as i64;
        let rows = match agent_id {
            Some(agent) => {
                let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM db_supervisor_log WHERE agent_id = ?1 AND at_ms >= ?2 ORDER BY at_ms DESC, id DESC LIMIT ?3"))?;
                let rows = stmt.query_map(params![agent, since_ms, limit], row_of)?;
                rows.collect::<Result<Vec<_>, _>>()?
            }
            None => {
                let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM db_supervisor_log WHERE at_ms >= ?1 ORDER BY at_ms DESC, id DESC LIMIT ?2"))?;
                let rows = stmt.query_map(params![since_ms, limit], row_of)?;
                rows.collect::<Result<Vec<_>, _>>()?
            }
        };
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(agent: &str, at_ms: i64, outcome: &str) -> SupervisorLogRow {
        SupervisorLogRow {
            at_ms,
            agent_id: agent.to_string(),
            block_id: format!("block-{agent}"),
            turn_id: 7,
            mode: "steady".to_string(),
            outcome: outcome.to_string(),
            verdict: "continue".to_string(),
            reason: "It stopped to check in.".to_string(),
            next_step: "Run the tests.".to_string(),
            runner: "claude-haiku".to_string(),
            model: "claude-haiku-5-5".to_string(),
            tokens_in: 3000,
            tokens_out: 90,
            ..Default::default()
        }
    }

    #[test]
    fn a_decision_is_read_back_whole_newest_first() {
        let s = Store::open_in_memory().unwrap();
        s.supervisor_log_add(&row("a", 1_000, "sent")).unwrap();
        s.supervisor_log_add(&row("a", 2_000, "blocked")).unwrap();
        let got = s.supervisor_log_list(Some("a"), 0, 10).unwrap();
        assert_eq!(got.iter().map(|r| r.outcome.as_str()).collect::<Vec<_>>(), ["blocked", "sent"]);
        assert_eq!(SupervisorLogRow { id: 0, ..got[1].clone() }, row("a", 1_000, "sent"));
    }

    #[test]
    fn one_agents_decisions_are_not_another_s_and_since_and_limit_cut_the_list() {
        let s = Store::open_in_memory().unwrap();
        for (agent, at) in [("a", 1_000), ("b", 1_500), ("a", 2_000), ("a", 3_000)] {
            s.supervisor_log_add(&row(agent, at, "sent")).unwrap();
        }
        assert_eq!(s.supervisor_log_list(Some("b"), 0, 10).unwrap().len(), 1);
        assert_eq!(s.supervisor_log_list(None, 0, 10).unwrap().len(), 4);
        assert_eq!(s.supervisor_log_list(Some("a"), 2_000, 10).unwrap().iter().map(|r| r.at_ms).collect::<Vec<_>>(), [3_000, 2_000]);
        assert_eq!(s.supervisor_log_list(Some("a"), 0, 1).unwrap().len(), 1);
        assert!(s.supervisor_log_list(Some("nobody"), 0, 10).unwrap().is_empty());
    }

    #[test]
    fn a_decision_older_than_fourteen_days_is_dropped_when_a_new_one_is_added() {
        let s = Store::open_in_memory().unwrap();
        s.supervisor_log_add(&row("a", 1_000, "sent")).unwrap();
        s.supervisor_log_add(&row("a", 1_000 + RETENTION_MS - 1, "sent")).unwrap();
        assert_eq!(s.supervisor_log_list(Some("a"), 0, 10).unwrap().len(), 2, "still inside the window");
        s.supervisor_log_add(&row("a", 1_000 + RETENTION_MS + 1, "sent")).unwrap();
        let at: Vec<i64> = s.supervisor_log_list(Some("a"), 0, 10).unwrap().iter().map(|r| r.at_ms).collect();
        assert_eq!(at, [1_000 + RETENTION_MS + 1, 1_000 + RETENTION_MS - 1]);
    }
}
