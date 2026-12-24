// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! `factory.line` and `factory.bottlenecks` (docs/specs/SPEC_FACTORY_MUXAPI_TEMPLATES_AND_FIRST_RUN_2026_12_20.md
//! §1.1 and §1.2): what an agent asks to see how a board's line stands and where to help. Both read the tasks
//! the stage counts read (`kanban_counts::counted`), so `line` and `kanban.stage-counts` cannot disagree. The
//! answers hold counts, ids and ages only, never a task's payload or result.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{json, Value};

use agentmux_common::time::now_ms;

use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::*;
use crate::backend::storage::store::Store;
use crate::backend::storage::work_board::BoardTask;
use crate::backend::storage::work_board_stages::{self as stages, StageSet};
use crate::backend::storage::work_factory::FactoryRecord;
use crate::backend::storage::work_queue::work_state;

use super::factory_gates;
use super::factory_setup::{board_of, Refused};
use super::kanban::Actor;
use super::kanban_counts::{aggregate, column_of, counted, gate_counts, graph_json};
use super::AppState;

/// At most this many holders are named per stage; the rest are summed as `others`.
const MAX_HOLDERS: usize = 5;
/// `bottlenecks` names this many tasks unless asked, and never more than `MAX_STUCK`.
const DEFAULT_STUCK: usize = 10;
const MAX_STUCK: usize = 50;

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct LineRequest {
    board: String,
    limit: Option<usize>,
}

pub(super) fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let s = state.clone();
    engine.register_typed(COMMAND_FACTORY_LINE, move |data: Value, ctx: RpcContext| {
        let s = s.clone();
        async move {
            ctx.operator_only("the Factory pane reads the line; an agent uses the Factory tool")?;
            let req: LineRequest = serde_json::from_value(data).map_err(|e| format!("factory.line: {e}"))?;
            tokio::task::spawn_blocking(move || line(&s, &Actor::operator(), &req.board).map_err(|e| e.text())).await.map_err(|e| e.to_string())?
        }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_FACTORY_BOTTLENECKS, move |data: Value, ctx: RpcContext| {
        let s = s.clone();
        async move {
            ctx.operator_only("the Factory pane reads the bottlenecks; an agent uses the Factory tool")?;
            let req: LineRequest = serde_json::from_value(data).map_err(|e| format!("factory.bottlenecks: {e}"))?;
            tokio::task::spawn_blocking(move || bottlenecks(&s, &Actor::operator(), &req.board, req.limit).map_err(|e| e.text())).await.map_err(|e| e.to_string())?
        }
    });
}

/// What `line` and `bottlenecks` read of one board.
pub(super) struct View<'a> {
    pub(super) set: &'a StageSet,
    /// The factory record's per-stage seat and limits (a list), or null for a board with no record.
    pub(super) limits: &'a Value,
    pub(super) tasks: &'a [BoardTask],
    pub(super) holders: &'a [Option<&'static str>],
    pub(super) now: i64,
}

/// A board's line: its stages with counts, limits and state, and its gates with what waits at them.
pub(crate) fn line(state: &AppState, actor: &Actor, board_key: &str) -> Result<Value, Refused> {
    let (slug, rec, graph, c, set, marked) = load(state, actor, board_key)?;
    let limits = limits_of(&state.work_store, rec.as_ref(), &set)?;
    let view = View { set: &set, limits: &limits, tasks: &c.tasks, holders: &c.holders, now: c.now };
    Ok(line_json(&slug, rec.as_ref(), &view, &graph, &marked))
}

/// The stages over a limit and the longest stuck tasks, at most `limit` of them (10 unless asked, 50 at most).
pub(crate) fn bottlenecks(state: &AppState, actor: &Actor, board_key: &str, limit: Option<usize>) -> Result<Value, Refused> {
    let (_, rec, _, c, set, _) = load(state, actor, board_key)?;
    let limits = limits_of(&state.work_store, rec.as_ref(), &set)?;
    let view = View { set: &set, limits: &limits, tasks: &c.tasks, holders: &c.holders, now: c.now };
    Ok(bottlenecks_json(&view, limit.unwrap_or(DEFAULT_STUCK).clamp(1, MAX_STUCK)))
}

/// A board's slug, record, graph, counted tasks, stage set and the entries of its gates that carry marks.
type Loaded = (String, Option<FactoryRecord>, Value, super::kanban_counts::Counted, StageSet, Vec<Value>);

