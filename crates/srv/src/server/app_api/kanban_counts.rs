// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! `kanban.stage-counts` (docs/specs/SPEC_FACTORY_FLOW_LIVE_GRAPH_2026_12_19.md §2.2): per board and
//! stage, how many tasks sit there, how many of them are on hold, when the longest-unchanged one last
//! changed, and the median token tally. The Factory flow views read this instead of polling
//! `kanban.list`, whose whole-board answer is megabytes on a busy install
//! (SPEC_KANBAN_PERFORMANCE_2026_12_13.md).
//!
//! Which column a task sits in is the board's own computation
//! (`frontend/app/view/kanban/kanban-columns.ts` `columnOf`), ported here so the counts and the columns
//! cannot drift: same stored state, kind, `after` dependencies, PR facts and holder state.

use std::sync::Arc;

use serde_json::{json, Value};

use agentmux_common::time::now_ms;

use crate::backend::agent_state::{self};
use crate::backend::kanban::FINISHED_WINDOW_MS;
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::*;
use crate::backend::storage::work_board::BoardTask;
use crate::backend::storage::work_queue::{work_state, WorkItem};
use crate::server::app_api::kanban::holder_of;

use super::AppState;

/// The stage sources, in flow order: the columns a board's stage set takes from.
const SOURCES: [&str; 8] = ["backlog", "research", "specd", "progress", "needs", "review", "merged", "released"];

/// Tasks counted per board, mirroring `kanban.list`'s population: the pane follows the board with
/// `board: "all"`, whose limit is this per board times the board count (clamped), and filters locally —
/// so the counts cover the same tasks the columns can show, not a shorter window.
const COUNTS_LIMIT: usize = 500;

pub(super) fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let s = state.clone();
    engine.register_typed(COMMAND_KANBAN_STAGE_COUNTS, move |data: Value, _ctx| {
        let s = s.clone();
        async move { stage_counts(&s, &data).await }
    });
}

/// The kinds of task that write a document for the operator to approve, matched case-insensitively:
/// the frontend's `isResearchKind`.
fn is_research_kind(kind: &str) -> bool {
    matches!(kind.trim().to_ascii_lowercase().as_str(), "spec" | "research")
}

/// Approved and not started: a waiting task whose every predecessor is finished, at least one of them
/// a spec or research task that was accepted (done), not cancelled. The frontend's `isSpecd`.
fn is_specd(t: &BoardTask) -> bool {
    let after = &t.card.after;
    let research: Vec<_> = after.iter().filter(|a| is_research_kind(&a.kind)).collect();
    !research.is_empty()
        && after.iter().all(|a| a.state == work_state::DONE || a.state == work_state::CANCELLED)
        && research.iter().any(|a| a.state == work_state::DONE)
}

/// Whether a claimed task needs the operator because of its holder alone: the holder is gone or
/// waiting, or cannot work (out of quota, signed out, errored, stopped). The `claimed` arm of the
/// frontend's `needsReason`; `holder` is the holder's live state, or `None` for gone.
fn claimed_needs_holder(holder: Option<&str>) -> bool {
    matches!(holder, None | Some("gone" | "waiting" | "limited" | "signed_out" | "error" | "stopped"))
}

/// The column a task belongs in: the port of the frontend's `columnOf`.
fn column_of(t: &BoardTask, holder: Option<&str>) -> &'static str {
    match t.item.state.as_str() {
        work_state::OPEN | work_state::HELD => {
            if is_specd(t) {
                "specd"
            } else {
                "backlog"
            }
        }
        work_state::REVIEW => "review",
        work_state::DONE => {
            if t.card.pr.as_ref().is_some_and(|p| !p.released_in.is_empty()) {
                "released"
            } else {
                "merged"
            }
        }
        work_state::CANCELLED => "merged",
        work_state::BLOCKED | work_state::FAILED => "needs",
        work_state::CLAIMED => {
            if claimed_needs_holder(holder) {
                "needs"
            } else if t.card.pr.as_ref().and_then(|p| p.merged_at).is_some() {
                "merged"
            } else if !t.card.pr_url.is_empty() {
                "review"
            } else if is_research_kind(&t.item.kind) {
                "research"
            } else {
                "progress"
            }
        }
        _ => "backlog",
    }
}

