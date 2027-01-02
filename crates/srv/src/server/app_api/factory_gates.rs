// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Gates as data (the Factory MuxAPI spec §1.4, §2): the `gate_mark`,
//! `gate_clear`, `watch` and `unwatch` actions of the `Factory` tool, what the stage counts take from the marks,
//! and one task's marks for the Kanban's task drawer.
//!
//! A gate in the graph declares who may mark it (`who`: `computed`, `agent` or `person`), whether a new pull request
//! head undoes a mark (`resets_on`) and whether the gate needs a `passed` mark at all (`needs`). An agent marks any
//! gate that is not computed. A gate that needs a **person's** word counts a mark only with a quote of words this
//! machine itself heard the person type (`quote_of`, `jekt_quotes`): the agent gives the number of the message and
//! never the words, so nothing here can put words in a person's mouth. A mark without a quote is stored, shown as
//! "agent says you approved; no quote", and not counted.
//!
//! Every mark is recorded as the agent that made it, never as the person.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Value};

use agentmux_common::time::now_ms;

use crate::backend::jekt_quotes;
use crate::backend::reactive::sanitize::quote_in_system_note;
use crate::backend::storage::store::Store;
use crate::backend::storage::work_board::BoardTask;
use crate::backend::storage::work_boards::{parse_ref, Board, BoardError};
use crate::backend::storage::work_done_rules::{as_sentence, gate_id, words};
use crate::backend::storage::work_queue::work_state;
use crate::backend::storage::work_factory_gates::{
    effective, mark_state, same_heads, Effect, FactoryWatch, GateMark, GateResets, GateRule, GateWho, NewMark, DEFAULT_QUOTE_WINDOW_SECS,
};

use super::AppState;

/// The events a watch can name (§1.4).
pub(crate) const WATCH_EVENTS: [&str; 5] = ["over_limit", "age_limit", "gate_failed", "gate_waiting_over", "task_failed"];

/// How long a task may wait at a gate before a `gate_waiting_over` watch is told, when the watch names no `minutes`.
pub(super) const DEFAULT_WAITING_MINUTES: i64 = 60;

/// At most one note per stage or gate per hour per watcher (§1.4).
const NOTE_SPACING_MS: i64 = 60 * 60 * 1000;

/// The newest marks of a gate a count carries, for the pane's detail ("recent marks with who and when").
const RECENT_MARKS: usize = 5;

/// How long a passed mark counts as recent.
const RECENT_PASSED_MS: i64 = 24 * 60 * 60 * 1000;

// ---- the graph's gates ----

/// The gates a graph declares, with the rules each carries (§2.3). A gate that names none gets the rule its
/// `tracked` flag implies: a tracked gate is computed by the app, an untracked one is a rule an agent may mark.
pub(crate) fn rules_of(graph: &Value) -> Vec<GateRule> {
    let Some(gates) = graph.get("gates").and_then(Value::as_array) else { return Vec::new() };
    gates
        .iter()
        .filter_map(|g| {
            let id = g.get("id").and_then(Value::as_str)?.to_string();
            let after = g.get("after").and_then(Value::as_str).unwrap_or_default().to_string();
            let tracked = g.get("tracked").and_then(Value::as_bool).unwrap_or(false);
            let who = g
                .get("who")
                .and_then(Value::as_str)
                .and_then(GateWho::parse)
                .unwrap_or(if tracked { GateWho::Computed } else { GateWho::Agent });
            let resets_on = if g.get("resets_on").and_then(Value::as_str) == Some("new_head") { GateResets::NewHead } else { GateResets::Never };
            let needs_marks = match g.get("needs").and_then(Value::as_str) {
                Some("marks") => true,
                Some(_) => false,
                None => !tracked && who != GateWho::Computed,
            };
            let window_secs = g.get("window_hours").and_then(Value::as_i64).filter(|h| *h > 0).map_or(DEFAULT_QUOTE_WINDOW_SECS, |h| h * 3600);
            let by = g.get("by").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
            let from_start = g.get("from_start").and_then(Value::as_bool).unwrap_or(false);
            Some(GateRule { id, after, who, resets_on, needs_marks, window_secs, by, from_start })
        })
        .collect()
}