fn load(state: &AppState, actor: &Actor, board_key: &str) -> Result<Loaded, Refused> {
    let board = board_of(state, actor, board_key)?;
    let c = counted(state, Some(board.slug.as_str())).map_err(Refused::new)?;
    let set = stages::parse_stored(&board.stages).unwrap_or_else(|_| stages::default_set());
    let rec = state.work_store.factory_record_get(&board.id).map_err(|e| Refused::new(e.to_string()))?;
    let graph = crate::backend::factory::graph_for_board(&state.work_store, &board.id).unwrap_or_else(graph_json);
    let marked = marked_gates(state, &board.id, &graph, &c)?;
    Ok((board.slug, rec, graph, c, set, marked))
}

/// The gates that need marks, counted the way `kanban.stage-counts` counts them, so the two cannot disagree.
fn marked_gates(state: &AppState, board_id: &str, graph: &Value, c: &super::kanban_counts::Counted) -> Result<Vec<Value>, Refused> {
    let placed: Vec<(&BoardTask, &'static str)> = c
        .tasks
        .iter()
        .zip(&c.holders)
        .map(|(t, h)| (t, column_of(t, *h)))
        .filter(|(t, source)| !(*source == "merged" && t.item.state == work_state::CANCELLED))
        .collect();
    let marks = state.work_store.factory_gate_marks(Some(board_id), None).map_err(|e| Refused::new(e.to_string()))?;
    Ok(factory_gates::marked_gate_entries(&factory_gates::rules_of(graph), &marks, &placed, c.now))
}

/// The boards the caller sees, and which of them are factories.
pub(crate) fn boards(state: &AppState, actor: &Actor) -> Result<Value, Refused> {
    let all = state.work_store.work_boards_list(false, now_ms()).map_err(|e| Refused::new(e.to_string()))?;
    let mut out = Vec::new();
    for b in all.iter().filter(|b| actor.is_operator || b.visible_to(&actor.name, &actor.uid)) {
        let rec = state.work_store.factory_record_get(&b.id).map_err(|e| Refused::new(e.to_string()))?;
        let mut o = json!({ "slug": b.slug, "name": b.name, "default": b.is_default, "open": b.open, "factory": rec.is_some() });
        if let Some(r) = &rec {
            o["template"] = json!(format!("{}@{}", r.template, r.template_version));
            o["rev"] = json!(r.rev);
        }
        out.push(o);
    }
    Ok(json!({ "boards": out }))
}

/// Each stage's seat and limits as they are enforced now, for a factory's board; null for a board with no record.
fn limits_of(store: &Store, rec: Option<&FactoryRecord>, set: &StageSet) -> Result<Value, Refused> {
    let Some(rec) = rec else { return Ok(Value::Null) };
    let mut out = Vec::new();
    for stage in &set.stages {
        if let Some(op) = store.factory_stage_get(&rec.board_id, &stage.id).map_err(|e| Refused::new(e.to_string()))? {
            let seat = Some(op.seat).filter(|s| !s.is_empty());
            out.push(json!({ "id": stage.id, "seat": seat, "wip": op.wip, "age_limit_s": op.age_limit_s, "enforce": op.enforce }));
        }
    }
    Ok(Value::Array(out))
}

/// One stage of the line, before it is written out.
struct Row {
    id: String,
    name: String,
    count: i64,
    held: i64,
    oldest_age_s: Option<i64>,
    wip: Option<i64>,
    age_limit_s: Option<i64>,
    seat: Option<String>,
    holders: Vec<(String, i64)>,
    others: i64,
    state: &'static str,
}

/// `over` above a limit (the count over `wip`, or the oldest task older than `age_limit_s`), `near` from 80%
/// of either, else `ok`. A stage hold (the operate PR) adds `held`.
fn stage_state(count: i64, oldest_age_s: Option<i64>, wip: Option<i64>, age_limit_s: Option<i64>) -> &'static str {
    let age = oldest_age_s.zip(age_limit_s);
    if wip.is_some_and(|w| count > w) || age.is_some_and(|(a, l)| a > l) {
        "over"
    } else if wip.is_some_and(|w| w > 0 && count * 5 >= w * 4) || age.is_some_and(|(a, l)| l > 0 && a * 5 >= l * 4) {
        "near"
    } else {
        "ok"
    }
}

