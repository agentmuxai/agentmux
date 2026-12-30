// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Setting up a factory (docs/specs/SPEC_FACTORY_MUXAPI_TEMPLATES_AND_FIRST_RUN_2026_12_20.md §3.2, §3.3, §3.4):
//!
//!   factory.templates                      — the built-in templates, one line each
//!   factory.template   { id }              — one template whole, the plan an agent edits and sends back
//!   factory.create     { template | plan, name, slug?, agents?, staff? }
//!                                          — validate, make the board, set its stages, write the record
//!   factory.ledger     { board }           — a factory's change sets, newest first
//!
//! The pane calls these as the operator (its own click is recorded as the person); an agent reaches the same
//! functions through the MuxAPI tool, recorded as the agent. A plan that breaks a rule is refused with every
//! reason and nothing is written.

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{json, Value};

use agentmux_common::time::now_ms;

use crate::backend::factory::builtin;
use crate::backend::factory::plan::{self, Plan};
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::*;
use crate::backend::storage::work_boards::{Board, BoardEdit, BoardEvent};
use crate::backend::storage::work_factory::{FactoryChange, FactoryRecord, LEDGER_LIMIT};

use super::factory_edit::{self, BoardRequest, ChangeRequest, UndoRequest};
use super::kanban::Actor;
use super::AppState;

/// What `factory.create` takes.
#[derive(Debug, Deserialize, Default)]
pub(crate) struct CreateRequest {
    /// A template id (`software`). Either this or `plan`.
    #[serde(default)]
    pub template: Option<String>,
    /// A plan, in the shape `factory.template` returns.
    #[serde(default)]
    pub plan: Option<Value>,
    /// The factory's and its board's name; the template's own name when absent.
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub slug: Option<String>,
    /// The agents that see the board; empty for all.
    #[serde(default)]
    pub agents: Option<Vec<String>>,
    /// `none` or `suggest` (the default): the suggested staffing is recorded and returned, nothing is created.
    #[serde(default)]
    pub staff: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
struct TemplateRequest {
    #[serde(default)]
    id: String,
}

#[derive(Debug, Deserialize, Default)]
struct LedgerRequest {
    #[serde(default)]
    board: String,
}

/// A call that is refused: one sentence, and the reasons when a plan broke rules.
#[derive(Debug)]
pub(crate) struct Refused {
    pub message: String,
    pub reasons: Vec<String>,
}

impl Refused {
    pub(super) fn new(message: impl Into<String>) -> Self {
        Refused { message: message.into(), reasons: Vec::new() }
    }

