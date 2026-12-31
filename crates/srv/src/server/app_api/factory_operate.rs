// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Factory operate: `advance`, `wip`, `hold_stage`, `release_stage`, `assign_next`.
//!
//! These check the factory's gates and limits, then use the Kanban moves that already exist. Nothing here
//! weakens a gate or releases a task on its own. A stage hold is a flag on the stage: the claim statements
//! themselves skip a task that sits there (they do not share one statement, so each one AND-s in the same
//! predicate). A stage move names a board the caller can see. Taking a waiting task refuses one aimed at
//! another agent or at a group the caller is not in. `assign_next` starts only an agent the board lists, and
//! only a member of the group the task names. An aim stored as a user id follows that id, so a renamed
//! agent still receives it and another agent who only has the old name does not. A gate on the way refuses
//! it. It tells the agent it started, and puts the task back when that note does not arrive. On a factory board a
//! stage's seat is who works it, so `advance` starts an agent of that seat unless the caller holds the seat; and a
//! factory with one stage for research and spec'd work (the Upgrades line's Triage) takes every card through it
//! and then on to the build as the same card. A start and a hand-in are also the `started` and
//! `submitted` lines a hold is read from. `act` returns `None` for any other action, the same shape as the
//! gate actions.

use serde_json::{json, Value};

use agentmux_common::time::now_ms;

use crate::backend::storage::work_board::{BoardTask, WorkEvent};
use crate::backend::storage::work_boards::{parse_ref, Board, BoardError};
use crate::backend::storage::work_factory_gates::{effective, Effect, GateMark, GateRule, GateWho};
use crate::backend::storage::work_queue::work_state;
use crate::backend::storage::work_spend::{factory_stage_of, AFTER_RELEASE};
use crate::backend::storage::store::Store;
use crate::backend::storage::work_board_stages::{self, StageSet};
use crate::backend::storage::StoreError;
use crate::backend::reactive::types::AgentRegistration;

use super::AppState;

const LEASE_MS: i64 = 120_000;
/// Decisions read every task of the board: a capped listing would hide old waiting tasks and undercount a stage.
const EVERY_TASK: usize = i64::MAX as usize;
/// A move counts a stage and then writes, so moves run one at a time or two could both take the last place.
pub(super) static MOVES: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// An agent `assign_next` may start. `qualifier` and `area` are its seat; either can match the stage.
#[derive(Debug, Clone)]
pub(crate) struct SeatCandidate {
    pub id: String,
    pub uid: String,
    pub qualifier: String,
    pub area: String,
    pub held: i64,
    pub state: String,
    /// Group ids this agent's block belongs to. Empty when the list cannot be read, so a grouped task is not started.
    pub groups: Vec<String>,
}

struct GateBlock {
    id: String,
    how: &'static str,
    who: &'static str,
}

pub(super) enum Choose {
    Aimed,
    Why(&'static str),
}

/// What one operate action answered. `undo` is set only when a task was claimed for an agent that still has to be
/// told. `changed` says the board has to be redrawn, and `unlocked` names a finished task whose followers are told.
#[derive(Debug)]
pub(super) struct Started {
    answer: Value,
    undo: Option<Undo>,
    changed: bool,
    unlocked: Option<String>,
}

/// The claim a start made, so a note that does not arrive can be taken back.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Undo {
    id: String,
    agent: String,
    uid: String,
    attempt: i64,
    was: String,
    was_agent: String,
    was_uid: String,
    was_group: String,
    /// The task's kind before the start, when the start changed it.
    was_kind: Option<String>,
}

// ---- the pure choices ----

fn is_research(kind: &str) -> bool {
    matches!(kind.trim().to_ascii_lowercase().as_str(), "spec" | "research")
}

fn matches_seat(stage_seat: &str, c: &SeatCandidate) -> bool {
    let seat = stage_seat.trim();
    !seat.is_empty() && (c.qualifier.eq_ignore_ascii_case(seat) || c.area.eq_ignore_ascii_case(seat))
}

/// The first idle agent among those already of the seat, or why there is none. Order: none seated, all limited, all busy.
fn free_of<'a>(seated: &[&'a SeatCandidate]) -> Result<&'a SeatCandidate, &'static str> {
    if seated.is_empty() {
        return Err("none seated");
    }
    if seated.iter().all(|c| c.state == "limited" || c.state == "signed_out") {
        return Err("all limited");
    }
    seated.iter().copied().find(|c| c.state == "idle" && c.held == 0).ok_or("all busy")
}

/// The first idle agent of the stage's seat, or why there is none.
fn pick_free<'a>(stage_seat: &str, cands: &'a [SeatCandidate]) -> Result<&'a SeatCandidate, &'static str> {
    let seated: Vec<&SeatCandidate> = cands.iter().filter(|c| matches_seat(stage_seat, c)).collect();
    free_of(&seated)
}

fn in_group(c: &SeatCandidate, group: &str) -> bool {
    c.groups.iter().any(|g| g == group)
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
    let stage = factory_stage_of(task);
    // The spec approval is asked of a spec handed in, which stands in Review, not in the stage its gate follows.
    let applies = |r: &&GateRule| r.after == stage || (r.id == "spec-approval" && stage == "review");
    rules.iter().filter(applies).find_map(|rule| one_gate(task, rule, marks))
}

