// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The token ledger of a Kanban task (`docs/specs/SPEC_TOKEN_ANALYSIS_PER_KANBAN_TASK_2026_11_22.md` section 4.2):
//! counters per `(task, stage, agent, host, provider, model, cause, basis)`, added to when a call is counted, so the
//! tally depends on no transcript and no history that is trimmed later. Counts only: no money column, no text.
//!
//! `db_work_spend_calls` keeps every call counted for 90 days with where it was counted and what was counted for it,
//! so a replay or a restart, however long, adds nothing, and a call that grows across its lines adds only the growth.

use std::collections::HashMap;

use rusqlite::{params, params_from_iter};
use serde::{Deserialize, Serialize};

use super::store::Store;
use super::StoreError;
use crate::backend::usage_of::Buckets;

/// The tables are created and migrated by [`super::work_schema`] (versioned, ordered steps), which
/// also adds the columns a later release wrote.

/// How long a counted call is remembered, so a transcript replayed from far back still adds nothing.
const CALLS_KEPT_MS: i64 = 90 * 24 * 3600 * 1000;

/// The stage a call after the task was released is counted under: the tally at release does not move.
pub const AFTER_RELEASE: &str = "after_release";

/// What one row of the ledger is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpendKey {
    pub work_id: String,
    /// One of the eight sources (`work_board_stages::SOURCES`), or [`AFTER_RELEASE`].
    pub stage: String,
    pub agent: String,
    pub host: String,
    pub provider: String,
    pub model: String,
    /// What led to the call; empty until the cause is set.
    pub cause: String,
    /// `held` or `shared` (the agent held several tasks and this was the one it took last).
    pub basis: String,
}

/// Counts to add to one row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpendAdd {
    pub key: SpendKey,
    pub calls: u64,
    pub buckets: Buckets,
    pub at: i64,
}

/// Counts taken from one row and given to another: a call first counted as overhead that a later line of it shows
/// belongs to a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpendMove {
    pub from: SpendKey,
    pub to: SpendKey,
    pub calls: u64,
    pub buckets: Buckets,
    pub at: i64,
}

/// A call counted from a zone: its id, where it was counted and what has been counted for it, so later lines of it
/// add only what grew.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CountedCall {
    pub zone: String,
    pub id: String,
    pub at: i64,
    pub key: SpendKey,
    pub counted: Buckets,
}

/// What the ledger knows of a call id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallKnown {
    No,
    /// Counted, and where and how much.
    Counted(CountedCall),
    /// Counted by a build that did not keep where: nothing more can be added to it.
    Unreadable,
}

/// A task's tally as the card receives it (`tokens` next to `prs` and `pr_rollup`): counts only.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CardTokens {
    /// The sum of the buckets below, up to release once released.
    pub total: u64,
    pub fresh_input: u64,
    pub cache_read: u64,
    /// The 5-minute and 1-hour writes added.
    pub cache_write: u64,
    pub output: u64,
    /// Only where the provider reports it apart from output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<u64>,
    /// `cache_read / (cache_read + cache_write + fresh_input)`, null when there was no input at all.
    pub cache_hit: Option<f64>,
    /// API calls counted; 0 means srv counts for this task and has seen no spend.
    pub calls: u64,
    /// The task is released and the figure no longer moves.
    #[serde(rename = "final")]
    pub is_final: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_release: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_measured: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub lower_bound: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outside_review_rounds: Option<u64>,
    /// `cancelled` or `failed` once the task ended that way: the figure is final like a released task's, and a
    /// roll-up leaves it out of the cost per merged pull request. Omitted for any other task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_as: Option<String>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl CardTokens {
    /// The card's figure from the counts up to release (`counted`) and after it (`late`).
    pub fn from_counts(calls: u64, counted: &Buckets, late: &Buckets, is_final: bool) -> Self {
        let write = counted.cache_write();
        let denominator = counted.uncached_input + counted.cache_read + write;
        let late_total = late.total();
        Self {
            total: counted.total(),
            fresh_input: counted.uncached_input,
            cache_read: counted.cache_read,
            cache_write: write,
            output: counted.output,
            thinking: (counted.reasoning > 0).then_some(counted.reasoning),
            cache_hit: (denominator > 0).then(|| counted.cache_read as f64 / denominator as f64),
            calls,
            is_final,
            after_release: (late_total > 0).then_some(late_total),
            ..Self::default()
        }
    }
}