    /// The text an RPC error carries: the sentence, then every reason.
    pub(crate) fn text(&self) -> String {
        if self.reasons.is_empty() { self.message.clone() } else { format!("{}: {}", self.message, self.reasons.join("; ")) }
    }
}

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    engine.register_typed(COMMAND_FACTORY_TEMPLATES, move |_data: Value, _ctx| async move { Ok::<Value, String>(templates()) });
    engine.register_typed(COMMAND_FACTORY_TEMPLATE, move |data: Value, _ctx| async move {
        let req: TemplateRequest = serde_json::from_value(data).map_err(|e| format!("factory.template: {e}"))?;
        template(&req.id).map_err(|e| e.text())
    });
    let s = state.clone();
    engine.register_typed(COMMAND_FACTORY_CREATE, move |data: Value, ctx: RpcContext| {
        let s = s.clone();
        async move {
            ctx.operator_only("only the operator sets up a factory from the pane; an agent uses the Factory tool")?;
            let req: CreateRequest = serde_json::from_value(data).map_err(|e| format!("factory.create: {e}"))?;
            create(&s, &Actor::operator(), req).map_err(|e| e.text())
        }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_FACTORY_CHANGE, move |data: Value, ctx: RpcContext| {
        let s = s.clone();
        async move {
            ctx.operator_only("only the operator changes a factory from the pane; an agent uses the Factory tool")?;
            let req: ChangeRequest = serde_json::from_value(data).map_err(|e| format!("factory.change: {e}"))?;
            factory_edit::change(&s, &Actor::operator(), req).map_err(|e| e.text())
        }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_FACTORY_RETIRE, move |data: Value, ctx: RpcContext| {
        let s = s.clone();
        async move {
            ctx.operator_only("only the operator retires a factory from the pane; an agent uses the Factory tool")?;
            let req: BoardRequest = serde_json::from_value(data).map_err(|e| format!("factory.retire: {e}"))?;
            let done = factory_edit::retire(&s, &Actor::operator(), &req.board).map_err(|e| e.text());
            crate::server::agent_handlers::seat::refresh_pane_seats(&s).await;
            done
        }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_FACTORY_UNDO, move |data: Value, ctx: RpcContext| {
        let s = s.clone();
        async move {
            ctx.operator_only("only the operator undoes a change from the pane; an agent uses the Factory tool")?;
            let req: UndoRequest = serde_json::from_value(data).map_err(|e| format!("factory.undo: {e}"))?;
            let done = factory_edit::undo(&s, &Actor::operator(), req).map_err(|e| e.text());
            crate::server::agent_handlers::seat::refresh_pane_seats(&s).await;
            done
        }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_FACTORY_EXPORT, move |data: Value, ctx: RpcContext| {
        let s = s.clone();
        async move {
            ctx.operator_only("only the operator exports a factory from the pane; an agent uses the Factory tool")?;
            let req: BoardRequest = serde_json::from_value(data).map_err(|e| format!("factory.export: {e}"))?;
            factory_edit::export(&s, &Actor::operator(), &req.board).map_err(|e| e.text())
        }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_FACTORY_LEDGER, move |data: Value, ctx: RpcContext| {
        let s = s.clone();
        async move {
            ctx.operator_only("only the operator reads a factory's ledger from the pane; an agent uses the Factory tool")?;
            let req: LedgerRequest = serde_json::from_value(data).map_err(|e| format!("factory.ledger: {e}"))?;
            ledger(&s, &Actor::operator(), &req.board).map_err(|e| e.text())
        }
    });
}

/// The built-in templates, one entry each, for the first-run offer and for an agent choosing one.
pub(crate) fn templates() -> Value {
    let list: Vec<Value> = builtin::all()
        .iter()
        .map(|p| {
            json!({
                "id": p.id,
                "type": p.type_label,
                "name": p.name,
                "purpose": p.description,
                "version": p.version,
                "source": "builtin",
                "preview": p.preview,
                "stages": p.stages.iter().map(|s| json!({ "id": s.id, "name": s.name })).collect::<Vec<_>>(),
                "gate_count": p.gates.len(),
                "staffing": p.workers.iter().map(|w| json!({ "seat": w.seat, "suggested_model": w.suggested_model })).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({ "templates": list })
}

/// One template whole: the plan document, which an agent changes and sends back as `plan`.
pub(crate) fn template(id: &str) -> Result<Value, Refused> {
    let id = id.trim();
    match builtin::get(id) {
        Some(p) => Ok(json!({ "template": p })),
        None => Err(Refused::new(format!("no template \"{id}\"; the templates are {}", builtin::ids().join(", ")))),
    }
}

fn resolve_plan(req: &CreateRequest) -> Result<Plan, Refused> {
    let id = req.template.as_deref().map(str::trim).filter(|t| !t.is_empty());
    match (id, req.plan.as_ref()) {
        (Some(_), Some(_)) => Err(Refused::new("give a template id or a plan, not both")),
        (None, None) => Err(Refused::new("give a template id (factory.templates lists them) or a plan")),
        (Some(id), None) => builtin::get(id).ok_or_else(|| Refused::new(format!("no template \"{id}\"; the templates are {}", builtin::ids().join(", ")))),
        (None, Some(v)) => serde_json::from_value::<Plan>(v.clone()).map_err(|e| Refused::new(format!("the plan is not readable: {e}"))),
    }
}

fn step(name: &str, detail: impl Into<String>) -> Value {
    json!({ "step": name, "ok": true, "detail": detail.into() })
}

/// `n` of `noun`, with the noun agreeing.
fn counted(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

fn event(actor: &Actor, kind: &str, body: String, detail: Value, now: i64) -> BoardEvent {
    BoardEvent {
        at: now,
        actor: if actor.is_operator { String::new() } else { actor.name.clone() },
        actor_kind: actor_kind(actor).to_string(),
        kind: kind.to_string(),
        body,
        detail: detail.to_string(),
    }
}

pub(super) fn actor_kind(actor: &Actor) -> &'static str {
    if actor.is_operator { "operator" } else { "agent" }
}

/// Make a factory: validate the plan, make the board, set its stages, write the record and the change set.
/// A refusal at any point leaves nothing behind but, when the board was made and a later step failed, an
/// archived board that the answer names.
pub(crate) fn create(state: &AppState, actor: &Actor, req: CreateRequest) -> Result<Value, Refused> {
    let mut plan = resolve_plan(&req)?;
    if let Some(name) = req.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        plan.name = name.to_string();
    }
    let why = plan::validate(&plan);
    if !why.is_empty() {
        return Err(Refused { message: "the plan is refused and nothing was written".to_string(), reasons: why });
    }
    let staff = match req.staff.as_deref().map(str::trim).filter(|s| !s.is_empty()).unwrap_or("suggest") {
        "none" => "none",
        "suggest" => "suggest",
        "create" => return Err(Refused::new("staff \"create\" is not offered: use \"suggest\", make each suggested agent with Agents create (the person is asked for each), then seat it with the Factory tool's staff action")),
        other => return Err(Refused::new(format!("staff \"{other}\" is not one of none, suggest"))),
    };
    // A preview template (legacy porting) is listed and usable as a plan, with staffing off.
    let staff = if plan.preview { "none" } else { staff };

    let now = now_ms();
    let store = &state.work_store;
    let edit = BoardEdit { name: Some(plan.name.clone()), slug: req.slug.clone(), agents: req.agents.clone(), ..Default::default() };
    let board = store.work_board_create(&edit, &actor.name, now).map_err(|e| Refused::new(e.to_string()))?;
    let undo_board = |why: String| -> Refused {
        let _ = store.work_board_archive(&board.id, true, now_ms());
        Refused::new(format!("{why}; the board {} was made and is archived", board.slug))
    };

    let set = serde_json::to_value(plan.stage_set()).map_err(|e| undo_board(e.to_string()))?;
    let previous_set = crate::backend::storage::work_board_stages::parse_stored(&board.stages).unwrap_or_else(|_| crate::backend::storage::work_board_stages::default_set());
    let stages_edit = BoardEdit { stages: Some(set), stages_rev: Some(board.stages_rev), ..Default::default() };
    let board: Board = store.work_board_edit(&board.id, &stages_edit, now).map_err(|e| undo_board(e.to_string()))?;

    let template_id = if plan.id.trim().is_empty() { "custom".to_string() } else { plan.id.clone() };
    let record = FactoryRecord {
        board_id: board.id.clone(),
        template: template_id.clone(),
        template_version: plan.version,
        record: plan.record_json(),
        rev: 1,
        created_by: actor.name.clone(),
        created_at: now,
        updated_at: now,
    };
    store.factory_record_put(&record).map_err(|e| undo_board(e.to_string()))?;

    let summary = format!(
        "Made by {}: board {}, {}, {}, {} suggested",
        actor.name,
        board.slug,
        counted(plan.stages.len(), "stage"),
        counted(plan.gates.len(), "gate"),
        counted(if staff == "none" { 0 } else { plan.workers.len() }, "seat")
    );
    let change_id = uuid::Uuid::new_v4().to_string();
    let change = FactoryChange {
        id: change_id.clone(),
        board_id: board.id.clone(),
        at: now,
        actor: actor.name.clone(),
        actor_kind: actor_kind(actor).to_string(),
        kind: "create".to_string(),
        summary: summary.clone(),
        patch: json!({ "template": template_id, "name": plan.name, "staff": staff }),
        previous: json!({ "board_created": true, "stages": previous_set }),
        undone_by: None,
    };
    store.factory_change_add(&change).map_err(|e| undo_board(e.to_string()))?;
    let _ = store.work_board_event_add(&board.id, &event(actor, "factory", summary.clone(), json!({ "change_set": change_id, "template": template_id }), now));
    crate::server::work_queue::publish_changed(state);

    let staffing: Vec<Value> = if staff == "none" {
        Vec::new()
    } else {
        plan.workers.iter().map(|w| json!({ "seat": w.seat, "harness": w.harness, "suggested_model": w.suggested_model, "instructions": w.instructions })).collect()
    };
    let steps = vec![
        step("validate", "the plan passed every rule"),
        step("board", format!("made the board {}", board.slug)),
        step("stages", format!("set {}", counted(plan.stages.len(), "stage"))),
        step("record", format!("wrote the factory record ({})", counted(plan.gates.len(), "gate"))),
        step("staffing", if staff == "none" { "none requested".to_string() } else { format!("{} suggested, none created", counted(staffing.len(), "seat")) }),
    ];
    tracing::info!(target: "workqueue", actor = %actor.name, board = %board.slug, template = %template_id, "factory created");
    Ok(json!({
        "ok": true,
        "change_set": change_id,
        "board": { "id": board.id, "slug": board.slug, "name": board.name },
        "summary": summary,
        "steps": steps,
        "staffing": staffing,
    }))
}

/// The board a call names, when the caller sees it: an agent is refused a board its list leaves out like one
/// that does not exist.
pub(super) fn board_of(state: &AppState, actor: &Actor, key: &str) -> Result<Board, Refused> {
    let who = (!actor.is_operator).then_some((actor.name.as_str(), actor.uid.as_str()));
    let key = Some(key.trim()).filter(|b| !b.is_empty());
    crate::server::work_tasks::pick_board(state, key, who, false).map_err(Refused::new)
}

/// A factory's ledger: its change sets, newest first.
pub(crate) fn ledger(state: &AppState, actor: &Actor, board: &str) -> Result<Value, Refused> {
    let board = board_of(state, actor, board)?;
    let store = &state.work_store;
    let record = store.factory_record_get(&board.id).map_err(|e| Refused::new(e.to_string()))?;
    let changes = store.factory_changes(&board.id, LEDGER_LIMIT).map_err(|e| Refused::new(e.to_string()))?;
    let list: Vec<Value> = changes
        .iter()
        .map(|c| {
            json!({
                "id": c.id,
                "actor": c.actor,
                "actor_kind": c.actor_kind,
                "at": c.at,
                "kind": c.kind,
                "summary": c.summary,
                "undone": c.undone_by.is_some(),
                "undoable": c.undone_by.is_none() && c.kind != "undo",
            })
        })
        .collect();
    Ok(json!({
        "board": { "id": board.id, "slug": board.slug, "name": board.name },
        "factory": record.as_ref().map(|r| json!({ "template": r.template, "version": r.template_version, "rev": r.rev })),
        "changes": list,
    }))
}

#[cfg(test)]
#[path = "factory_setup_tests.rs"]
mod tests;
