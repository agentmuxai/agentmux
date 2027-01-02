// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One snapshot a day per agent of what its memory holds and what its Dreams did (docs/specs/SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES_2026_12_14.md
//! §7a.5, build step M1): notes, bytes, the fragmentation counts, the passes of the day by how they ended, and their tokens.
//! The metrics view reads these for its trend, so opening it counts nothing and calls no model. Kept 90 days.
//!
//! A day is the person's local day, as `dream_triggers::local_time` numbers it (days since 0001-01-01). It lives in the
//! always-global identity store beside the record of Dreams, created on every open with no schema version bump.

use rusqlite::params;

use super::dreams::{state as dstate, verdict};
use super::pollination_offers::state as ostate;
use super::store::Store;
use super::StoreError;

/// How long a snapshot is kept, in days.
pub const KEEP_DAYS: i64 = 90;

pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_dream_snapshots (
        agent_id       TEXT NOT NULL,
        day            INTEGER NOT NULL,
        notes          INTEGER NOT NULL DEFAULT 0,
        bytes          INTEGER NOT NULL DEFAULT 0,
        est_tokens     INTEGER NOT NULL DEFAULT 0,
        dup_within     INTEGER NOT NULL DEFAULT 0,
        dup_across     INTEGER NOT NULL DEFAULT 0,
        stale          INTEGER NOT NULL DEFAULT 0,
        refused_ops    INTEGER NOT NULL DEFAULT 0,
        passes_applied INTEGER NOT NULL DEFAULT 0,
        passes_partly  INTEGER NOT NULL DEFAULT 0,
        passes_refused INTEGER NOT NULL DEFAULT 0,
        passes_held    INTEGER NOT NULL DEFAULT 0,
        passes_failed  INTEGER NOT NULL DEFAULT 0,
        input_tokens   INTEGER NOT NULL DEFAULT 0,
        output_tokens  INTEGER NOT NULL DEFAULT 0,
        taken_at_ms    INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (agent_id, day)
    );
    CREATE INDEX IF NOT EXISTS idx_ids_dream_snapshots_day ON db_dream_snapshots(day);";

/// The score's columns (SPEC_MEMORY_SCORE §9): a day taken before them reads as zero characters, which is no score.
const COLUMNS: [&str; 11] = [
    "ALTER TABLE db_dream_snapshots ADD COLUMN score_chars INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE db_dream_snapshots ADD COLUMN lost_replaced INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE db_dream_snapshots ADD COLUMN lost_repeated INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE db_dream_snapshots ADD COLUMN lost_too_long INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE db_dream_snapshots ADD COLUMN lost_unlisted INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE db_dream_snapshots ADD COLUMN held_twice INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE db_dream_snapshots ADD COLUMN offers_made INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE db_dream_snapshots ADD COLUMN offers_accepted INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE db_dream_snapshots ADD COLUMN offers_merged INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE db_dream_snapshots ADD COLUMN offers_declined INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE db_dream_snapshots ADD COLUMN offers_expired INTEGER NOT NULL DEFAULT 0",
];

pub(crate) fn apply_schema(conn: &rusqlite::Connection) -> Result<(), StoreError> {
    conn.execute_batch(SCHEMA)?;
    super::migrations::apply_additive_columns(conn, COLUMNS)
}

/// One agent's day.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Snapshot {
    pub agent_id: String,
    pub day: i64,
    pub notes: i64,
    pub bytes: i64,
    pub est_tokens: i64,
    pub dup_within: i64,
    pub dup_across: i64,
    pub stale: i64,
    /// Operations a check refused, of the passes queued that day.
    pub refused_ops: i64,
    pub passes_applied: i64,
    pub passes_partly: i64,
    pub passes_refused: i64,
    pub passes_held: i64,
    pub passes_failed: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub taken_at_ms: i64,
    /// The characters of the notes, and what of them can't be used, by reason (`memory::dream_score`).
    pub score_chars: i64,
    pub lost_replaced: i64,
    pub lost_repeated: i64,
    pub lost_too_long: i64,
    pub lost_unlisted: i64,
    /// Characters another agent's memory has too.
    pub held_twice: i64,
    /// Offers this agent made that day, and what became of its offers that day.
    pub offers_made: i64,
    pub offers_accepted: i64,
    pub offers_merged: i64,
    pub offers_declined: i64,
    pub offers_expired: i64,
}

