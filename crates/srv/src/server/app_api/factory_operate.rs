// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Factory operate: `advance`, `wip`, `hold_stage`, `release_stage`, `assign_next`.
//!
//! These check the factory's gates and limits, then use the Kanban moves that already exist. Nothing here
//! weakens a gate or releases a task on its own. A stage hold is a flag on the stage: the claim statements
//! themselves skip a task that sits there (they do not share one statement, so each one AND-s in the same
//! predicate). `act` returns `None` for any other action, the same shape as the gate actions.

use serde_json::{json, Value};

use agentmux_common::time::now_ms;

use crate::backend::storage::work_board::{BoardTask, WorkEvent};
use crate::backend::storage::work_boards::{parse_ref, Board, BoardError};
use crate::backend::storage::work_factory_gates::{effective, Effect, GateMark, GateRule, GateWho};
use crate::backend::storage::work_queue::work_state;
use crate::backend::storage::work_spend::{stage_of, AFTER_RELEASE};
use crate::backend::storage::store::Store;
use crate::backend::storage::work_board_stages::{self, StageSet};
use crate::backend::storage::StoreError;
use crate::backend::reactive::types::AgentRegistration;

use super::AppState;

const LEASE_MS: i64 = 120_000;
const LIST_CAP: usize = 2000;

/// An agent `assign_next` may start. `qualifier` and `area` are its seat; either can match the stage.
pub(crate) struct SeatCandidate {
    pub id: String,
    pub uid: String,
    pub qualifier: String,
    pub area: String,
    pub held: i64,
    pub state: String,
}

struct GateBlock {
    id: String,
    how: &'static str,
    who: &'static str,
}

enum Choose {
    Aimed,
    Why(&'static str),
}

// ---- the pure choices ----

fn is_research(kind: &str) -> bool {
    matches!(kind.trim().to_ascii_lowercase().as_str(), "spec" | "research")
}

fn matches_seat(stage_seat: &str, c: &SeatCandidate) -> bool {
    let seat = stage_seat.trim();
    !seat.is_empty() && (c.qualifier.eq_ignore_ascii_case(seat) || c.area.eq_ignore_ascii_case(seat))
}

/// The first idle agent of the stage's seat, or why there is none. Order: none seated, all limited, all busy.
fn pick_free<'a>(stage_seat: &str, cands: &'a [SeatCandidate]) -> Result<&'a SeatCandidate, &'static str> {
    let seated: Vec<&'a SeatCandidate> = cands.iter().filter(|c| matches_seat(stage_seat, c)).collect();
    if seated.is_empty() {
        return Err("none seated");
    }
    if seated.iter().all(|c| c.state == "limited" || c.state == "signed_out") {
        return Err("all limited");
    }
    seated.into_iter().find(|c| c.state == "idle" && c.held == 0).ok_or("all busy")
}

fn who_passes(who: GateWho) -> &'static str {
    match who {
        GateWho::Computed => "the app computes it",
        GateWho::Agent => "an agent that can see the board",
        GateWho::Person => "the person's own words",
    }
}

fn open_waits(task: &BoardTask, waits: &str) -> bool {
    task.card.prs.iter().any(|p| p.state == "open" && p.waits_on == waits)
}

/// A computed gate blocks when this task is one the stage counts would count.
fn computed_blocks(task: &BoardTask, id: &str) -> bool {
    match id {
        "spec-approval" => task.item.state == work_state::REVIEW && is_research(&task.item.kind),
        "checks" => open_waits(task, "ci"),
        "review" => open_waits(task, "reviewer"),
        "merge-queue" => open_waits(task, "queue"),
        _ => false,
    }
}

fn blocking(task: &BoardTask, rules: &[GateRule], marks: &[GateMark]) -> Option<GateBlock> {
    let stage = stage_of(task);
    rules.iter().filter(|r| r.after == stage).find_map(|rule| one_gate(task, rule, marks))
}

fn one_gate(task: &BoardTask, rule: &GateRule, marks: &[GateMark]) -> Option<GateBlock> {
    if !rule.needs_marks {
        return computed_blocks(task, &rule.id).then(|| blocked(rule, "waiting"));
    }
    let mark = marks.iter().find(|m| m.gate == rule.id && m.work_id == task.item.id);
    match mark.map(|m| effective(m, rule, &super::factory_gates::head_key(task))) {
        Some(Effect::Passed) => None,
        Some(Effect::Failed) => Some(blocked(rule, "failing")),
        _ => Some(blocked(rule, "waiting")),
    }
}