/// The agents holding claimed tasks in a stage, most first: at most `MAX_HOLDERS` named, the rest summed.
fn holders_in(v: &View, takes: &[String]) -> (Vec<(String, i64)>, i64) {
    let mut by_agent: BTreeMap<&str, i64> = BTreeMap::new();
    for (t, h) in v.tasks.iter().zip(v.holders) {
        if t.item.state == work_state::CLAIMED && !t.item.claimed_by.is_empty() && takes.iter().any(|x| x == column_of(t, *h)) {
            *by_agent.entry(t.item.claimed_by.as_str()).or_default() += 1;
        }
    }
    let mut all: Vec<(String, i64)> = by_agent.into_iter().map(|(a, n)| (a.to_string(), n)).collect();
    all.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let others = all.iter().skip(MAX_HOLDERS).map(|(_, n)| n).sum();
    all.truncate(MAX_HOLDERS);
    (all, others)
}

fn rows(v: &View) -> Vec<Row> {
    let per = aggregate(v.tasks, v.holders);
    v.set
        .stages
        .iter()
        .map(|st| {
            let mine = per.iter().filter(|(source, _)| st.takes.iter().any(|t| t == source));
            let (mut count, mut held, mut oldest) = (0, 0, None::<i64>);
            for (_, c) in mine {
                count += c.count;
                held += c.held;
                oldest = match (oldest, c.oldest_updated_at) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                };
            }
            let lim = v.limits.as_array().and_then(|a| a.iter().find(|s| s["id"] == st.id.as_str()));
            let (wip, age_limit_s) = (lim.and_then(|l| l["wip"].as_i64()), lim.and_then(|l| l["age_limit_s"].as_i64()));
            let oldest_age_s = oldest.map(|o| (v.now - o).max(0) / 1000);
            let (holders, others) = holders_in(v, &st.takes);
            Row {
                id: st.id.clone(),
                name: st.name.clone(),
                count,
                held,
                oldest_age_s,
                wip,
                age_limit_s,
                seat: lim.and_then(|l| l["seat"].as_str()).map(str::to_string),
                holders,
                others,
                state: stage_state(count, oldest_age_s, wip, age_limit_s),
            }
        })
        .collect()
}

fn row_json(r: &Row) -> Value {
    let mut o = json!({ "id": r.id, "name": r.name, "count": r.count, "held": r.held, "state": r.state });
    // What a stage has no value for is left out, so the answer stays small.
    for (key, value) in [("oldest_age_s", r.oldest_age_s), ("wip", r.wip), ("age_limit_s", r.age_limit_s), ("others", Some(r.others).filter(|n| *n > 0))] {
        if let Some(v) = value {
            o[key] = json!(v);
        }
    }
    if let Some(seat) = &r.seat {
        o["seat"] = json!(seat);
    }
    if !r.holders.is_empty() {
        o["holders"] = json!(r.holders.iter().map(|(agent, count)| json!({ "agent": agent, "count": count })).collect::<Vec<_>>());
    }
    o
}

/// Tasks with a pull request whose checks are failing: the `failing` of the checks gate.
fn failing_checks(tasks: &[BoardTask]) -> i64 {
    tasks.iter().filter(|t| t.card.prs.iter().any(|p| p.state == "open" && p.checks == "failing")).count() as i64
}

/// The graph's gates, each with how many tasks wait at it (the Kanban counts the computed ones).
fn gates_json(graph: &Value, tasks: &[BoardTask], marked: &[Value]) -> Vec<Value> {
    let counts = gate_counts(tasks);
    let gates = graph["gates"].as_array().cloned().unwrap_or_default();
    gates
        .iter()
        .map(|g| {
            let id = g["id"].as_str().unwrap_or_default();
            let mark = marked.iter().find(|m| m["id"] == id);
            let waiting = mark.map_or_else(|| counts.iter().find(|(c, _)| *c == id).map_or(0, |(_, n)| *n), |m| m["waiting"].as_i64().unwrap_or(0));
            let failing = mark.map_or_else(|| if id == "checks" { failing_checks(tasks) } else { 0 }, |m| m["failing"].as_i64().unwrap_or(0));
            let tracked = if mark.is_some() { json!(true) } else { g["tracked"].clone() };
            let label = g["label"].as_str().filter(|l| !l.is_empty()).unwrap_or(id);
            json!({ "id": id, "label": label, "after": g["after"], "tracked": tracked, "waiting": waiting, "failing": failing })
        })
        .collect()
}

