// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The steps a task went through, saved as they change, for its timeline.
//!
//! A task's column is worked out when it is read and never stored. Its history (`db_work_events`) does not name the
//! column and is trimmed [`EVENTS_RETENTION_MS`](super::work_board::EVENTS_RETENTION_MS) after the task ends.
//! `db_work_steps` keeps one row each time the column, the holder, or whether it waits for a person changed. srv's
//! Kanban loop writes it ([`Store::work_steps_record`]), and a read writes what is due first, so it is never pruned
//! with the history: a task's rows go when the task is deleted.
//!
//! A task that was there before this table has its rows rebuilt from what its history still holds, marked `rebuilt`.
//!
//! Not recorded: an agent waiting inside its own pane (a permission prompt, a sign-in), and working against idle.

use std::collections::HashMap;

use rusqlite::{params, params_from_iter, Connection, OptionalExtension, TransactionBehavior};
use serde::Serialize;

use super::store::Store;
use super::work_board::{q_cols, row_to_card, BoardTask, CARD_COLS};
use super::work_queue::{row_to_item, work_state};
use super::work_spend::{factory_stage_of, AFTER_RELEASE};
use super::StoreError;

/// Tasks read and written per transaction, so a long sweep doesn't hold the store.
const PER_TRANSACTION: usize = 200;
/// The columns `row_to_step` reads. Named, so a later column can be added under an older build.
const STEP_COLS: &str = "at, step, waiting, ended, who, rebuilt";

/// One part of a task's time: where it was from `at` until the next row's `at`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct WorkStep {
    pub at: i64,
    /// The board source the task was in (`backlog`, `research`, `specd`, `progress`, `needs`, `review`, `merged`,
    /// `released`), or `cancelled` or `failed`.
    pub step: String,
    /// It waits for a person: a question, or a hand-in to accept.
    pub waiting: bool,
    /// The task ended here: no time runs after it.
    pub ended: bool,
    /// Who held it.
    pub who: String,
    /// Rebuilt from the task's history, not saved as it happened.
    pub rebuilt: bool,
}

impl WorkStep {
    fn new(step: &str, waiting: bool, ended: bool, who: &str) -> Self {
        WorkStep { step: step.to_string(), waiting, ended, who: who.to_string(), ..Default::default() }
    }

    fn same_place(&self, other: &WorkStep) -> bool {
        self.step == other.step && self.waiting == other.waiting && self.ended == other.ended && self.who == other.who
    }
}

/// Where a task stands now, with no time.
fn standing(t: &BoardTask) -> WorkStep {
    use work_state as s;
    let state = t.item.state.as_str();
    let who = if matches!(state, s::CLAIMED | s::BLOCKED | s::REVIEW) { t.item.claimed_by.as_str() } else { "" };
    if state == s::CANCELLED {
        return WorkStep::new("cancelled", false, true, "");
    }
    match factory_stage_of(t) {
        AFTER_RELEASE => WorkStep::new("released", false, true, ""),
        _ if state == s::FAILED => WorkStep::new("failed", false, true, ""),
        step => WorkStep::new(step, matches!(state, s::BLOCKED | s::REVIEW), state == s::DONE, who),
    }
}

/// When the task came to stand at `step`, after the row at `after`: the merge or release it names, else the task's last
/// write. A task that is specd because another finished was not written itself.
fn changed_at(t: &BoardTask, step: &WorkStep, after: i64, now_ms: i64) -> i64 {
    let pr = t.card.pr.as_ref();
    let named = match step.step.as_str() {
        "released" => pr.and_then(|p| p.released_at),
        "merged" => pr.and_then(|p| p.merged_at),
        "specd" => Some(now_ms),
        _ => None,
    };
    let at = named.filter(|at| *at > after).unwrap_or_else(|| t.item.updated_at.max(t.card.updated_at));
    at.max(after + 1).min(now_ms.max(after + 1))
}

/// Something the history or the pull request says happened to a task.
enum Seen {
    Moved { to: String, claimed_by: Option<String> },
    Linked,
    Merged,
    Released,
}