/// Whether `task`, at the gate's `after` stage, waits at it: what the `gate_waiting_over` watch times.
pub(super) fn waits_at(task: &BoardTask, rule: &GateRule, marks: &[GateMark]) -> bool {
    one_gate(task, rule, marks).is_some()
}

fn one_gate(task: &BoardTask, rule: &GateRule, marks: &[GateMark]) -> Option<GateBlock> {
    if !rule.needs_marks {
        return computed_blocks(task, &rule.id).then(|| blocked(rule, "waiting"));
    }
    let mark = marks.iter().find(|m| m.gate == rule.id && m.work_id == task.item.id);
    match mark.map(|m| effective(m, rule, &super::factory_gates::head_key_since(task, Some(m.at)))) {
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
    match (factory_stage_of(task), task.item.state.as_str()) {
        ("backlog", s) if s == work_state::OPEN || s == work_state::HELD => {
            if is_research(&task.item.kind) { "research" } else { "progress" }
        }
        ("specd", s) if s == work_state::OPEN || s == work_state::HELD => "progress",
        ("research" | "progress", s) if s == work_state::CLAIMED => "review",
        ("review", s) if s == work_state::REVIEW => "merged",
        _ => "",
    }
}

/// A stage that takes both research and spec'd work, and is neither the backlog nor the build: one triage stage
/// every card goes through before it is built, as the same card. A board that keeps the two apart, or folds them
/// into its backlog or its build stage, has none.
fn triage_stage(set: &StageSet) -> Option<&str> {
    set.stages.iter().find_map(|s| {
        let has = |source: &str| s.takes.iter().any(|t| t == source);
        (has("research") && has("specd") && !has("backlog") && !has("progress")).then_some(s.id.as_str())
    })
}

/// Where a move takes the task, and the kind it has to have there (`None` keeps it).
pub(super) struct Route {
    pub(super) to: &'static str,
    kind: Option<&'static str>,
}

/// [`landing`], except on a factory with a triage stage, where a card goes from the backlog into triage and from
/// triage to the build, whatever kind it was filed with.
pub(super) fn route(task: &BoardTask, board: &Board, factory: bool) -> Route {
    if factory && triage_stage(&stage_set(board)).is_some() {
        let state = task.item.state.as_str();
        match factory_stage_of(task) {
            "backlog" if state == work_state::OPEN || state == work_state::HELD => {
                return Route { to: "research", kind: (!is_research(&task.item.kind)).then_some("research") };
            }
            "research" if state == work_state::CLAIMED => return Route { to: "progress", kind: Some("build") },
            _ => {}
        }
    }
    Route { to: landing(task), kind: None }
}

/// Whether the caller is one of the agents of `seat`. A stage with no seat is anyone's.
fn holds_seat(seat: &str, who: (&str, &str), cands: &[SeatCandidate]) -> bool {
    seat.trim().is_empty()
        || cands.iter().any(|c| ((!who.0.is_empty() && c.uid == who.0) || c.id == who.1) && matches_seat(seat, c))
}

/// A waiting task stays waiting while earlier work is unfinished, or its start time has not come.
pub(super) fn refuse_ready(task: &BoardTask, now: i64) -> Result<(), String> {
    if let Some(after) = task.card.after.iter().find(|a| a.state != work_state::DONE && a.state != work_state::CANCELLED) {
        return Err(format!("REFUSED: it starts after {} \"{}\", which is {}", after.label(), after.title, after.state));
    }
    if task.item.not_before.is_some_and(|t| t > now) {
        return Err("REFUSED: its start time hasn't come".into());
    }
    Ok(())
}

fn no_move(task: &BoardTask) -> String {
    if factory_stage_of(task) == "review" && task.item.state == work_state::CLAIMED {
        "REFUSED: advance does not merge a pull request".into()
    } else {
        format!("REFUSED: a task in {} has no next move", factory_stage_of(task))
    }
}

fn stage_set(board: &Board) -> StageSet {
    work_board_stages::parse_stored(&board.stages).unwrap_or_else(|_| work_board_stages::default_set())
}

/// The stage id a source sits in: the stage that takes it, as the claim statements resolve it. A stage may be
/// named like a source it does not take.
pub(super) fn stage_id(board: &Board, source: &str) -> String {
    stage_set(board).stages.into_iter().find(|s| s.takes.iter().any(|t| t == source)).map(|s| s.id).unwrap_or_else(|| source.to_string())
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

fn board_stage(store: &Store, who: (&str, &str), body: &Value, now: i64) -> Result<(Board, String), String> {
    let stage = text(body, "stage");
    if stage.is_empty() {
        return Err("INVALID_ARG: stage is required".into());
    }
    let board = resolve_board(store, body, now)?;
    if !board.visible_to(who.1, who.0) {
        return Err(format!("FORBIDDEN: board {} is not one you can see", board.slug));
    }
    if !stage_known(&board, &stage) {
        return Err(format!("INVALID_ARG: no stage {stage}"));
    }
    Ok((board, stage))
}

/// Tasks on the board. `factory_stage_of` does not reclassify a claimed task whose holder is gone.
fn listed(store: &Store, board_id: &str, now: i64) -> Result<Vec<BoardTask>, String> {
    store.work_board_list_in(Some(board_id), 0, EVERY_TASK, now).map_err(store_err)
}

fn count_in(store: &Store, board: &Board, stage: &str, now: i64) -> Result<i64, String> {
    let tasks = listed(store, &board.id, now)?;
    Ok(tasks.iter().filter(|t| stage_id(board, factory_stage_of(t)) == stage).count() as i64)
}

pub(super) fn refuse_gate(store: &Store, task: &BoardTask, graph: &Value) -> Result<(), String> {
    let marks = store.factory_gate_marks(Some(task.card.board_id.as_str()), None).map_err(store_err)?;
    let Some(block) = blocking(task, &super::factory_gates::rules_of(graph), &marks) else { return Ok(()) };
    Err(format!("REFUSED: gate {} is {}; {} can pass it", block.id, block.how, block.who))
}

pub(super) fn refuse_held(store: &Store, board: &Board, source: &str) -> Result<(), String> {
    let stage = stage_id(board, source);
    let Some(op) = store.factory_stage_get(&board.id, &stage).map_err(store_err)? else { return Ok(()) };
    if op.held_reason.is_empty() {
        Ok(())
    } else {
        Err(format!("REFUSED: stage {stage} is held: {}", op.held_reason))
    }
}

pub(super) fn refuse_limit(store: &Store, board: &Board, source: &str, now: i64) -> Result<(), String> {
    let stage = stage_id(board, source);
    let Some(op) = store.factory_stage_get(&board.id, &stage).map_err(store_err)? else { return Ok(()) };
    let Some(limit) = op.wip.filter(|_| op.enforce) else { return Ok(()) };
    if count_in(store, board, &stage, now)? >= limit {
        Err(format!("REFUSED: stage {stage} is at its limit of {limit}"))
    } else {
        Ok(())
    }
}

/// Say on a move's answer that the stage it went to is now over its limit, which an advisory limit allows.
fn note_over_limit(store: &Store, board: &Board, source: &str, answer: &mut Value, now: i64) -> Result<(), String> {
    let stage = stage_id(board, source);
    let Some(limit) = store.factory_stage_get(&board.id, &stage).map_err(store_err)?.and_then(|o| o.wip) else { return Ok(()) };
    let count = count_in(store, board, &stage, now)?;
    if count > limit {
        answer["over_limit"] = json!({ "stage": stage, "limit": limit, "count": count });
    }
    Ok(())
}

fn limit_of(body: &Value) -> Result<Option<i64>, String> {
    match body.get("limit") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n.as_i64().filter(|v| *v >= 0).ok_or_else(|| "INVALID_ARG: limit must be a non-negative integer".to_string()).map(Some),
        Some(_) => Err("INVALID_ARG: limit must be a number or null".into()),
    }
}

fn age_of(body: &Value) -> Result<Option<i64>, String> {
    match body.get("age_limit_s") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n.as_i64().filter(|v| *v >= 0).ok_or_else(|| "INVALID_ARG: age_limit_s must be a non-negative integer".to_string()).map(Some),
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

/// A waiting task is taken only by the agent it names, and only by a member of the group it names.
fn refuse_aim(task: &BoardTask, who: (&str, &str), groups: &[String]) -> Result<(), String> {
    let uid = task.item.target_agent_uid.trim();
    let agent = task.item.target_agent.trim();
    let mine = if !uid.is_empty() { !who.0.is_empty() && uid == who.0 } else { agent.is_empty() || agent == who.1 };
    if !mine {
        return Err("REFUSED: the task is aimed at another agent".into());
    }
    let group = task.item.target_group.trim();
    if !group.is_empty() && !groups.iter().any(|g| g == group) {
        return Err(format!("REFUSED: the task is for group {group}, which you aren't in"));
    }
    Ok(())
}

fn perform(store: &Store, task: &BoardTask, route: &Route, who: (&str, &str), groups: &[String], now: i64) -> Result<(String, String), String> {
    let before = task.item.state.clone();
    let id = task.item.id.as_str();
    let waiting = task.item.state == work_state::OPEN || task.item.state == work_state::HELD;
    match route.to {
        "research" | "progress" if waiting => {
            refuse_aim(task, who, groups)?;
            refuse_ready(task, now)?;
            let row = store.work_start_for_kind(id, who.1, who.0, route.kind, now, LEASE_MS).map_err(store_err)?.ok_or("REFUSED: the task is no longer waiting")?;
            Ok((before, row.state))
        }
        // Triage hands the same card to the build: the holder keeps it, under the build's kind.
        "progress" if task.item.state == work_state::CLAIMED => {
            let holds = task.item.claimed_by == who.1 || (!who.0.is_empty() && task.item.claimed_by_uid == who.0);
            if !holds {
                return Err("REFUSED: only the holder can move this task on".into());
            }
            if let Some(kind) = route.kind {
                if !store.work_set_kind(id, kind, task.item.attempts, now).map_err(store_err)? {
                    return Err("REFUSED: the task changed hands".into());
                }
            }
            Ok((before.clone(), before))
        }
        "review" => {
            if let Some(why) = super::super::work_media::submit_refusal(store, id, task.item.attempts) {
                return Err(format!("REFUSED: {why}"));
            }
            store.work_submit(id, who.1, who.0, task.item.attempts, "", now).map_err(store_err)?.ok_or("REFUSED: only the holder can hand this task in")?;
            let row = store.work_queue_get(id).map_err(store_err)?.ok_or_else(|| "factory: task missing".to_string())?;
            Ok((before, row.state))
        }
        "merged" => {
            if let Some(why) = crate::server::work_done::unmet_refusal(store, id) {
                return Err(format!("REFUSED: {why}"));
            }
            let moved = store.work_accept(id, now).map_err(store_err)?.ok_or("REFUSED: only a task in review can be accepted")?;
            // As the Kanban's own Accept writes it: an agent's acceptance is one the person can reopen.
            let own = task.item.claimed_by == who.1 || (!who.0.is_empty() && task.item.claimed_by_uid == who.0);
            let line = WorkEvent {
                work_id: id.to_string(),
                at: now,
                actor: who.1.to_string(),
                actor_kind: "delegate".into(),
                kind: "accepted".into(),
                from_state: moved.from.clone(),
                to_state: moved.to.clone(),
                body: if own { "its own work".into() } else { String::new() },
                ..WorkEvent::default()
            };
            store.work_event_add(&line).map_err(store_err)?;
            Ok((moved.from, moved.to))
        }
        _ => Err(no_move(task)),
    }
}

/// Claim the waiting task for `agent` and write `line` on its history. The note to the agent is [`deliver`]'s.
#[allow(clippy::too_many_arguments)]
pub(super) fn start_on(store: &Store, task: &BoardTask, route: &Route, agent: &SeatCandidate, line: (&str, &str), who: (&str, &str), mut answer: Value, now: i64) -> Result<Started, String> {
    let was = task.item.state.clone();
    let row = store
        .work_start_for_kind(&task.item.id, &agent.id, &agent.uid, route.kind, now, LEASE_MS)
        .map_err(store_err)?
        .ok_or("REFUSED: the task is no longer waiting")?;
    record_task(store, &task.item.id, who.1, line.0, &was, &row.state, line.1, now)?;
    if let Some((kind, body)) = hold_event(route.to, &agent.id) {
        record_task(store, &task.item.id, who.1, kind, &was, &row.state, &body, now)?;
    }
    answer["holder"] = json!(agent.id);
    let undo = undo_of(task, route, agent, row.attempts);
    Ok(Started { answer, undo: Some(undo), changed: true, unlocked: None })
}

fn undo_of(task: &BoardTask, route: &Route, agent: &SeatCandidate, attempt: i64) -> Undo {
    Undo {
        id: task.item.id.clone(),
        agent: agent.id.clone(),
        uid: agent.uid.clone(),
        attempt,
        was: task.item.state.clone(),
        was_agent: task.item.target_agent.clone(),
        was_uid: task.item.target_agent_uid.clone(),
        was_group: task.item.target_group.clone(),
        was_kind: route.kind.map(|_| task.item.kind.clone()),
    }
}

/// The start about to be made of `task` on `agent`, as text to keep until its message has arrived.
pub(super) fn in_flight(task: &BoardTask, route: &Route, agent: &SeatCandidate) -> String {
    serde_json::to_string(&undo_of(task, route, agent, task.item.attempts + 1)).unwrap_or_default()
}

/// The start `kept` describes and its agent (uid, or id when it has none), to send the message again. `None` when the
/// task is no longer held that way.
pub(super) fn again(kept: &str, task: &BoardTask) -> Option<(Started, String, String)> {
    let undo: Undo = serde_json::from_str(kept).ok()?;
    let held = task.item.state == work_state::CLAIMED && task.item.claimed_by == undo.agent && task.item.attempts == undo.attempt;
    held.then(|| {
        let (uid, agent) = (undo.uid.clone(), undo.agent.clone());
        (Started { answer: json!({ "ok": true }), undo: Some(undo), changed: true, unlocked: None }, uid, agent)
    })
}

/// The history line a hold is read from, beside the factory line. A start names its agent as `on {agent}`.
fn hold_event(to: &str, holder: &str) -> Option<(&'static str, String)> {
    match to {
        "research" | "progress" => Some(("started", format!("on {holder}"))),
        "review" => Some(("submitted", String::new())),
        _ => None,
    }
}

fn advance(store: &Store, graph_of: &dyn Fn(&Board) -> Value, who: (&str, &str), body: &Value, groups: &[String], cands: &[SeatCandidate], now: i64) -> Result<Started, String> {
    let (task, board) = resolve_task(store, who, &text(body, "task"), named_board(body), now)?;
    let graph = graph_of(&board);
    let from = factory_stage_of(&task);
    if from == AFTER_RELEASE {
        return Err("REFUSED: a released task has no next stage".into());
    }
    refuse_gate(store, &task, &graph)?;
    if from == "merged" {
        return Err("REFUSED: advance does not release a task".into());
    }
    let factory = store.factory_record_get(&board.id).map_err(store_err)?.is_some();
    let route = route(&task, &board, factory);
    let to = route.to;
    if to.is_empty() {
        return Err(no_move(&task));
    }
    refuse_held(store, &board, from)?;
    refuse_limit(store, &board, to, now)?;
    let mut answer = json!({"ok": true, "task": task.card.task_ref, "from": from, "to": to, "by": who.1});
    let waiting = task.item.state == work_state::OPEN || task.item.state == work_state::HELD;
    // On a factory board the stage's seat works it: a caller outside the seat does not take the card.
    if factory && matches!(to, "research" | "progress") {
        let stage = stage_id(&board, to);
        let seat = store.factory_stage_get(&board.id, &stage).map_err(store_err)?.map(|o| o.seat).unwrap_or_default();
        if !holds_seat(&seat, who, cands) {
            if !waiting {
                return Err(format!("REFUSED: stage {stage} is for seat {seat}; give the task to an agent of that seat (Tasks reassign), who then advances it"));
            }
            refuse_ready(&task, now)?;
            let line = format!("{from} to {to}");
            return match choose(&task, &board, &seat, cands) {
                Ok(agent) => {
                    let mut started = start_on(store, &task, &route, agent, ("factory_advance", &line), who, answer, now)?;
                    note_over_limit(store, &board, to, &mut started.answer, now)?;
                    Ok(started)
                }
                Err(Choose::Aimed) => Err("REFUSED: the task is aimed at another agent".into()),
                Err(Choose::Why(why)) => Err(format!("REFUSED: stage {stage} is for seat {seat}: {why}. The task waits")),
            };
        }
    }
    let (before, after) = perform(store, &task, &route, who, groups, now)?;
    record_task(store, &task.item.id, who.1, "factory_advance", &before, &after, &format!("{from} to {to}"), now)?;
    // A card its holder keeps has no new hold to record.
    let kept = !waiting && to == "progress";
    if let Some((kind, body)) = hold_event(to, who.1).filter(|_| !kept) {
        record_task(store, &task.item.id, who.1, kind, &before, &after, &body, now)?;
    }
    if matches!(to, "research" | "progress") {
        answer["holder"] = json!(who.1);
    }
    note_over_limit(store, &board, to, &mut answer, now)?;
    let unlocked = (to == "merged").then(|| task.item.id.clone());
    Ok(Started { answer, undo: None, changed: true, unlocked })
}

fn sets_limit(body: &Value) -> bool {
    body.get("limit").is_some() || body.get("age_limit_s").is_some() || body.get("enforce").is_some()
}

fn seat_text(body: &Value) -> Result<Option<String>, String> {
    match body.get("seat") {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.trim().chars().take(80).collect())),
        Some(_) => Err("INVALID_ARG: seat must be a string".into()),
    }
}