const COUNTERS: [&str; 6] = ["uncached_input", "cache_read", "cache_write_5m", "cache_write_1h", "output", "reasoning"];

fn counter_values(b: &Buckets) -> [i64; 6] {
    [b.uncached_input, b.cache_read, b.cache_write_5m, b.cache_write_1h, b.output, b.reasoning].map(|n| i64::try_from(n).unwrap_or(i64::MAX))
}

impl Store {
    /// Add `adds` to the ledger, then carry out `moves`, and write `calls` (the calls counted or grown, with what has
    /// been counted for each) in one transaction, so they never disagree after a crash.
    pub fn work_spend_apply(&self, adds: &[SpendAdd], moves: &[SpendMove], calls: &[CountedCall]) -> Result<(), StoreError> {
        let mut conn = self.conn().lock().unwrap();
        let tx = conn.transaction()?;
        for add in adds {
            upsert(&tx, add)?;
        }
        for m in moves {
            take_from(&tx, &m.from, m.calls, &m.buckets)?;
            touch_board(&tx, &m.from.work_id, agentmux_common::time::now_ms())?;
            upsert(&tx, &SpendAdd { key: m.to.clone(), calls: m.calls, buckets: m.buckets, at: m.at })?;
        }
        for c in calls {
            let key = serde_json::to_string(&c.key).unwrap_or_default();
            let counted = serde_json::to_string(&c.counted).unwrap_or_default();
            tx.execute(
                "INSERT INTO db_work_spend_calls (zone, id, at, key, counted) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (zone, id) DO UPDATE SET counted = excluded.counted, key = excluded.key",
                params![c.zone, c.id, c.at, key, counted],
            )?;
        }
        if let Some(newest) = calls.iter().map(|c| c.at).max() {
            tx.execute("DELETE FROM db_work_spend_calls WHERE at < ?1", params![newest - CALLS_KEPT_MS])?;
        }
        Ok(tx.commit()?)
    }

    /// What the ledger knows of the call `id` of `zone`.
    pub fn work_spend_call(&self, zone: &str, id: &str) -> CallKnown {
        let conn = self.conn().lock().unwrap();
        let row = conn.query_row("SELECT at, key, counted FROM db_work_spend_calls WHERE zone = ?1 AND id = ?2", params![zone, id], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
        });
        let Ok((at, key, counted)) = row else { return CallKnown::No };
        match (serde_json::from_str(&key), serde_json::from_str(&counted)) {
            (Ok(key), Ok(counted)) => CallKnown::Counted(CountedCall { zone: zone.to_string(), id: id.to_string(), at, key, counted }),
            _ => CallKnown::Unreadable,
        }
    }

    /// Each task's counts: those up to release and those after it.
    pub fn work_spend_sums(&self, work_ids: &[String]) -> Result<HashMap<String, (u64, Buckets, Buckets)>, StoreError> {
        let conn = self.conn().lock().unwrap();
        sums_in(&conn, work_ids)
    }
}

fn upsert(tx: &rusqlite::Transaction, add: &SpendAdd) -> Result<(), StoreError> {
    let sql = format!(
        "INSERT INTO db_work_spend (work_id, stage, agent, host, provider, model, cause, basis, calls, {cols}, first_at, last_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?16)
         ON CONFLICT (work_id, stage, agent, host, provider, model, cause, basis) DO UPDATE SET
             calls = calls + excluded.calls, {sums}, first_at = MIN(first_at, excluded.first_at), last_at = MAX(last_at, excluded.last_at)",
        cols = COUNTERS.join(", "),
        sums = COUNTERS.iter().map(|c| format!("{c} = {c} + excluded.{c}")).collect::<Vec<_>>().join(", "),
    );
    let k = &add.key;
    let [a, b, c, d, e, f] = counter_values(&add.buckets);
    tx.execute(&sql, params![k.work_id, k.stage, k.agent, k.host, k.provider, k.model, k.cause, k.basis, add.calls as i64, a, b, c, d, e, f, add.at])?;
    // Mark it changed at the write time, not the call's line time: a late flush must not land behind `since`.
    touch_board(tx, &k.work_id, agentmux_common::time::now_ms())?;
    Ok(())
}

