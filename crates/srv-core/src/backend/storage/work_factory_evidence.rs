// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! A card's evidence hash, the hash each gate mark was given for, and the drone runs gates started (the Factory
//! MuxAPI spec §2.5, §2.6). Whoever works the
//! card names what is to be judged; a mark records the hash it was checked against. On a gate that resets on new
//! evidence it counts only while the card still has that hash, and a new hash undoes it; other gates don't look.
//! AgentMux compares hashes it is told; it computes none.
//!
//! The three tables are made on open with no schema version step: a version step would make an older AgentMux sharing this
//! store refuse it. An older build reads none of them, and takes a mark with no hash on a gate that requires one.

use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::Serialize;

use super::store::Store;
use super::work_factory_gates::{mark_state, GateMark};
use super::StoreError;

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS db_factory_evidence (
    work_id  TEXT PRIMARY KEY,
    hash     TEXT NOT NULL,
    rev      INTEGER NOT NULL DEFAULT 1,
    by_agent TEXT NOT NULL,
    at       INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS db_factory_mark_hashes (
    board   TEXT NOT NULL,
    gate    TEXT NOT NULL,
    work_id TEXT NOT NULL,
    mark_at INTEGER NOT NULL,
    hash    TEXT NOT NULL,
    drone   TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (board, gate, work_id)
);
CREATE TABLE IF NOT EXISTS db_factory_gate_runs (
    run_id   TEXT PRIMARY KEY,
    board    TEXT NOT NULL,
    gate     TEXT NOT NULL,
    work_id  TEXT NOT NULL,
    drone    TEXT NOT NULL,
    hash     TEXT NOT NULL,
    head_key TEXT NOT NULL,
    by_agent TEXT NOT NULL,
    at       INTEGER NOT NULL,
    verdict  TEXT NOT NULL DEFAULT '',
    spent    INTEGER NOT NULL DEFAULT 0
);
";

/// A card's evidence hash as it stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Evidence {
    pub hash: String,
    /// One more each time the hash changes.
    pub rev: i64,
    pub by: String,
    pub at: i64,
}

/// A pass a new hash undid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lapsed {
    pub board: String,
    pub gate: String,
    /// The pass carried the person's own words.
    pub by_person: bool,
}

/// A drone run a gate started for one card (`Factory check`): the only kind of run whose mark that gate takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateRun {
    pub run_id: String,
    pub board: String,
    pub gate: String,
    pub work_id: String,
    /// `drone:<id>@<graph hash>`, as the gate's `by` names it.
    pub drone: String,
    /// The card's evidence hash when the run started.
    pub hash: String,
    /// The heads of the card's pull requests then.
    pub head_key: String,
    pub at: i64,
}

/// `sha256:` and 64 hex digits, lowercased; `None` for anything else.
pub fn evidence_hash(text: &str) -> Option<String> {
    let text = text.trim().to_ascii_lowercase();
    let hex = text.strip_prefix("sha256:")?;
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then_some(text)
}

/// The card's hash, or empty.
pub(super) fn current_hash(conn: &Connection, work_id: &str) -> rusqlite::Result<String> {
    let found = conn.query_row("SELECT hash FROM db_factory_evidence WHERE work_id = ?1", params![work_id], |r| r.get(0)).optional()?;
    Ok(found.unwrap_or_default())
}

/// Keep beside a mark the hash it was given for and the drone whose run made it; a mark with neither keeps neither.
pub(super) fn keep_mark_hash(tx: &Transaction, mark: &GateMark) -> rusqlite::Result<()> {
    if mark.hash.is_empty() && mark.drone.is_empty() {
        return drop_mark_hash(tx, &mark.board, &mark.gate, &mark.work_id);
    }
    tx.execute(
        "INSERT INTO db_factory_mark_hashes (board, gate, work_id, mark_at, hash, drone) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(board, gate, work_id) DO UPDATE SET mark_at = excluded.mark_at, hash = excluded.hash, drone = excluded.drone",
        params![mark.board, mark.gate, mark.work_id, mark.at, mark.hash, mark.drone],
    )?;
    Ok(())
}

