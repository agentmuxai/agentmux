// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What of a Kanban task's spend looks like waste, as counts (`docs/specs/SPEC_TOKEN_ANALYSIS_PER_KANBAN_TASK_2026_11_22.md`
//! section 4.6), beside the token ledger (`work_spend.rs`). Nothing here holds a text, a path or a value:
//!
//! - **Rounds** (`db_work_rounds`): a task sent back (`rework`), a commit whose checks failed (`ci`), a review by a
//!   reviewer that runs outside AgentMux (`outside_review`: the review bot and Codex report no usage, so their tokens
//!   are not counted and the card names the rounds). One row per round, keyed by what makes it a round, so a notice
//!   delivered twice is one round.
//! - **Tool-result weight** (`db_work_weight`): per tool name, how many answers, how much the prompt grew after them
//!   in all, and the largest growth. Never the answer.
//! - **Counts** (`db_work_waste`): reads repeated with the same target, and compactions. The calls spent rebuilding
//!   after a compaction are the ledger's rows with the cause `rebuilt`, read as they are.

use std::collections::HashMap;

use rusqlite::params;
use rusqlite::params_from_iter;
use serde::Serialize;

use super::store::Store;
use super::StoreError;

/// The tables, created with the board's (`work_board::SCHEMA`), with no schema version bump.
pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_work_rounds (
        work_id TEXT NOT NULL,
        kind    TEXT NOT NULL,
        key     TEXT NOT NULL,
        at      INTEGER NOT NULL,
        PRIMARY KEY (work_id, kind, key)
    );
    CREATE TABLE IF NOT EXISTS db_work_weight (
        work_id TEXT NOT NULL,
        tool    TEXT NOT NULL,
        calls   INTEGER NOT NULL DEFAULT 0,
        total   INTEGER NOT NULL DEFAULT 0,
        largest INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (work_id, tool)
    );
    CREATE TABLE IF NOT EXISTS db_work_waste (
        work_id TEXT NOT NULL,
        name    TEXT NOT NULL,
        n       INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (work_id, name)
    );";

/// The kinds of round.
pub mod round {
    pub const REWORK: &str = "rework";
    pub const CI: &str = "ci";
    pub const OUTSIDE_REVIEW: &str = "outside_review";
}

/// The counts kept in `db_work_waste`.
pub mod count {
    pub const REPEAT: &str = "repeat";
    pub const COMPACTION: &str = "compaction";
}

/// The growth of the prompt after one tool's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolGrowth {
    pub work_id: String,
    pub tool: String,
    pub growth: u64,
}

/// A count to add.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WasteCount {
    pub work_id: String,
    pub name: &'static str,
    pub n: u64,
}

/// What the ledger has seen and not yet written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WasteBatch {
    pub weights: Vec<ToolGrowth>,
    pub counts: Vec<WasteCount>,
}

impl WasteBatch {
    pub fn is_empty(&self) -> bool {
        self.weights.is_empty() && self.counts.is_empty()
    }
}

/// One tool's answers to a task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToolWeight {
    pub tool: String,
    pub calls: u64,
    pub total: u64,
    pub largest: u64,
}

/// A task's waste signals, all counts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TaskWaste {
    pub rework_rounds: u64,
    pub ci_rounds: u64,
    pub outside_review_rounds: u64,
    pub repeated_reads: u64,
    pub compactions: u64,
    /// The calls made to rebuild the context after a compaction, and their tokens, beside the task's whole tally.
    pub rebuilt_calls: u64,
    pub rebuilt_tokens: u64,
    pub total_tokens: u64,
    /// Largest total first.
    pub tools: Vec<ToolWeight>,
}

/// Note a round of `kind` for `work_id` on a connection already held. `key` is what makes it a round (a commit, a
/// reviewer and its commit, a time), so noting the same round again changes nothing. Whether it was new.
pub(crate) fn round_in(conn: &rusqlite::Connection, work_id: &str, kind: &str, key: &str, at: i64) -> Result<bool, StoreError> {
    let n = conn.execute("INSERT OR IGNORE INTO db_work_rounds (work_id, kind, key, at) VALUES (?1, ?2, ?3, ?4)", params![work_id, kind, key, at])?;
    Ok(n > 0)
}

impl Store {
    /// Note a round of `kind` for `work_id`; whether it was new.
    pub fn work_round_note(&self, work_id: &str, kind: &str, key: &str, at: i64) -> Result<bool, StoreError> {
        round_in(&self.conn().lock().unwrap(), work_id, kind, key, at)
    }