/// The heads of a task's pull requests, which a gate that resets on a new head compares: a change of any of them, or
/// a new pull request, is a new head. Each is the newest commit anything named (a report, the checks or a review notice),
/// as the card's own flow reads it. This is what a mark made now is on.
pub(crate) fn head_key(t: &BoardTask) -> String {
    head_key_since(t, None)
}

/// [`head_key`] as a mark made at `since` is compared with: a commit named after the mark counts too.
pub(crate) fn head_key_since(t: &BoardTask, since: Option<i64>) -> String {
    let heads: BTreeSet<String> = t.card.prs.iter().flat_map(|p| p.heads_since(since)).map(|h| h.chars().take(12).collect()).collect();
    heads.into_iter().collect::<Vec<_>>().join(",")
}

/// Whether a task in `stage` (`factory_stage_of`'s, or the counts' column) still stands at `rule`'s gate. A gate counted
/// from the start after `merged` asks for each change to be tried, so a release doesn't end the wait.
pub(super) fn still_at(stage: &str, rule: &GateRule) -> bool {
    let released = stage == "released" || stage == crate::backend::storage::work_spend::AFTER_RELEASE;
    stage == rule.after || (released && rule.from_start && rule.after == "merged")
}

// ---- what the counts take from the marks ----

/// The counts of the gates that need marks, for `kanban.stage-counts`: a gate with no mark on the board stays "rule only"
/// (unless it is counted from the start); one with marks is tracked, counting the tasks at its stage that have no
/// counted `passed` mark (§2.2). `placed` is the tasks the counts cover, each with the stage source it sits in.
pub(crate) fn marked_gate_entries(rules: &[GateRule], marks: &[GateMark], placed: &[(&BoardTask, &'static str)], now: i64) -> Vec<Value> {
    let mut out = Vec::new();
    for rule in rules.iter().filter(|r| r.needs_marks && r.who != GateWho::Computed) {
        let of_gate: HashMap<&str, &GateMark> = marks.iter().filter(|m| m.gate == rule.id).map(|m| (m.work_id.as_str(), m)).collect();
        if of_gate.is_empty() && !rule.from_start {
            continue;
        }
        let (mut waiting, mut failing, mut passed_recent) = (0i64, 0i64, 0i64);
        let mut shown: Vec<(&GateMark, Effect, &BoardTask)> = Vec::new();
        for &(task, source) in placed {
            let mark = of_gate.get(task.item.id.as_str()).copied();
            let effect = mark.map(|m| effective(m, rule, &head_key_since(task, Some(m.at))));
            if still_at(source, rule) {
                match effect {
                    Some(Effect::Passed) => {}
                    Some(Effect::Failed) => failing += 1,
                    _ => waiting += 1,
                }
            }
            if let (Some(m), Some(e)) = (mark, effect) {
                if e == Effect::Passed && now - m.at <= RECENT_PASSED_MS {
                    passed_recent += 1;
                }
                shown.push((m, e, task));
            }
        }
        shown.sort_by(|a, b| b.0.at.cmp(&a.0.at));
        let recent: Vec<Value> = shown.iter().take(RECENT_MARKS).map(|(m, e, t)| mark_json(m, *e, &t.card.task_ref)).collect();
        out.push(json!({
            "id": rule.id,
            "count": waiting + failing,
            "tracked": true,
            "source": "marked",
            "waiting": waiting,
            "failing": failing,
            "passed_recent": passed_recent,
            "recent": recent,
        }));
    }
    out
}

/// One mark as the pane and the tool show it: who, when, what it is worth, and a person's words only as the quote the machine
/// itself heard.
fn mark_json(m: &GateMark, effect: Effect, task_ref: &str) -> Value {
    let mut v = json!({ "task": task_ref, "state": m.state, "effect": effect, "by": m.by, "at": m.at });
    if !m.note.is_empty() {
        v["note"] = json!(m.note);
    }
    if m.quote_at.is_some() && !m.quote_text.is_empty() {
        v["quote"] = json!({ "person": m.quote_person, "text": m.quote_text, "at": m.quote_at });
    }
    v
}

/// One task's current marks, newest first, each with its gate's name: what the Kanban's task drawer shows. A mark of a gate
/// the board's graph no longer has is left out.
pub(super) fn marks_of_task(store: &Store, t: &BoardTask, now: i64) -> Vec<Value> {
    let Ok(board) = store.work_board_resolve(Some(t.card.board_id.as_str()), now) else { return Vec::new() };
    let marks = store.factory_gate_marks(Some(&board.id), None).unwrap_or_default();
    let own: Vec<&GateMark> = marks.iter().filter(|m| m.work_id == t.item.id).collect();
    if own.is_empty() {
        return Vec::new();
    }
    let graph = super::kanban_counts::graph_of(store, &board);
    let rules = rules_of(&graph);
    own.into_iter()
        .filter_map(|m| {
            let rule = rules.iter().find(|r| r.id == m.gate)?;
            let mut v = mark_json(m, effective(m, rule, &head_key_since(t, Some(m.at))), &t.card.task_ref);
            v["gate"] = json!(rule.id);
            v["label"] = json!(gate_label(&graph, &rule.id));
            Some(v)
        })
        .collect()
}

// ---- marking ----

/// What `gate_mark` or `gate_clear` did, for the answer and for the notes it may cause.
pub(crate) struct MarkOutcome {
    pub board_id: String,
    pub board: String,
    pub gate: String,
    pub gate_label: String,
    pub task_ref: String,
    /// `passed`, `failed` or `cleared`.
    pub state: String,
    pub answer: Value,
    /// A "done means" point marked failed: the task's id and the words, for sending it back.
    pub failed_point: Option<(String, String)>,
}

/// The task a request names and the board it is on, when the caller may see it.
fn resolve_task(store: &Store, who: (&str, &str), task: &str, board: Option<&str>, now: i64) -> Result<(BoardTask, Board), String> {
    let key = task.trim();
    if key.is_empty() {
        return Err("INVALID_ARG: task is required (its number, `#12` or `work#12`)".into());
    }
    // A bare number on a named board is that board's task, as in `Tasks`.
    let scoped = match (parse_ref(key), board) {
        (Some((None, n)), Some(b)) if !b.trim().is_empty() => {
            let board = store.work_board_resolve(Some(b), now).map_err(board_err)?;
            format!("{}#{n}", board.slug)
        }
        _ => key.to_string(),
    };
    let t = store
        .work_board_get(&scoped)
        .map_err(|e| format!("factory: {e}"))?
        .ok_or_else(|| format!("NOT_FOUND: no task {key}"))?;
    let b = store.work_board_resolve(Some(t.card.board_id.as_str()), now).map_err(board_err)?;
    if let Some(named) = board.filter(|n| !n.trim().is_empty()) {
        let asked = store.work_board_resolve(Some(named), now).map_err(board_err)?;
        if asked.id != b.id {
            return Err(format!("INVALID_ARG: task {key} is on board {}, not {}", b.slug, asked.slug));
        }
    }
    if !b.visible_to(who.1, who.0) {
        return Err(format!("FORBIDDEN: board {} is not one you can see", b.slug));
    }
    Ok((t, b))
}

fn board_err(e: BoardError) -> String {
    match e {
        BoardError::Refused(why) => format!("INVALID_ARG: {why}"),
        BoardError::Store(e) => format!("factory: {e}"),
    }
}

/// The gate of `board`'s graph that `id` names, and the words to say when there is none.
fn gate_of(graph: &Value, id: &str) -> Result<GateRule, String> {
    let rules = rules_of(graph);
    let id = id.trim();
    rules.iter().find(|r| r.id == id).cloned().ok_or_else(|| {
        let ids: Vec<&str> = rules.iter().map(|r| r.id.as_str()).collect();
        format!("INVALID_ARG: no gate `{id}` on this board; its gates are: {}", ids.join(", "))
    })
}

pub(super) fn gate_label(graph: &Value, id: &str) -> String {
    graph
        .get("gates")
        .and_then(Value::as_array)
        .and_then(|g| g.iter().find(|g| g.get("id").and_then(Value::as_str) == Some(id)))
        .and_then(|g| g.get("label").and_then(Value::as_str))
        .map_or_else(|| id.to_string(), str::to_string)
}

fn text(body: &Value, key: &str) -> String {
    body.get(key).and_then(Value::as_str).unwrap_or_default().trim().to_string()
}

/// A person's words for a gate that needs them: `quote_of` is the number of a message the person typed to `agent`, and
/// this machine copies the words from its own record. Empty when the gate needs none or none was named.
fn persons_words(rule: &GateRule, agent: &str, quote_of: &str, now: i64) -> Result<(String, String, Option<i64>), String> {
    if rule.who != GateWho::Person || quote_of.is_empty() {
        return Ok((String::new(), String::new(), None));
    }
    let heard = jekt_quotes::find(agent, quote_of, now / 1000).map_err(|why| format!("INVALID_ARG: quote_of: {why}"))?;
    let words = heard.text.ok_or("INVALID_ARG: quote_of: that message is too long to quote")?;
    Ok((heard.person, words, Some(heard.at)))
}

/// `gate_mark`: record that a task passed or failed a gate (§2.2). `who` is the acting agent's (uid, slug).
pub(crate) fn gate_mark(store: &Store, graph_of: &dyn Fn(&Board) -> Value, who: (&str, &str), body: &Value, now: i64) -> Result<MarkOutcome, String> {
    let state = text(body, "state");
    if state != mark_state::PASSED && state != mark_state::FAILED {
        return Err("INVALID_ARG: state is `passed` or `failed` (`gate_clear` puts a gate back to waiting)".into());
    }
    let board_arg = text(body, "board");
    let (task, board) = resolve_task(store, who, &text(body, "task"), Some(board_arg.as_str()), now)?;
    if board.archived {
        return Err(format!("INVALID_ARG: board {} is archived and read-only", board.slug));
    }
    if let Some(number) = text(body, "gate").trim().strip_prefix("done-") {
        return mark_point(store, who.1, (&task, &board), number, (&state, &text(body, "note")), now);
    }
    let graph = graph_of(&board);
    let rule = gate_of(&graph, &text(body, "gate"))?;
    if rule.who == GateWho::Computed {
        return Err(format!(
            "INVALID_ARG: gate `{}` is computed by AgentMux from the pull request's checks, review or merge queue: nobody marks it",
            rule.id
        ));
    }

    // A gate that names its agents takes no other agent's mark.
    if rule.who == GateWho::Agent && !rule.by.is_empty() && !rule.by.iter().any(|a| a.eq_ignore_ascii_case(who.1) || a == who.0) {
        return Err(format!("FORBIDDEN: gate `{}` is marked only by {}", rule.id, rule.by.join(", ")));
    }

    let (quote_person, quote_text, quote_at) = persons_words(&rule, who.1, &text(body, "quote_of"), now)?;

    let head = head_key(&task);
    let new = NewMark {
        board: board.id.clone(),
        gate: rule.id.clone(),
        work_id: task.item.id.clone(),
        state: state.clone(),
        by: who.1.to_string(),
        note: text(body, "note"),
        evidence: text(body, "evidence"),
        head_key: head.clone(),
        quote_person,
        quote_text,
        quote_at,
    };
    // One message of the person passes one gate of one task: an unrelated "yes" must not pass the next one.
    if state == mark_state::PASSED {
        if let Some(first) = store.factory_quote_use(&new, now).map_err(|e| format!("factory: {e}"))? {
            if first.board != new.board || first.gate != new.gate || first.work_id != new.work_id {
                let other = store.work_board_get(&first.work_id).ok().flatten().map_or_else(|| "another task".to_string(), |t| t.card.task_ref);
                return Err(format!(
                    "INVALID_ARG: quote_of: those words already passed gate `{}` of {other}. One message passes one gate of one task: ask the person again",
                    first.gate
                ));
            }
            // The same gate again: only while nothing moved under it since the words first passed.
            let moved = rule.resets_on == GateResets::NewHead && !same_heads(&first.head_key, &head_key_since(&task, Some(first.at)));
            if first.spent || moved {
                return Err("INVALID_ARG: quote_of: those words were typed before the task was sent back or its pull request moved: ask the person again".into());
            }
        }
    }
    let mark = store.factory_gate_mark(&new, now).map_err(|e| format!("factory: {e}"))?;
    let effect = effective(&mark, &rule, &head);
    let task_ref = task.card.task_ref.clone();
    let mut answer = json!({
        "ok": true,
        "board": board.slug,
        "gate": rule.id,
        "task": task_ref,
        "state": state,
        "effect": effect,
        "counted": effect.counts(),
        "by": mark.by,
    });
    if effect == Effect::PassedUnattested {
        answer["note"] = json!(format!(
            "stored as agent-marked, not attested: gate `{}` needs a person's own words, so it is not counted until a mark carries quote_of (the number after TS= of a message the person typed to you)",
            rule.id
        ));
    }
    if effect == Effect::PassedStale {
        answer["note"] = json!(format!("stored, but the person's words were older than the gate's {} hours when this was marked: not counted", rule.window_secs / 3600));
    }
    Ok(MarkOutcome {
        board_id: board.id.clone(),
        board: board.slug.clone(),
        gate_label: gate_label(&graph, &rule.id),
        gate: rule.id,
        task_ref,
        state: mark.state,
        answer,
        failed_point: None,
    })
}

/// `gate_mark` on `done-<n>`, the card's n-th "done means" point: anyone may mark it failed, which sends the task back. It is
/// met only by the holder's hand-in.
fn mark_point(store: &Store, by: &str, (task, board): (&BoardTask, &Board), number: &str, (state, note): (&str, &str), now: i64) -> Result<MarkOutcome, String> {
    if state != mark_state::FAILED {
        return Err("INVALID_ARG: a \"done means\" point is met by its holder's hand-in; mark it `failed` to send the task back".into());
    }
    // A mark on a task nobody has could not be answered: whoever claimed it later could never hand it in.
    if !matches!(task.item.state.as_str(), work_state::CLAIMED | work_state::BLOCKED | work_state::REVIEW) {
        return Err(format!(
            "INVALID_ARG: {} is {}; a \"done means\" point is marked failed while the task is claimed or in Review",
            task.card.task_ref, task.item.state
        ));
    }
    let points = store.work_done_points(&task.item.id).map_err(|e| format!("factory: {e}"))?;
    let point = number.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).and_then(|i| points.get(i));
    let Some(point) = point else {
        return Err(format!("INVALID_ARG: {} has {} \"done means\" points; there is no done-{number}", task.card.task_ref, points.len()));
    };
    let gate = gate_id(point.id);
    let new = NewMark {
        board: board.id.clone(),
        gate: gate.clone(),
        work_id: task.item.id.clone(),
        state: state.to_string(),
        by: by.to_string(),
        note: note.to_string(),
        ..Default::default()
    };
    store.factory_gate_mark(&new, now).map_err(|e| format!("factory: {e}"))?;
    // This mark sends it back now: the loop over the waiting cards must not count the same failure again.
    store.work_done_end_wait(&task.item.id).map_err(|e| format!("factory: {e}"))?;
    let label = words(point).to_string();
    let reason = format!("point {number} ({label}) is not met. {}", as_sentence(note));
    Ok(MarkOutcome {
        board_id: board.id.clone(),
        board: board.slug.clone(),
        answer: json!({ "ok": true, "board": board.slug, "gate": format!("done-{number}"), "task": task.card.task_ref, "state": state, "by": by }),
        gate,
        failed_point: Some((task.item.id.clone(), reason.trim().to_string())),
        gate_label: label,
        task_ref: task.card.task_ref.clone(),
        state: state.to_string(),
    })
}

/// `gate_clear`: put a task's gate back to waiting (§2.2).
pub(crate) fn gate_clear(store: &Store, graph_of: &dyn Fn(&Board) -> Value, who: (&str, &str), body: &Value, now: i64) -> Result<MarkOutcome, String> {
    let board_arg = text(body, "board");
    let (task, board) = resolve_task(store, who, &text(body, "task"), Some(board_arg.as_str()), now)?;
    if board.archived {
        return Err(format!("INVALID_ARG: board {} is archived and read-only", board.slug));
    }
    let graph = graph_of(&board);
    let rule = gate_of(&graph, &text(body, "gate"))?;
    let cleared = store.factory_gate_clear(&board.id, &rule.id, &task.item.id, who.1, now).map_err(|e| format!("factory: {e}"))?;
    let task_ref = task.card.task_ref.clone();
    Ok(MarkOutcome {
        board_id: board.id.clone(),
        board: board.slug.clone(),
        gate_label: gate_label(&graph, &rule.id),
        answer: json!({ "ok": true, "board": board.slug, "gate": rule.id, "task": task_ref, "cleared": cleared }),
        gate: rule.id,
        task_ref,
        state: "cleared".into(),
        failed_point: None,
    })
}

// ---- watching ----

/// `watch`: this agent asks to be told (§1.4). Replaces its earlier watch of the board.
pub(crate) fn watch(store: &Store, who: (&str, &str), body: &Value, now: i64) -> Result<Value, String> {
    let board_arg = text(body, "board");
    let board = store.work_board_resolve(Some(board_arg.as_str()).filter(|b| !b.is_empty()), now).map_err(board_err)?;
    if !board.visible_to(who.1, who.0) {
        return Err(format!("FORBIDDEN: board {} is not one you can see", board.slug));
    }
    let mut on: Vec<String> = Vec::new();
    if let Some(items) = body.get("on").and_then(Value::as_array) {
        for item in items.iter().filter_map(Value::as_str) {
            let item = item.trim();
            if !WATCH_EVENTS.contains(&item) {
                return Err(format!("INVALID_ARG: on names `{item}`; it is any of {}", WATCH_EVENTS.join(", ")));
            }
            if !on.iter().any(|o| o == item) {
                on.push(item.to_string());
            }
        }
    }
    if on.is_empty() {
        return Err(format!("INVALID_ARG: on is required: any of {}", WATCH_EVENTS.join(", ")));
    }
    let minutes = match body.get("minutes") {
        None | Some(Value::Null) => on.iter().any(|o| o == "gate_waiting_over").then_some(DEFAULT_WAITING_MINUTES),
        Some(v) => Some(v.as_i64().filter(|m| (1..=10_080).contains(m)).ok_or("INVALID_ARG: minutes is a whole number from 1 to 10080")?),
    };
    let wake = body.get("wake").and_then(Value::as_bool).unwrap_or(false);
    store
        .factory_watch_set(&FactoryWatch { board: board.id.clone(), agent: who.1.to_string(), agent_uid: who.0.to_string(), on: on.clone(), minutes, wake, created_at: now })
        .map_err(|e| format!("factory: {e}"))?;
    let note = if wake {
        "told by a message that starts a turn, at most once an hour per stage or gate, and once more when it clears"
    } else {
        "told by a note that arrives with your next message, at most once an hour per stage or gate, and once more when it clears"
    };
    let mut note = note.to_string();
    if on.iter().any(|o| o == "task_failed") {
        note.push_str("; task_failed instead names each failed task once, and sends nothing when it clears");
    }
    Ok(json!({ "ok": true, "board": board.slug, "on": on, "minutes": minutes, "wake": wake, "note": note }))
}

/// `unwatch`: stop this agent's watch of a board.
pub(crate) fn unwatch(store: &Store, who: (&str, &str), body: &Value, now: i64) -> Result<Value, String> {
    let board_arg = text(body, "board");
    let board = store.work_board_resolve(Some(board_arg.as_str()).filter(|b| !b.is_empty()), now).map_err(board_err)?;
    let removed = store.factory_watch_remove(&board.id, who.1).map_err(|e| format!("factory: {e}"))?;
    Ok(json!({ "ok": true, "board": board.slug, "removed": removed }))
}

// ---- telling the watchers ----

/// The notes already sent, so a watcher hears of one gate or stage at most once an hour and once more when it clears.
#[derive(Default)]
pub(crate) struct Coalescer {
    seen: HashMap<(String, String, String), Spoken>,
}

#[derive(Default, Clone, Copy)]
struct Spoken {
    /// When a problem note was last sent (ms), or 0.
    last_problem: i64,
    /// A problem note was sent and the "back to normal" one has not been.
    open: bool,
}

impl Coalescer {
    /// A problem at `key` for `watcher`: whether to send a note now.
    pub(crate) fn problem(&mut self, board: &str, watcher: &str, key: &str, now: i64) -> bool {
        let entry = self.seen.entry((board.into(), watcher.into(), key.into())).or_default();
        if entry.last_problem != 0 && now - entry.last_problem < NOTE_SPACING_MS {
            return false;
        }
        entry.last_problem = now;
        entry.open = true;
        true
    }

    /// `key` is back to normal for `watcher`: whether to say so (only after a problem note, once).
    pub(crate) fn cleared(&mut self, board: &str, watcher: &str, key: &str) -> bool {
        let entry = self.seen.entry((board.into(), watcher.into(), key.into())).or_default();
        std::mem::take(&mut entry.open)
    }
}

fn coalescer() -> std::sync::MutexGuard<'static, Coalescer> {
    static C: OnceLock<Mutex<Coalescer>> = OnceLock::new();
    C.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// Where a note goes. The agents' own handler in production; a recorder in tests.
pub(crate) trait NoteSink {
    /// A note that waits for the agent's next message (`wake` false) or a message that starts a turn (`wake` true).
    fn send(&self, agent: &str, key: &str, text: &str, wake: bool) -> Result<(), String>;
}

pub(super) struct AgentNotes;

impl NoteSink for AgentNotes {
    fn send(&self, agent: &str, key: &str, text: &str, wake: bool) -> Result<(), String> {
        let handler = crate::backend::reactive::get_global_handler();
        if wake {
            handler.deliver_system_note(agent, text)
        } else {
            handler.hold_system_note(agent, key, text)
        }
    }
}

/// What the watchers of a board are told: that `kind` happened at `key` (`problem`) or ended (`!problem`).
pub(crate) struct Telling<'a> {
    pub board_id: &'a str,
    /// One of [`WATCH_EVENTS`]: the watchers who named it are told.
    pub kind: &'a str,
    /// The stage or gate it is about: one note per key per hour per watcher.
    pub key: &'a str,
    pub problem: bool,
    pub text: &'a str,
    /// The agent whose move it was, who knows and is not told.
    pub actor: &'a str,
}