/// What the history and the pull request still say happened to `t`, oldest first.
fn seen_events(conn: &Connection, t: &BoardTask) -> Result<Vec<(i64, Seen)>, StoreError> {
    let mut seen: Vec<(i64, Seen)> = Vec::new();
    let mut stmt = conn.prepare_cached(
        "SELECT at, kind, to_state, actor, actor_kind, body FROM db_work_events WHERE work_id = ?1 AND to_state <> '' ORDER BY at, id",
    )?;
    let rows = stmt.query_map(params![t.item.id], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?))
    })?;
    for row in rows {
        let (at, kind, to, actor, actor_kind, body) = row?;
        // A start or a tracking is recorded by whoever asked for it; the agent is named in its text.
        let claimed_by = match kind.as_str() {
            "claimed" if actor_kind == "agent" => Some(actor),
            "started" => body.strip_prefix("on ").map(str::to_string),
            "tracked" => body.strip_suffix("'s work").map(str::to_string),
            _ => None,
        };
        seen.push((at, Seen::Moved { to, claimed_by }));
    }
    // Another repository's pull request is something the work needed, and says nothing about its step.
    if !super::work_prs::linked_elsewhere(&t.card.repo, &t.card.pr_url) {
        let linked: Option<i64> = conn.query_row(
            "SELECT MIN(linked_at) FROM db_work_card_prs WHERE work_id = ?1 AND unlinked = 0 AND linked_at > 0",
            params![t.item.id],
            |r| r.get(0),
        )?;
        seen.extend(linked.map(|at| (at, Seen::Linked)));
        if let Some(pr) = t.card.pr.as_ref() {
            seen.extend(pr.merged_at.map(|at| (at, Seen::Merged)));
            seen.extend(pr.released_at.filter(|_| !pr.released_in.is_empty()).map(|at| (at, Seen::Released)));
        }
    }
    seen.sort_by_key(|(at, _)| *at);

    Ok(seen)
}

/// The rows of a task seen for the first time: what its history and pull request still say happened, then where it
/// stands. The history does not say when a task became specd, so that shows as backlog.
fn rebuilt(conn: &Connection, t: &BoardTask, now_ms: i64) -> Result<Vec<WorkStep>, StoreError> {
    use work_state as s;
    let seen = seen_events(conn, t)?;

    let research = matches!(t.item.kind.trim().to_ascii_lowercase().as_str(), "spec" | "research");
    let mut out: Vec<WorkStep> = Vec::new();
    let (mut holder, mut linked, mut merged, mut state) = (String::new(), false, false, String::new());
    for (at, event) in seen {
        let next = match event {
            Seen::Moved { to, claimed_by } => {
                if let Some(who) = claimed_by {
                    holder = who;
                }
                state = to;
                // Taken back, finished or waiting again: whoever had it no longer does.
                if !matches!(state.as_str(), s::CLAIMED | s::BLOCKED | s::REVIEW) {
                    holder.clear();
                }
                match state.as_str() {
                    s::CLAIMED if merged => WorkStep::new("merged", false, false, &holder),
                    s::CLAIMED if linked => WorkStep::new("review", false, false, &holder),
                    s::CLAIMED => WorkStep::new(if research { "research" } else { "progress" }, false, false, &holder),
                    s::BLOCKED => WorkStep::new("needs", true, false, &holder),
                    s::REVIEW => WorkStep::new("review", true, false, &holder),
                    s::DONE => WorkStep::new("merged", false, true, ""),
                    s::CANCELLED => WorkStep::new("cancelled", false, true, ""),
                    s::FAILED => WorkStep::new("failed", false, true, ""),
                    _ => WorkStep::new("backlog", false, false, ""),
                }
            }
            Seen::Linked => {
                linked = true;
                if state != s::CLAIMED {
                    continue;
                }
                WorkStep::new("review", false, false, &holder)
            }
            Seen::Merged => {
                merged = true;
                if state != s::CLAIMED {
                    continue;
                }
                WorkStep::new("merged", false, false, &holder)
            }
            Seen::Released => WorkStep::new("released", false, true, ""),
        };
        if out.last().is_none_or(|last| !last.same_place(&next)) {
            out.push(WorkStep { at, rebuilt: true, ..next });
        }
    }

    let now = standing(t);
    match out.last() {
        Some(last) if last.same_place(&now) => {}
        Some(last) => {
            let at = changed_at(t, &now, last.at, now_ms);
            out.push(WorkStep { at, ..now });
        }
        // No history left: an open task has stood here since it was filed, an ended one is known only by its end.
        None => {
            let at = if now.ended { changed_at(t, &now, 0, now_ms) } else { t.item.created_at };
            out.push(WorkStep { at, rebuilt: true, ..now });
        }
    }
    Ok(out)
}

