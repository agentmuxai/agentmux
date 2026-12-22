// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The record of retiring lost agents (docs/specs/SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES_2026_12_14.md §9,
//! build step R1): one row per proposal, with who proposed it and why, how long its countdown runs, who kept or retired it,
//! the archive that was written and who restored it.
//!
//! A row changes nothing about the agent by being recorded: the proposal is a countdown anyone can stop, and the retirement
//! itself (stop, archive, registry tombstone) is done by srv's caller, which then marks the row. Nothing here deletes an agent
//! or an archive.
//!
//! It lives in the always-global identity store beside the record of Dreams, created on every open with no schema version
//! bump: an older build ignores the table.

use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use super::store::Store;
use super::StoreError;
use crate::backend::agent_retire_rules::{COUNTDOWN_HOURS, KEEP_BLOCK_DAYS};

pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_agent_retirements (
        id             TEXT PRIMARY KEY,
        agent_id       TEXT NOT NULL,
        agent_name     TEXT NOT NULL DEFAULT '',
        state          TEXT NOT NULL,
        source         TEXT NOT NULL,
        proposed_by    TEXT NOT NULL DEFAULT '',
        reason         TEXT NOT NULL DEFAULT '',
        proposed_at_ms INTEGER NOT NULL,
        ends_at_ms     INTEGER NOT NULL,
        kept_by        TEXT NOT NULL DEFAULT '',
        kept_at_ms     INTEGER,
        retired_by     TEXT NOT NULL DEFAULT '',
        retired_at_ms  INTEGER,
        archive_path   TEXT NOT NULL DEFAULT '',
        archive_hash   TEXT NOT NULL DEFAULT '',
        detached       TEXT NOT NULL DEFAULT '[]',
        restored_by    TEXT NOT NULL DEFAULT '',
        restored_at_ms INTEGER,
        accelerated_by TEXT NOT NULL DEFAULT '',
        claim_until_ms INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX IF NOT EXISTS idx_ids_agent_retirements_agent ON db_agent_retirements(agent_id, proposed_at_ms);
    CREATE INDEX IF NOT EXISTS idx_ids_agent_retirements_state ON db_agent_retirements(state, ends_at_ms);";

/// Where a retirement stands.
pub mod state {
    /// The countdown runs; anyone may keep the agent.
    pub const PROPOSED: &str = "proposed";
    /// Someone pressed Keep: the agent stays, and is not proposed again for `KEEP_BLOCK_DAYS`.
    pub const KEPT: &str = "kept";
    /// Stopped, archived and tombstoned in the registry.
    pub const RETIRED: &str = "retired";
    /// Brought back from the retired list.
    pub const RESTORED: &str = "restored";
}

/// Who proposed it.
pub mod source {
    /// srv's rules (no model).
    pub const RULE: &str = "rule";
    /// An agent asked (`Agents retire`).
    pub const REQUEST: &str = "request";
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Retirement {
    pub id: String,
    pub agent_id: String,
    pub agent_name: String,
    pub state: String,
    pub source: String,
    pub proposed_by: String,
    pub reason: String,
    pub proposed_at_ms: i64,
    pub ends_at_ms: i64,
    pub kept_by: String,
    pub kept_at_ms: Option<i64>,
    pub retired_by: String,
    pub retired_at_ms: Option<i64>,
    pub archive_path: String,
    pub archive_hash: String,
    /// What retirement let go of (sign-in links, signing keys), as a JSON list of names, so a restore knows what to ask for again.
    pub detached: String,
    pub restored_by: String,
    pub restored_at_ms: Option<i64>,
    /// Who ended the countdown early ("retire now"), when someone did; empty otherwise. Kept apart from `proposed_by`, which stays
    /// who started it.
    pub accelerated_by: String,
}

/// What a proposal came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Proposal {
    /// A new countdown started.
    Created(Retirement),
    /// The agent already has a countdown running; nothing was added.
    AlreadyOpen(Retirement),
    /// Someone kept the agent less than `KEEP_BLOCK_DAYS` ago; no new proposal until `until_ms`.
    KeptUntil { until_ms: i64 },
    /// The agent is already retired.
    AlreadyRetired(Retirement),
}

/// What a proposal says about itself.
#[derive(Debug, Clone)]
pub struct NewProposal<'a> {
    pub agent_id: &'a str,
    pub agent_name: &'a str,
    pub source: &'a str,
    pub proposed_by: &'a str,
    pub reason: &'a str,
    pub now_ms: i64,
    /// A leader's or steward's "retire now" ends the countdown at once and is not stopped by an earlier Keep.
    pub retire_now: bool,
}

const COLS: &str = "id, agent_id, agent_name, state, source, proposed_by, reason, proposed_at_ms, ends_at_ms, kept_by, kept_at_ms, \
                    retired_by, retired_at_ms, archive_path, archive_hash, detached, restored_by, restored_at_ms, accelerated_by";