/// Tell the watchers of a board (§1.4): one note per stage or gate per hour per watcher, and one more when it clears. A watcher
/// that cannot be reached any more is dropped.
pub(crate) fn tell_watchers(store: &Store, sink: &dyn NoteSink, t: &Telling<'_>, now: i64) {
    let Ok(watches) = store.factory_watches(t.board_id) else { return };
    let board = store.work_board_resolve(Some(t.board_id), now).ok();
    for w in watches.iter().filter(|w| w.agent != t.actor && w.on.iter().any(|o| o == t.kind)) {
        tell_one(store, sink, board.as_ref(), w, t, now);
    }
}

/// [`tell_watchers`] for one watcher, for a note whose threshold is that watcher's own.
pub(super) fn tell_one(store: &Store, sink: &dyn NoteSink, board: Option<&Board>, w: &FactoryWatch, t: &Telling<'_>, now: i64) {
    // A board's agent list can change after a watch was made: an agent that can no longer see the board is told nothing, and
    // its watch is dropped.
    if board.is_some_and(|b| !b.visible_to(&w.agent, &w.agent_uid)) {
        let _ = store.factory_watch_remove(t.board_id, &w.agent);
        return;
    }
    let send = {
        let mut c = coalescer();
        if t.problem {
            c.problem(t.board_id, &w.agent, t.key, now)
        } else {
            c.cleared(t.board_id, &w.agent, t.key)
        }
    };
    if !send {
        return;
    }
    if let Err(why) = sink.send(&w.agent, &format!("factory:{}:{}", t.board_id, t.key), t.text, w.wake) {
        tracing::info!(agent = %w.agent, "factory watch dropped, the note could not be delivered: {why}");
        let _ = store.factory_watch_remove(t.board_id, &w.agent);
    }
}