fn insert(conn: &Connection, work_id: &str, step: &WorkStep) -> Result<usize, StoreError> {
    Ok(conn
        .prepare_cached(
            "INSERT OR IGNORE INTO db_work_steps (work_id, at, step, waiting, ended, who, rebuilt)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?
        .execute(params![work_id, step.at, step.step, step.waiting, step.ended, step.who, step.rebuilt])?)
}

fn row_to_step(r: &rusqlite::Row) -> rusqlite::Result<WorkStep> {
    Ok(WorkStep {
        at: r.get("at")?,
        step: r.get("step")?,
        waiting: r.get("waiting")?,
        ended: r.get("ended")?,
        who: r.get("who")?,
        rebuilt: r.get("rebuilt")?,
    })
}

/// A task first seen this soon after it was filed has its whole history, so none of it counts as rebuilt.
const WHOLE_HISTORY_MS: i64 = 10 * 60_000;

/// Whether the task's history names a move after `since`.
fn moved_since(conn: &Connection, work_id: &str, since: i64) -> Result<bool, StoreError> {
    Ok(conn
        .prepare_cached("SELECT EXISTS (SELECT 1 FROM db_work_events WHERE work_id = ?1 AND at > ?2 AND to_state <> '')")?
        .query_row(params![work_id, since], |r| r.get(0))?)
}

/// Write the rows `t` is due, or its whole rebuilt list when it has none. Returns how many rows went in.
fn record_one(conn: &Connection, t: &BoardTask, now_ms: i64) -> Result<usize, StoreError> {
    let sql = format!("SELECT {STEP_COLS} FROM db_work_steps WHERE work_id = ?1 ORDER BY at DESC, rowid DESC LIMIT 1");
    let last = conn
        .prepare_cached(&sql)?
        .query_row(params![t.item.id], row_to_step)
        .optional()?;
    let Some(mut last) = last else {
        let new = now_ms - t.item.created_at < WHOLE_HISTORY_MS;
        let mut n = 0;
        for mut step in rebuilt(conn, t, now_ms)? {
            step.rebuilt &= !new;
            n += insert(conn, &t.item.id, &step)?;
        }
        return Ok(n);
    };
    let now = standing(t);
    let mut n = 0;
    // A step entered and left since the last look shows only in the history.
    if moved_since(conn, &t.item.id, last.at)? {
        let seen_to = last.at;
        for mut step in rebuilt(conn, t, now_ms)?.into_iter().filter(|s| s.at > seen_to) {
            step.rebuilt = false;
            if step.who.is_empty() && step.step == now.step {
                step.who = now.who.clone();
            }
            if !last.same_place(&step) {
                n += insert(conn, &t.item.id, &step)?;
                last = step;
            }
        }
    }
    if !last.same_place(&now) {
        let at = changed_at(t, &now, last.at, now_ms);
        n += insert(conn, &t.item.id, &WorkStep { at, ..now })?;
    }
    Ok(n)
}

fn marks(n: usize) -> String {
    vec!["?"; n].join(",")
}

impl Store {
    /// Write what is due for these tasks. Returns how many rows went in.
    pub fn work_steps_record(&self, ids: &[String], now_ms: i64) -> Result<usize, StoreError> {
        let mut n = 0;
        for chunk in ids.chunks(PER_TRANSACTION) {
            let mut conn = self.conn().lock().unwrap();
            // Immediate, so two AgentMux processes on one store don't both write the same change.
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let sql = format!(
                "SELECT {q}, {CARD_COLS} FROM db_work_queue q JOIN db_work_cards c ON c.work_id = q.id WHERE q.id IN ({})",
                marks(chunk.len()),
                q = q_cols()
            );
            let mut tasks = {
                let mut stmt = tx.prepare(&sql)?;
                let rows = stmt.query_map(params_from_iter(chunk), |r| Ok(BoardTask { item: row_to_item(r)?, card: row_to_card(r)? }))?;
                rows.collect::<Result<Vec<_>, _>>()?
            };
            super::work_deps::attach_after(&tx, &mut tasks)?;
            super::work_prs::attach_prs(&tx, &mut tasks)?;
            for t in &tasks {
                n += record_one(&tx, t, now_ms)?;
            }
            tx.commit()?;
        }
        Ok(n)
    }

    /// The tasks whose step may have changed at or since `since_ms`: themselves, their pull request's state, or a task
    /// they start after.
    pub fn work_steps_changed_since(&self, since_ms: i64) -> Result<Vec<String>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT q.id FROM db_work_queue q JOIN db_work_cards c ON c.work_id = q.id
              WHERE q.updated_at >= ?1 OR c.updated_at >= ?1
                 OR q.id IN (SELECT work_id FROM db_work_prs WHERE updated_at >= ?1)
                 OR q.id IN (SELECT d.work_id FROM db_work_deps d JOIN db_work_queue p ON p.id = d.after_id
                              WHERE p.updated_at >= ?1)",
        )?;
        let rows = stmt.query_map(params![since_ms], |r| r.get(0))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Up to `limit` tasks with no step recorded yet, the latest written first.
    pub fn work_steps_missing(&self, limit: usize) -> Result<Vec<String>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT q.id FROM db_work_queue q JOIN db_work_cards c ON c.work_id = q.id
              WHERE NOT EXISTS (SELECT 1 FROM db_work_steps s WHERE s.work_id = q.id)
              ORDER BY q.updated_at DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |r| r.get(0))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// The steps of these tasks, each oldest first. A task with none is not in the answer.
    pub fn work_steps_of(&self, ids: &[String]) -> Result<HashMap<String, Vec<WorkStep>>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut out: HashMap<String, Vec<WorkStep>> = HashMap::new();
        for chunk in ids.chunks(500) {
            let ids = marks(chunk.len());
            let sql = format!("SELECT work_id, {STEP_COLS} FROM db_work_steps WHERE work_id IN ({ids}) ORDER BY at, rowid");
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(chunk), |r| Ok((r.get::<_, String>("work_id")?, row_to_step(r)?)))?;
            for row in rows {
                let (id, step) = row?;
                out.entry(id).or_default().push(step);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
#[path = "work_steps_tests.rs"]
mod tests;