pub(super) fn line_json(slug: &str, rec: Option<&FactoryRecord>, v: &View, graph: &Value, marked: &[Value]) -> Value {
    let rows = rows(v);
    let gates = gates_json(graph, v.tasks, marked);
    let over: Vec<&str> = rows.iter().filter(|r| r.state == "over").map(|r| r.id.as_str()).collect();
    let failing: Vec<Value> = gates.iter().filter(|g| g["failing"].as_i64().unwrap_or(0) > 0).map(|g| g["id"].clone()).collect();
    json!({
        "board": slug,
        "template": rec.map(|r| format!("{}@{}", r.template, r.template_version)),
        "rev": rec.map(|r| r.rev),
        "stages": rows.iter().map(row_json).collect::<Vec<_>>(),
        "gates": gates,
        "over": over,
        "failing_gates": failing,
    })
}

/// A task as people write it: `#12`, or `work#12` off the default board.
fn task_ref(t: &BoardTask) -> String {
    if t.card.task_ref.is_empty() { format!("#{}", t.card.num) } else { t.card.task_ref.clone() }
}

/// The gate a task's open pull requests wait at, from the fixed set. Every open one is read, a failing check first, then
/// checks, review and the merge queue, so a later pull request's gate is never hidden by an earlier one.
fn gate_wait(t: &BoardTask) -> Option<String> {
    let open: Vec<_> = t.card.prs.iter().filter(|p| p.state == "open").collect();
    let wait = |on: &str| open.iter().any(|p| p.waits_on == on);
    let (gate, how) = if open.iter().any(|p| p.checks == "failing") {
        ("checks", "failing")
    } else if wait("ci") {
        ("checks", "waiting")
    } else if wait("reviewer") {
        ("review", "waiting")
    } else if wait("queue") {
        ("merge-queue", "waiting")
    } else {
        return None;
    };
    Some(format!("waiting on gate {gate} ({how})"))
}

/// Why a task is where it is, from a small fixed set so an agent can act on it; never free text.
fn why(t: &BoardTask, now: i64) -> String {
    match t.item.state.as_str() {
        work_state::HELD => return "on hold".into(),
        work_state::BLOCKED => return "waiting on an answer from a person".into(),
        work_state::FAILED => return "failed, retry or close".into(),
        _ => {}
    }
    if let Some(a) = t.card.after.iter().find(|a| a.state != work_state::DONE && a.state != work_state::CANCELLED) {
        let r = if a.task_ref.is_empty() { format!("#{}", a.num) } else { a.task_ref.clone() };
        return format!("blocked by task {r}");
    }
    if let Some(g) = gate_wait(t) {
        return g;
    }
    if let Some(exp) = t.item.claim_expires.filter(|e| t.item.state == work_state::CLAIMED && *e < now) {
        return format!("claimed, no heartbeat for {} min", (now - exp) / 60_000);
    }
    if t.item.state == work_state::OPEN && t.item.target_agent.is_empty() {
        return "no holder (unassigned)".into();
    }
    "in progress".into()
}

pub(super) fn bottlenecks_json(v: &View, limit: usize) -> Value {
    let rows = rows(v);
    let over: Vec<&str> = rows.iter().filter(|r| r.state == "over").map(|r| r.id.as_str()).collect();
    let live = [work_state::OPEN, work_state::HELD, work_state::CLAIMED, work_state::BLOCKED, work_state::REVIEW, work_state::FAILED];
    let mut stuck: Vec<(i64, Value)> = Vec::new();
    for (t, h) in v.tasks.iter().zip(v.holders) {
        let source = column_of(t, *h);
        // Done work is not stuck, and a task still in the Backlog is not on the line yet.
        if !live.contains(&t.item.state.as_str()) || source == "backlog" {
            continue;
        }
        let stage = v.set.stages.iter().find(|s| s.takes.iter().any(|x| x == source)).map(|s| s.id.as_str());
        let age_s = (v.now - t.item.updated_at).max(0) / 1000;
        let holder = Some(t.item.claimed_by.as_str()).filter(|a| !a.is_empty());
        stuck.push((age_s, json!({ "task": task_ref(t), "stage": stage, "age_s": age_s, "holder": holder, "why": why(t, v.now) })));
    }
    stuck.sort_by(|a, b| b.0.cmp(&a.0));
    stuck.truncate(limit);
    json!({ "over": over, "stuck": stuck.into_iter().map(|(_, j)| j).collect::<Vec<_>>() })
}

#[cfg(test)]
#[path = "factory_line_tests.rs"]
mod tests;