pub(super) fn drop_mark_hash(conn: &Connection, board: &str, gate: &str, work_id: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM db_factory_mark_hashes WHERE board = ?1 AND gate = ?2 AND work_id = ?3", params![board, gate, work_id])?;
    Ok(())
}

/// The end of a `WHERE` on `db_work_queue` that makes a state change wait on the card's evidence being at the revision
/// its gates were judged at. Nothing for `None`.
pub(super) fn unmoved_sql(seen: Option<i64>) -> String {
    seen.map_or_else(String::new, |rev| {
        format!(" AND IFNULL((SELECT v.rev FROM db_factory_evidence v WHERE v.work_id = db_work_queue.id), 0) = {rev}")
    })
}

impl Store {
    /// Remember that a gate started this run, for `by`, before it starts. Returns which run of the gate on this card it
    /// is. With `limit`, `None` and nothing written once that many runs on the same evidence have not passed.
    pub fn factory_gate_run_add(&self, run: &GateRun, by: &str, limit: Option<usize>) -> Result<Option<usize>, StoreError> {
        let mut conn = self.conn().lock().unwrap();
        let tx = conn.transaction()?;
        if let Some(limit) = limit {
            let unpassed: i64 = tx.query_row(
                "SELECT COUNT(*) FROM db_factory_gate_runs
                  WHERE board = ?1 AND gate = ?2 AND work_id = ?3 AND hash = ?4 AND head_key = ?5 AND verdict <> ?6",
                params![run.board, run.gate, run.work_id, run.hash, run.head_key, mark_state::PASSED],
                |r| r.get(0),
            )?;
            if unpassed >= limit as i64 {
                return Ok(None);
            }
        }
        tx.execute(
            "INSERT INTO db_factory_gate_runs (run_id, board, gate, work_id, drone, hash, head_key, by_agent, at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![run.run_id, run.board, run.gate, run.work_id, run.drone, run.hash, run.head_key, by, run.at],
        )?;
        let number: i64 = tx.query_row(
            "SELECT COUNT(*) FROM db_factory_gate_runs WHERE board = ?1 AND gate = ?2 AND work_id = ?3",
            params![run.board, run.gate, run.work_id],
            |r| r.get(0),
        )?;
        tx.commit()?;
        Ok(Some(number as usize))
    }

