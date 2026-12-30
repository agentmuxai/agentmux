// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What ran a Dreams pass, one row per runner attempt
//! (docs/specs/SPEC_DREAMS_ANY_RUNNER_HARNESS_MODEL_CREDENTIAL_2026_12_20.md §4.1).
//!
//! A row is a copy of what was configured when the attempt ran, so a later edit of the settings does not rewrite history.
//! It names a credential by its kind and a label or a stable account id, never by a value.

use rusqlite::params;

use super::store::Store;
use super::StoreError;

pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_dream_runs (
        id                TEXT PRIMARY KEY,
        dream_id          TEXT NOT NULL,
        attempt           INTEGER NOT NULL,
        role              TEXT NOT NULL,
        runner_id         TEXT NOT NULL,
        kind              TEXT NOT NULL,
        harness           TEXT NOT NULL DEFAULT '',
        route             TEXT NOT NULL DEFAULT '',
        model             TEXT NOT NULL DEFAULT '',
        maker             TEXT NOT NULL DEFAULT '',
        credential_kind   TEXT NOT NULL,
        account_stable_id TEXT NOT NULL DEFAULT '',
        vault_label       TEXT NOT NULL DEFAULT '',
        privacy_level     TEXT NOT NULL DEFAULT '',
        outcome           TEXT NOT NULL,
        reason            TEXT NOT NULL DEFAULT '',
        input_tokens      INTEGER NOT NULL DEFAULT 0,
        output_tokens     INTEGER NOT NULL DEFAULT 0,
        cost_usd          REAL NOT NULL DEFAULT 0,
        cost_known        INTEGER NOT NULL DEFAULT 0,
        quota_before_pct  REAL,
        quota_after_pct   REAL,
        started_at_ms     INTEGER NOT NULL,
        ended_at_ms       INTEGER NOT NULL,
        verdict           TEXT NOT NULL DEFAULT ''
    );
    CREATE INDEX IF NOT EXISTS idx_ids_dream_runs_dream ON db_dream_runs(dream_id, attempt);
    CREATE INDEX IF NOT EXISTS idx_ids_dream_runs_started ON db_dream_runs(started_at_ms);";

pub(crate) fn apply_schema(conn: &rusqlite::Connection) -> Result<(), StoreError> {
    conn.execute_batch(SCHEMA)?;
    Ok(())
}

/// Which side of the pass an attempt was.
pub mod role {
    pub const PROPOSER: &str = "proposer";
    pub const CHECKER: &str = "checker";
}

/// What kind of runner it was (§2).
pub mod kind {
    /// A harness's own CLI, on a login.
    pub const HARNESS: &str = "harness";
    /// A model through the gateway, on a key.
    pub const ROUTE: &str = "route";
    /// An outside assistant the person connected, taking the pass as a task on its board.
    pub const ASSISTANT: &str = "assistant";
}

/// Whose credential ran it (§2.1).
pub mod credential {
    /// The dreamed agent's own harness and account.
    pub const OWN: &str = "own";
    /// A signed-in account on the machine, by its stable id.
    pub const ACCOUNT: &str = "account";
    /// A Vault entry, by its label.
    pub const VAULT: &str = "vault";
}

/// How an attempt ended.
pub mod outcome {
    pub const OK: &str = "ok";
    /// The runner could not be used now (signed out, out of quota): the pass moves on or is held.
    pub const SKIPPED: &str = "skipped";
    pub const FAILED: &str = "failed";
}

/// One runner attempt of a pass.
#[derive(Debug, Clone, PartialEq)]
pub struct DreamRun {
    pub id: String,
    pub dream_id: String,
    pub attempt: u32,
    pub role: String,
    pub runner_id: String,
    pub kind: String,
    pub harness: String,
    pub route: String,
    pub model: String,
    /// The model the runner was configured to call: what the trust table is keyed by. `model` is what the provider said answered.
    pub asked_model: String,
    pub maker: String,
    pub credential_kind: String,
    pub account_stable_id: String,
    pub vault_label: String,
    pub privacy_level: String,
    pub outcome: String,
    pub reason: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: f64,
    pub cost_known: bool,
    pub quota_before_pct: Option<f64>,
    pub quota_after_pct: Option<f64>,
    pub started_at_ms: i64,
    pub ended_at_ms: i64,
    /// For a checker: the counts of operations agreed, refused and unchecked, as JSON; empty otherwise.
    pub verdict: String,
}

const COLS: &str = "id, dream_id, attempt, role, runner_id, kind, harness, route, model, maker, credential_kind, account_stable_id, vault_label, \
    privacy_level, outcome, reason, input_tokens, output_tokens, cost_usd, cost_known, quota_before_pct, quota_after_pct, started_at_ms, \
    ended_at_ms, verdict, asked_model";