fn blocked(rule: &GateRule, how: &'static str) -> GateBlock {
    GateBlock { id: rule.id.clone(), how, who: who_passes(rule.who) }
}

/// Where a real Kanban move leaves the task. Empty when this action has no such move.
fn landing(task: &BoardTask) -> &'static str {
    match (stage_of(task), task.item.state.as_str()) {
        ("backlog", s) if s == work_state::OPEN || s == work_state::HELD => {
            if is_research(&task.item.kind) { "research" } else { "progress" }
        }
        ("specd", s) if s == work_state::OPEN || s == work_state::HELD => "progress",
        ("research" | "progress", s) if s == work_state::CLAIMED => "review",
        ("review", s) if s == work_state::REVIEW => "merged",
        _ => "",
    }
}

fn no_move(task: &BoardTask) -> String {
    if stage_of(task) == "review" && task.item.state == work_state::CLAIMED {
        "REFUSED: advance does not merge a pull request".into()
    } else {
        format!("REFUSED: a task in {} has no next move", stage_of(task))
    }
}

fn stage_set(board: &Board) -> StageSet {
    work_board_stages::parse_stored(&board.stages).unwrap_or_else(|_| work_board_stages::default_set())
}

/// The stage id a source sits in. A board with no custom set uses the source name, which is the id.
fn stage_id(board: &Board, source: &str) -> String {
    let set = stage_set(board);
    if let Some(s) = set.stages.iter().find(|s| s.id == source) {
        return s.id.clone();
    }
    set.stages.into_iter().find(|s| s.takes.iter().any(|t| t == source)).map(|s| s.id).unwrap_or_else(|| source.to_string())
}

fn stage_known(board: &Board, stage: &str) -> bool {
    stage_set(board).stages.iter().any(|s| s.id == stage)
}

// ---- store ----

fn store_err(e: StoreError) -> String {
    format!("factory: {e}")
}

fn board_err(e: BoardError) -> String {
    match e {
        BoardError::Refused(why) => format!("INVALID_ARG: {why}"),
        BoardError::Store(e) => format!("factory: {e}"),
    }
}

fn text(body: &Value, key: &str) -> String {
    body.get(key).and_then(Value::as_str).unwrap_or_default().trim().to_string()
}

