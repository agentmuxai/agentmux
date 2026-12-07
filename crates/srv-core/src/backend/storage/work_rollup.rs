// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The board's token roll-up (`docs/specs/SPEC_TOKEN_ANALYSIS_PER_KANBAN_TASK_2026_11_22.md` section 5.3): what a board's
//! tasks spent in a range, as counts. A median and a 90th percentile (a mean hides the heavy few) for the tasks whose
//! pull request merged, the same by task kind, the stages that took the most, the cache hit rate, and the tasks that
//! ended without merging listed apart, so they are never taken for a cost per merged pull request.

use std::collections::HashMap;

use rusqlite::{params, params_from_iter};
use serde::Serialize;

use super::store::Store;
use super::work_board::BoardTask;
use super::work_queue::work_state;
use super::work_spend::AFTER_RELEASE;
use super::StoreError;

/// The most tasks one roll-up reads.
const MAX_TASKS: usize = 20_000;
/// How many of the heaviest tasks are named.
const TOP: usize = 5;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// A set of task totals as a median and a 90th percentile.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Spread {
    pub tasks: u64,
    pub median: u64,
    pub p90: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KindSpread {
    pub kind: String,
    #[serde(flatten)]
    pub spread: Spread,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StageTotal {
    pub name: String,
    pub total: u64,
}

/// Tasks that ended one way, and what they spent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct EndedTotal {
    pub tasks: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Apart {
    pub cancelled: EndedTotal,
    pub failed: EndedTotal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TopTask {
    /// The task as its board names it (`#12`, `work#12`).
    #[serde(rename = "ref")]
    pub task_ref: String,
    pub title: String,
    pub total: u64,
}

/// The roll-up of one board (or every board) over a range.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Rollup {
    pub merged: Spread,
    pub by_kind: Vec<KindSpread>,
    pub stages: Vec<StageTotal>,
    pub cache_hit: Option<f64>,
    /// Tasks in range with no counted spend: not a zero cost, a task srv has seen nothing of.
    pub not_counted: u64,
    /// More tasks than one roll-up reads: the oldest were left out, so the figures are of the newest.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub partial: bool,
    pub apart: Apart,
    pub top: Vec<TopTask>,
}

/// The range a roll-up reads: `7d`, `30d` or `all`, as the first moment in it (none for all).
pub fn since_of(range: &str, now_ms: i64) -> Option<Option<i64>> {
    match range {
        "7d" => Some(Some(now_ms - 7 * DAY_MS)),
        "30d" => Some(Some(now_ms - 30 * DAY_MS)),
        "all" => Some(None),
        _ => None,
    }
}

/// The median (the middle one, the mean of the two middle ones for an even count) and the nearest-rank 90th percentile.
fn spread(mut totals: Vec<u64>) -> Spread {
    totals.sort_unstable();
    let n = totals.len();
    if n == 0 {
        return Spread::default();
    }
    let median = if n % 2 == 1 { totals[n / 2] } else { (totals[n / 2 - 1] + totals[n / 2]) / 2 };
    let rank = (n * 9).div_ceil(10).max(1);
    Spread { tasks: n as u64, median, p90: totals[rank - 1] }
}

fn is_merged(t: &BoardTask) -> bool {
    t.card.pr_rollup.merged > 0 || t.card.pr.as_ref().is_some_and(|p| p.merged_at.is_some())
}

/// The day a task counts for: when it was released, or ended without merging, or merged; while it is still open,
/// its last counted spend; failing all that, when it last changed.
fn anchor(t: &BoardTask, closed_at: Option<i64>, last_spend: Option<i64>) -> i64 {
    let pr = t.card.pr.as_ref();
    // A merge noted by a pull request event is on the card's linked pull requests, not on the legacy row.
    let merged = t.card.prs.iter().filter_map(|p| p.merged_at).max().or_else(|| pr.and_then(|p| p.merged_at));
    pr.and_then(|p| p.released_at).or(closed_at).or(merged).or(last_spend).unwrap_or(t.item.updated_at)
}

impl Store {
    /// `board_id`'s tasks (every board when none) whose day falls in the range, rolled up.
    pub fn work_tokens_rollup(&self, board_id: Option<&str>, since_ms: Option<i64>, now_ms: i64) -> Result<Rollup, StoreError> {
        let tasks = self.work_board_list_in(board_id, 0, MAX_TASKS, now_ms)?;
        let ids: Vec<String> = tasks.iter().map(|t| t.item.id.clone()).collect();
        let conn = self.conn().lock().unwrap();
        // (stage, total) and the last time of any, per task.
        let mut per_stage: HashMap<String, Vec<(String, u64)>> = HashMap::new();
        let mut last_spend: HashMap<String, i64> = HashMap::new();
        let mut closed_at: HashMap<String, i64> = HashMap::new();
        for chunk in ids.chunks(500) {
            let marks = vec!["?"; chunk.len()].join(",");
            let sql = format!(
                "SELECT work_id, stage, SUM(uncached_input + cache_read + cache_write_5m + cache_write_1h + output + reasoning), MAX(last_at)
                   FROM db_work_spend WHERE work_id IN ({marks}) GROUP BY work_id, stage"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(chunk.iter()), |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?)))?;
            for row in rows {
                let (id, stage, total, last) = row?;
                per_stage.entry(id.clone()).or_default().push((stage, total.max(0) as u64));
                let latest = last_spend.entry(id).or_insert(last);
                *latest = (*latest).max(last);
            }
            let mut stmt = conn.prepare(&format!("SELECT work_id, at FROM db_work_closed WHERE work_id IN ({marks})"))?;
            for row in stmt.query_map(params_from_iter(chunk.iter()), |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
                let (id, at) = row?;
                closed_at.insert(id, at);
            }
        }
        drop(conn);
        let in_range = |t: &&BoardTask| since_ms.is_none_or(|since| anchor(t, closed_at.get(&t.item.id).copied(), last_spend.get(&t.item.id).copied()) >= since);
        let mut out = build(tasks.iter().filter(in_range).collect(), &per_stage);
        out.partial = tasks.len() >= MAX_TASKS;
        Ok(out)
    }
}

/// The roll-up of the tasks given, with the stage totals each of them has.
fn build(tasks: Vec<&BoardTask>, per_stage: &HashMap<String, Vec<(String, u64)>>) -> Rollup {
    let mut out = Rollup::default();
    let mut merged_totals = Vec::new();
    let mut kinds: HashMap<String, Vec<u64>> = HashMap::new();
    let mut stages: HashMap<String, u64> = HashMap::new();
    let (mut fresh, mut read, mut write) = (0u64, 0u64, 0u64);
    let mut heavy: Vec<(u64, &BoardTask)> = Vec::new();
    for t in tasks {
        let tokens = t.card.tokens.clone().unwrap_or_default();
        // A task srv counted nothing for is named, never taken for a zero: it is in none of the spreads.
        if tokens.calls == 0 {
            out.not_counted += 1;
            continue;
        }
        (fresh, read, write) = (fresh + tokens.fresh_input, read + tokens.cache_read, write + tokens.cache_write);
        for (stage, total) in per_stage.get(&t.item.id).into_iter().flatten().filter(|(s, _)| s != AFTER_RELEASE) {
            *stages.entry(stage.clone()).or_default() += total;
        }
        if is_merged(t) {
            merged_totals.push(tokens.total);
            let kind = t.item.kind.trim().to_lowercase();
            kinds.entry(if kind.is_empty() { "untyped".to_string() } else { kind }).or_default().push(tokens.total);
        } else {
            let ended = match (tokens.closed_as.as_deref(), t.item.state.as_str()) {
                (Some(work_state::CANCELLED), _) | (None, work_state::CANCELLED) => Some(&mut out.apart.cancelled),
                (Some(work_state::FAILED), _) | (None, work_state::FAILED) => Some(&mut out.apart.failed),
                _ => None,
            };
            if let Some(ended) = ended {
                ended.tasks += 1;
                ended.total += tokens.total;
            }
        }
        if tokens.total > 0 {
            heavy.push((tokens.total, t));
        }
    }
    out.merged = spread(merged_totals);
    out.by_kind = kinds.into_iter().map(|(kind, totals)| KindSpread { kind, spread: spread(totals) }).collect();
    out.by_kind.sort_by(|a, b| b.spread.median.cmp(&a.spread.median).then_with(|| a.kind.cmp(&b.kind)));
    out.stages = stages.into_iter().filter(|(_, total)| *total > 0).map(|(name, total)| StageTotal { name, total }).collect();
    out.stages.sort_by(|a, b| b.total.cmp(&a.total).then_with(|| a.name.cmp(&b.name)));
    let denominator = fresh + read + write;
    out.cache_hit = (denominator > 0).then(|| read as f64 / denominator as f64);
    heavy.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.card.name().cmp(&b.1.card.name())));
    out.top = heavy.into_iter().take(TOP).map(|(total, t)| TopTask { task_ref: t.card.name(), title: t.item.title.clone(), total }).collect();
    out
}

#[cfg(test)]
#[path = "work_rollup_tests.rs"]
mod tests;
