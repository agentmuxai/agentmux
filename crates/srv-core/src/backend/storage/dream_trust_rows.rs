// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The trust ladder of each proposer model and the lab result of each checker model, as they are kept between runs
//! (docs/specs/SPEC_DREAMS_ANY_RUNNER_HARNESS_MODEL_CREDENTIAL_2026_12_20.md §6). One row per (harness or route, its name, model),
//! never per credential or agent. The rules are `memory::dream_trust`; this module only keeps the counts.

use std::collections::VecDeque;

use rusqlite::{params, OptionalExtension};

use super::store::Store;
use super::StoreError;
use crate::backend::memory::dream_trust::{Demotion, State, Trust};

pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_dream_trust (
        kind        TEXT NOT NULL,
        runner      TEXT NOT NULL,
        model       TEXT NOT NULL,
        state       TEXT NOT NULL,
        passes      INTEGER NOT NULL,
        ops         INTEGER NOT NULL,
        agreed      INTEGER NOT NULL,
        recent      TEXT NOT NULL DEFAULT '[]',
        demoted_for TEXT NOT NULL DEFAULT '',
        since_ms    INTEGER NOT NULL,
        PRIMARY KEY (kind, runner, model)
    );
    CREATE TABLE IF NOT EXISTS db_dream_checker_lab (
        route   TEXT NOT NULL,
        model   TEXT NOT NULL,
        passed  INTEGER NOT NULL,
        at_ms   INTEGER NOT NULL,
        PRIMARY KEY (route, model)
    );";

pub(crate) fn apply_schema(conn: &rusqlite::Connection) -> Result<(), StoreError> {
    conn.execute_batch(SCHEMA)?;
    Ok(())
}

/// One model's row.
#[derive(Debug, Clone, PartialEq)]
pub struct TrustRow {
    pub kind: String,
    pub runner: String,
    pub model: String,
    pub trust: Trust,
    /// When the state last changed.
    pub since_ms: i64,
}

const COLS: &str = "kind, runner, model, state, passes, ops, agreed, recent, demoted_for, since_ms";

fn from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<TrustRow> {
    let state: String = r.get(3)?;
    let recent: String = r.get(7)?;
    let demoted_for: String = r.get(8)?;
    let recent: VecDeque<(u32, u32)> = serde_json::from_str(&recent).unwrap_or_default();
    Ok(TrustRow {
        kind: r.get(0)?,
        runner: r.get(1)?,
        model: r.get(2)?,
        // A word this build does not know is the cautious state: the model waits for a person again.
        trust: Trust {
            state: State::parse(&state).unwrap_or(State::Review),
            passes: u32::try_from(r.get::<_, i64>(4)?).unwrap_or(0),
            ops: u64::try_from(r.get::<_, i64>(5)?).unwrap_or(0),
            agreed: u64::try_from(r.get::<_, i64>(6)?).unwrap_or(0),
            recent,
            demoted_for: Demotion::parse(&demoted_for),
        },
        since_ms: r.get(9)?,
    })
}

impl Store {
    /// A model's kept trust, or `None` when it has no row (the caller then applies the shipped starting state).
    pub fn dream_trust_get(&self, kind: &str, runner: &str, model: &str) -> Result<Option<TrustRow>, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn
            .query_row(&format!("SELECT {COLS} FROM db_dream_trust WHERE kind = ?1 AND runner = ?2 AND model = ?3"), params![kind, runner, model], from_row)
            .optional()?)
    }

    /// Change a model's trust in one step: `change` gets the kept trust, or `start` when there is none, and the result is kept.
    /// `since_ms` moves only when the state changed.
    pub fn dream_trust_update(&self, (kind, runner, model): (&str, &str, &str), start: Trust, now_ms: i64, change: impl FnOnce(&mut Trust)) -> Result<TrustRow, StoreError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let kept = tx
            .query_row(&format!("SELECT {COLS} FROM db_dream_trust WHERE kind = ?1 AND runner = ?2 AND model = ?3"), params![kind, runner, model], from_row)
            .optional()?;
        let (mut trust, mut since_ms) = kept.map_or((start, now_ms), |row| (row.trust, row.since_ms));
        let before = trust.state;
        change(&mut trust);
        if trust.state != before {
            since_ms = now_ms;
        }
        let recent = serde_json::to_string(&trust.recent).unwrap_or_else(|_| "[]".to_string());
        tx.execute(
            "INSERT INTO db_dream_trust (kind, runner, model, state, passes, ops, agreed, recent, demoted_for, since_ms)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
             ON CONFLICT (kind, runner, model) DO UPDATE SET state = ?4, passes = ?5, ops = ?6, agreed = ?7, recent = ?8, demoted_for = ?9, since_ms = ?10",
            params![
                kind,
                runner,
                model,
                trust.state.as_str(),
                i64::from(trust.passes),
                i64::try_from(trust.ops).unwrap_or(i64::MAX),
                i64::try_from(trust.agreed).unwrap_or(i64::MAX),
                recent,
                trust.demoted_for.map_or("", Demotion::code),
                since_ms,
            ],
        )?;
        tx.commit()?;
        Ok(TrustRow { kind: kind.to_string(), runner: runner.to_string(), model: model.to_string(), trust, since_ms })
    }

    /// Every model that has a row, for the pane's runner rows.
    pub fn dream_trust_list(&self) -> Result<Vec<TrustRow>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM db_dream_trust ORDER BY kind, runner, model"))?;
        let rows = stmt.query_map([], from_row)?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Whether a checker model passed the five-proposal lab: `None` when it was never measured.
    pub fn dream_checker_lab_get(&self, route: &str, model: &str) -> Result<Option<bool>, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn
            .query_row("SELECT passed FROM db_dream_checker_lab WHERE route = ?1 AND model = ?2", params![route, model], |r| r.get::<_, i64>(0))
            .optional()?
            .map(|n| n != 0))
    }

    pub fn dream_checker_lab_set(&self, route: &str, model: &str, passed: bool, at_ms: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO db_dream_checker_lab (route, model, passed, at_ms) VALUES (?1,?2,?3,?4)
             ON CONFLICT (route, model) DO UPDATE SET passed = ?3, at_ms = ?4",
            params![route, model, i64::from(passed), at_ms],
        )?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "dream_trust_rows_tests.rs"]
mod tests;