fn named_board(body: &Value) -> Option<&str> {
    body.get("board").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn clip(text: &str) -> String {
    text.trim().chars().take(300).collect()
}

fn see(task: &BoardTask, board: &Board, who: (&str, &str)) -> Result<(), String> {
    let holds = task.item.claimed_by == who.1 || (!who.0.is_empty() && task.item.claimed_by_uid == who.0);
    if holds || board.visible_to(who.1, who.0) {
        Ok(())
    } else {
        Err(format!("FORBIDDEN: board {} is not one you can see", board.slug))
    }
}

fn resolve_task(store: &Store, who: (&str, &str), task: &str, board: Option<&str>, now: i64) -> Result<(BoardTask, Board), String> {
    let key = task.trim();
    if key.is_empty() {
        return Err("INVALID_ARG: task is required (its number, `#12` or `work#12`)".into());
    }
    let scoped = match (parse_ref(key), board) {
        (Some((None, n)), Some(b)) => {
            let board = store.work_board_resolve(Some(b), now).map_err(board_err)?;
            format!("{}#{n}", board.slug)
        }
        _ => key.to_string(),
    };
    let t = store.work_board_get(&scoped).map_err(store_err)?.ok_or_else(|| format!("NOT_FOUND: no task {key}"))?;
    let b = store.work_board_resolve(Some(t.card.board_id.as_str()), now).map_err(board_err)?;
    if let Some(named) = board {
        let asked = store.work_board_resolve(Some(named), now).map_err(board_err)?;
        if asked.id != b.id {
            return Err(format!("INVALID_ARG: task {key} is on board {}, not {}", b.slug, asked.slug));
        }
    }
    see(&t, &b, who)?;
    Ok((t, b))
}

fn resolve_board(store: &Store, body: &Value, now: i64) -> Result<Board, String> {
    store.work_board_resolve(named_board(body), now).map_err(board_err)
}

fn board_stage(store: &Store, body: &Value, now: i64) -> Result<(Board, String), String> {
    let stage = text(body, "stage");
    if stage.is_empty() {
        return Err("INVALID_ARG: stage is required".into());
    }
    let board = resolve_board(store, body, now)?;
    if !stage_known(&board, &stage) {
        return Err(format!("INVALID_ARG: no stage {stage}"));
    }
    Ok((board, stage))
}

/// Tasks on the board. `stage_of` does not reclassify a claimed task whose holder is gone.
fn listed(store: &Store, board_id: &str, now: i64) -> Result<Vec<BoardTask>, String> {
    store.work_board_list_in(Some(board_id), 0, LIST_CAP, now).map_err(store_err)
}

fn count_in(store: &Store, board: &Board, stage: &str, now: i64) -> Result<i64, String> {
    let tasks = listed(store, &board.id, now)?;
    Ok(tasks.iter().filter(|t| stage_id(board, stage_of(t)) == stage).count() as i64)
}

fn refuse_gate(store: &Store, task: &BoardTask, graph: &Value) -> Result<(), String> {
    let marks = store.factory_gate_marks(Some(task.card.board_id.as_str()), None).map_err(store_err)?;
    let Some(block) = blocking(task, &super::factory_gates::rules_of(graph), &marks) else { return Ok(()) };
    Err(format!("REFUSED: gate {} is {}; {} can pass it", block.id, block.how, block.who))
}

fn refuse_held(store: &Store, board: &Board, source: &str) -> Result<(), String> {
    let stage = stage_id(board, source);
    let Some(op) = store.factory_stage_get(&board.id, &stage).map_err(store_err)? else { return Ok(()) };
    if op.held_reason.is_empty() {
        Ok(())
    } else {
        Err(format!("REFUSED: stage {stage} is held: {}", op.held_reason))
    }
}

fn refuse_limit(store: &Store, board: &Board, source: &str, now: i64) -> Result<(), String> {
    let stage = stage_id(board, source);
    let Some(op) = store.factory_stage_get(&board.id, &stage).map_err(store_err)? else { return Ok(()) };
    let Some(limit) = op.wip.filter(|_| op.enforce) else { return Ok(()) };
    if count_in(store, board, &stage, now)? >= limit {
        Err(format!("REFUSED: stage {stage} is at its limit of {limit}"))
    } else {
        Ok(())
    }
}

fn limit_of(body: &Value) -> Result<Option<i64>, String> {
    match body.get("limit") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n.as_i64().filter(|v| *v >= 0).ok_or_else(|| "INVALID_ARG: limit must be a non-negative integer".to_string()),
        Some(_) => Err("INVALID_ARG: limit must be a number or null".into()),
    }
}

fn age_of(body: &Value) -> Result<Option<i64>, String> {
    match body.get("age_limit_s") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n.as_i64().filter(|v| *v >= 0).ok_or_else(|| "INVALID_ARG: age_limit_s must be a non-negative integer".to_string()),
        Some(_) => Err("INVALID_ARG: age_limit_s must be a number or null".into()),
    }
}

fn record_task(store: &Store, id: &str, actor: &str, kind: &str, from: &str, to: &str, body: &str, now: i64) -> Result<(), String> {
    store
        .work_event_add(&WorkEvent {
            work_id: id.to_string(),
            at: now,
            actor: actor.to_string(),
            actor_kind: "agent".into(),
            kind: kind.to_string(),
            from_state: from.to_string(),
            to_state: to.to_string(),
            body: body.to_string(),
            ..WorkEvent::default()
        })
        .map_err(store_err)
}

fn record_board(store: &Store, board: &str, actor: &str, kind: &str, body: &str, now: i64) -> Result<(), String> {
    use crate::backend::storage::work_boards::BoardEvent;
    store
        .work_board_event_add(
            board,
            &BoardEvent { at: now, actor: actor.to_string(), actor_kind: "agent".into(), kind: kind.to_string(), body: body.to_string(), detail: String::new() },
        )
        .map_err(store_err)
}

fn perform(store: &Store, task: &BoardTask, who: (&str, &str), now: i64) -> Result<(String, String), String> {
    let before = task.item.state.clone();
    let id = task.item.id.as_str();
    let waiting = task.item.state == work_state::OPEN || task.item.state == work_state::HELD;
    match landing(task) {
        "research" | "progress" if waiting => {
            let row = store.work_start_for(id, who.1, who.0, now, LEASE_MS).map_err(store_err)?.ok_or("REFUSED: the task is no longer waiting")?;
            Ok((before, row.state))
        }
        "review" => {
            store.work_submit(id, who.1, who.0, task.item.attempts, "", now).map_err(store_err)?.ok_or("REFUSED: only the holder can hand this task in")?;
            let row = store.work_queue_get(id).map_err(store_err)?.ok_or_else(|| "factory: task missing".to_string())?;
            Ok((before, row.state))
        }
        "merged" => {
            let moved = store.work_accept(id, now).map_err(store_err)?.ok_or("REFUSED: only a task in review can be accepted")?;
            Ok((moved.from, moved.to))
        }
        _ => Err(no_move(task)),
    }
}