/// What one agent's offers came to in a span of time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OfferStats {
    pub made: i64,
    pub accepted: i64,
    pub merged: i64,
    pub declined: i64,
    pub expired: i64,
}

/// What the passes queued in a span of time came to, for one agent.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PassStats {
    pub applied: i64,
    pub partly: i64,
    pub refused: i64,
    pub held: i64,
    pub failed: i64,
    pub refused_ops: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
}

impl Store {
    /// Write the snapshot of an agent's day, replacing one already taken for it (a refresh the same day).
    pub fn snapshot_put(&self, s: &Snapshot) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO db_dream_snapshots
               (agent_id, day, notes, bytes, est_tokens, dup_within, dup_across, stale, refused_ops,
                passes_applied, passes_partly, passes_refused, passes_held, passes_failed, input_tokens, output_tokens, taken_at_ms,
                score_chars, lost_replaced, lost_repeated, lost_too_long, lost_unlisted, held_twice,
                offers_made, offers_accepted, offers_merged, offers_declined, offers_expired)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,
                     ?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28)",
            params![
                s.agent_id, s.day, s.notes, s.bytes, s.est_tokens, s.dup_within, s.dup_across, s.stale, s.refused_ops,
                s.passes_applied, s.passes_partly, s.passes_refused, s.passes_held, s.passes_failed, s.input_tokens,
                s.output_tokens, s.taken_at_ms, s.score_chars, s.lost_replaced, s.lost_repeated, s.lost_too_long,
                s.lost_unlisted, s.held_twice, s.offers_made, s.offers_accepted, s.offers_merged, s.offers_declined,
                s.offers_expired,
            ],
        )?;
        Ok(())
    }

    /// When the last snapshot of any agent was taken, or `None` when none was.
    pub fn snapshot_last_taken_ms(&self) -> Result<Option<i64>, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.query_row("SELECT MAX(taken_at_ms) FROM db_dream_snapshots", [], |r| r.get(0))?)
    }

    /// Every snapshot of `since_day` or later, oldest day first, then by agent.
    pub fn snapshots_since(&self, since_day: i64) -> Result<Vec<Snapshot>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT agent_id, day, notes, bytes, est_tokens, dup_within, dup_across, stale, refused_ops,
                    passes_applied, passes_partly, passes_refused, passes_held, passes_failed, input_tokens, output_tokens, taken_at_ms,
                    score_chars, lost_replaced, lost_repeated, lost_too_long, lost_unlisted, held_twice,
                    offers_made, offers_accepted, offers_merged, offers_declined, offers_expired
             FROM db_dream_snapshots WHERE day >= ?1 ORDER BY day, agent_id",
        )?;
        let rows = stmt
            .query_map(params![since_day], |r| {
                Ok(Snapshot {
                    agent_id: r.get(0)?,
                    day: r.get(1)?,
                    notes: r.get(2)?,
                    bytes: r.get(3)?,
                    est_tokens: r.get(4)?,
                    dup_within: r.get(5)?,
                    dup_across: r.get(6)?,
                    stale: r.get(7)?,
                    refused_ops: r.get(8)?,
                    passes_applied: r.get(9)?,
                    passes_partly: r.get(10)?,
                    passes_refused: r.get(11)?,
                    passes_held: r.get(12)?,
                    passes_failed: r.get(13)?,
                    input_tokens: r.get(14)?,
                    output_tokens: r.get(15)?,
                    taken_at_ms: r.get(16)?,
                    score_chars: r.get(17)?,
                    lost_replaced: r.get(18)?,
                    lost_repeated: r.get(19)?,
                    lost_too_long: r.get(20)?,
                    lost_unlisted: r.get(21)?,
                    held_twice: r.get(22)?,
                    offers_made: r.get(23)?,
                    offers_accepted: r.get(24)?,
                    offers_merged: r.get(25)?,
                    offers_declined: r.get(26)?,
                    offers_expired: r.get(27)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Remove the snapshots of days before `day`; how many went.
    pub fn snapshots_prune_before(&self, day: i64) -> Result<usize, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute("DELETE FROM db_dream_snapshots WHERE day < ?1", params![day])?)
    }

    /// What each agent's offers came to in `[from_ms, to_ms)`: made by when they were placed, the rest by when they
    /// were decided. Agents with neither are not listed.
    pub fn offer_stats(&self, from_ms: i64, to_ms: i64) -> Result<Vec<(String, OfferStats)>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stats: std::collections::BTreeMap<String, OfferStats> = std::collections::BTreeMap::new();
        let mut made = conn.prepare(
            "SELECT source_agent, COUNT(*) FROM db_pollination_offers WHERE created_at_ms >= ?1 AND created_at_ms < ?2
             GROUP BY source_agent",
        )?;
        for row in made.query_map(params![from_ms, to_ms], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
            let (agent, n) = row?;
            stats.entry(agent).or_default().made += n;
        }
        let mut decided = conn.prepare(
            "SELECT source_agent, state, COUNT(*) FROM db_pollination_offers WHERE decided_at_ms >= ?1 AND decided_at_ms < ?2
             GROUP BY source_agent, state",
        )?;
        let rows = decided.query_map(params![from_ms, to_ms], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)))?;
        for row in rows {
            let (agent, st, n) = row?;
            let s = stats.entry(agent).or_default();
            match st.as_str() {
                ostate::ACCEPTED => s.accepted += n,
                ostate::MERGED => s.merged += n,
                ostate::DECLINED => s.declined += n,
                ostate::EXPIRED => s.expired += n,
                _ => {}
            }
        }
        Ok(stats.into_iter().collect())
    }

    /// What each agent's personal passes queued in `[from_ms, to_ms)` came to: by how they ended, the operations a check
    /// refused and the tokens they cost. Agents with no pass in the span are not listed.
    pub fn dream_pass_stats(&self, from_ms: i64, to_ms: i64) -> Result<Vec<(String, PassStats)>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stats: std::collections::BTreeMap<String, PassStats> = std::collections::BTreeMap::new();
        let mut by_state = conn.prepare(
            "SELECT agent_id, state, COUNT(*), COALESCE(SUM(input_tokens), 0), COALESCE(SUM(output_tokens), 0) FROM db_dreams
             WHERE memory_kind = 'personal' AND created_at_ms >= ?1 AND created_at_ms < ?2 GROUP BY agent_id, state",
        )?;
        let rows = by_state.query_map(params![from_ms, to_ms], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?, r.get::<_, i64>(4)?))
        })?;
        for row in rows {
            let (agent, st, n, tin, tout) = row?;
            let s = stats.entry(agent).or_default();
            s.input_tokens += tin;
            s.output_tokens += tout;
            match st.as_str() {
                dstate::APPLIED => s.applied += n,
                dstate::PARTLY => s.partly += n,
                dstate::REFUSED => s.refused += n,
                dstate::HELD => s.held += n,
                dstate::FAILED => s.failed += n,
                _ => {}
            }
        }
        let mut refused = conn.prepare(
            "SELECT d.agent_id, COUNT(*) FROM db_dream_checks c JOIN db_dreams d ON d.id = c.dream_id
             WHERE c.outcome = ?3 AND d.memory_kind = 'personal' AND d.created_at_ms >= ?1 AND d.created_at_ms < ?2 GROUP BY d.agent_id",
        )?;
        let rows = refused.query_map(params![from_ms, to_ms, verdict::REFUSED], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        for row in rows {
            let (agent, n) = row?;
            stats.entry(agent).or_default().refused_ops += n;
        }
        Ok(stats.into_iter().collect())
    }
}

#[cfg(test)]
#[path = "dream_snapshots_tests.rs"]
mod tests;