fn from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<DreamRun> {
    Ok(DreamRun {
        id: r.get(0)?,
        dream_id: r.get(1)?,
        attempt: r.get::<_, i64>(2)? as u32,
        role: r.get(3)?,
        runner_id: r.get(4)?,
        kind: r.get(5)?,
        harness: r.get(6)?,
        route: r.get(7)?,
        model: r.get(8)?,
        maker: r.get(9)?,
        credential_kind: r.get(10)?,
        account_stable_id: r.get(11)?,
        vault_label: r.get(12)?,
        privacy_level: r.get(13)?,
        outcome: r.get(14)?,
        reason: r.get(15)?,
        input_tokens: r.get::<_, i64>(16)?.max(0) as u64,
        output_tokens: r.get::<_, i64>(17)?.max(0) as u64,
        cost_usd: r.get(18)?,
        cost_known: r.get::<_, i64>(19)? != 0,
        quota_before_pct: r.get(20)?,
        quota_after_pct: r.get(21)?,
        started_at_ms: r.get(22)?,
        ended_at_ms: r.get(23)?,
        verdict: r.get(24)?,
        asked_model: r.get(25)?,
    })
}

/// What a list of runs is narrowed to; every field left `None` is no narrowing.
#[derive(Debug, Clone, Default)]
pub struct RunFilter<'a> {
    pub agent_id: Option<&'a str>,
    /// A runner id, or a model.
    pub runner: Option<&'a str>,
    pub outcome: Option<&'a str>,
    pub since_ms: Option<i64>,
}

impl Store {
    pub fn dream_run_insert(&self, run: &DreamRun) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            &format!("INSERT INTO db_dream_runs ({COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26)"),
            params![
                run.id,
                run.dream_id,
                run.attempt as i64,
                run.role,
                run.runner_id,
                run.kind,
                run.harness,
                run.route,
                run.model,
                run.maker,
                run.credential_kind,
                run.account_stable_id,
                run.vault_label,
                run.privacy_level,
                run.outcome,
                run.reason,
                run.input_tokens as i64,
                run.output_tokens as i64,
                run.cost_usd,
                run.cost_known as i64,
                run.quota_before_pct,
                run.quota_after_pct,
                run.started_at_ms,
                run.ended_at_ms,
                run.verdict,
                run.asked_model,
            ],
        )?;
        Ok(())
    }

    /// The runs of one dream, in the order they happened (proposer attempts first within an attempt).
    pub fn dream_runs_of(&self, dream_id: &str) -> Result<Vec<DreamRun>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM db_dream_runs WHERE dream_id = ?1 ORDER BY started_at_ms, attempt, role DESC, id"
        ))?;
        let rows = stmt.query_map(params![dream_id], from_row)?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Runs across dreams, newest first: "which runner dreamed this agent last, and what did it cost?".
    pub fn dream_runs_list(&self, filter: &RunFilter<'_>, limit: usize) -> Result<Vec<DreamRun>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {} FROM db_dream_runs r
             WHERE (?1 IS NULL OR r.dream_id IN (SELECT id FROM db_dreams WHERE agent_id = ?1))
               AND (?2 IS NULL OR r.runner_id = ?2 OR r.model = ?2)
               AND (?3 IS NULL OR r.outcome = ?3)
               AND (?4 IS NULL OR r.started_at_ms >= ?4)
             ORDER BY r.started_at_ms DESC, r.id DESC LIMIT ?5",
            COLS.split(", ").map(|c| format!("r.{}", c.trim())).collect::<Vec<_>>().join(", ")
        ))?;
        let rows = stmt
            .query_map(params![filter.agent_id, filter.runner, filter.outcome, filter.since_ms, limit as i64], from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Set the verdict of a dream's checker runs: the counts of operations agreed, refused and unchecked.
    pub fn dream_runs_set_verdict(&self, dream_id: &str, verdict_json: &str) -> Result<usize, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute(
            "UPDATE db_dream_runs SET verdict = ?2 WHERE dream_id = ?1 AND role = ?3",
            params![dream_id, verdict_json, role::CHECKER],
        )?)
    }

    /// What the runs of dreams started at or after `since_ms` cost, in millionths of a dollar, for known prices only.
    pub fn dream_runs_spent_micro_usd(&self, since_ms: i64) -> Result<u64, StoreError> {
        let conn = self.conn.lock().unwrap();
        let micro: i64 = conn.query_row(
            "SELECT CAST(ROUND(COALESCE(SUM(cost_usd), 0) * 1000000) AS INTEGER) FROM db_dream_runs WHERE cost_known = 1 AND started_at_ms >= ?1",
            params![since_ms],
            |r| r.get(0),
        )?;
        Ok(micro.max(0) as u64)
    }
}

#[cfg(test)]
#[path = "dream_runs_tests.rs"]
mod tests;