fn advance(store: &Store, graph_of: &dyn Fn(&Board) -> Value, who: (&str, &str), body: &Value, now: i64) -> Result<Value, String> {
    let (task, board) = resolve_task(store, who, &text(body, "task"), named_board(body), now)?;
    let graph = graph_of(&board);
    let from = stage_of(&task);
    if from == AFTER_RELEASE {
        return Err("REFUSED: a released task has no next stage".into());
    }
    refuse_gate(store, &task, &graph)?;
    if from == "merged" {
        return Err("REFUSED: advance does not release a task".into());
    }
    let to = landing(&task);
    if to.is_empty() {
        return Err(no_move(&task));
    }
    refuse_held(store, &board, from)?;
    refuse_limit(store, &board, to, now)?;
    let (before, after) = perform(store, &task, who, now)?;
    record_task(store, &task.item.id, who.1, "factory_advance", &before, &after, &format!("{from} to {to}"), now)?;
    Ok(json!({"ok": true, "task": task.card.task_ref, "from": from, "to": to, "by": who.1}))
}

fn wip(store: &Store, who: (&str, &str), body: &Value, now: i64) -> Result<Value, String> {
    let (board, stage) = board_stage(store, body, now)?;
    let limit = limit_of(body)?;
    let enforce = body.get("enforce").and_then(Value::as_bool).unwrap_or(false);
    let age = age_of(body)?;
    if enforce {
        if let Some(n) = limit {
            let have = count_in(store, &board, &stage, now)?;
            if n < have {
                return Err(format!("REFUSED: limit {n} is below the {have} tasks already in {stage}"));
            }
        }
    }
    store.factory_stage_wip(&board.id, &stage, limit, age, enforce, who.1, now).map_err(store_err)?;
    record_board(store, &board.id, who.1, "factory_wip", &stage, now)?;
    Ok(json!({"ok": true, "stage": stage, "limit": limit, "enforce": enforce, "by": who.1}))
}

fn hold_stage(store: &Store, who: (&str, &str), body: &Value, now: i64) -> Result<Value, String> {
    let (board, stage) = board_stage(store, body, now)?;
    let reason = clip(&text(body, "reason"));
    if reason.is_empty() {
        return Err("INVALID_ARG: reason is required".into());
    }
    store.factory_stage_hold(&board.id, &stage, &reason, who.1, now).map_err(store_err)?;
    record_board(store, &board.id, who.1, "factory_hold", &reason, now)?;
    Ok(json!({"ok": true, "stage": stage, "held": true, "reason": reason, "by": who.1}))
}

fn release_stage(store: &Store, who: (&str, &str), body: &Value, now: i64) -> Result<Value, String> {
    let (board, stage) = board_stage(store, body, now)?;
    store.factory_stage_release(&board.id, &stage, who.1, now).map_err(store_err)?;
    record_board(store, &board.id, who.1, "factory_release", &stage, now)?;
    Ok(json!({"ok": true, "stage": stage, "held": false, "by": who.1}))
}

fn rank_of(t: &BoardTask) -> f64 {
    t.card.rank.unwrap_or(t.item.created_at as f64)
}

fn next_waiting<'a>(tasks: &'a [BoardTask], board: &Board, stage: &str) -> Option<&'a BoardTask> {
    let mut rows: Vec<&BoardTask> = tasks.iter().filter(|t| is_waiting(t, board, stage)).collect();
    rows.sort_by(|a, b| b.item.priority.cmp(&a.item.priority).then(rank_of(a).total_cmp(&rank_of(b))).then(a.item.id.cmp(&b.item.id)));
    rows.into_iter().next()
}

fn is_waiting(t: &BoardTask, board: &Board, stage: &str) -> bool {
    t.item.state == work_state::OPEN
        && stage_id(board, stage_of(t)) == stage
        && t.card.after.iter().all(|a| a.state == work_state::DONE || a.state == work_state::CANCELLED)
}

fn choose<'a>(task: &BoardTask, seat: &str, cands: &'a [SeatCandidate]) -> Result<&'a SeatCandidate, Choose> {
    let aimed = task.item.target_agent.trim();
    if aimed.is_empty() {
        return pick_free(seat, cands).map_err(Choose::Why);
    }
    cands
        .iter()
        .find(|c| c.id == aimed && matches_seat(seat, c) && c.state == "idle" && c.held == 0)
        .ok_or(Choose::Aimed)
}