/// Token changes are part of a card's answer (`card.tokens`), so a spend write marks the task changed for the
/// incremental Kanban list (which selects rows by queue/card `updated_at`).
fn touch_board(tx: &rusqlite::Transaction, work_id: &str, at_ms: i64) -> Result<(), StoreError> {
    tx.execute(
        "UPDATE db_work_queue SET updated_at = MAX(updated_at, ?2) WHERE id = ?1",
        params![work_id, at_ms],
    )?;
    tx.execute(
        "UPDATE db_work_cards SET updated_at = MAX(updated_at, ?2) WHERE work_id = ?1",
        params![work_id, at_ms],
    )?;
    Ok(())
}

/// Take `calls` and `buckets` off the row of `key`, and drop the row when nothing is left in it.
fn take_from(tx: &rusqlite::Transaction, key: &SpendKey, calls: u64, buckets: &Buckets) -> Result<(), StoreError> {
    let sets = COUNTERS.iter().enumerate().map(|(i, c)| format!("{c} = MAX({c} - ?{}, 0)", i + 10)).collect::<Vec<_>>().join(", ");
    let sql = format!(
        "UPDATE db_work_spend SET calls = MAX(calls - ?9, 0), {sets}
          WHERE work_id = ?1 AND stage = ?2 AND agent = ?3 AND host = ?4 AND provider = ?5 AND model = ?6 AND cause = ?7 AND basis = ?8"
    );
    let [a, b, c, d, e, f] = counter_values(buckets);
    tx.execute(&sql, params![key.work_id, key.stage, key.agent, key.host, key.provider, key.model, key.cause, key.basis, calls as i64, a, b, c, d, e, f])?;
    tx.execute(
        "DELETE FROM db_work_spend WHERE calls = 0 AND uncached_input = 0 AND cache_read = 0 AND cache_write_5m = 0 AND cache_write_1h = 0 AND output = 0 AND reasoning = 0",
        [],
    )?;
    Ok(())
}

/// [`Store::work_spend_sums`] on a connection already held.
pub(crate) fn sums_in(conn: &rusqlite::Connection, work_ids: &[String]) -> Result<HashMap<String, (u64, Buckets, Buckets)>, StoreError> {
    let mut out: HashMap<String, (u64, Buckets, Buckets)> = HashMap::new();
    for chunk in work_ids.chunks(500) {
        let marks = vec!["?"; chunk.len()].join(",");
        let sql = format!(
            "SELECT work_id, stage = '{AFTER_RELEASE}', SUM(calls), {sums}
               FROM db_work_spend WHERE work_id IN ({marks}) GROUP BY work_id, stage = '{AFTER_RELEASE}'",
            sums = COUNTERS.iter().map(|c| format!("SUM({c})")).collect::<Vec<_>>().join(", "),
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(chunk.iter()), |r| {
            let n = |i: usize| r.get::<_, i64>(i).map(|v| v.max(0) as u64);
            let buckets = Buckets { uncached_input: n(3)?, cache_read: n(4)?, cache_write_5m: n(5)?, cache_write_1h: n(6)?, output: n(7)?, reasoning: n(8)? };
            Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?, n(2)?, buckets))
        })?;
        for row in rows {
            let (id, late, calls, b) = row?;
            let entry = out.entry(id).or_default();
            let target = if late { &mut entry.2 } else { &mut entry.1 };
            *target = add(target, &b);
            if !late {
                entry.0 += calls;
            }
        }
    }
    Ok(out)
}

