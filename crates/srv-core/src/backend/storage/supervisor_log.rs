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

/// The judge calls and continuations of the last hour, kept so a restart does not reset the hourly limit.
const HOUR_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_supervisor_hour (
        ticket   INTEGER PRIMARY KEY,
        at_ms    INTEGER NOT NULL
    );";

/// Columns added after the table first shipped: each is added to a log made without it, so no row is lost. An older build
/// reads and writes the columns it knows and leaves these at their defaults.
const ADDED_COLUMNS: &[(&str, &str)] = &[
    ("account", "TEXT NOT NULL DEFAULT ''"),
    ("started_by", "TEXT NOT NULL DEFAULT ''"),
    ("held_task", "INTEGER"),
    ("followed", "INTEGER"),
];

/// The log table, made or brought up to date.
fn ensure_log(conn: &rusqlite::Connection) -> Result<(), StoreError> {
    conn.execute_batch(SCHEMA)?;
    let mut stmt = conn.prepare("SELECT name FROM pragma_table_info('db_supervisor_log')")?;
    let have = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
    for (name, kind) in ADDED_COLUMNS {
        if !have.iter().any(|h| h == name) {
            conn.execute_batch(&format!("ALTER TABLE db_supervisor_log ADD COLUMN {name} {kind}"))?;
        }
    }
    Ok(())
}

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
    /// Whose sign-in a Claude judge ran on (an agent's id, or "its own sign-in"); empty for a route or a local model.
    pub account: String,
    /// What started the turn (`user`, `agent`, `service`, ...); empty when the ledger did not say.
    pub started_by: String,
    /// Whether the agent held a Kanban task; `None` in a row from before it was recorded.
    pub held_task: Option<bool>,
    /// For a continuation: the tool calls of the turn it started that were work; `None` until that turn ended.
    pub followed: Option<i64>,
}

/// How many decisions of one kind an agent has: a judged verdict, or no verdict (`outcome` `no_verdict`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogCount {
    pub agent_id: String,
    pub outcome: String,
    pub verdict: String,
    pub n: u32,
}

/// What the Supervisor judged about one agent over a window: the verdicts it gave and the turns it could not judge.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentHealth {
    pub agent_id: String,
    pub continued: u32,
    pub waiting: u32,
    pub done: u32,
    pub needs_user: u32,
    pub blocked: u32,
    pub no_verdict: u32,
}

impl AgentHealth {
    /// Turns the judge was asked about: a verdict, or none.
    pub fn judged(&self) -> u32 {
        self.continued + self.waiting + self.done + self.needs_user + self.blocked + self.no_verdict
    }

    /// The share of those that came out with no verdict (0 when none was asked).
    pub fn no_verdict_rate(&self) -> f64 {
        match self.judged() {
            0 => 0.0,
            n => f64::from(self.no_verdict) / f64::from(n),
        }
    }

    fn add(&mut self, count: &LogCount) {
        let slot = match (count.outcome.as_str(), count.verdict.as_str()) {
            ("no_verdict", _) => &mut self.no_verdict,
            (_, "continue") => &mut self.continued,
            (_, "waiting") => &mut self.waiting,
            (_, "done") => &mut self.done,
            (_, "needs_user") => &mut self.needs_user,
            (_, "blocked") => &mut self.blocked,
            // A mode change, a Stop, a pause at a cap: not a judgement.
            _ => return,
        };
        *slot += count.n;
    }
}

/// The counts folded into one [`AgentHealth`] per agent, the agent with the most turns not judged first.
pub fn health_of(counts: &[LogCount]) -> Vec<AgentHealth> {
    let mut by_agent: std::collections::BTreeMap<&str, AgentHealth> = std::collections::BTreeMap::new();
    for count in counts {
        by_agent.entry(count.agent_id.as_str()).or_insert_with(|| AgentHealth { agent_id: count.agent_id.clone(), ..Default::default() }).add(count);
    }
    let mut out: Vec<AgentHealth> = by_agent.into_values().filter(|h| h.judged() > 0).collect();
    out.sort_by(|a, b| b.no_verdict.cmp(&a.no_verdict).then_with(|| a.agent_id.cmp(&b.agent_id)));
    out
}