fn assign_next(store: &Store, _graph_of: &dyn Fn(&Board) -> Value, who: (&str, &str), body: &Value, cands: &[SeatCandidate], now: i64) -> Result<Value, String> {
    let (board, stage) = board_stage(store, body, now)?;
    refuse_held(store, &board, &stage)?;
    let tasks = listed(store, &board.id, now)?;
    let Some(task) = next_waiting(&tasks, &board, &stage) else {
        return Ok(json!({"started": false, "why": "no waiting task", "stage": stage, "by": who.1}));
    };
    let seat = store.factory_stage_get(&board.id, &stage).map_err(store_err)?.map(|o| o.seat).unwrap_or_default();
    let to = landing(task);
    if to.is_empty() {
        return Err(no_move(task));
    }
    refuse_limit(store, &board, to, now)?;
    let agent = match choose(task, &seat, cands) {
        Ok(c) => c,
        Err(Choose::Aimed) => return Err("REFUSED: the task is aimed at another agent".into()),
        Err(Choose::Why(why)) => return Ok(json!({"started": false, "why": why, "stage": stage, "by": who.1})),
    };
    let id = agent.id.clone();
    let uid = agent.uid.clone();
    let before = task.item.state.clone();
    let row = store.work_start_for(&task.item.id, &id, &uid, now, LEASE_MS).map_err(store_err)?.ok_or("REFUSED: the task is no longer waiting")?;
    record_task(store, &task.item.id, who.1, "factory_assign", &before, &row.state, &id, now)?;
    Ok(json!({"started": true, "task": task.card.task_ref, "agent": id, "from": stage, "to": to, "by": who.1}))
}

fn candidate(defs: &crate::registry::DefinitionStore, work: &Store, mstore: &Store, reg: AgentRegistration) -> SeatCandidate {
    // A definition file is named by the agent's uid, not its slug.
    let uid = reg.uid.unwrap_or_default();
    let seat = (!uid.is_empty())
        .then(|| defs.get(&uid).ok().flatten())
        .flatten()
        .and_then(|r| r.data.seat)
        .unwrap_or_default();
    let state = crate::backend::agent_state::current_state(mstore, &reg.block_id).map(|s| s.as_str().to_string()).unwrap_or_else(|| "gone".into());
    let held = work.work_queue_claimed_by(&reg.agent_id, &uid).map(|v| v.len() as i64).unwrap_or(i64::MAX);
    SeatCandidate { id: reg.agent_id, uid, qualifier: seat.qualifier.unwrap_or_default(), area: seat.area.unwrap_or_default(), held, state }
}

fn gather(state: &AppState) -> Vec<SeatCandidate> {
    let Some(dir) = crate::registry::resolve_shared_definitions_dir() else { return Vec::new() };
    let Ok(defs) = crate::registry::DefinitionStore::open(dir) else { return Vec::new() };
    state.reactive_handler.list_agents().into_iter().map(|reg| candidate(&defs, &state.work_store, &state.mstore, reg)).collect()
}

/// Run one operate action for the agent `who` (uid, slug). `None` when `action` is not one of them.
pub(crate) async fn act(state: &AppState, who: (&str, &str), action: &str, body: &Value) -> Option<Result<Value, String>> {
    if !matches!(action, "advance" | "wip" | "hold_stage" | "release_stage" | "assign_next") {
        return None;
    }
    let candidates = if action == "assign_next" { gather(state) } else { Vec::new() };
    let store = state.work_store.clone();
    let (uid, slug) = (who.0.to_string(), who.1.to_string());
    let (action, body) = (action.to_string(), body.clone());
    let done = tokio::task::spawn_blocking(move || {
        let who = (uid.as_str(), slug.as_str());
        let now = now_ms();
        let graph = &super::kanban_counts::graph_for_board;
        match action.as_str() {
            "advance" => advance(&store, graph, who, &body, now),
            "wip" => wip(&store, who, &body, now),
            "hold_stage" => hold_stage(&store, who, &body, now),
            "release_stage" => release_stage(&store, who, &body, now),
            _ => assign_next(&store, graph, who, &body, &candidates, now),
        }
    })
    .await;
    Some(match done {
        Ok(r) => r,
        Err(e) => Err(format!("factory: {e}")),
    })
}

#[cfg(test)]
#[path = "factory_operate_tests.rs"]
mod tests;
