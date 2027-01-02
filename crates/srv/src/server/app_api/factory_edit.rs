// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Changing, retiring, undoing and exporting a factory (docs/specs/SPEC_FACTORY_MUXAPI_TEMPLATES_AND_FIRST_RUN_2026_12_20.md
//! §3.3, §3.4):
//!
//!   factory.change  { board, patch, stages_rev? }  — a patch of the plan, applied as one change set
//!   factory.retire  { board }                      — archive the board (read-only, reversible)
//!   factory.undo    { board, change_set }          — reverse a change set and every one after it
//!   factory.export  { board }                      — the board's plan, which `factory.create` takes back
//!
//! Every one is recorded as the acting agent, or as the operator for the pane's own click. Each writes its
//! change set before it returns, and a refusal writes nothing.

use serde::Deserialize;
use serde_json::{json, Value};

use agentmux_common::time::now_ms;

use crate::backend::factory::plan::{self, Plan};
use crate::backend::storage::work_board_stages as stages;
use crate::backend::storage::work_boards::{Board, BoardEdit, BoardEvent};
use crate::backend::storage::work_factory::{FactoryChange, FactoryRecord, LEDGER_LIMIT};
use crate::backend::storage::work_factory_stages::StageRules;
use crate::backend::storage::store::Store;
use crate::backend::storage::StoreError;

use super::factory_setup::{actor_kind, board_of, Refused};
use super::factory_staff;
use super::kanban::Actor;
use super::AppState;

#[derive(Debug, Deserialize, Default)]
pub(crate) struct ChangeRequest {
    #[serde(default)]
    pub board: String,
    #[serde(default)]
    pub patch: Value,
    /// The `stages_rev` the caller read; a different one is refused.
    #[serde(default)]
    pub stages_rev: Option<i64>,
}

#[derive(Debug, Deserialize, Default)]
pub(crate) struct BoardRequest {
    #[serde(default)]
    pub board: String,
}

#[derive(Debug, Deserialize, Default)]
pub(crate) struct UndoRequest {
    #[serde(default)]
    pub board: String,
    #[serde(default)]
    pub change_set: String,
}

/// The factory of a board and the board: refused when the board is an ordinary one.
fn factory_of(state: &AppState, actor: &Actor, key: &str) -> Result<(Board, FactoryRecord), Refused> {
    let board = board_of(state, actor, key)?;
    let rec = state
        .work_store
        .factory_record_get(&board.id)
        .map_err(|e| Refused::new(e.to_string()))?
        .ok_or_else(|| Refused::new(format!("board {} has no factory; make one with factory.create", board.slug)))?;
    Ok((board, rec))
}

fn set_of(board: &Board) -> stages::StageSet {
    stages::parse_stored(&board.stages).unwrap_or_else(|_| stages::default_set())
}

fn event(actor: &Actor, body: String, detail: Value, now: i64) -> BoardEvent {
    BoardEvent {
        at: now,
        actor: if actor.is_operator { String::new() } else { actor.name.clone() },
        actor_kind: actor_kind(actor).to_string(),
        kind: "factory".to_string(),
        body,
        detail: detail.to_string(),
    }
}

/// Write a change set and the board's history line.
pub(super) fn record_change(state: &AppState, actor: &Actor, board: &Board, what: (&str, String), patch: Value, previous: Value, now: i64) -> Result<String, Refused> {
    let (kind, summary) = what;
    let id = uuid::Uuid::new_v4().to_string();
    let change = FactoryChange {
        id: id.clone(),
        board_id: board.id.clone(),
        at: now,
        actor: actor.name.clone(),
        actor_kind: actor_kind(actor).to_string(),
        kind: kind.to_string(),
        summary: summary.clone(),
        patch,
        previous,
        undone_by: None,
    };
    state.work_store.factory_change_add(&change).map_err(|e| Refused::new(e.to_string()))?;
    let _ = state.work_store.work_board_event_add(&board.id, &event(actor, summary, json!({ "change_set": id, "kind": kind }), now));
    Ok(id)
}