fn add(a: &Buckets, b: &Buckets) -> Buckets {
    Buckets {
        uncached_input: a.uncached_input + b.uncached_input,
        cache_read: a.cache_read + b.cache_read,
        cache_write_5m: a.cache_write_5m + b.cache_write_5m,
        cache_write_1h: a.cache_write_1h + b.cache_write_1h,
        output: a.output + b.output,
        reasoning: a.reasoning + b.reasoning,
    }
}

/// Fill each task's `card.tokens`: its tally, or the empty one when srv has counted nothing for it.
pub(crate) fn attach_tokens(conn: &rusqlite::Connection, tasks: &mut [super::work_board::BoardTask]) -> Result<(), StoreError> {
    let ids: Vec<String> = tasks.iter().map(|t| t.item.id.clone()).collect();
    let mut sums = sums_in(conn, &ids)?;
    let outside = super::work_waste::outside_rounds_in(conn, &ids)?;
    let closed = note_closed(conn, tasks)?;
    for t in tasks {
        let (calls, counted, late) = sums.remove(&t.item.id).unwrap_or_default();
        // Released once is final for good: a task reopened afterwards (a fix after release) keeps its figure.
        // So is one cancelled or failed: the spend was real, and a retry is the person's decision, not a new tally.
        let closed_as = closed.get(&t.item.id).cloned();
        let mut tokens = CardTokens::from_counts(calls, &counted, &late, is_released(t) || closed_as.is_some());
        tokens.outside_review_rounds = outside.get(&t.item.id).copied().filter(|n| *n > 0);
        tokens.closed_as = closed_as;
        t.card.tokens = Some(tokens);
    }
    Ok(())
}

/// How each task that has ended without a release ended (`cancelled` or `failed`), as first seen: a task in either
/// state is recorded once, and stays closed if it is retried or reopened. A task released is closed by its release.
fn note_closed(conn: &rusqlite::Connection, tasks: &[super::work_board::BoardTask]) -> Result<HashMap<String, String>, StoreError> {
    use super::work_queue::work_state as s;
    let mut out = HashMap::new();
    for chunk in tasks.chunks(500) {
        let marks = vec!["?"; chunk.len()].join(",");
        let mut stmt = conn.prepare(&format!("SELECT work_id, how FROM db_work_closed WHERE work_id IN ({marks})"))?;
        for row in stmt.query_map(params_from_iter(chunk.iter().map(|t| &t.item.id)), |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (id, how) = row?;
            out.insert(id, how);
        }
    }
    let ended: Vec<&super::work_board::BoardTask> =
        tasks.iter().filter(|t| !out.contains_key(&t.item.id) && !is_released(t) && matches!(t.item.state.as_str(), s::CANCELLED | s::FAILED)).collect();
    for t in ended {
        conn.execute("INSERT OR IGNORE INTO db_work_closed (work_id, how, at) VALUES (?1, ?2, ?3)", params![t.item.id, t.item.state, t.item.updated_at])?;
        out.insert(t.item.id.clone(), t.item.state.clone());
    }
    Ok(out)
}

/// Whether the task's pull request has shipped in a release. That is recorded once and never undone, so it holds
/// when the task is reopened or moved after it (the tally at release is the card's figure, and the spend that comes
/// later is [`AFTER_RELEASE`]; a reopened task is the person's decision, not a new tally).
fn is_released(t: &super::work_board::BoardTask) -> bool {
    // Until a task is finished, another repository's release is not a release of its work.
    use super::work_queue::work_state as s;
    let finished = matches!(t.item.state.as_str(), s::DONE | s::CANCELLED);
    let elsewhere = !finished && super::work_prs::linked_elsewhere(&t.card.repo, &t.card.pr_url);
    !elsewhere && t.card.pr.as_ref().is_some_and(|p| !p.released_in.is_empty())
}