/// One stage source's counts.
#[derive(Debug, Default, PartialEq)]
struct StageCount {
    count: i64,
    held: i64,
    oldest_updated_at: Option<i64>,
    tokens: Vec<u64>,
}

impl StageCount {
    fn add(&mut self, t: &BoardTask) {
        self.count += 1;
        if t.item.state == work_state::HELD {
            self.held += 1;
        }
        self.oldest_updated_at = Some(self.oldest_updated_at.map_or(t.item.updated_at, |o| o.min(t.item.updated_at)));
        if let Some(tokens) = t.card.tokens.as_ref().filter(|x| x.total > 0) {
            self.tokens.push(tokens.total);
        }
    }

    fn median_tokens(&self) -> Option<u64> {
        median(&self.tokens)
    }
}

/// The median of `values` (the upper of the two middles for an even count), or `None` when empty.
fn median(values: &[u64]) -> Option<u64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    Some(sorted[sorted.len() / 2])
}

/// Counts per stage source for `tasks`, whose holder states (parallel to `tasks`) decide the claimed
/// arm. Cancelled tasks sit under Merged folded away, so the merged count excludes them, as the
/// column header's does.
fn aggregate(tasks: &[BoardTask], holders: &[Option<&str>]) -> Vec<(&'static str, StageCount)> {
    let mut out: Vec<(&str, StageCount)> = SOURCES.iter().map(|s| (*s, StageCount::default())).collect();
    for (t, holder) in tasks.iter().zip(holders) {
        let source = column_of(t, *holder);
        if source == "merged" && t.item.state == work_state::CANCELLED {
            continue;
        }
        if let Some((_, counts)) = out.iter_mut().find(|(s, _)| *s == source) {
            counts.add(t);
        }
    }
    out
}

/// The holder state `agent_json` would carry for `item`: its registration's live state, or gone.
fn holder_state(regs: &[crate::backend::reactive::types::AgentRegistration], mstore: &crate::backend::storage::store::Store, item: &WorkItem) -> Option<&'static str> {
    let reg = holder_of(regs, item)?;
    Some(agent_state::current_state(mstore, &reg.block_id).map_or("gone", |s| s.as_str()))
}