/// After a mark or a clear: the event, and the notes. A failed mark is a problem for the gate; when no failed mark is left
/// on the gate, it is back to normal. The notes read the store, so they run off the async task.
pub(crate) async fn after_mark(state: &AppState, out: MarkOutcome, actor: &str) {
    state.broker.publish_event::<crate::backend::mps_events::FactoryGate>(
        &crate::backend::mps_events::FactoryGateEvent { board: out.board.clone(), gate: out.gate.clone(), task: out.task_ref.clone(), state: out.state.clone() },
        vec![],
        0,
    );
    let (store, actor) = (state.work_store.clone(), actor.to_string());
    let _ = tokio::task::spawn_blocking(move || notify_after_mark(&store, &AgentNotes, &out, &actor, now_ms())).await;
}

fn notify_after_mark(store: &Store, sink: &dyn NoteSink, out: &MarkOutcome, actor: &str, now: i64) {
    let key = format!("gate:{}", out.gate);
    if out.state == mark_state::FAILED {
        let text = format!(
            "[AgentMux] Factory gate \"{}\" failed on {} (board {}), marked by {}.",
            quote_in_system_note(&out.gate_label),
            quote_in_system_note(&out.task_ref),
            quote_in_system_note(&out.board),
            quote_in_system_note(actor),
        );
        tell_watchers(store, sink, &Telling { board_id: &out.board_id, kind: "gate_failed", key: &key, problem: true, text: &text, actor }, now);
        return;
    }
    let still_failing = store
        .factory_gate_marks(Some(&out.board_id), Some(&out.gate))
        .map(|marks| marks.iter().any(|m| m.state == mark_state::FAILED))
        .unwrap_or(true);
    if !still_failing {
        let text = format!(
            "[AgentMux] Factory gate \"{}\" has no failed mark left (board {}).",
            quote_in_system_note(&out.gate_label),
            quote_in_system_note(&out.board),
        );
        tell_watchers(store, sink, &Telling { board_id: &out.board_id, kind: "gate_failed", key: &key, problem: false, text: &text, actor }, now);
    }
}