/// The stage a task is in now, as the board's `columnOf` puts it, for a task whose holder is working (so never
/// the part of `needs` that comes from the holder's own state). A task released is [`AFTER_RELEASE`], in whatever
/// state it is now.
pub fn stage_of(t: &super::work_board::BoardTask) -> &'static str {
    if t.card.tokens.as_ref().is_some_and(|k| k.closed_as.is_some()) {
        return AFTER_RELEASE;
    }
    placed(t)
}

/// Where a factory places a task: [`stage_of`] without the mark of how it once ended. That mark stays when a failed task
/// is retried, which is right for what the task cost and wrong for where it stands. A cancelled task has no next stage.
pub fn factory_stage_of(t: &super::work_board::BoardTask) -> &'static str {
    if t.item.state == super::work_queue::work_state::CANCELLED {
        return AFTER_RELEASE;
    }
    placed(t)
}

fn placed(t: &super::work_board::BoardTask) -> &'static str {
    use super::work_queue::work_state as s;
    let research = |kind: &str| matches!(kind.trim().to_ascii_lowercase().as_str(), "spec" | "research");
    let specd = || {
        let after = &t.card.after;
        after.iter().any(|a| research(&a.kind)) && after.iter().all(|a| a.state == s::DONE || a.state == s::CANCELLED) && after.iter().any(|a| research(&a.kind) && a.state == s::DONE)
    };
    if is_released(t) {
        return AFTER_RELEASE;
    }
    match t.item.state.as_str() {
        s::OPEN | s::HELD => if specd() { "specd" } else { "backlog" },
        s::REVIEW => "review",
        s::DONE | s::CANCELLED => "merged",
        s::BLOCKED | s::FAILED => "needs",
        s::CLAIMED => super::work_prs::pr_stage(t).unwrap_or(if research(&t.item.kind) { "research" } else { "progress" }),
        _ => "backlog",
    }
}

/// The stage the task was in at `at_ms`, for a call that is counted after it was made (a Codex turn's calls are read
/// when the turn exits). It is [`stage_of`] moved back past what happened later: a release or a merge after the call
/// leaves the call before it, and a pull request or a hand-in after the call leaves it in progress.
/// `review_since` is when the task first showed its pull request or was handed in ([`Store::work_review_since`]).
pub fn stage_at(t: &super::work_board::BoardTask, review_since: Option<i64>, at_ms: i64) -> &'static str {
    use super::work_queue::work_state as s;
    let now = stage_of(t);
    let closed = t.card.tokens.as_ref().is_some_and(|k| k.closed_as.is_some());
    let pr = t.card.pr.as_ref();
    let mut stage = now;
    if stage == AFTER_RELEASE && !closed && pr.and_then(|p| p.released_at).is_some_and(|r| at_ms < r) {
        stage = match t.item.state.as_str() {
            s::DONE | s::CANCELLED => "merged",
            _ => "review",
        };
    }
    if stage == "merged" && pr.and_then(|p| p.merged_at).is_some_and(|m| at_ms < m) {
        stage = "review";
    }
    if stage == "review" && review_since.is_some_and(|r| at_ms < r) {
        stage = if matches!(t.item.kind.trim().to_ascii_lowercase().as_str(), "spec" | "research") { "research" } else { "progress" };
    }
    stage
}

impl Store {
    /// When a task first showed its pull request (the earliest link on its card) or was handed in (its earliest
    /// `submitted` event); `None` when neither is on record.
    pub fn work_review_since(&self, work_id: &str) -> Option<i64> {
        let conn = self.conn().lock().unwrap();
        conn.query_row(
            "SELECT MIN(at) FROM (
                SELECT linked_at AS at FROM db_work_card_prs WHERE work_id = ?1 AND unlinked = 0 AND linked_at > 0
                UNION ALL
                SELECT at FROM db_work_events WHERE work_id = ?1 AND kind = 'submitted')",
            params![work_id],
            |r| r.get::<_, Option<i64>>(0),
        )
        .ok()
        .flatten()
    }
}

#[cfg(test)]
#[path = "work_spend_tests.rs"]
mod tests;