async fn stage_counts(state: &AppState, data: &Value) -> Result<Value, String> {
    let regs = state.reactive_handler.list_agents();
    let board_key = data.get("board").and_then(Value::as_str).map(str::trim).filter(|b| !b.is_empty()).map(str::to_string);
    let (work, mstore) = (state.work_store.clone(), state.mstore.clone());
    tokio::task::spawn_blocking(move || {
        let now = now_ms();
        let all = board_key.as_deref().is_some_and(|k| k.eq_ignore_ascii_case("all"));
        let board = if all {
            None
        } else {
            Some(work.work_board_resolve(board_key.as_deref(), now).map_err(|e| e.to_string())?)
        };
        let boards = work.work_boards_list(true, now).map_err(|e| e.to_string())?;
        let limit = COUNTS_LIMIT * boards.len().clamp(1, 8);
        let tasks = work
            .work_board_list_in(board.as_ref().map(|b| b.id.as_str()), now - FINISHED_WINDOW_MS, limit, now)
            .map_err(|e| e.to_string())?;
        let holders: Vec<Option<&str>> = tasks.iter().map(|t| holder_state(&regs, &mstore, &t.item)).collect();
        let stages: Vec<Value> = aggregate(&tasks, &holders)
            .iter()
            .map(|(stage, c)| {
                json!({
                    "stage": stage,
                    "count": c.count,
                    "held": c.held,
                    "oldest_updated_at": c.oldest_updated_at,
                    "median_tokens": c.median_tokens(),
                })
            })
            .collect();
        Ok(json!({
            "board": board.map_or("all".to_string(), |b| b.slug),
            "now": now,
            "stages": stages,
        }))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::storage::work_board::WorkCard;
    use crate::backend::storage::work_deps::AfterTask;
    use crate::backend::storage::work_prs::WorkPr;
    use crate::backend::storage::work_spend::CardTokens;

    fn task(state: &str) -> BoardTask {
        BoardTask {
            item: WorkItem {
                id: "t1".into(),
                title: String::new(),
                payload: String::new(),
                kind: String::new(),
                target_agent: String::new(),
                target_group: String::new(),
                priority: 0,
                state: state.into(),
                claimed_by: String::new(),
                target_agent_uid: String::new(),
                claimed_by_uid: String::new(),
                claim_expires: None,
                attempts: 0,
                max_attempts: 0,
                created_by: String::new(),
                created_by_uid: String::new(),
                created_at: 0,
                updated_at: 100,
                not_before: None,
                result: String::new(),
            },
            card: WorkCard::default(),
        }
    }

    fn after(kind: &str, state: &str) -> AfterTask {
        AfterTask { kind: kind.into(), state: state.into(), ..Default::default() }
    }

    #[test]
    fn columns_match_the_board() {
        assert_eq!(column_of(&task("open"), None), "backlog");
        assert_eq!(column_of(&task("held"), None), "backlog");
        let mut specd = task("open");
        specd.card.after = vec![after("Spec", "done")];
        assert_eq!(column_of(&specd, None), "specd");
        let mut unfinished = task("open");
        unfinished.card.after = vec![after("spec", "open")];
        assert_eq!(column_of(&unfinished, None), "backlog");
        assert_eq!(column_of(&task("review"), None), "review");
        assert_eq!(column_of(&task("blocked"), None), "needs");
        assert_eq!(column_of(&task("failed"), None), "needs");
        assert_eq!(column_of(&task("cancelled"), None), "merged");
        let mut done = task("done");
        assert_eq!(column_of(&done, None), "merged");
        done.card.pr = Some(WorkPr { merged_at: Some(1), released_in: "v1".into(), released_at: None });
        assert_eq!(column_of(&done, None), "released");
    }

    #[test]
    fn claimed_columns_follow_holder_pr_and_kind() {
        let working = task("claimed");
        assert_eq!(column_of(&working, Some("working")), "progress");
        assert_eq!(column_of(&working, Some("idle")), "progress");
        // A holder the board cannot show working needs the operator.
        assert_eq!(column_of(&working, None), "needs");
        assert_eq!(column_of(&working, Some("waiting")), "needs");
        assert_eq!(column_of(&working, Some("limited")), "needs");
        let mut research = task("claimed");
        research.item.kind = "research".into();
        assert_eq!(column_of(&research, Some("working")), "research");
        let mut with_pr = task("claimed");
        with_pr.card.pr_url = "https://example.invalid/pr/1".into();
        assert_eq!(column_of(&with_pr, Some("working")), "review");
        with_pr.card.pr = Some(WorkPr { merged_at: Some(1), released_in: String::new(), released_at: None });
        assert_eq!(column_of(&with_pr, Some("working")), "merged");
    }

    #[test]
    fn aggregate_counts_held_oldest_and_median() {
        let mut a = task("open");
        a.item.updated_at = 300;
        a.card.tokens = Some(CardTokens { total: 30, ..Default::default() });
        let mut b = task("held");
        b.item.updated_at = 100;
        b.card.tokens = Some(CardTokens { total: 10, ..Default::default() });
        let mut c = task("open");
        c.item.updated_at = 200;
        c.card.tokens = Some(CardTokens { total: 20, ..Default::default() });
        let cancelled = task("cancelled");
        let counts = aggregate(&[a, b, c, cancelled], &[None, None, None, None]);
        let by_stage: std::collections::HashMap<&str, &StageCount> = counts.iter().map(|(s, c)| (*s, c)).collect();
        // Cancelled tasks are folded away under Merged: not in its count.
        assert_eq!(by_stage["merged"].count, 0);
        let backlog = by_stage["backlog"];
        assert_eq!(backlog.count, 3);
        assert_eq!(backlog.held, 1);
        assert_eq!(backlog.oldest_updated_at, Some(100));
        assert_eq!(backlog.median_tokens(), Some(20));
        assert_eq!(by_stage["released"].median_tokens(), None);
    }

    #[test]
    fn median_is_the_upper_middle() {
        assert_eq!(median(&[]), None);
        assert_eq!(median(&[7]), Some(7));
        assert_eq!(median(&[1, 9, 3]), Some(3));
        assert_eq!(median(&[1, 2, 3, 4]), Some(3));
    }
}