    /// What the run `run_id` marked. Returns which run of the gate on the card it was, how many there have been, and who
    /// it was started for.
    pub fn factory_gate_run_answered(&self, run_id: &str, verdict: &str) -> Result<Option<(usize, usize, String)>, StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute("UPDATE db_factory_gate_runs SET verdict = ?2 WHERE run_id = ?1", params![run_id, verdict])?;
        Ok(conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM db_factory_gate_runs a
                          WHERE a.board = r.board AND a.gate = r.gate AND a.work_id = r.work_id AND a.rowid <= r.rowid),
                        (SELECT COUNT(*) FROM db_factory_gate_runs a
                          WHERE a.board = r.board AND a.gate = r.gate AND a.work_id = r.work_id),
                        r.by_agent
                   FROM db_factory_gate_runs r WHERE r.run_id = ?1",
                params![run_id],
                |r| Ok((r.get::<_, i64>(0)? as usize, r.get::<_, i64>(1)? as usize, r.get(2)?)),
            )
            .optional()?)
    }

    /// What a gate started the run `run_id` for, if one did and the card has not been sent back since.
    pub fn factory_gate_run(&self, run_id: &str) -> Result<Option<GateRun>, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn
            .query_row(
                "SELECT run_id, board, gate, work_id, drone, hash, head_key, at FROM db_factory_gate_runs WHERE run_id = ?1 AND spent = 0",
                params![run_id],
                |r| {
                    Ok(GateRun {
                        run_id: r.get(0)?,
                        board: r.get(1)?,
                        gate: r.get(2)?,
                        work_id: r.get(3)?,
                        drone: r.get(4)?,
                        hash: r.get(5)?,
                        head_key: r.get(6)?,
                        at: r.get(7)?,
                    })
                },
            )
            .optional()?)
    }

    /// Forget a run that did not start.
    pub fn factory_gate_run_drop(&self, run_id: &str) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute("DELETE FROM db_factory_gate_runs WHERE run_id = ?1", params![run_id])?;
        Ok(())
    }

    pub fn factory_evidence(&self, work_id: &str) -> Result<Option<Evidence>, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn
            .query_row("SELECT hash, rev, by_agent, at FROM db_factory_evidence WHERE work_id = ?1", params![work_id], |r| {
                Ok(Evidence { hash: r.get(0)?, rev: r.get(1)?, by: r.get(2)?, at: r.get(3)? })
            })
            .optional()?)
    }

    /// The revision of the card's evidence, 0 with none. Read it before judging gates, and pass it to the state change.
    pub fn factory_evidence_rev(&self, work_id: &str) -> Result<i64, StoreError> {
        Ok(self.factory_evidence(work_id)?.map_or(0, |e| e.rev))
    }

    /// Set the card's evidence hash (`hash` came through [`evidence_hash`]). The same hash changes nothing. Any other
    /// undoes, in one transaction, the passed marks given for another hash at the gates in `tied` (those that reset on
    /// new evidence). Returns what was undone.
    pub fn factory_evidence_set(&self, work_id: &str, hash: &str, tied: &[String], by: &str, now_ms: i64) -> Result<Vec<Lapsed>, StoreError> {
        let mut conn = self.conn().lock().unwrap();
        let tx = conn.transaction()?;
        if current_hash(&tx, work_id)? == hash {
            return Ok(Vec::new());
        }
        tx.execute(
            "INSERT INTO db_factory_evidence (work_id, hash, rev, by_agent, at) VALUES (?1, ?2, 1, ?3, ?4)
             ON CONFLICT(work_id) DO UPDATE SET hash = excluded.hash, rev = rev + 1, by_agent = excluded.by_agent, at = excluded.at",
            params![work_id, hash, by, now_ms],
        )?;
        let mut lapsed: Vec<Lapsed> = {
            let mut stmt = tx.prepare(
                "SELECT m.board, m.gate, m.quote_text <> '' FROM db_factory_gate_marks m
                   JOIN db_factory_mark_hashes h ON h.board = m.board AND h.gate = m.gate AND h.work_id = m.work_id AND h.mark_at = m.at
                  WHERE m.work_id = ?1 AND m.state = ?2 AND h.hash <> ?3",
            )?;
            let rows = stmt.query_map(params![work_id, mark_state::PASSED, hash], |r| {
                Ok(Lapsed { board: r.get(0)?, gate: r.get(1)?, by_person: r.get(2)? })
            })?;
            rows.collect::<Result<_, _>>()?
        };
        lapsed.retain(|l| tied.contains(&l.gate));
        for Lapsed { board, gate, .. } in &lapsed {
            tx.execute("DELETE FROM db_factory_gate_marks WHERE board = ?1 AND gate = ?2 AND work_id = ?3", params![board, gate, work_id])?;
            drop_mark_hash(&tx, board, gate, work_id)?;
            tx.execute(
                "INSERT INTO db_factory_gate_history (board, gate, work_id, event, by_agent, at, note, evidence, attested)
                 VALUES (?1, ?2, ?3, 'reset', ?4, ?5, 'the evidence changed', '', 0)",
                params![board, gate, work_id, by, now_ms],
            )?;
        }
        tx.commit()?;
        Ok(lapsed)
    }
}

#[cfg(test)]
#[path = "work_factory_evidence_tests.rs"]
mod tests;
