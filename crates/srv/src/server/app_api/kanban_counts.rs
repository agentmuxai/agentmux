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
use crate::backend::storage::work_boards::Board;
use crate::backend::storage::work_prs::pr_stage;
use crate::backend::storage::work_queue::{work_state, WorkItem};
use crate::server::app_api::kanban::holder_of;

use super::factory_gates;
use super::AppState;

/// The stage sources, in flow order: the columns a board's stage set takes from.
pub(crate) const SOURCES: [&str; 8] = ["backlog", "research", "specd", "progress", "needs", "review", "merged", "released"];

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

/// The column of a task's work in hand: where its pull request puts it, else research or progress.
fn working_column(t: &BoardTask) -> &'static str {
    pr_stage(t).unwrap_or(if is_research_kind(&t.item.kind) { "research" } else { "progress" })
}

/// The column a task belongs in: the port of the frontend's `columnOf`.
pub(crate) fn column_of(t: &BoardTask, holder: Option<&str>) -> &'static str {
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
        work_state::CLAIMED if claimed_needs_holder(holder) => "needs",
        work_state::CLAIMED => working_column(t),
        _ => "backlog",
    }
}

/// One stage source's counts.
#[derive(Debug, Default, PartialEq)]
pub(super) struct StageCount {
    pub(super) count: i64,
    pub(super) held: i64,
    pub(super) oldest_updated_at: Option<i64>,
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
pub(super) fn aggregate(tasks: &[BoardTask], holders: &[Option<&str>]) -> Vec<(&'static str, StageCount)> {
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

/// The tracked gates a task can be waiting at, counted over `tasks`: a spec or research task in
/// Review waits on the operator's word; a task whose blocking pull request waits on CI, a reviewer
/// or the merge queue waits at that gate (any open pull request, as the board's waits-on filter).
/// The look-check and operator-word gates are rules with no record today, so they carry no count.
pub(super) fn gate_counts(tasks: &[BoardTask]) -> Vec<(&'static str, i64)> {
    let mut out: Vec<(&str, i64)> = [("spec-approval", 0), ("checks", 0), ("review", 0), ("merge-queue", 0)]
        .into_iter()
        .collect();
    let bump = |out: &mut Vec<(&'static str, i64)>, id: &'static str| {
        if let Some((_, n)) = out.iter_mut().find(|(g, _)| *g == id) {
            *n += 1;
        }
    };
    for t in tasks {
        let for_a_check = t.card.done.as_ref().is_some_and(|d| d.waiting);
        if t.item.state == work_state::REVIEW && is_research_kind(&t.item.kind) && !for_a_check {
            bump(&mut out, "spec-approval");
        }
        for gate in ["checks", "review", "merge-queue"] {
            let waits = match gate {
                "checks" => "ci",
                "review" => "reviewer",
                _ => "queue",
            };
            if t.card.prs.iter().any(|p| p.state == "open" && p.waits_on == waits) {
                bump(&mut out, gate);
            }
        }
    }
    out
}

/// The factory's stage graph as data (SPEC_FACTORY_FLOW_LIVE_GRAPH_2026_12_19.md §3): the nodes are
/// the stage sources in flow order, the edges the flow between them (the spec-to-build edge is the
/// spec-fed build starting), and the gates work waits at, each after the node it follows. A
/// fleet-as-code blueprint replaces this definition when one exists; until then this is the graph.
pub(super) fn graph_json() -> Value {
    let nodes: Vec<Value> = SOURCES.iter().map(|s| json!({ "id": s, "stage": s })).collect();
    let flow = |from: &'static str, to: &'static str| json!({ "from": from, "to": to, "kind": "flow" });
    let edges = vec![
        flow("backlog", "research"),
        flow("research", "specd"),
        json!({ "from": "specd", "to": "progress", "kind": "spec-to-build" }),
        flow("progress", "review"),
        flow("review", "merged"),
        flow("merged", "released"),
    ];
    // A gate says who may mark it (`who`: `computed` by the app, `agent`, or `person`, which needs the person's own quoted
    // words), whether a new pull request head undoes a mark (`resets_on`) and whether it needs a `passed` mark (`needs`)
    // (the Factory MuxAPI spec 2.3). A gate that needs marks stays "rule only" until
    // its first mark, then is tracked.
    let gate = |id: &'static str, label: &'static str, after: &'static str, tracked: bool, who: &'static str, resets_on: &'static str, needs: &'static str| {
        json!({ "id": id, "label": label, "after": after, "tracked": tracked, "who": who, "resets_on": resets_on, "needs": needs })
    };
    let gates = vec![
        gate("spec-approval", "Spec approval", "specd", true, "computed", "none", "computed"),
        gate("checks", "Checks", "progress", true, "computed", "none", "computed"),
        gate("review", "Review", "progress", true, "computed", "none", "computed"),
        gate("merge-queue", "Merge queue", "review", true, "computed", "none", "computed"),
        gate("look-check", "Look check", "merged", false, "agent", "new_head", "marks"),
        gate("operator-word", "Operator's word", "merged", false, "person", "none", "marks"),
    ];
    json!({ "nodes": nodes, "edges": edges, "gates": gates })
}

/// The graph a board draws and its gates follow. Every board has the built-in one until a factory record gives it another.
pub(crate) fn graph_for_board(_board: &Board) -> Value {
    graph_json()
}

/// The graph of a board read from the store: its factory record's when it has one, else [`graph_for_board`]'s.
pub(crate) fn graph_of(store: &crate::backend::storage::store::Store, board: &Board) -> Value {
    crate::backend::factory::graph_for_board(store, &board.id).unwrap_or_else(|| graph_for_board(board))
}

/// The holder state `agent_json` would carry for `item`: its registration's live state, or gone.
pub(crate) fn holder_state(regs: &[crate::backend::reactive::types::AgentRegistration], mstore: &crate::backend::storage::store::Store, item: &WorkItem) -> Option<&'static str> {
    let reg = holder_of(regs, item)?;
    Some(agent_state::current_state(mstore, &reg.block_id).map_or("gone", |s| s.as_str()))
}

/// What the stage counts and the Factory's `line` and `bottlenecks` all read: the tasks of one board (or of
/// every board) and each holder's live state, so the three answers cannot disagree.
pub(super) struct Counted {
    pub(super) board: Option<Board>,
    pub(super) now: i64,
    pub(super) tasks: Vec<BoardTask>,
    pub(super) holders: Vec<Option<&'static str>>,
}

/// Load the tasks the counts cover for `board_key` (`all` for every board; none for the default). Blocking.
pub(super) fn counted(state: &AppState, board_key: Option<&str>) -> Result<Counted, String> {
    let (work, mstore) = (&state.work_store, &state.mstore);
    let regs = state.reactive_handler.list_agents();
    let now = now_ms();
    let all = board_key.is_some_and(|k| k.eq_ignore_ascii_case("all"));
    let board = if all { None } else { Some(work.work_board_resolve(board_key, now).map_err(|e| e.to_string())?) };
    let boards = work.work_boards_list(true, now).map_err(|e| e.to_string())?;
    let limit = COUNTS_LIMIT * boards.len().clamp(1, 8);
    let tasks = work.work_board_list_in(board.as_ref().map(|b| b.id.as_str()), now - FINISHED_WINDOW_MS, limit, now).map_err(|e| e.to_string())?;
    let holders = tasks.iter().map(|t| holder_state(&regs, mstore, &t.item)).collect();
    Ok(Counted { board, now, tasks, holders })
}

async fn stage_counts(state: &AppState, data: &Value) -> Result<Value, String> {
    let board_key = data.get("board").and_then(Value::as_str).map(str::trim).filter(|b| !b.is_empty()).map(str::to_string);
    let state = state.clone();
    tokio::task::spawn_blocking(move || {
        let Counted { board, now, tasks, holders } = counted(&state, board_key.as_deref())?;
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
        // A board with a factory record shows its own graph; every other board keeps the built-in software flow.
        let graph = board.as_ref().map_or_else(graph_json, |b| graph_of(&state.work_store, b));
        let mut gates: Vec<Value> = gate_counts(&tasks).iter().map(|(id, count)| json!({ "id": id, "count": count })).collect();
        // The gates that need marks: tracked once an agent has marked one, counting the tasks at the stage with no counted pass.
        let placed: Vec<(&BoardTask, &'static str)> = tasks
            .iter()
            .zip(&holders)
            .map(|(t, h)| (t, column_of(t, *h)))
            .filter(|(t, source)| !(*source == "merged" && t.item.state == work_state::CANCELLED))
            .collect();
        let marks = state.work_store.factory_gate_marks(board.as_ref().map(|b| b.id.as_str()), None).map_err(|e| e.to_string())?;
        let marked = factory_gates::marked_gate_entries(&factory_gates::rules_of(&graph), &marks, &placed, now);
        gates.retain(|g| !marked.iter().any(|m| m["id"] == g["id"]));
        gates.extend(marked);
        Ok(json!({
            "board": board.map_or("all".to_string(), |b| b.slug),
            "now": now,
            "stages": stages,
            "gates": gates,
            "graph": graph,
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
    use crate::backend::storage::work_spend::factory_stage_of;
    use crate::backend::storage::work_spend::CardTokens;

    #[derive(serde::Deserialize)]
    struct RepoName {
        repo: String,
        github: bool,
    }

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
    fn a_merged_pull_request_of_another_repository_is_not_the_tasks_merge() {
        let mut t = task("claimed");
        t.card.repo = "Acme/App".into();
        t.card.pr_url = "https://github.com/acme/engine/pull/7".into();
        assert_eq!(column_of(&t, Some("working")), "review", "open, so still in review");
        t.card.pr = Some(WorkPr { merged_at: Some(1), released_in: String::new(), released_at: None });
        assert_eq!(column_of(&t, Some("working")), "progress");
        assert_eq!(factory_stage_of(&t), "progress");
        // Nor is that repository's release a release of the task's work, whatever unfinished state it is in.
        t.card.pr = Some(WorkPr { merged_at: Some(1), released_in: "v1".into(), released_at: None });
        assert_eq!(factory_stage_of(&t), "progress");
        t.item.state = "held".into();
        assert_eq!(factory_stage_of(&t), "backlog");
        t.item.state = "claimed".into();
        t.card.pr = Some(WorkPr { merged_at: Some(1), released_in: String::new(), released_at: None });
        t.card.pr_url = "https://github.com/acme/app/pull/8".into();
        assert_eq!(column_of(&t, Some("working")), "merged");
        assert_eq!(factory_stage_of(&t), "merged");
    }

    /// The same names as `frontend/app/view/kanban/repository-names.json`, which the page test reads.
    #[test]
    fn a_card_repository_is_judged_as_the_page_judges_it() {
        let rows: Vec<RepoName> = serde_json::from_str(include_str!(
            "../../../../../frontend/app/view/kanban/repository-names.json"
        ))
        .unwrap();
        for row in rows {
            assert_eq!(
                crate::backend::storage::work_card_prs::owner_and_repo(&row.repo).is_some(),
                row.github,
                "{}",
                row.repo
            );
            let mut t = task("claimed");
            t.card.repo = row.repo.clone();
            t.card.pr_url = "https://github.com/acme/engine/pull/7".into();
            t.card.pr = Some(WorkPr { merged_at: Some(1), released_in: String::new(), released_at: None });
            let column = if row.github { "progress" } else { "merged" };
            assert_eq!(column_of(&t, Some("working")), column, "{}", row.repo);
        }
    }

    #[test]
    fn a_card_on_another_host_still_reaches_merged() {
        let mut t = task("claimed");
        t.card.repo = "https://gitlab.com/group/project".into();
        t.card.pr_url = "https://github.com/acme/app/pull/8".into();
        t.card.pr = Some(WorkPr { merged_at: Some(1), released_in: String::new(), released_at: None });
        assert_eq!(pr_stage(&t), Some("merged"));
        t.card.repo = "gitlab.com/group/project".into();
        assert_eq!(pr_stage(&t), Some("merged"));
        t.card.repo = "host/group/project".into();
        assert_eq!(pr_stage(&t), Some("merged"));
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
    fn gates_count_what_waits_on_them() {
        use crate::backend::storage::work_card_prs::WorkCardPr;
        let mut spec = task("review");
        spec.item.kind = "spec".into();
        let mut build = task("claimed");
        build.card.prs = vec![WorkCardPr { state: "open".into(), waits_on: "ci".into(), ..Default::default() }];
        let mut queued = task("claimed");
        queued.card.prs = vec![
            WorkCardPr { state: "merged".into(), waits_on: "queue".into(), ..Default::default() },
            WorkCardPr { state: "open".into(), waits_on: "reviewer".into(), ..Default::default() },
        ];
        let counts = gate_counts(&[spec, build, queued]);
        let by_gate: std::collections::HashMap<&str, i64> = counts.iter().copied().collect();
        assert_eq!(by_gate["spec-approval"], 1);
        assert_eq!(by_gate["checks"], 1);
        assert_eq!(by_gate["review"], 1);
        // The merged pull request's queue wait is history, not a current gate.
        assert_eq!(by_gate["merge-queue"], 0);
    }

    #[test]
    fn graph_is_the_default_flow() {
        let graph = graph_json();
        let nodes = graph["nodes"].as_array().expect("nodes");
        assert_eq!(nodes.len(), 8);
        assert_eq!(nodes[0]["stage"], "backlog");
        let gates = graph["gates"].as_array().expect("gates");
        assert_eq!(gates.len(), 6);
        // Who may mark each gate, and whether a new head undoes a mark.
        let rule = |i: usize| (gates[i]["who"].as_str().unwrap(), gates[i]["resets_on"].as_str().unwrap(), gates[i]["needs"].as_str().unwrap());
        assert_eq!(rule(1), ("computed", "none", "computed"));
        assert_eq!(rule(4), ("agent", "new_head", "marks"));
        assert_eq!(rule(5), ("person", "none", "marks"));
        // The look-check and operator-word gates are rules only: untracked, with no count anywhere.
        assert_eq!(gates[4]["id"], "look-check");
        assert_eq!(gates[4]["tracked"], false);
        assert_eq!(gates[5]["tracked"], false);
    }

    #[test]
    fn median_is_the_upper_middle() {
        assert_eq!(median(&[]), None);
        assert_eq!(median(&[7]), Some(7));
        assert_eq!(median(&[1, 9, 3]), Some(3));
        assert_eq!(median(&[1, 2, 3, 4]), Some(3));
    }
}
