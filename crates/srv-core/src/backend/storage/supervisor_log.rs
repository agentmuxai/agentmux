// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Supervisor's decision log: one row per decision it takes about an agent, kept for 14 days. A pane's own
//! `supervisor:state` keeps the last ten for its chip; this is the record Swarm and an agent read for more than that.
//!
//! Rows live in `db_supervisor_log`, created on first use without a schema bump (like `db_agent_intro_pending`):
//! additive, and reversible by dropping the table. Reasons and next steps are the judge's one-line words about the
//! agent's work, already clipped; the digest it read is never stored.
//!
//! The daily count of judge calls (`db_supervisor_judge_day`) is kept beside it, for the caps the person sets.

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

const DAY_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_supervisor_judge_day (
        day      INTEGER NOT NULL,
        agent_id TEXT NOT NULL,
        calls    INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (day, agent_id)
    );";

/// How many days of counts are kept.
const DAY_RETENTION: i64 = 7;

/// The judge calls made on one day: by one agent, and by all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct JudgeDay {
    pub agent: u32,
    pub fleet: u32,
}

/// What asking for one more judge call came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JudgeTake {
    /// Counted: the totals now.
    Taken(JudgeDay),
    /// Not counted: the fleet's cap is reached (its totals).
    FleetCapped(JudgeDay),
    /// Not counted: this agent's cap is reached (its totals).
    AgentCapped(JudgeDay),
}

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

    /// Count one more judge call by `agent_id` on `day` (the UTC day number) unless a cap is reached (0 is no cap). The check
    /// and the count are one step, so two judgements at once cannot both take the last call.
    pub fn supervisor_judge_take(&self, day: i64, agent_id: &str, fleet_cap: u32, agent_cap: u32) -> Result<JudgeTake, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(DAY_SCHEMA)?;
        let now = Self::judge_day_totals(&conn, day, agent_id)?;
        if fleet_cap > 0 && now.fleet >= fleet_cap {
            return Ok(JudgeTake::FleetCapped(now));
        }
        if agent_cap > 0 && now.agent >= agent_cap {
            return Ok(JudgeTake::AgentCapped(now));
        }
        conn.execute(
            "INSERT INTO db_supervisor_judge_day (day, agent_id, calls) VALUES (?1, ?2, 1) ON CONFLICT(day, agent_id) DO UPDATE SET calls = calls + 1",
            params![day, agent_id],
        )?;
        conn.execute("DELETE FROM db_supervisor_judge_day WHERE day < ?1", params![day - DAY_RETENTION])?;
        Ok(JudgeTake::Taken(JudgeDay { agent: now.agent + 1, fleet: now.fleet + 1 }))
    }

    /// Take back a call counted by [`Store::supervisor_judge_take`] that never ran.
    pub fn supervisor_judge_give_back(&self, day: i64, agent_id: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(DAY_SCHEMA)?;
        conn.execute("UPDATE db_supervisor_judge_day SET calls = MAX(calls - 1, 0) WHERE day = ?1 AND agent_id = ?2", params![day, agent_id])?;
        Ok(())
    }

    /// The judge calls made on `day`.
    pub fn supervisor_judge_day(&self, day: i64, agent_id: &str) -> Result<JudgeDay, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(DAY_SCHEMA)?;
        Self::judge_day_totals(&conn, day, agent_id)
    }

    fn judge_day_totals(conn: &rusqlite::Connection, day: i64, agent_id: &str) -> Result<JudgeDay, StoreError> {
        let agent: i64 = conn
            .query_row("SELECT COALESCE(SUM(calls), 0) FROM db_supervisor_judge_day WHERE day = ?1 AND agent_id = ?2", params![day, agent_id], |r| r.get(0))?;
        let fleet: i64 = conn.query_row("SELECT COALESCE(SUM(calls), 0) FROM db_supervisor_judge_day WHERE day = ?1", params![day], |r| r.get(0))?;
        Ok(JudgeDay { agent: agent.max(0) as u32, fleet: fleet.max(0) as u32 })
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
    fn a_judge_call_is_counted_per_agent_and_fleet_and_stops_at_each_cap() {
        let s = Store::open_in_memory().unwrap();
        let take = |agent: &str, fleet: u32, per: u32| s.supervisor_judge_take(5, agent, fleet, per).unwrap();
        assert_eq!(take("a", 3, 2), JudgeTake::Taken(JudgeDay { agent: 1, fleet: 1 }));
        assert_eq!(take("a", 3, 2), JudgeTake::Taken(JudgeDay { agent: 2, fleet: 2 }));
        assert_eq!(take("a", 3, 2), JudgeTake::AgentCapped(JudgeDay { agent: 2, fleet: 2 }), "a's own cap");
        assert_eq!(take("b", 3, 2), JudgeTake::Taken(JudgeDay { agent: 1, fleet: 3 }));
        assert_eq!(take("c", 3, 2), JudgeTake::FleetCapped(JudgeDay { agent: 0, fleet: 3 }), "the fleet's cap");
        assert!(matches!(take("c", 0, 0), JudgeTake::Taken(_)), "0 is no cap");
        assert_eq!(s.supervisor_judge_take(6, "a", 3, 2).unwrap(), JudgeTake::Taken(JudgeDay { agent: 1, fleet: 1 }), "a new day starts at none");
    }

    #[test]
    fn a_judge_call_that_never_ran_is_given_back_and_old_days_are_dropped() {
        let s = Store::open_in_memory().unwrap();
        s.supervisor_judge_take(5, "a", 0, 0).unwrap();
        s.supervisor_judge_take(5, "a", 0, 0).unwrap();
        s.supervisor_judge_give_back(5, "a").unwrap();
        assert_eq!(s.supervisor_judge_day(5, "a").unwrap(), JudgeDay { agent: 1, fleet: 1 });
        s.supervisor_judge_give_back(5, "a").unwrap();
        s.supervisor_judge_give_back(5, "a").unwrap();
        assert_eq!(s.supervisor_judge_day(5, "a").unwrap(), JudgeDay::default(), "never below none");
        s.supervisor_judge_take(5, "a", 0, 0).unwrap();
        s.supervisor_judge_take(5 + DAY_RETENTION + 1, "a", 0, 0).unwrap();
        assert_eq!(s.supervisor_judge_day(5, "a").unwrap(), JudgeDay::default(), "dropped with the next day's first call");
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