fn write_limit(store: &Store, board: &Board, stage: &str, by: &str, body: &Value, now: i64) -> Result<(Option<i64>, bool), String> {
    // Only what the call names changes; a null clears.
    let now_has = store.factory_stage_get(&board.id, stage).map_err(store_err)?.map(|o| o.rules()).unwrap_or_default();
    let limit = if body.get("limit").is_some() { limit_of(body)? } else { now_has.wip };
    let age = if body.get("age_limit_s").is_some() { age_of(body)? } else { now_has.age_limit_s };
    let enforce = body.get("enforce").map_or(now_has.enforce, |v| v.as_bool().unwrap_or(false));
    if enforce && (body.get("limit").is_some() || body.get("enforce").is_some()) {
        if let Some(n) = limit {
            let have = count_in(store, board, stage, now)?;
            if n < have {
                return Err(format!("REFUSED: limit {n} is below the {have} tasks already in {stage}"));
            }
        }
    }
    store.factory_stage_wip(&board.id, stage, limit, age, enforce, by, now).map_err(store_err)?;
    Ok((limit, enforce))
}

fn wip(store: &Store, who: (&str, &str), body: &Value, now: i64) -> Result<Started, String> {
    let (board, stage) = board_stage(store, who, body, now)?;
    let seat = seat_text(body)?;
    // A call that only names a seat must not clear the limit. A call with no seat still writes the limit, including clearing it.
    let limits = sets_limit(body) || seat.is_none();
    let rules = || store.factory_stage_get(&board.id, &stage).map(|o| o.map(|o| o.rules()).unwrap_or_default()).map_err(store_err);
    let was = rules()?;
    let written = if limits { Some(write_limit(store, &board, &stage, who.1, body, now)?) } else { None };
    if let Some(name) = seat.as_deref() {
        store.factory_stage_put_seat(&board.id, &stage, name, who.1, now).map_err(store_err)?;
    }
    record_board(store, &board.id, who.1, "factory_wip", &stage, now)?;
    // The limit is already written: a History line that can't be is logged, not reported as a refusal.
    let recorded = super::factory_edit::record_rules(store, &board, &stage, who.1, &was, &rules()?, now).unwrap_or_else(|e| {
        tracing::warn!(error = %e, board = %board.slug, "factory wip: History line not written");
        false
    });
    let mut answer = json!({"ok": true, "stage": stage, "by": who.1});
    if let Some((limit, enforce)) = written {
        answer["limit"] = json!(limit);
        answer["enforce"] = json!(enforce);
        if let Some(limit) = limit {
            let count = count_in(store, &board, &stage, now)?;
            answer["count"] = json!(count);
            answer["over"] = json!(count > limit);
        }
    }
    if let Some(name) = seat {
        answer["seat"] = json!(name);
    }
    // A new History line has to reach an open factory page.
    Ok(Started { changed: recorded, ..quiet(answer) })
}