fn from_row(r: &Row) -> rusqlite::Result<Retirement> {
    Ok(Retirement {
        id: r.get(0)?,
        agent_id: r.get(1)?,
        agent_name: r.get(2)?,
        state: r.get(3)?,
        source: r.get(4)?,
        proposed_by: r.get(5)?,
        reason: r.get(6)?,
        proposed_at_ms: r.get(7)?,
        ends_at_ms: r.get(8)?,
        kept_by: r.get(9)?,
        kept_at_ms: r.get(10)?,
        retired_by: r.get(11)?,
        retired_at_ms: r.get(12)?,
        archive_path: r.get(13)?,
        archive_hash: r.get(14)?,
        detached: r.get(15)?,
        restored_by: r.get(16)?,
        restored_at_ms: r.get(17)?,
        accelerated_by: r.get(18)?,
    })
}

/// Columns added after the table's first shape (run on every open, as the other stores' are).
const COLUMNS: [&str; 2] = [
    "ALTER TABLE db_agent_retirements ADD COLUMN accelerated_by TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE db_agent_retirements ADD COLUMN claim_until_ms INTEGER NOT NULL DEFAULT 0",
];

/// Create the table, then add any column an earlier build's table lacks.
pub(crate) fn apply_schema(conn: &rusqlite::Connection) -> Result<(), StoreError> {
    conn.execute_batch(SCHEMA)?;
    super::migrations::apply_additive_columns(conn, COLUMNS)
}

const HOUR_MS: i64 = 60 * 60 * 1000;
const DAY_MS: i64 = 24 * HOUR_MS;