    /// Add what the ledger has seen, in one transaction.
    pub fn work_waste_apply(&self, batch: &WasteBatch) -> Result<(), StoreError> {
        let mut conn = self.conn().lock().unwrap();
        let tx = conn.transaction()?;
        for w in &batch.weights {
            let g = i64::try_from(w.growth).unwrap_or(i64::MAX);
            tx.execute(
                "INSERT INTO db_work_weight (work_id, tool, calls, total, largest) VALUES (?1, ?2, 1, ?3, ?3)
                 ON CONFLICT (work_id, tool) DO UPDATE SET calls = calls + 1, total = total + excluded.total, largest = MAX(largest, excluded.largest)",
                params![w.work_id, w.tool, g],
            )?;
        }
        for c in &batch.counts {
            tx.execute(
                "INSERT INTO db_work_waste (work_id, name, n) VALUES (?1, ?2, ?3) ON CONFLICT (work_id, name) DO UPDATE SET n = n + excluded.n",
                params![c.work_id, c.name, i64::try_from(c.n).unwrap_or(i64::MAX)],
            )?;
        }
        Ok(tx.commit()?)
    }

    /// A task's waste signals.
    pub fn work_waste_of(&self, work_id: &str) -> Result<TaskWaste, StoreError> {
        let conn = self.conn().lock().unwrap();
        let n = |v: i64| v.max(0) as u64;
        let mut out = TaskWaste::default();
        let mut rounds = conn.prepare("SELECT kind, COUNT(*) FROM db_work_rounds WHERE work_id = ?1 GROUP BY kind")?;
        for row in rounds.query_map(params![work_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
            let (kind, count) = row?;
            match kind.as_str() {
                round::REWORK => out.rework_rounds = n(count),
                round::CI => out.ci_rounds = n(count),
                round::OUTSIDE_REVIEW => out.outside_review_rounds = n(count),
                _ => {}
            }
        }
        let mut counts = conn.prepare("SELECT name, n FROM db_work_waste WHERE work_id = ?1")?;
        for row in counts.query_map(params![work_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
            let (name, count) = row?;
            match name.as_str() {
                count::REPEAT => out.repeated_reads = n(count),
                count::COMPACTION => out.compactions = n(count),
                _ => {}
            }
        }
        let mut tools = conn.prepare("SELECT tool, calls, total, largest FROM db_work_weight WHERE work_id = ?1 ORDER BY total DESC, tool")?;
        for row in tools.query_map(params![work_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?)))? {
            let (tool, calls, total, largest) = row?;
            out.tools.push(ToolWeight { tool, calls: n(calls), total: n(total), largest: n(largest) });
        }
        // The calls that rebuilt a context are the ledger's own rows; the stage after release is not part of the tally.
        const SUM: &str = "uncached_input + cache_read + cache_write_5m + cache_write_1h + output + reasoning";
        let spent = conn.query_row(
            &format!(
                "SELECT COALESCE(SUM(CASE WHEN cause = 'rebuilt' THEN calls END), 0), COALESCE(SUM(CASE WHEN cause = 'rebuilt' THEN {SUM} END), 0), COALESCE(SUM({SUM}), 0)
                   FROM db_work_spend WHERE work_id = ?1 AND stage <> '{after}'",
                after = super::work_spend::AFTER_RELEASE
            ),
            params![work_id],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?)),
        )?;
        (out.rebuilt_calls, out.rebuilt_tokens, out.total_tokens) = (n(spent.0), n(spent.1), n(spent.2));
        Ok(out)
    }
}

/// Each of `work_ids`' outside review rounds (those with none are left out).
pub(crate) fn outside_rounds_in(conn: &rusqlite::Connection, work_ids: &[String]) -> Result<HashMap<String, u64>, StoreError> {
    let mut out = HashMap::new();
    for chunk in work_ids.chunks(500) {
        let marks = vec!["?"; chunk.len()].join(",");
        let sql = format!("SELECT work_id, COUNT(*) FROM db_work_rounds WHERE kind = '{}' AND work_id IN ({marks}) GROUP BY work_id", round::OUTSIDE_REVIEW);
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(chunk.iter()), |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        for row in rows {
            let (id, n) = row?;
            out.insert(id, n.max(0) as u64);
        }
    }
    Ok(out)
}

#[cfg(test)]
#[path = "work_waste_tests.rs"]
mod tests;