fn hold_stage(store: &Store, who: (&str, &str), body: &Value, now: i64) -> Result<Value, String> {
    let (board, stage) = board_stage(store, who, body, now)?;
    let reason = clip(&text(body, "reason"));
    if reason.is_empty() {
        return Err("INVALID_ARG: reason is required".into());
    }
    store.factory_stage_hold(&board.id, &stage, &reason, who.1, now).map_err(store_err)?;
    record_board(store, &board.id, who.1, "factory_hold", &reason, now)?;
    Ok(json!({"ok": true, "stage": stage, "held": true, "reason": reason, "by": who.1}))
}

fn release_stage(store: &Store, who: (&str, &str), body: &Value, now: i64) -> Result<Value, String> {
    let (board, stage) = board_stage(store, who, body, now)?;
    store.factory_stage_release(&board.id, &stage, who.1, now).map_err(store_err)?;
    record_board(store, &board.id, who.1, "factory_release", &stage, now)?;
    Ok(json!({"ok": true, "stage": stage, "held": false, "by": who.1}))
}

fn rank_of(t: &BoardTask) -> f64 {
    t.card.rank.unwrap_or(t.item.created_at as f64)
}

fn next_waiting<'a>(tasks: &'a [BoardTask], board: &Board, stage: &str, now: i64) -> Option<&'a BoardTask> {
    let mut rows: Vec<&BoardTask> = tasks.iter().filter(|t| is_waiting(t, board, stage, now)).collect();
    rows.sort_by(|a, b| b.item.priority.cmp(&a.item.priority).then(rank_of(a).total_cmp(&rank_of(b))).then(a.item.id.cmp(&b.item.id)));
    rows.into_iter().next()
}