impl Store {
    /// The newest row of an agent, whatever its state.
    pub fn retirement_latest(&self, agent_id: &str) -> Result<Option<Retirement>, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn
            .query_row(
                &format!("SELECT {COLS} FROM db_agent_retirements WHERE agent_id = ?1 ORDER BY rowid DESC LIMIT 1"),
                params![agent_id],
                from_row,
            )
            .optional()?)
    }

    pub fn retirement_get(&self, id: &str) -> Result<Option<Retirement>, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.query_row(&format!("SELECT {COLS} FROM db_agent_retirements WHERE id = ?1"), params![id], from_row).optional()?)
    }

    /// Start a countdown for an agent, unless it already has one, is retired, or was kept lately (a "retire now" ignores a
    /// Keep). One transaction, so two proposals at once make one row.
    pub fn retirement_propose(&self, p: &NewProposal) -> Result<Proposal, StoreError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let latest = tx
            .query_row(
                &format!("SELECT {COLS} FROM db_agent_retirements WHERE agent_id = ?1 ORDER BY rowid DESC LIMIT 1"),
                params![p.agent_id],
                from_row,
            )
            .optional()?;
        if let Some(last) = latest {
            match last.state.as_str() {
                state::RETIRED => return Ok(Proposal::AlreadyRetired(last)),
                state::PROPOSED if !p.retire_now => return Ok(Proposal::AlreadyOpen(last)),
                state::PROPOSED => {
                    // Retire now on a running countdown: it ends now, as the person who asked.
                    tx.execute("UPDATE db_agent_retirements SET ends_at_ms = ?2, accelerated_by = ?3 WHERE id = ?1", params![last.id, p.now_ms, p.proposed_by])?;
                    let ended = Retirement { ends_at_ms: p.now_ms, accelerated_by: p.proposed_by.to_string(), ..last };
                    tx.commit()?;
                    return Ok(Proposal::AlreadyOpen(ended));
                }
                state::KEPT if !p.retire_now => {
                    let until = last.kept_at_ms.unwrap_or(last.proposed_at_ms) + KEEP_BLOCK_DAYS * DAY_MS;
                    if p.now_ms < until {
                        return Ok(Proposal::KeptUntil { until_ms: until });
                    }
                }
                _ => {}
            }
        }
        let row = Retirement {
            id: uuid::Uuid::new_v4().to_string(),
            agent_id: p.agent_id.to_string(),
            agent_name: p.agent_name.to_string(),
            state: state::PROPOSED.to_string(),
            source: p.source.to_string(),
            proposed_by: p.proposed_by.to_string(),
            reason: p.reason.to_string(),
            proposed_at_ms: p.now_ms,
            ends_at_ms: if p.retire_now { p.now_ms } else { p.now_ms + COUNTDOWN_HOURS * HOUR_MS },
            kept_by: String::new(),
            kept_at_ms: None,
            retired_by: String::new(),
            retired_at_ms: None,
            archive_path: String::new(),
            archive_hash: String::new(),
            detached: "[]".to_string(),
            restored_by: String::new(),
            restored_at_ms: None,
            accelerated_by: if p.retire_now { p.proposed_by.to_string() } else { String::new() },
        };
        tx.execute(
            &format!("INSERT INTO db_agent_retirements ({COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)"),
            params![
                row.id, row.agent_id, row.agent_name, row.state, row.source, row.proposed_by, row.reason, row.proposed_at_ms,
                row.ends_at_ms, row.kept_by, row.kept_at_ms, row.retired_by, row.retired_at_ms, row.archive_path,
                row.archive_hash, row.detached, row.restored_by, row.restored_at_ms, row.accelerated_by,
            ],
        )?;
        tx.commit()?;
        Ok(Proposal::Created(row))
    }

    /// Keep: stop a running countdown, as `by`. `None` when the agent has none.
    pub fn retirement_keep(&self, agent_id: &str, by: &str, now_ms: i64) -> Result<Option<Retirement>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE db_agent_retirements SET state = ?2, kept_by = ?3, kept_at_ms = ?4 WHERE agent_id = ?1 AND state = ?5",
            params![agent_id, state::KEPT, by, now_ms, state::PROPOSED],
        )?;
        if n == 0 {
            return Ok(None);
        }
        Ok(conn
            .query_row(
                &format!("SELECT {COLS} FROM db_agent_retirements WHERE agent_id = ?1 ORDER BY rowid DESC LIMIT 1"),
                params![agent_id],
                from_row,
            )
            .optional()?)
    }

    /// The agent is stopped, archived and tombstoned: mark the row, with the archive's place and hash and what was let go.
    /// Only a running countdown becomes retired; `false` when it was kept in the meantime.
    pub fn retirement_retired(&self, id: &str, by: &str, archive_path: &str, archive_hash: &str, detached: &[String], now_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE db_agent_retirements SET state = ?2, retired_by = ?3, retired_at_ms = ?4, archive_path = ?5, archive_hash = ?6, detached = ?7
             WHERE id = ?1 AND state = ?8",
            params![id, state::RETIRED, by, now_ms, archive_path, archive_hash, serde_json::json!(detached).to_string(), state::PROPOSED],
        )?;
        Ok(n == 1)
    }

    /// The archive of retirement `id` is at `archive_path` now.
    pub fn retirement_archive_moved(&self, id: &str, archive_path: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute("UPDATE db_agent_retirements SET archive_path = ?2 WHERE id = ?1", params![id, archive_path])?;
        Ok(())
    }

    /// Restore: a retired agent comes back, as `by`. `None` when it is not retired.
    pub fn retirement_restored(&self, agent_id: &str, by: &str, now_ms: i64) -> Result<Option<Retirement>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE db_agent_retirements SET state = ?2, restored_by = ?3, restored_at_ms = ?4 WHERE agent_id = ?1 AND state = ?5",
            params![agent_id, state::RESTORED, by, now_ms, state::RETIRED],
        )?;
        if n == 0 {
            return Ok(None);
        }
        Ok(conn
            .query_row(
                &format!("SELECT {COLS} FROM db_agent_retirements WHERE agent_id = ?1 ORDER BY rowid DESC LIMIT 1"),
                params![agent_id],
                from_row,
            )
            .optional()?)
    }

    /// A countdown that could not be carried out yet (the agent would not stop) waits until `until_ms`. Only a running countdown.
    pub fn retirement_postpone(&self, id: &str, until_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute("UPDATE db_agent_retirements SET ends_at_ms = ?2, claim_until_ms = 0 WHERE id = ?1 AND state = ?3", params![id, until_ms, state::PROPOSED])?;
        Ok(n == 1)
    }

    /// Take a countdown that ran out to carry it out, for `lease_ms`: one conditional update, so of two AgentMux channels sharing this
    /// record exactly one gets `true`. A lease that ran out (the one that took it died) can be taken again.
    pub fn retirement_claim(&self, id: &str, now_ms: i64, lease_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE db_agent_retirements SET claim_until_ms = ?2 + ?3 WHERE id = ?1 AND state = ?4 AND ends_at_ms <= ?2 AND claim_until_ms <= ?2",
            params![id, now_ms, lease_ms, state::PROPOSED],
        )?;
        Ok(n == 1)
    }

    /// Countdowns that have run out, oldest first: the ones to retire now.
    pub fn retirements_due(&self, now_ms: i64) -> Result<Vec<Retirement>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM db_agent_retirements WHERE state = ?1 AND ends_at_ms <= ?2 AND claim_until_ms <= ?2 ORDER BY ends_at_ms, id"))?;
        let rows = stmt.query_map(params![state::PROPOSED, now_ms], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Every row in the given state, newest first (the Retiring and Retired lists).
    pub fn retirements_in(&self, st: &str) -> Result<Vec<Retirement>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM db_agent_retirements WHERE state = ?1 ORDER BY proposed_at_ms DESC, id DESC"))?;
        let rows = stmt.query_map(params![st], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
}

#[cfg(test)]
#[path = "agent_retirements_tests.rs"]
mod tests;
