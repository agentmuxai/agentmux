// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Gates as data (the Factory MuxAPI spec §1.4, §2): the `gate_mark`,
//! `gate_clear`, `watch` and `unwatch` actions of the `Factory` tool, and what the Factory pane's counts take from
//! the marks.
//!
//! A gate in the graph declares who may mark it (`who`: `computed`, `agent` or `person`), whether a new pull request
//! head undoes a mark (`resets_on`) and whether the gate needs a `passed` mark at all (`needs`). An agent marks any
//! gate that is not computed. A gate that needs a **person's** word counts a mark only with a quote of words this
//! machine itself heard the person type (`quote_of`, `jekt_quotes`): the agent gives the number of the message and
//! never the words, so nothing here can put words in a person's mouth. A mark without a quote is stored, shown as
//! "agent says the person approved; no quote", and not counted.
//!
//! A mark can carry the hash of what it was given for: the card's evidence hash (`evidence`). A gate with
//! `resets_on: new_evidence` takes only a mark whose caller passes that hash. A Drone run marks a gate whose `by` names
//! its drone at the graph version the run started on, and only when the gate started that run ([`drone_mark`]).
//!
//! Every mark is recorded as the agent or the run that made it, never as the person.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Value};

use agentmux_common::time::now_ms;

use crate::backend::jekt_quotes;
use crate::backend::reactive::sanitize::quote_in_system_note;
use crate::backend::storage::store::Store;
use crate::backend::storage::work_queue::work_state;
use crate::backend::storage::work_board::{BoardTask, Moved, WorkEvent};
use crate::backend::storage::work_boards::{parse_ref, Board, BoardError};
use crate::backend::storage::drone_store::DroneStore;
use crate::backend::storage::drone_types::DroneDefinition;
use crate::backend::storage::work_factory_evidence::{evidence_hash, GateRun};
use crate::backend::storage::work_factory_gates::{
    effective, mark_state, same_heads, Effect, FactoryWatch, GateMark, GateResets, GateRule, GateWho, NewMark,
};

use super::AppState;

/// The events a watch can name (§1.4).
pub(crate) const WATCH_EVENTS: [&str; 4] = ["over_limit", "age_limit", "gate_failed", "gate_waiting_over"];

/// How long a task may wait at a gate before a `gate_waiting_over` watch is told, when the watch names no `minutes`.
pub(super) const DEFAULT_WAITING_MINUTES: i64 = 60;

/// At most one note per stage or gate per hour per watcher (§1.4).
const NOTE_SPACING_MS: i64 = 60 * 60 * 1000;

/// The newest marks of a gate a count carries, for the pane's detail ("recent marks with who and when").
const RECENT_MARKS: usize = 5;

/// How long a passed mark counts as recent.
const RECENT_PASSED_MS: i64 = 24 * 60 * 60 * 1000;

// ---- the graph's gates ----

pub(crate) use crate::backend::factory::hold::{head_key, head_key_since, rules_of, Move};

/// Accept a task in Review. For an agent the gates were judged against evidence at revision `seen`: nothing moves if
/// the card's evidence moved since. The person moves it all the same.
pub(super) fn accept_judged(store: &Store, id: &str, seen: i64, by_person: bool, now: i64) -> Result<Moved, String> {
    let guard = (!by_person).then_some(seen);
    if let Some(moved) = store.work_accept_unmoved(id, now, guard).map_err(|e| e.to_string())? {
        return Ok(moved);
    }
    if guard.is_some() && store.factory_evidence_rev(id).map_err(|e| e.to_string())? != seen {
        return Err("REFUSED: the card's evidence changed while its gates were checked: try again".into());
    }
    Err("only a task in Review can be accepted".into())
}