fn is_waiting(t: &BoardTask, board: &Board, stage: &str, now: i64) -> bool {
    t.item.state == work_state::OPEN
        && stage_id(board, factory_stage_of(t)) == stage
        && t.card.after.iter().all(|a| a.state == work_state::DONE || a.state == work_state::CANCELLED)
        && t.item.not_before.is_none_or(|at| at <= now)
}

/// An open task: an idle agent of the seat who can see the board and, when the task names a group, is in it.
fn choose_open<'a>(board: &Board, seat: &str, group: &str, cands: &'a [SeatCandidate]) -> Result<&'a SeatCandidate, Choose> {
    let visible: Vec<&SeatCandidate> = cands.iter().filter(|c| board.visible_to(&c.id, &c.uid) && matches_seat(seat, c)).collect();
    if group.is_empty() {
        return free_of(&visible).map_err(Choose::Why);
    }
    let members: Vec<&SeatCandidate> = visible.iter().copied().filter(|c| in_group(c, group)).collect();
    if members.is_empty() {
        return Err(Choose::Why(if visible.is_empty() { "none seated" } else { "none in the group" }));
    }
    free_of(&members).map_err(Choose::Why)
}

/// A task aimed at one agent. `Aimed` only when that agent is not one this call could start.
/// A stored user id matches that id. A name matches only when the task stores no user id.
fn choose_aimed<'a>(
    board: &Board,
    seat: &str,
    group: &str,
    is_aimed: impl Fn(&SeatCandidate) -> bool,
    cands: &'a [SeatCandidate],
) -> Result<&'a SeatCandidate, Choose> {
    let Some(named) = cands.iter().find(|c| is_aimed(c)) else {
        return Err(Choose::Aimed);
    };
    if !board.visible_to(&named.id, &named.uid) {
        return Err(Choose::Aimed);
    }
    if !group.is_empty() && !in_group(named, group) {
        return Err(Choose::Why("none in the group"));
    }
    if !matches_seat(seat, named) {
        return Err(Choose::Why("none seated"));
    }
    if named.state == "limited" || named.state == "signed_out" {
        return Err(Choose::Why("all limited"));
    }
    if named.state == "idle" && named.held == 0 {
        return Ok(named);
    }
    Err(Choose::Why("all busy"))
}