const COLS: &str = "id, at_ms, agent_id, block_id, turn_id, mode, outcome, verdict, reason, next_step, runner, model, tokens_in, tokens_out, account, started_by, held_task, followed";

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
        account: r.get(14)?,
        started_by: r.get(15)?,
        held_task: r.get(16)?,
        followed: r.get(17)?,
    })
}

impl Store {
    /// Record a decision, and drop the ones older than [`RETENTION_MS`].
    pub fn supervisor_log_add(&self, row: &SupervisorLogRow) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        ensure_log(&conn)?;
        conn.execute(
            "INSERT INTO db_supervisor_log (at_ms, agent_id, block_id, turn_id, mode, outcome, verdict, reason, next_step, runner, model, tokens_in, tokens_out, account, started_by, held_task, followed)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
            params![
                row.at_ms, row.agent_id, row.block_id, row.turn_id, row.mode, row.outcome, row.verdict, row.reason, row.next_step, row.runner, row.model,
                row.tokens_in, row.tokens_out, row.account, row.started_by, row.held_task, row.followed
            ],
        )?;
        conn.execute("DELETE FROM db_supervisor_log WHERE at_ms < ?1", params![row.at_ms.saturating_sub(RETENTION_MS)])?;
        Ok(())
    }

    /// Record the work that followed the newest continuation sent to `block_id` that has none recorded.
    pub fn supervisor_log_followed(&self, block_id: &str, calls: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        ensure_log(&conn)?;
        conn.execute(
            "UPDATE db_supervisor_log SET followed = ?1 WHERE id = (SELECT id FROM db_supervisor_log WHERE block_id = ?2 AND outcome = 'sent' AND followed IS NULL ORDER BY at_ms DESC, id DESC LIMIT 1)",
            params![calls, block_id],
        )?;
        Ok(())
    }

    /// [`Store::supervisor_log_followed`] for the turn a reminder of an initiative started.
    pub fn supervisor_log_followed_reminder(&self, block_id: &str, calls: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        ensure_log(&conn)?;
        conn.execute(
            "UPDATE db_supervisor_log SET followed = ?1 WHERE id = (SELECT id FROM db_supervisor_log WHERE block_id = ?2 AND outcome = 'reminded' AND followed IS NULL ORDER BY at_ms DESC, id DESC LIMIT 1)",
            params![calls, block_id],
        )?;
        Ok(())
    }

    /// Replace the stored hour with `sent`, as (reservation number, unix ms).
    pub fn supervisor_hour_save(&self, sent: &[(u64, u64)]) -> Result<(), StoreError> {
        let mut conn = self.conn.lock().unwrap();
        conn.execute_batch(HOUR_SCHEMA)?;
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM db_supervisor_hour", [])?;
        for (ticket, at_ms) in sent {
            tx.execute("INSERT INTO db_supervisor_hour (ticket, at_ms) VALUES (?1, ?2)", params![*ticket as i64, *at_ms as i64])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The stored hour, oldest reservation first.
    pub fn supervisor_hour_load(&self) -> Result<Vec<(u64, u64)>, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(HOUR_SCHEMA)?;
        let mut stmt = conn.prepare("SELECT ticket, at_ms FROM db_supervisor_hour ORDER BY ticket")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?.max(0) as u64, r.get::<_, i64>(1)?.max(0) as u64)))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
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

    /// How many decisions of each kind each agent has had at or after `since_ms`.
    pub fn supervisor_log_counts(&self, since_ms: i64) -> Result<Vec<LogCount>, StoreError> {
        let conn = self.conn.lock().unwrap();
        ensure_log(&conn)?;
        let mut stmt = conn.prepare(
            "SELECT agent_id, outcome, verdict, COUNT(*) FROM db_supervisor_log WHERE at_ms >= ?1 GROUP BY agent_id, outcome, verdict",
        )?;
        let rows = stmt.query_map(params![since_ms], |r| {
            Ok(LogCount { agent_id: r.get(0)?, outcome: r.get(1)?, verdict: r.get(2)?, n: r.get::<_, i64>(3)?.max(0) as u32 })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// The decisions about `agent_id` (every agent's when `None`) at or after `since_ms`, newest first, at most `limit`.
    pub fn supervisor_log_list(&self, agent_id: Option<&str>, since_ms: i64, limit: usize) -> Result<Vec<SupervisorLogRow>, StoreError> {
        let conn = self.conn.lock().unwrap();
        ensure_log(&conn)?;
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

    fn decided(agent: &str, at_ms: i64, outcome: &str, verdict: &str) -> SupervisorLogRow {
        SupervisorLogRow { outcome: outcome.to_string(), verdict: verdict.to_string(), ..row(agent, at_ms, outcome) }
    }

    #[test]
    fn the_counts_are_per_agent_and_kind_and_only_from_the_window() {
        let s = Store::open_in_memory().unwrap();
        for (agent, at, outcome, verdict) in [
            ("a", 100, "sent", "continue"),
            ("a", 2_000, "sent", "continue"),
            ("a", 2_100, "waited", "waiting"),
            ("a", 2_200, "no_verdict", ""),
            ("b", 2_300, "done", "done"),
            ("b", 2_400, "mode_set", ""),
        ] {
            s.supervisor_log_add(&decided(agent, at, outcome, verdict)).unwrap();
        }
        let counts = s.supervisor_log_counts(1_000).unwrap();
        let find = |agent: &str, outcome: &str| counts.iter().find(|c| c.agent_id == agent && c.outcome == outcome).map(|c| c.n);
        assert_eq!(find("a", "sent"), Some(1), "the one before the window is not counted");
        assert_eq!(find("a", "no_verdict"), Some(1));
        assert_eq!(find("b", "done"), Some(1));
    }

    #[test]
    fn health_counts_verdicts_and_the_share_with_none_and_ignores_what_was_not_a_judgement() {
        let count = |agent: &str, outcome: &str, verdict: &str, n: u32| LogCount { agent_id: agent.into(), outcome: outcome.into(), verdict: verdict.into(), n };
        let health = health_of(&[
            count("a", "sent", "continue", 6),
            count("a", "waited", "waiting", 2),
            count("a", "no_verdict", "", 2),
            count("b", "no_verdict", "", 5),
            count("b", "done", "done", 1),
            count("c", "mode_set", "", 3),
            count("c", "stopped", "", 1),
        ]);
        assert_eq!(health.iter().map(|h| h.agent_id.as_str()).collect::<Vec<_>>(), ["b", "a"], "most unjudged first; c judged nothing");
        let a = health.iter().find(|h| h.agent_id == "a").unwrap();
        assert_eq!((a.continued, a.waiting, a.no_verdict, a.judged()), (6, 2, 2, 10));
        assert!((a.no_verdict_rate() - 0.2).abs() < 1e-9);
        assert_eq!(AgentHealth::default().no_verdict_rate(), 0.0, "nothing asked is not a failure");
    }

    /// A log made before a column was added gets it on the next use, and keeps its rows.
    #[test]
    fn a_log_made_by_an_earlier_build_gains_the_new_columns_and_keeps_its_rows() {
        let s = Store::open_in_memory().unwrap();
        {
            let conn = s.conn.lock().unwrap();
            conn.execute_batch(SCHEMA).unwrap();
            conn.execute("INSERT INTO db_supervisor_log (at_ms, agent_id, block_id, mode, outcome) VALUES (1000, 'a', 'b', 'steady', 'waited')", []).unwrap();
        }
        s.supervisor_log_add(&SupervisorLogRow { account: "loap".into(), ..row("a", 2_000, "sent") }).unwrap();
        let got = s.supervisor_log_list(Some("a"), 0, 10).unwrap();
        assert_eq!(got.iter().map(|r| r.account.as_str()).collect::<Vec<_>>(), ["loap", ""]);
        assert_eq!(got[1].held_task, None, "a row from before says it does not know");
    }

    #[test]
    fn what_followed_goes_on_the_newest_continuation_that_has_none() {
        let s = Store::open_in_memory().unwrap();
        for (at, outcome) in [(1_000, "sent"), (2_000, "sent"), (3_000, "waited")] {
            s.supervisor_log_add(&row("a", at, outcome)).unwrap();
        }
        s.supervisor_log_followed("block-a", 4).unwrap();
        let followed: Vec<Option<i64>> = s.supervisor_log_list(Some("a"), 0, 10).unwrap().iter().map(|r| r.followed).collect();
        assert_eq!(followed, [None, Some(4), None]);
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