/// What a factory's gate makes of an Accept: an agent is refused while one is open; the person moves the card all the
/// same, and the answer is what the history line then says about the gate.
pub(super) fn accepted_past(store: &Store, t: &BoardTask, by_person: bool) -> Result<String, String> {
    if t.item.state != work_state::REVIEW {
        return Ok(String::new());
    }
    match crate::backend::factory::hold::holding(store, t, Move::Finish).map_err(|e| e.to_string())? {
        None => Ok(String::new()),
        Some(gate) if by_person => Ok(format!(" (accepted while {})", gate.says())),
        Some(gate) => Err(format!("REFUSED: {}. It stays in Review", gate.says())),
    }
}

/// Refuse the move `mv` of `t` while a factory's gate holds it, for a caller that is not the person.
pub(crate) fn refuse_move(store: &Store, t: &BoardTask, mv: Move) -> Result<(), String> {
    match crate::backend::factory::hold::holding(store, t, mv).map_err(|e| format!("factory: {e}"))? {
        Some(gate) => Err(format!("REFUSED: {}", gate.says())),
        None => Ok(()),
    }
}

/// Why the waiting task `id` may not be claimed or started: the gate that holds it.
pub(crate) fn held_from_start(store: &Store, id: &str) -> Option<String> {
    let task = store.work_board_get(id).ok().flatten()?;
    if task.item.state != work_state::OPEN && task.item.state != work_state::HELD {
        return None;
    }
    refuse_move(store, &task, Move::Start).err()
}

/// A factory's gates read a card's kind: whether it is research says which gates a claim asks, and a spec is approved by
/// accepting it. Where a change of kind would ask fewer, an agent doesn't make it.
pub(crate) fn refuse_kind_change(store: &Store, t: &BoardTask, new_kind: &str) -> Result<(), String> {
    let research = |k: &str| matches!(k.trim().to_ascii_lowercase().as_str(), "spec" | "research");
    let (was, will) = (research(&t.item.kind), research(new_kind));
    if was == will || t.item.state == work_state::DONE {
        return Ok(());
    }
    let Some(graph) = crate::backend::factory::graph_for_board(store, &t.card.board_id) else { return Ok(()) };
    let rules = rules_of(&graph);
    // A claim of a research card stops at research, so it asks nothing that comes after research or specd.
    if will && rules.iter().any(|r| r.needs_marks && matches!(r.after.as_str(), "research" | "specd")) {
        return Err(
            "REFUSED: a claim of a research card would not ask every gate this card's claim asks, so its kind stays. If the card belongs elsewhere, take it off the board with a reason (Tasks move)"
                .into(),
        );
    }
    if was && rules.iter().any(|r| r.id == "spec-approval") {
        return Err(
            "REFUSED: gate spec-approval: a spec is approved by accepting it, not by changing its kind. Hand it in and accept it from Review, or take the card off the board with a reason (Tasks move)"
                .into(),
        );
    }
    // A card somebody works is asked, as a build card, what a build card's claim asks.
    if was && !matches!(t.item.state.as_str(), work_state::OPEN | work_state::HELD) {
        let mut built = t.clone();
        built.item.kind = new_kind.to_string();
        refuse_move(store, &built, Move::Start)?;
    }
    Ok(())
}

/// What an agent's move of a card off a board with gates leaves on its history.
pub(crate) struct Leaving {
    not_passed: Vec<String>,
    /// The agent leads the one whose card it is.
    as_lead: bool,
}

impl Leaving {
    fn gates(&self) -> String {
        if self.not_passed.is_empty() {
            "every gate had passed".to_string()
        } else {
            format!("gates not passed: {}", self.not_passed.join(", "))
        }
    }

    pub(crate) fn refusal(&self) -> String {
        format!("REFUSED: taking a card off a board with gates needs a `reason`, which the card records with your name; {}", self.gates())
    }

    pub(crate) fn event(&self) -> &'static str {
        if self.as_lead {
            "left_gates_lead"
        } else {
            "left_gates"
        }
    }

    pub(crate) fn line(&self, reason: &str) -> String {
        format!("{}. Reason: {reason}", self.gates())
    }
}