pub(super) fn choose<'a>(task: &BoardTask, board: &Board, seat: &str, cands: &'a [SeatCandidate]) -> Result<&'a SeatCandidate, Choose> {
    let group = task.item.target_group.trim();
    let uid = task.item.target_agent_uid.trim();
    if !uid.is_empty() {
        return choose_aimed(board, seat, group, |c| c.uid.trim() == uid, cands);
    }
    let name = task.item.target_agent.trim();
    if name.is_empty() {
        choose_open(board, seat, group, cands)
    } else {
        choose_aimed(board, seat, group, |c| c.id == name, cands)
    }
}

fn assign_next(store: &Store, graph_of: &dyn Fn(&Board) -> Value, who: (&str, &str), body: &Value, cands: &[SeatCandidate], now: i64) -> Result<Started, String> {
    let (board, stage) = board_stage(store, who, body, now)?;
    refuse_held(store, &board, &stage)?;
    let tasks = listed(store, &board.id, now)?;
    let Some(task) = next_waiting(&tasks, &board, &stage, now) else {
        return Ok(quiet(json!({"started": false, "why": "no waiting task", "stage": stage, "by": who.1})));
    };
    let seat = store.factory_stage_get(&board.id, &stage).map_err(store_err)?.map(|o| o.seat).unwrap_or_default();
    let factory = store.factory_record_get(&board.id).map_err(store_err)?.is_some();
    let route = route(task, &board, factory);
    if route.to.is_empty() {
        return Err(no_move(task));
    }
    refuse_limit(store, &board, route.to, now)?;
    let graph = graph_of(&board);
    refuse_gate(store, task, &graph)?;
    let agent = match choose(task, &board, &seat, cands) {
        Ok(c) => c,
        Err(Choose::Aimed) => return Err("REFUSED: the task is aimed at another agent".into()),
        Err(Choose::Why(why)) => return Ok(quiet(json!({"started": false, "why": why, "stage": stage, "by": who.1}))),
    };
    let answer = json!({"started": true, "task": task.card.task_ref, "agent": agent.id, "from": stage, "to": route.to, "by": who.1});
    let mut started = start_on(store, task, &route, agent, ("factory_assign", &agent.id), who, answer, now)?;
    note_over_limit(store, &board, route.to, &mut started.answer, now)?;
    Ok(started)
}