/// A task was sent back and its marks were undone: a gate whose last failed mark that was is back to normal for its watchers. Safe
/// to call for any send-back: a watcher is told only after a problem note it was sent, and once.
pub(crate) fn after_send_back(store: &Store, sink: &dyn NoteSink, task_id: &str, now: i64) {
    let Ok(Some((board, _))) = store.work_task_board(task_id) else { return };
    let graph = super::kanban_counts::graph_of(store, &board);
    let Ok(marks) = store.factory_gate_marks(Some(&board.id), None) else { return };
    for rule in rules_of(&graph).iter().filter(|r| r.needs_marks && r.who != GateWho::Computed) {
        if marks.iter().any(|m| m.gate == rule.id && m.state == mark_state::FAILED) {
            continue;
        }
        let text = format!(
            "[AgentMux] Factory gate \"{}\" has no failed mark left (board {}).",
            quote_in_system_note(&gate_label(&graph, &rule.id)),
            quote_in_system_note(&board.slug),
        );
        let key = format!("gate:{}", rule.id);
        tell_watchers(store, sink, &Telling { board_id: &board.id, kind: "gate_failed", key: &key, problem: false, text: &text, actor: "" }, now);
    }
}

/// [`after_send_back`] with the agents' own notes, off the async task.
pub(crate) fn after_send_back_notes(store: std::sync::Arc<Store>, task_id: String) {
    let _ = tokio::task::spawn_blocking(move || after_send_back(&store, &AgentNotes, &task_id, now_ms()));
}