/// Put a board's stage set back: the default set clears the stored one.
fn restore_stages(store: &Store, board_id: &str, previous: &Value, now: i64) -> Result<(), Refused> {
    let rev = store.work_board_resolve(Some(board_id), now).map_err(|e| Refused::new(e.to_string()))?.stages_rev;
    let default = serde_json::to_value(stages::default_set()).unwrap_or(Value::Null);
    let edit = if *previous == default {
        BoardEdit { stages_reset: true, stages_rev: Some(rev), ..Default::default() }
    } else {
        BoardEdit { stages: Some(previous.clone()), stages_rev: Some(rev), ..Default::default() }
    };
    store.work_board_edit(board_id, &edit, now).map_err(|e| Refused::new(e.to_string()))?;
    Ok(())
}

fn refused_plan(what: &str, reasons: Vec<String>) -> Refused {
    Refused { message: format!("the {what} is refused and nothing was written"), reasons }
}

/// The stages whose enforced seat or limits a change sets: each with what it has now and what it gets. Only what the
/// patch names, or changes in the plan, is written, so a `wip` call's values stay otherwise.
fn rule_changes(store: &Store, board_id: &str, patch: &Value, old: &Plan, new: &Plan) -> Result<Vec<(String, StageRules, StageRules)>, Refused> {
    let of = |plan: &Plan, id: &str| {
        plan.stages.iter().find(|s| s.id == id).map_or_else(StageRules::default, |s| StageRules {
            seat: s.seat.clone().unwrap_or_default(),
            wip: s.wip,
            age_limit_s: s.age_limit_s,
            enforce: s.enforce,
        })
    };
    let mut ids: Vec<&str> = old.stages.iter().chain(&new.stages).map(|s| s.id.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    let mut out = Vec::new();
    for id in ids {
        let (was, is) = (of(old, id), of(new, id));
        let live = store.factory_stage_get(board_id, id).map_err(|e| Refused::new(e.to_string()))?.map(|o| o.rules()).unwrap_or_default();
        let named = |key: &str| patch["limits"][id].get(key).is_some();
        let next = StageRules {
            seat: if named("seat") || was.seat != is.seat { is.seat.clone() } else { live.seat.clone() },
            wip: if named("wip") || was.wip != is.wip { is.wip } else { live.wip },
            age_limit_s: if named("age_limit_s") || was.age_limit_s != is.age_limit_s { is.age_limit_s } else { live.age_limit_s },
            enforce: if named("enforce") || was.enforce != is.enforce { is.enforce } else { live.enforce },
        };
        if next != live {
            out.push((id.to_string(), live, next));
        }
    }
    Ok(out)
}

fn rules_json(r: &StageRules) -> Value {
    json!({ "seat": r.seat, "wip": r.wip, "age_limit_s": r.age_limit_s, "enforce": r.enforce })
}

/// What changed of a step's seat and limits, in a History line's words: "Doing (seat closer, limit 3)".
fn rules_words(step: &str, was: &StageRules, is: &StageRules) -> String {
    let mut out = Vec::new();
    if was.seat != is.seat {
        out.push(if is.seat.is_empty() { "no seat".to_string() } else { format!("seat {}", is.seat) });
    }
    if was.wip != is.wip {
        out.push(is.wip.map_or_else(|| "no limit".to_string(), |n| format!("limit {n}")));
    }
    if was.age_limit_s != is.age_limit_s {
        out.push(is.age_limit_s.map_or_else(|| "no age limit".to_string(), |s| format!("age limit {s}s")));
    }
    if was.enforce != is.enforce {
        out.push(if is.enforce { "limit enforced" } else { "limit not enforced" }.to_string());
    }
    format!("{step} ({})", out.join(", "))
}

fn step_name<'a>(set: &'a stages::StageSet, id: &'a str) -> &'a str {
    set.stages.iter().find(|s| s.id == id).map_or(id, |s| s.name.as_str())
}

/// Which steps and checks a patch changed, for its History line; any other part of the plan by its name.
fn change_words(patch: &Value, set: &stages::StageSet, rules: &[(String, StageRules, StageRules)], old: &Plan, new: &Plan) -> String {
    let mut parts: Vec<String> = rules.iter().map(|(id, was, is)| rules_words(step_name(set, id), was, is)).collect();
    let mut ids: Vec<&str> = old.gates.iter().chain(&new.gates).map(|g| g.id.trim()).collect();
    ids.sort_unstable();
    ids.dedup();
    for id in ids {
        // Both sides with their defaults filled in: a patch may leave them out.
        let of = |plan: &Plan| plan.gates.iter().find(|g| g.id.trim() == id).map(Plan::gate_filled);
        let (was, is) = (of(old), of(new));
        if was == is {
            continue;
        }
        let gone = if is.is_none() { " removed" } else { "" };
        let label = is.or(was).map(|g| g.label).filter(|l| !l.is_empty()).unwrap_or_else(|| id.replace('-', " "));
        parts.push(format!("check {label}{gone}"));
    }
    let keys = || patch.as_object().into_iter().flat_map(|o| o.keys().map(String::as_str));
    parts.extend(keys().filter(|k| !matches!(*k, "limits" | "gates")).map(str::to_string));
    if parts.is_empty() {
        parts = keys().map(str::to_string).collect();
    }
    parts.join(", ")
}

/// A factory's History line for a seat or limit changed outside its plan (`Factory wip`), which undo puts back. Nothing
/// is written for a board with no factory, or when nothing changed. True when a line was written.
pub(super) fn record_rules(store: &Store, board: &Board, stage: &str, by: &str, was: &StageRules, wrote: &StageRules, now: i64) -> Result<bool, StoreError> {
    if was == wrote || store.factory_record_get(&board.id)?.is_none() {
        return Ok(false);
    }
    let words = rules_words(step_name(&set_of(board), stage), was, wrote);
    store.factory_change_add(&FactoryChange {
        id: uuid::Uuid::new_v4().to_string(),
        board_id: board.id.clone(),
        at: now,
        actor: by.to_string(),
        actor_kind: "agent".to_string(),
        kind: "limit".to_string(),
        summary: format!("Changed by {by}: {words}"),
        patch: json!({ "limits": { stage: rules_json(wrote) } }),
        previous: json!({ "stage_rules": [{ "id": stage, "was": rules_json(was), "wrote": rules_json(wrote) }] }),
        undone_by: None,
    })?;
    Ok(true)
}

fn rules_of_json(v: &Value) -> StageRules {
    StageRules {
        seat: v["seat"].as_str().unwrap_or_default().to_string(),
        wip: v["wip"].as_i64(),
        age_limit_s: v["age_limit_s"].as_i64(),
        enforce: v["enforce"].as_bool().unwrap_or(false),
    }
}

/// What each stage's seat and limits become when a change set is undone. Only what that change set itself changed goes
/// back; one of those edited since refuses the undo, so the later edit isn't lost.
fn rules_to_put_back(store: &Store, board_id: &str, c: &FactoryChange) -> Result<Vec<(String, StageRules)>, Refused> {
    let mut out = Vec::new();
    let mut edited = Vec::new();
    for entry in c.previous["stage_rules"].as_array().into_iter().flatten() {
        let id = entry["id"].as_str().unwrap_or_default();
        let (was, wrote) = (rules_of_json(&entry["was"]), rules_of_json(&entry["wrote"]));
        let live = store.factory_stage_get(board_id, id).map_err(|e| Refused::new(e.to_string()))?.map(|o| o.rules()).unwrap_or_default();
        let mut next = live.clone();
        macro_rules! put_back {
            ($field:ident) => {
                if was.$field != wrote.$field {
                    if live.$field != wrote.$field && live.$field != was.$field {
                        edited.push(format!("stage {id}: its {} was changed", stringify!($field)));
                    }
                    next.$field.clone_from(&was.$field);
                }
            };
        }
        put_back!(seat);
        put_back!(wip);
        put_back!(age_limit_s);
        put_back!(enforce);
        out.push((id.to_string(), next));
    }
    if !edited.is_empty() {
        edited.push("set them back as this change left them, then undo again".to_string());
        return Err(Refused { message: "undo refused: stage limits changed since this change was made, and putting them back would lose those edits".to_string(), reasons: edited });
    }
    Ok(out)
}

/// Apply a patch of the plan as one change set.
pub(crate) fn change(state: &AppState, actor: &Actor, req: ChangeRequest) -> Result<Value, Refused> {
    let (board, rec) = factory_of(state, actor, &req.board)?;
    if board.archived {
        return Err(Refused::new(format!("board {} is retired (archived); undo the retire first", board.slug)));
    }
    if let Some(rev) = req.stages_rev.filter(|r| *r != board.stages_rev) {
        return Err(Refused::new(format!("the stages changed since you read them (now revision {}, you sent {rev}); read them again", board.stages_rev)));
    }
    let store = &state.work_store;
    let old_set = set_of(&board);
    let old_plan = Plan::from_board(&board.name, &old_set, &rec);
    let new_plan = old_plan.patched(&req.patch).map_err(|r| refused_plan("patch", r))?;
    let why = plan::validate(&new_plan);
    if !why.is_empty() {
        return Err(refused_plan("patch", why));
    }
    factory_staff::may_retell(state, actor, &rec.record, &new_plan.record_json_over(&rec.record))?;

    let now = now_ms();
    let new_set = new_plan.stage_set();
    let stages_changed = new_set != old_set;
    let renamed = new_plan.name != board.name;
    let old_set_json = serde_json::to_value(&old_set).unwrap_or(Value::Null);
    let mut board_now = board.clone();
    if stages_changed || renamed {
        let edit = BoardEdit {
            name: renamed.then(|| new_plan.name.clone()),
            stages: stages_changed.then(|| serde_json::to_value(&new_set).unwrap_or(Value::Null)),
            stages_rev: stages_changed.then_some(board.stages_rev),
            ..Default::default()
        };
        board_now = store.work_board_edit(&board.id, &edit, now).map_err(|e| Refused::new(e.to_string()))?;
    }

    // Read before the record is written: a stage with no row of its own has the record's values.
    let rules = rule_changes(store, &board.id, &req.patch, &old_plan, &new_plan)?;

    let next = FactoryRecord { record: new_plan.record_json_over(&rec.record), rev: rec.rev + 1, updated_at: now, ..rec.clone() };
    if let Err(e) = store.factory_record_put(&next) {
        if stages_changed {
            let _ = restore_stages(store, &board.id, &old_set_json, now);
        }
        return Err(Refused::new(e.to_string()));
    }
    let summary = format!("Changed by {}: {}", actor.name, change_words(&req.patch, &new_set, &rules, &old_plan, &new_plan));
    let stage_rules: Vec<Value> = rules.iter().map(|(id, was, wrote)| json!({ "id": id, "was": rules_json(was), "wrote": rules_json(wrote) })).collect();
    let previous = json!({ "stages": old_set_json, "record": rec.record, "rev": rec.rev, "name": board.name, "stages_changed": stages_changed, "renamed": renamed, "stages_written": serde_json::to_value(&new_set).unwrap_or(Value::Null), "stage_rules": stage_rules });
    let change_id = match record_change(state, actor, &board_now, ("change", summary.clone()), req.patch.clone(), previous, now) {
        Ok(id) => id,
        Err(e) => {
            // No change set, no change: put the board and the record back as they were.
            if stages_changed {
                let _ = restore_stages(store, &board.id, &old_set_json, now);
            }
            if renamed {
                let _ = store.work_board_edit(&board.id, &BoardEdit { name: Some(board.name.clone()), ..Default::default() }, now);
            }
            let _ = store.factory_record_put(&rec);
            return Err(e);
        }
    };
    for (id, _, rules) in &rules {
        store.factory_stage_set_rules(&board.id, id, rules, &actor.name, now).map_err(|e| Refused::new(e.to_string()))?;
    }
    crate::server::work_queue::publish_changed(state);
    Ok(json!({
        "ok": true,
        "change_set": change_id,
        "board": { "id": board_now.id, "slug": board_now.slug, "name": board_now.name },
        "summary": summary,
        "rev": next.rev,
        "stages_rev": board_now.stages_rev,
    }))
}

/// Retire a factory: the board is archived (read-only), and nothing is deleted.
pub(crate) fn retire(state: &AppState, actor: &Actor, key: &str) -> Result<Value, Refused> {
    let (board, rec) = factory_of(state, actor, key)?;
    if board.archived {
        return Err(Refused::new(format!("board {} is already retired", board.slug)));
    }
    let now = now_ms();
    state.work_store.work_board_archive(&board.id, true, now).map_err(|e| Refused::new(e.to_string()))?;
    let (cleared, kept) = factory_staff::clear_for_retire(state, actor, &rec);
    let left = if kept > 0 { format!(", {kept} left as they are (not yours to change)") } else { String::new() };
    let summary = format!("Retired by {}: board {}, its {} tasks stay where they are, {} seats cleared{left}", actor.name, board.slug, board.total, cleared.len());
    let change_id = match record_change(state, actor, &board, ("retire", summary.clone()), json!({}), json!({ "archived": false, "seats": cleared }), now) {
        Ok(id) => id,
        Err(e) => {
            let _ = state.work_store.work_board_archive(&board.id, false, now);
            factory_staff::reseat(state, actor, &cleared);
            return Err(e);
        }
    };
    crate::server::work_queue::publish_changed(state);
    Ok(json!({ "ok": true, "change_set": change_id, "board": { "id": board.id, "slug": board.slug, "name": board.name }, "summary": summary }))
}

/// The agents a factory created that have work or a past: undoing the creation would remove them.
fn used_agents(state: &AppState, rec: &FactoryRecord) -> Vec<String> {
    let ids = rec.record["created_agents"].as_array().cloned().unwrap_or_default();
    ids.iter()
        .filter_map(|a| a["id"].as_str().map(|id| (id.to_string(), a["uid"].as_str().unwrap_or_default().to_string())))
        .filter(|(id, uid)| state.work_store.work_queue_unfinished_for(id, uid).map(|n| n > 0).unwrap_or(false))
        .map(|(id, _)| id)
        .collect()
}

/// Reverse a change set and every one after it on the same board, newest first.
pub(crate) fn undo(state: &AppState, actor: &Actor, req: UndoRequest) -> Result<Value, Refused> {
    let (board, rec) = factory_of(state, actor, &req.board)?;
    let store = &state.work_store;
    let id = req.change_set.trim();
    let target = store
        .factory_change_get(&board.id, id)
        .map_err(|e| Refused::new(e.to_string()))?
        .ok_or_else(|| Refused::new(format!("no change set \"{id}\" on board {}; factory.ledger lists them", board.slug)))?;
    if target.kind == "undo" {
        return Err(Refused::new("an undo can't be undone; make the change again"));
    }
    if let Some(by) = &target.undone_by {
        return Err(Refused::new(format!("that change set was already undone by {by}")));
    }
    let all = store.factory_changes(&board.id, LEDGER_LIMIT).map_err(|e| Refused::new(e.to_string()))?;
    let pos = all.iter().position(|c| c.id == target.id).ok_or_else(|| Refused::new("that change set is older than the ledger keeps"))?;
    // Newest first, ending with the target: what is still in force of it and everything after it.
    let chain: Vec<&FactoryChange> = all[..=pos].iter().filter(|c| c.kind != "undo" && c.undone_by.is_none()).collect();
    let creation = chain.iter().any(|c| c.kind == "create");

    if creation {
        if board.is_default {
            return Err(Refused::new(format!("board {} is the default board and can't be archived; make another board the default first", board.slug)));
        }
        let used = used_agents(state, &rec);
        if !used.is_empty() {
            let mut reasons = vec![format!("these agents the factory created have work or a past: {}", used.join(", "))];
            if chain.len() > 1 {
                reasons.push(format!("undoing everything after the creation is safe: undo change set {}", chain[chain.len() - 2].id));
            }
            return Err(Refused { message: "undo refused: something it would remove has been used".to_string(), reasons });
        }
    }

    let now = now_ms();
    let mut reversed: Vec<String> = Vec::new();
    let mut stopped: Option<Refused> = None;
    for c in &chain {
        match reverse_one(state, actor, &board, &rec, c, now) {
            Ok(()) => reversed.push(c.id.clone()),
            Err(e) => {
                stopped = Some(e);
                break;
            }
        }
    }
    if reversed.is_empty() {
        return Err(stopped.unwrap_or_else(|| Refused::new("nothing to undo")));
    }

    let undo_id = uuid::Uuid::new_v4().to_string();
    let summary = format!("Undone by {}: {}", actor.name, target.summary);
    let change = FactoryChange {
        id: undo_id.clone(),
        board_id: board.id.clone(),
        at: now,
        actor: actor.name.clone(),
        actor_kind: actor_kind(actor).to_string(),
        kind: "undo".to_string(),
        summary: summary.clone(),
        patch: json!({ "undid": reversed }),
        previous: json!({}),
        undone_by: None,
    };
    store.factory_change_add(&change).map_err(|e| Refused::new(e.to_string()))?;
    for r in &reversed {
        store.factory_change_mark_undone(&board.id, r, &undo_id).map_err(|e| Refused::new(e.to_string()))?;
    }
    let _ = store.work_board_event_add(&board.id, &event(actor, summary.clone(), json!({ "change_set": undo_id, "undid": reversed }), now));
    crate::server::work_queue::publish_changed(state);
    if let Some(e) = stopped {
        // What was reversed is on the ledger as undone; the rest stands, and the reason is the failure's.
        let message = format!("undo stopped part way: {} change set(s) were undone and the rest were not", reversed.len());
        return Err(Refused { message, reasons: vec![e.text()] });
    }
    Ok(json!({ "ok": true, "change_set": undo_id, "restored": reversed, "summary": summary, "archived": creation }))
}

/// The stage set a change set wrote, so undo can tell whether the columns moved since.
/// Change sets recorded before `stages_written` was kept replay their patch on what they replaced.
fn written_stages(c: &FactoryChange, prev_record: &Value) -> Option<stages::StageSet> {
    // Read back as the board reads its stored set, so legacy colour names compare equal.
    let read_back = |set: stages::StageSet| stages::parse_stored(&serde_json::to_string(&set).unwrap_or_default()).unwrap_or(set);
    if let Some(set) = c.previous.get("stages_written").and_then(|v| serde_json::from_value(v.clone()).ok()) {
        return Some(read_back(set));
    }
    let prev_set: stages::StageSet = serde_json::from_value(c.previous.get("stages")?.clone()).ok()?;
    let name = c.previous.get("name").and_then(Value::as_str).unwrap_or("");
    let replaced = FactoryRecord { board_id: c.board_id.clone(), template: String::new(), template_version: 0, record: prev_record.clone(), rev: 0, created_by: String::new(), created_at: 0, updated_at: 0 };
    Plan::from_board(name, &prev_set, &replaced).patched(&c.patch).ok().map(|plan| plan.stage_set()).map(read_back)
}

/// How the board's columns now differ from the set a change set wrote, in words for the refusal.
fn stage_differences(written: &stages::StageSet, current: &stages::StageSet) -> Vec<String> {
    let mut out = Vec::new();
    for w in &written.stages {
        match current.stages.iter().find(|s| s.id == w.id) {
            None => out.push(format!("column {} (\"{}\") is gone", w.id, w.name)),
            Some(cur) if cur.name != w.name => out.push(format!("column {} was renamed from \"{}\" to \"{}\"", w.id, w.name, cur.name)),
            Some(cur) if cur != w => out.push(format!("column {} was edited: its colour or sources changed", w.id)),
            _ => {}
        }
    }
    for cur in &current.stages {
        if !written.stages.iter().any(|s| s.id == cur.id) {
            out.push(format!("column {} (\"{}\") was added", cur.id, cur.name));
        }
    }
    if out.is_empty() && written != current {
        out.push("the columns were reordered".to_string());
    }
    out
}

/// Reverse one change set of a factory: what it replaced goes back.
fn reverse_one(state: &AppState, actor: &Actor, board: &Board, rec: &FactoryRecord, c: &FactoryChange, now: i64) -> Result<(), Refused> {
    let store = &state.work_store;
    match c.kind.as_str() {
        "change" => {
            let kept = || Refused::new("that change set did not keep what it replaced");
            let prev_stages = c.previous.get("stages").cloned().ok_or_else(kept)?;
            let prev_record = c.previous.get("record").cloned().ok_or_else(kept)?;
            // Only what the change set touched goes back: a limits-only change must not roll back stage edits made after it.
            let touched = |key: &str| c.previous.get(key).and_then(Value::as_bool).unwrap_or(true);
            // Checked before anything is written.
            let rules = rules_to_put_back(store, &board.id, c)?;
            let now_record = store.factory_record_get(&board.id).map_err(|e| Refused::new(e.to_string()))?.unwrap_or_else(|| rec.clone());
            factory_staff::may_retell(state, actor, &now_record.record, &prev_record)?;
            if touched("stages_changed") {
                // A stage-changing change goes back only over the set it wrote: columns edited through the
                // board since then are the person's, and overwriting them would silently lose that work.
                if let Some(written) = written_stages(c, &prev_record) {
                    let now_board = store.work_board_resolve(Some(&board.id), now).map_err(|e| Refused::new(e.to_string()))?;
                    let current = set_of(&now_board);
                    if current != written {
                        let mut reasons = stage_differences(&written, &current);
                        reasons.push("put the columns back as this change left them, then undo again".to_string());
                        return Err(Refused { message: "undo refused: the board's columns changed since this change was made, and putting its stage set back would lose those edits".to_string(), reasons });
                    }
                }
                restore_stages(store, &board.id, &prev_stages, now)?;
            }
            let current = store.factory_record_get(&board.id).map_err(|e| Refused::new(e.to_string()))?.unwrap_or_else(|| rec.clone());
            let back = FactoryRecord { record: prev_record, rev: current.rev + 1, updated_at: now, ..current };
            store.factory_record_put(&back).map_err(|e| Refused::new(e.to_string()))?;
            for (id, rules) in &rules {
                store.factory_stage_set_rules(&board.id, id, rules, &actor.name, now).map_err(|e| Refused::new(e.to_string()))?;
            }
            if let Some(name) = c.previous.get("name").and_then(Value::as_str).filter(|_| touched("renamed")) {
                let edit = BoardEdit { name: Some(name.to_string()), ..Default::default() };
                store.work_board_edit(&board.id, &edit, now).map_err(|e| Refused::new(e.to_string()))?;
            }
        }
        "retire" => {
            store.work_board_archive(&board.id, false, now).map_err(|e| Refused::new(e.to_string()))?;
            if let Some(seats) = c.previous.get("seats").and_then(Value::as_array) {
                factory_staff::reseat(state, actor, seats);
            }
        }
        "limit" => {
            for (id, rules) in &rules_to_put_back(store, &board.id, c)? {
                store.factory_stage_set_rules(&board.id, id, rules, &actor.name, now).map_err(|e| Refused::new(e.to_string()))?;
            }
        }
        "staff" => factory_staff::restore(state, actor, board, c, now)?,
        "create" => {
            let default = serde_json::to_value(stages::default_set()).unwrap_or(Value::Null);
            restore_stages(store, &board.id, c.previous.get("stages").unwrap_or(&default), now)?;
            store.work_board_archive(&board.id, true, now).map_err(|e| Refused::new(e.to_string()))?;
            store.factory_record_delete(&board.id).map_err(|e| Refused::new(e.to_string()))?;
        }
        other => return Err(Refused::new(format!("a change set of kind \"{other}\" can't be undone"))),
    }
    Ok(())
}

/// A factory's plan, which `factory.create` takes back as `plan`.
pub(crate) fn export(state: &AppState, actor: &Actor, key: &str) -> Result<Value, Refused> {
    let (board, rec) = factory_of(state, actor, key)?;
    let mut plan = Plan::from_board(&board.name, &set_of(&board), &rec);
    // The seat and limits enforced, which a `wip` call changes without writing the record. `live` has them as they
    // are; the plan takes only what `factory.create` accepts back.
    let seats: Vec<String> = plan.workers.iter().map(|w| w.seat.clone()).collect();
    let mut in_force = Vec::new();
    for stage in &mut plan.stages {
        let Some(op) = state.work_store.factory_stage_get(&board.id, &stage.id).map_err(|e| Refused::new(e.to_string()))? else { continue };
        let live = op.rules();
        let mut entry = rules_json(&live);
        entry["id"] = json!(stage.id);
        in_force.push(entry);
        if live.seat.is_empty() || seats.contains(&live.seat) {
            stage.seat = Some(live.seat).filter(|seat| !seat.is_empty());
        }
        if live.wip.is_none_or(|w| w >= 1) {
            stage.wip = live.wip;
        }
        if live.age_limit_s.is_none_or(|a| a >= 60) {
            stage.age_limit_s = live.age_limit_s;
        }
        stage.enforce = live.enforce;
    }
    Ok(json!({ "plan": plan, "live": in_force, "board": { "id": board.id, "slug": board.slug, "name": board.name }, "rev": rec.rev }))
}

#[cfg(test)]
#[path = "factory_edit_tests.rs"]
mod tests;