fn candidate(
    defs: &crate::registry::DefinitionStore,
    work: &Store,
    mstore: &Store,
    net: &crate::connectivity::ConnectivityStatus,
    now: i64,
    reg: AgentRegistration,
) -> SeatCandidate {
    // A definition file is named by the agent's uid, not its slug.
    let uid = reg.uid.unwrap_or_default();
    let seat = (!uid.is_empty())
        .then(|| defs.get(&uid).ok().flatten())
        .flatten()
        .and_then(|r| r.data.seat)
        .unwrap_or_default();
    let state = readiness(mstore, &reg.block_id, net, now);
    let held = work.work_queue_claimed_by(&reg.agent_id, &uid).map(|v| v.len() as i64).unwrap_or(i64::MAX);
    let groups = groups_of(mstore, Some(reg.block_id.as_str())).unwrap_or_default();
    SeatCandidate { id: reg.agent_id, uid, qualifier: seat.qualifier.unwrap_or_default(), area: seat.area.unwrap_or_default(), held, state, groups }
}

/// Whether this agent can take a task, in the words `assign_next` already uses. Limited and signed out stay
/// those words. Only an idle agent a message would reach is idle; one whose model API is offline is not.
fn readiness(mstore: &Store, block_id: &str, net: &crate::connectivity::ConnectivityStatus, now: i64) -> String {
    use crate::backend::agent_availability::Availability;
    use crate::backend::agent_status::{decide, Decision, Intent};
    let block = mstore.get::<crate::backend::obj::Block>(block_id).ok().flatten();
    let now_ms = u64::try_from(now).unwrap_or(0);
    let status = super::super::availability_view::status_of(mstore, Some(block_id), block.as_ref(), net, now_ms);
    let message = Intent::Message { urgent: false, routine: false, cold_after_ms: None };
    let reached = matches!(decide(&status, message, || false), Decision::Deliver);
    let word = match status.availability {
        Availability::Limited { .. } | Availability::Refused { .. } => "limited",
        Availability::SignedOut { .. } => "signed_out",
        Availability::Idle { .. } if reached => "idle",
        _ => "working",
    };
    word.to_string()
}

pub(super) fn gather(state: &AppState) -> Vec<SeatCandidate> {
    let Some(dir) = crate::registry::resolve_shared_definitions_dir() else { return Vec::new() };
    let Ok(defs) = crate::registry::DefinitionStore::open(dir) else { return Vec::new() };
    let net = crate::connectivity::status();
    let now = now_ms();
    state.reactive_handler.list_agents().into_iter().map(|reg| candidate(&defs, &state.work_store, &state.mstore, &net, now, reg)).collect()
}

fn quiet(answer: Value) -> Started {
    Started { answer, undo: None, changed: false, unlocked: None }
}

fn caller_block(state: &AppState, who: (&str, &str)) -> Option<String> {
    state.reactive_handler.list_agents().into_iter().find_map(|r| {
        let same = (!who.0.is_empty() && r.uid.as_deref() == Some(who.0)) || r.agent_id == who.1;
        same.then_some(r.block_id)
    })
}

/// Group ids whose saved members include this block. Membership is `db_agent_groups` on the channel store.
fn groups_of(store: &Store, block: Option<&str>) -> Result<Vec<String>, String> {
    let Some(block) = block else { return Ok(Vec::new()) };
    let all = store.agent_group_list().map_err(store_err)?;
    Ok(all.into_iter().filter(|g| g.member_ids.iter().any(|id| id == block)).map(|g| g.id).collect())
}

fn run(store: &Store, action: &str, who: (&str, &str), body: &Value, cands: &[SeatCandidate], groups: &[String], now: i64) -> Result<Started, String> {
    // The board's factory record when it has gates, otherwise the built-in graph.
    let graph = |board: &Board| super::kanban_counts::graph_of(store, board);
    let _one_at_a_time = MOVES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match action {
        "advance" => advance(store, &graph, who, body, groups, cands, now),
        "wip" => wip(store, who, body, now),
        "hold_stage" => hold_stage(store, who, body, now).map(quiet),
        "release_stage" => release_stage(store, who, body, now).map(quiet),
        _ => assign_next(store, &graph, who, body, cands, now),
    }
}

fn seated(state: &AppState, undo: &Undo) -> Result<AgentRegistration, String> {
    let reg = state.reactive_handler.list_agents().into_iter().find(|r| {
        if undo.uid.is_empty() { r.agent_id == undo.agent } else { r.uid.as_deref() == Some(undo.uid.as_str()) }
    });
    let Some(reg) = reg else { return Err(format!("{} is not here", undo.agent)) };
    if reachable(state, &reg) { Ok(reg) } else { Err(format!("{} isn't running", reg.agent_id)) }
}