/// What taking `t` off its board leaves behind, `None` for a finished card or a board with no gates. `leads` says
/// whether the caller leads the agent with that uid.
pub(crate) fn leaving(store: &Store, t: &BoardTask, leads: &dyn Fn(&str) -> bool) -> Result<Option<Leaving>, String> {
    if matches!(t.item.state.as_str(), work_state::DONE | work_state::CANCELLED) {
        return Ok(None);
    }
    let Some(graph) = crate::backend::factory::graph_for_board(store, &t.card.board_id) else { return Ok(None) };
    let rules = rules_of(&graph);
    if rules.is_empty() {
        return Ok(None);
    }
    let marks = store.factory_gate_marks(Some(t.card.board_id.as_str()), None).map_err(|e| format!("factory: {e}"))?;
    let theirs = if t.item.claimed_by_uid.is_empty() { &t.item.target_agent_uid } else { &t.item.claimed_by_uid };
    let not_passed = crate::backend::factory::hold::unpassed(t, &rules, &marks);
    Ok(Some(Leaving { not_passed, as_lead: !theirs.is_empty() && leads(theirs) }))
}

/// One line on the card's history, under an agent's name.
fn card_event(store: &Store, task: &BoardTask, actor: &str, kind: &str, body: String, now: i64) -> Result<(), String> {
    let event = WorkEvent {
        work_id: task.item.id.clone(),
        at: now,
        actor: actor.to_string(),
        actor_kind: "agent".to_string(),
        kind: kind.to_string(),
        from_state: task.item.state.clone(),
        to_state: task.item.state.clone(),
        body,
        ..WorkEvent::default()
    };
    store.work_event_add(&event).map_err(|e| format!("factory: {e}"))
}

// ---- what the counts take from the marks ----