// ---- the actions, for the Factory tool's route ----

/// Run one of this module's actions for the agent `who` (uid, slug). `None` when `action` is not one of them.
pub(crate) async fn act(state: &AppState, who: (&str, &str), action: &str, body: &Value) -> Option<Result<Value, String>> {
    if !matches!(action, "gate_mark" | "gate_clear" | "watch" | "unwatch") {
        return None;
    }
    let store = state.work_store.clone();
    let (uid, slug) = (who.0.to_string(), who.1.to_string());
    let (action, body) = (action.to_string(), body.clone());
    let done = tokio::task::spawn_blocking(move || {
        let who = (uid.as_str(), slug.as_str());
        let now = now_ms();
        match action.as_str() {
            "gate_mark" => gate_mark(&store, &|b| super::kanban_counts::graph_of(&store, b), who, &body, now).map(|o| (o.answer.clone(), Some(o))),
            "gate_clear" => gate_clear(&store, &|b| super::kanban_counts::graph_of(&store, b), who, &body, now).map(|o| (o.answer.clone(), Some(o))),
            "watch" => watch(&store, who, &body, now).map(|v| (v, None)),
            _ => unwatch(&store, who, &body, now).map(|v| (v, None)),
        }
    })
    .await;
    Some(match done {
        Ok(Ok((answer, outcome))) => {
            if let Some(mut out) = outcome {
                let failed = out.failed_point.take();
                after_mark(state, out, who.1).await;
                if let Some((work_id, reason)) = failed {
                    if let Err(e) = crate::server::work_done::marked_failed(state, &work_id, who.1, &reason).await {
                        return Some(Err(format!("factory: marked, but the task was not sent back: {e}")));
                    }
                }
            }
            Ok(answer)
        }
        Ok(Err(e)) => Err(e),
        Err(e) => Err(format!("factory: {e}")),
    })
}

#[cfg(test)]
#[path = "factory_gates_tests.rs"]
mod tests;