/// Whether a message given to the agent now reaches it: its process runs, or it starts a process for each turn,
/// is ready for the next one (which reads as idle, by the rule `assign_next` picks by) and nobody stopped it.
pub(super) fn reachable(state: &AppState, reg: &AgentRegistration) -> bool {
    if super::kanban::alive(reg) {
        return true;
    }
    let block = state.mstore.get::<crate::backend::obj::Block>(&reg.block_id).ok().flatten();
    !block.is_some_and(|b| super::agent_attach::stopped_on_purpose(&b))
        && readiness(&state.mstore, &reg.block_id, &crate::connectivity::status(), now_ms()) == "idle"
}

async fn note_text(state: &AppState, actor: &super::kanban::Actor, undo: &Undo) -> Result<String, String> {
    let store = state.work_store.clone();
    let id = undo.id.clone();
    let attempt = undo.attempt;
    let task = tokio::task::spawn_blocking(move || store.work_board_get(&id).map_err(store_err)?.ok_or_else(|| "factory: task missing".to_string()))
        .await
        .map_err(|e| format!("factory: {e}"))??;
    Ok(super::kanban::start_message(state, &task, attempt, actor))
}

async fn put_back(state: &AppState, actor: &str, undo: &Undo, why: &str) -> Result<Value, String> {
    let store = state.work_store.clone();
    let agent = undo.agent.clone();
    let undo = undo.clone();
    let actor = actor.to_string();
    let _ = tokio::task::spawn_blocking(move || undo_start(&store, &undo, &actor, now_ms())).await;
    crate::server::work_queue::publish_changed(state);
    Err(format!("couldn't reach {agent}: {why}"))
}

/// Take back a start whose note did not arrive, and put the group aim back.
fn undo_start(store: &Store, undo: &Undo, actor: &str, now: i64) {
    let back = store.work_unstart(&undo.id, &undo.agent, undo.attempt, &undo.was, &undo.was_agent, &undo.was_uid, now).unwrap_or(false);
    if back && !undo.was_group.is_empty() {
        let _ = store.work_restore_group(&undo.id, &undo.was_group, now);
    }
    if let Some(kind) = undo.was_kind.as_deref().filter(|_| back) {
        // The unstart gave the attempt back.
        let _ = store.work_set_kind(&undo.id, kind, undo.attempt - 1, now);
    }
    let _ = record_task(store, &undo.id, actor, "factory_assign_failed", work_state::CLAIMED, &undo.was, &format!("couldn't reach {}", undo.agent), now);
    // A hold ends only at a later time, and the note can fail in the same millisecond as the start.
    if back {
        let _ = record_task(store, &undo.id, actor, "taken_back", work_state::CLAIMED, &undo.was, &format!("couldn't reach {}", undo.agent), now.saturating_add(1));
    }
}

pub(super) async fn deliver(state: &AppState, who: (&str, &str), started: Started) -> Result<Value, String> {
    if let Some(finished) = started.unlocked.as_deref() {
        crate::backend::kanban::notify_unlocked(&state.work_store, &state.mstore, finished);
    }
    let Some(undo) = started.undo else {
        if started.changed {
            crate::server::work_queue::publish_changed(state);
        }
        return Ok(started.answer);
    };
    let reg = match seated(state, &undo) {
        Ok(reg) => reg,
        Err(why) => return put_back(state, who.1, &undo, &why).await,
    };
    let actor = super::kanban::Actor::agent(who.1).with_uid(who.0);
    let text = match note_text(state, &actor, &undo).await {
        Ok(text) => text,
        Err(why) => return put_back(state, who.1, &undo, &why).await,
    };
    if let Err(e) = super::kanban::tell(state, &reg, &actor, text).await {
        return put_back(state, who.1, &undo, &e).await;
    }
    crate::server::work_queue::publish_changed(state);
    crate::server::turn_gate_tasks::started(state, &undo.id, &crate::server::turn_gate_tasks::Who { is_operator: false, uid: who.0, name: who.1 }, &reg.block_id);
    crate::server::task_flow_notes::note(state, &undo.id, crate::backend::task_flow::TaskFlowKind::Started, who.1, &reg.agent_id);
    Ok(started.answer)
}

/// Run one operate action for the agent `who` (uid, slug). `None` when `action` is not one of them.
pub(crate) async fn act(state: &AppState, who: (&str, &str), action: &str, body: &Value) -> Option<Result<Value, String>> {
    if !matches!(action, "advance" | "wip" | "hold_stage" | "release_stage" | "assign_next") {
        return None;
    }
    let candidates = if matches!(action, "advance" | "assign_next") { gather(state) } else { Vec::new() };
    let block = if action == "advance" { caller_block(state, who) } else { None };
    let store = state.work_store.clone();
    let groups_store = state.mstore.clone();
    let (uid, slug) = (who.0.to_string(), who.1.to_string());
    let (action, body) = (action.to_string(), body.clone());
    let done = tokio::task::spawn_blocking(move || {
        let who = (uid.as_str(), slug.as_str());
        let groups = if action == "advance" { groups_of(&groups_store, block.as_deref())? } else { Vec::new() };
        run(&store, &action, who, &body, &candidates, &groups, now_ms())
    })
    .await;
    let started = match done {
        Ok(r) => r,
        Err(e) => return Some(Err(format!("factory: {e}"))),
    };
    Some(match started {
        Ok(s) => deliver(state, who, s).await,
        Err(e) => Err(e),
    })
}

#[cfg(test)]
#[path = "factory_operate_tests.rs"]
mod tests;