/// The counts of the gates that need marks, for `kanban.stage-counts`: a gate with no mark on the board stays "rule only"; one
/// with marks is tracked, counting the tasks at its stage that have no counted `passed` mark (§2.2). `placed` is the tasks the
/// counts cover, each with the stage source it sits in.
pub(crate) fn marked_gate_entries(rules: &[GateRule], marks: &[GateMark], placed: &[(&BoardTask, &'static str)], now: i64) -> Vec<Value> {
    let mut out = Vec::new();
    for rule in rules.iter().filter(|r| r.needs_marks && r.who != GateWho::Computed) {
        let of_gate: HashMap<&str, &GateMark> = marks.iter().filter(|m| m.gate == rule.id).map(|m| (m.work_id.as_str(), m)).collect();
        if of_gate.is_empty() {
            continue;
        }
        let (mut waiting, mut failing, mut passed_recent) = (0i64, 0i64, 0i64);
        let mut shown: Vec<(&GateMark, Effect, &BoardTask)> = Vec::new();
        for &(task, source) in placed {
            let mark = of_gate.get(task.item.id.as_str()).copied();
            let effect = mark.map(|m| effective(m, rule, &head_key_since(task, Some(m.at))));
            if source == rule.after {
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

/// The verdict a mark names.
fn verdict(body: &Value) -> Result<String, String> {
    let state = text(body, "state");
    if state != mark_state::PASSED && state != mark_state::FAILED {
        return Err("INVALID_ARG: state is `passed` or `failed` (`gate_clear` puts a gate back to waiting)".into());
    }
    Ok(state)
}

/// The hash a mark is given for. A gate that wants one takes only the hash the caller checked: the card's own would
/// pass whatever it became since. Any other gate takes the card's, and no other.
fn mark_hash(store: &Store, task: &BoardTask, rule: &GateRule, body: &Value) -> Result<String, String> {
    let given = text(body, "hash");
    let card = store.factory_evidence(&task.item.id).map_err(|e| format!("factory: {e}"))?.map(|e| e.hash).unwrap_or_default();
    if given.is_empty() {
        if rule.resets_on != GateResets::NewEvidence {
            return Ok(card);
        }
        return Err(format!("INVALID_ARG: gate `{}` needs hash: the evidence hash you checked (sha256:...)", rule.id));
    }
    let given = evidence_hash(&given).ok_or("INVALID_ARG: hash is `sha256:` and 64 hex digits")?;
    if card.is_empty() {
        return Err(format!("INVALID_ARG: {} has no evidence hash yet: whoever works it sets one (Factory `evidence`)", task.card.task_ref));
    }
    if given != card {
        return Err(format!("REFUSED: {} has another evidence hash now ({card}): check that one", task.card.task_ref));
    }
    Ok(given)
}

/// `gate_mark`: record that a task passed or failed a gate (§2.2). `who` is the acting agent's (uid, slug).
pub(crate) fn gate_mark(store: &Store, graph_of: &dyn Fn(&Board) -> Value, who: (&str, &str), body: &Value, now: i64) -> Result<MarkOutcome, String> {
    let state = verdict(body)?;
    let board_arg = text(body, "board");
    let (task, board) = resolve_task(store, who, &text(body, "task"), Some(board_arg.as_str()), now)?;
    if board.archived {
        return Err(format!("INVALID_ARG: board {} is archived and read-only", board.slug));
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

    let hash = mark_hash(store, &task, &rule, body)?;

    // A person's words: the number of a message the person typed to this agent; this machine copies the words from its own record.
    let quote_of = text(body, "quote_of");
    let (mut quote_person, mut quote_text, mut quote_at) = (String::new(), String::new(), None);
    if rule.who == GateWho::Person && !quote_of.is_empty() {
        let heard = jekt_quotes::find(who.1, &quote_of, now / 1000).map_err(|why| format!("INVALID_ARG: quote_of: {why}"))?;
        let words = heard.text.ok_or("INVALID_ARG: quote_of: that message is too long to quote")?;
        quote_person = heard.person;
        quote_text = words;
        quote_at = Some(heard.at);
    }
    // Words typed before the card's evidence took its present hash were not given for it.
    if let Some(at) = quote_at.filter(|_| !hash.is_empty()) {
        let since = store.factory_evidence(&task.item.id).map_err(|e| format!("factory: {e}"))?.map_or(0, |e| e.at);
        if at < since / 1000 {
            return Err("INVALID_ARG: quote_of: those words were typed before the card's evidence changed: ask the person again".into());
        }
    }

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
        hash,
        drone: String::new(),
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
    let mut out = record_mark(store, &new, &task, &board, &graph, &rule, now)?;
    card_event(store, &task, who.1, "gate_mark", mark_line(&out, &new.note), now)?;
    let answer = &mut out.answer;
    let effect = answer["effect"].clone();
    if effect == json!(Effect::PassedUnattested) {
        answer["note"] = json!(format!(
            "stored as agent-marked, not attested: gate `{}` needs a person's own words, so it is not counted until a mark carries quote_of (the number after TS= of a message the person typed to you)",
            rule.id
        ));
    }
    if effect == json!(Effect::PassedStale) {
        answer["note"] = json!(format!("stored, but the person's words were older than the gate's {} hours when this was marked: not counted", rule.window_secs / 3600));
    }
    Ok(out)
}

/// What a card's history says of an agent's own mark: the gate, what was said, whether it counts, and why.
fn mark_line(out: &MarkOutcome, note: &str) -> String {
    let uncounted = out.state == mark_state::PASSED && out.answer["counted"] == json!(false);
    let counted = if uncounted { ", not counted" } else { "" };
    let reason = if note.trim().is_empty() { String::new() } else { format!(". Reason: {}", note.trim()) };
    format!("{}: {}{counted}{reason}", out.gate_label, out.state)
}

/// Write a checked mark and say what it is worth.
fn record_mark(store: &Store, new: &NewMark, task: &BoardTask, board: &Board, graph: &Value, rule: &GateRule, now: i64) -> Result<MarkOutcome, String> {
    let mark = store.factory_gate_mark(new, now).map_err(|e| format!("factory: {e}"))?;
    let effect = effective(&mark, rule, &new.head_key);
    let task_ref = task.card.task_ref.clone();
    let answer = json!({
        "ok": true,
        "board": board.slug,
        "gate": rule.id,
        "task": task_ref,
        "state": mark.state,
        "effect": effect,
        "counted": effect.counts(),
        "by": mark.by,
    });
    Ok(MarkOutcome {
        board_id: board.id.clone(),
        board: board.slug.clone(),
        gate_label: gate_label(graph, &rule.id),
        gate: rule.id.clone(),
        task_ref,
        state: mark.state,
        answer,
    })
}

/// A Drone run that wants to mark a gate: which drone, the graph version it started on, and which run it is.
pub(crate) struct DroneRunMarker<'a> {
    pub drone_id: &'a str,
    pub drone_name: &'a str,
    /// `versions::graph_hash` of the graph the run started on.
    pub graph_hash: &'a str,
    pub run_id: &'a str,
}

/// A drone's mark counts only from a run the gate started for this card, while what that run started on still stands.
fn started_for_this(store: &Store, run_id: &str, drone: &str, board: &Board, rule: &GateRule, task: &BoardTask) -> Result<(), String> {
    let started = store.factory_gate_run(run_id).map_err(|e| format!("factory: {e}"))?;
    let Some(started) = started.filter(|r| r.board == board.id && r.gate == rule.id && r.work_id == task.item.id && r.drone == drone) else {
        return Err(format!(
            "FORBIDDEN: gate `{}` takes a drone's mark only from a run it started for this card: start it with Factory check",
            rule.id
        ));
    };
    let evidence_moved = rule.resets_on == GateResets::NewEvidence
        && started.hash != store.factory_evidence(&task.item.id).map_err(|e| format!("factory: {e}"))?.map(|e| e.hash).unwrap_or_default();
    let head_moved = rule.resets_on == GateResets::NewHead && !same_heads(&started.head_key, &head_key_since(task, Some(started.at)));
    if evidence_moved || head_moved {
        return Err(format!("REFUSED: what gate `{}` judges changed since this run started: run Factory check again", rule.id));
    }
    Ok(())
}

/// A run marks a gate its drone is named for at the run's graph version (§2.6). Never a gate that needs a person's own
/// words, never a computed one. `body` carries task, gate, state, note and hash. Recorded as the run.
pub(crate) fn drone_mark(store: &Store, graph_of: &dyn Fn(&Board) -> Value, run: &DroneRunMarker<'_>, body: &Value, now: i64) -> Result<MarkOutcome, String> {
    let state = verdict(body)?;
    let key = text(body, "task");
    let task = store.work_board_get(&key).map_err(|e| format!("factory: {e}"))?.ok_or_else(|| format!("NOT_FOUND: no task {key}"))?;
    let board = store.work_board_resolve(Some(task.card.board_id.as_str()), now).map_err(board_err)?;
    if board.archived {
        return Err(format!("INVALID_ARG: board {} is archived and read-only", board.slug));
    }
    let graph = graph_of(&board);
    let rule = gate_of(&graph, &text(body, "gate"))?;
    if rule.who != GateWho::Agent || !rule.needs_marks {
        return Err(format!("FORBIDDEN: gate `{}` is not one a drone marks: it is computed by AgentMux or needs a person's own words", rule.id));
    }
    let name = crate::backend::factory::plan::drone_name(run.drone_id, run.graph_hash);
    if !rule.by.contains(&name) {
        return Err(format!("FORBIDDEN: gate `{}` does not name this drone at the version this run started on; to name it, put {name} in the gate's `by`", rule.id));
    }
    started_for_this(store, run.run_id, &name, &board, &rule, &task)?;
    let hash = mark_hash(store, &task, &rule, body)?;
    let new = NewMark {
        board: board.id.clone(),
        gate: rule.id.clone(),
        work_id: task.item.id.clone(),
        state,
        by: format!("drone:{}, run {}", run.drone_name, run.run_id),
        note: text(body, "note"),
        head_key: head_key(&task),
        hash,
        drone: name,
        ..NewMark::default()
    };
    let out = record_mark(store, &new, &task, &board, &graph, &rule, now)?;
    let answered = store.factory_gate_run_answered(run.run_id, &new.state).map_err(|e| format!("factory: {e}"))?;
    if let Some((number, of, by)) = answered {
        let line = format!("{}: the drone {} it on run {number} of {of}", out.gate_label, new.state);
        card_event(store, &task, &by, "gate_check", line, now)?;
    }
    Ok(out)
}

/// [`drone_mark`] on the server's store, with the event and the watchers' notes of any mark.
pub(crate) async fn mark_from_run(state: &AppState, run: &DroneRunMarker<'_>, body: &Value) -> Result<Value, String> {
    let store = state.work_store.clone();
    let out = drone_mark(&store, &|b| super::kanban_counts::graph_of(&store, b), run, body, now_ms())?;
    let answer = out.answer.clone();
    after_mark(state, out, &format!("drone:{}", run.drone_name)).await;
    Ok(answer)
}

// ---- a gate's own drone run ----

/// What `check` starts: the drone the gate names, at the version it names, with the gate's own input.
pub(crate) struct GateCheck {
    pub drone: DroneDefinition,
    pub input: Value,
    /// What lets this run, and no other, mark the gate for the card.
    pub run: GateRun,
    pub task: BoardTask,
    pub gate_label: String,
}

/// The run `check` (task, gate) would start. `drone_of` reads a drone by id. Nothing of the input is the caller's.
pub(crate) fn plan_check(
    store: &Store,
    graph_of: &dyn Fn(&Board) -> Value,
    drone_of: &dyn Fn(&str) -> Option<DroneDefinition>,
    who: (&str, &str),
    body: &Value,
    now: i64,
) -> Result<GateCheck, String> {
    let board_arg = text(body, "board");
    let (task, board) = resolve_task(store, who, &text(body, "task"), Some(board_arg.as_str()), now)?;
    if board.archived {
        return Err(format!("INVALID_ARG: board {} is archived and read-only", board.slug));
    }
    let graph = graph_of(&board);
    let rule = gate_of(&graph, &text(body, "gate"))?;
    if rule.who != GateWho::Agent || !rule.needs_marks || !rule.by.iter().any(|name| name.starts_with("drone:")) {
        return Err(format!("INVALID_ARG: gate `{}` names no drone, so there is no run to start", rule.id));
    }
    let current = |name: &String| {
        let (id, _) = name.strip_prefix("drone:")?.split_once('@')?;
        let drone = drone_of(id)?;
        let now_named = crate::backend::factory::plan::drone_name(id, &crate::drone::versions::graph_hash(&drone.graph));
        (now_named == *name).then(|| (drone, now_named))
    };
    let Some((drone, name)) = rule.by.iter().find_map(current) else {
        return Err(format!(
            "REFUSED: gate `{}` names a drone at a version it no longer has: name its current version (Drone get gives it as gate_name)",
            rule.id
        ));
    };
    let hash = store.factory_evidence(&task.item.id).map_err(|e| format!("factory: {e}"))?.map(|e| e.hash).unwrap_or_default();
    if hash.is_empty() && rule.resets_on == GateResets::NewEvidence {
        return Err(format!("INVALID_ARG: {} has no evidence hash yet: whoever works it sets one (Factory `evidence`)", task.card.task_ref));
    }
    let input = json!({ "gate": rule.id, "task": task.card.task_ref, "board": board.slug, "hash": hash });
    let run = GateRun {
        run_id: uuid::Uuid::new_v4().to_string(),
        board: board.id.clone(),
        gate: rule.id.clone(),
        work_id: task.item.id.clone(),
        drone: name,
        hash,
        head_key: head_key(&task),
        at: now,
    };
    let gate_label = gate_label(&graph, &rule.id);
    Ok(GateCheck { drone, input, run, task, gate_label })
}

/// How many runs on the same evidence may fail to pass before a drone that starts an agent needs new evidence, or the
/// holder's lead, to run again.
const MAX_UNPASSED_RUNS: usize = 3;

/// `check`: start the run of the drone a gate names, for one card (§2.6). The agent must be able to start that drone
/// without the person being asked.
async fn check(state: &AppState, who: (&str, &str), body: &Value) -> Result<Value, String> {
    let store = state.work_store.clone();
    let drone_of = |id: &str| state.id_store.drone_get(id).ok().flatten();
    let plan = plan_check(&store, &|b| super::kanban_counts::graph_of(&store, b), &drone_of, who, body, now_ms())?;
    if !matches!(crate::server::drone_agent::stand(state, who, &plan.drone)?, crate::server::drone_agent::Stand::Now) {
        return Err(format!(
            "FORBIDDEN: starting {:?} asks the person first, so it can't be started here: an agent that may start it can run this check",
            plan.drone.name
        ));
    }
    let item = &plan.task.item;
    let theirs = if item.claimed_by_uid.is_empty() { &item.target_agent_uid } else { &item.claimed_by_uid };
    let lead = !who.0.is_empty() && !theirs.is_empty() && crate::backend::quiet_watch::leads(&state.mstore, who.0, theirs);
    // A drone whose steps are all fixed answers the same every time; one that starts an agent may not.
    let limit = (!lead && crate::server::drone_agent::why_spends(state, &plan.drone).is_some()).then_some(MAX_UNPASSED_RUNS);
    let added = store.factory_gate_run_add(&plan.run, who.1, limit).map_err(|e| format!("factory: {e}"))?;
    let Some(number) = added else {
        return Err(format!(
            "REFUSED: gate `{}` has {MAX_UNPASSED_RUNS} runs that did not pass on this evidence: run it again after a new commit or a changed result, or have the holder's lead run it",
            plan.run.gate
        ));
    };
    let run_id = plan.run.run_id.clone();
    let started = crate::server::drone_handlers::start_gate_drone_run(state, &plan.drone, plan.input.clone(), who.0, run_id.clone()).await;
    if let Err(e) = started {
        if let Err(dropped) = store.factory_gate_run_drop(&run_id) {
            tracing::warn!(run = %run_id, "factory: a run that did not start is still remembered: {dropped}");
        }
        return Err(format!("factory: the drone did not start: {e}"));
    }
    card_event(&store, &plan.task, who.1, "gate_check", format!("{}: run {number} started", plan.gate_label), now_ms())?;
    Ok(json!({ "ok": true, "gate": plan.run.gate, "task": plan.input["task"], "run_id": run_id }))
}

// ---- the card's evidence hash ----

/// Whether `who` may name the evidence of `task`: its holder, or the lead of its holder (with none, of the agent it is
/// for).
fn may_set_evidence(task: &BoardTask, leads: &dyn Fn(&str) -> bool, who: (&str, &str)) -> Result<(), String> {
    let item = &task.item;
    let (holder, holder_uid) = (item.claimed_by.as_str(), item.claimed_by_uid.as_str());
    let unheld = holder.is_empty() && holder_uid.is_empty();
    if (!holder.is_empty() && holder == who.1) || (!holder_uid.is_empty() && holder_uid == who.0) {
        return Ok(());
    }
    let theirs = if unheld { item.target_agent_uid.as_str() } else { holder_uid };
    if !theirs.is_empty() && leads(theirs) {
        return Ok(());
    }
    let card = &task.card.task_ref;
    Err(if unheld {
        format!("FORBIDDEN: nobody holds {card}: claim it before setting its evidence hash")
    } else {
        format!("FORBIDDEN: {card} is {holder}'s; its holder or their lead sets its evidence hash")
    })
}

/// `evidence`: a card's holder, or the holder's lead, says which hash its gates are judged against (§2.5). On a card
/// nobody holds, only the lead of the agent it is for. `leads` says whether the caller leads the agent with that uid.
/// Where the new hash ends the person's own approval, the card's history says that the gate asks again.
pub(crate) fn set_evidence(
    store: &Store,
    graph_of: &dyn Fn(&Board) -> Value,
    leads: &dyn Fn(&str) -> bool,
    who: (&str, &str),
    body: &Value,
    now: i64,
) -> Result<Value, String> {
    let board_arg = text(body, "board");
    let (task, board) = resolve_task(store, who, &text(body, "task"), Some(board_arg.as_str()), now)?;
    if board.archived {
        return Err(format!("INVALID_ARG: board {} is archived and read-only", board.slug));
    }
    may_set_evidence(&task, leads, who)?;
    let hash = evidence_hash(&text(body, "hash")).ok_or("INVALID_ARG: hash is `sha256:` and 64 hex digits")?;
    let graph = graph_of(&board);
    let tied: Vec<String> = rules_of(&graph).into_iter().filter(|r| r.resets_on == GateResets::NewEvidence).map(|r| r.id).collect();
    let lapsed = store.factory_evidence_set(&task.item.id, &hash, &tied, who.1, now).map_err(|e| format!("factory: {e}"))?;
    for gate in lapsed.iter().filter(|l| l.by_person) {
        card_event(store, &task, who.1, "gate_asks_again", gate_label(&graph, &gate.gate), now)?;
    }
    let gates: Vec<&str> = lapsed.iter().map(|l| l.gate.as_str()).collect();
    Ok(json!({ "ok": true, "board": board.slug, "task": task.card.task_ref, "hash": hash, "lapsed": gates }))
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
    if cleared {
        card_event(store, &task, who.1, "gate_mark", format!("{}: cleared", gate_label(&graph, &rule.id)), now)?;
    }
    let task_ref = task.card.task_ref.clone();
    Ok(MarkOutcome {
        board_id: board.id.clone(),
        board: board.slug.clone(),
        gate_label: gate_label(&graph, &rule.id),
        answer: json!({ "ok": true, "board": board.slug, "gate": rule.id, "task": task_ref, "cleared": cleared }),
        gate: rule.id,
        task_ref,
        state: "cleared".into(),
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
    if !matches!(action, "gate_mark" | "gate_clear" | "evidence" | "watch" | "unwatch" | "check") {
        return None;
    }
    if action == "check" {
        return Some(check(state, who, body).await);
    }
    let store = state.work_store.clone();
    let mstore = state.mstore.clone();
    let (uid, slug) = (who.0.to_string(), who.1.to_string());
    let (action, body) = (action.to_string(), body.clone());
    let done = tokio::task::spawn_blocking(move || {
        let who = (uid.as_str(), slug.as_str());
        let now = now_ms();
        let leads = |agent: &str| !uid.is_empty() && crate::backend::quiet_watch::leads(&mstore, &uid, agent);
        match action.as_str() {
            "gate_mark" => gate_mark(&store, &|b| super::kanban_counts::graph_of(&store, b), who, &body, now).map(|o| (o.answer.clone(), Some(o))),
            "gate_clear" => gate_clear(&store, &|b| super::kanban_counts::graph_of(&store, b), who, &body, now).map(|o| (o.answer.clone(), Some(o))),
            "watch" => watch(&store, who, &body, now).map(|v| (v, None)),
            "evidence" => set_evidence(&store, &|b| super::kanban_counts::graph_of(&store, b), &leads, who, &body, now).map(|v| (v, None)),
            _ => unwatch(&store, who, &body, now).map(|v| (v, None)),
        }
    })
    .await;
    Some(match done {
        Ok(Ok((answer, outcome))) => {
            if let Some(out) = outcome {
                after_mark(state, out, who.1).await;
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
