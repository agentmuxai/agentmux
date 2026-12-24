// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The setup actions of the `Factory` tool (docs/specs/SPEC_FACTORY_MUXAPI_TEMPLATES_AND_FIRST_RUN_2026_12_20.md §3):
//! `templates`, `template`, `create`, `change`, `retire`, `undo`, `ledger`, `export`, `line`, `bottlenecks`, `boards` and `staff` (seat an agent), for the agent whose token made
//! the call. They are the same functions the pane's RPCs call as the operator (`factory_setup`, `factory_edit`);
//! here the actor is the agent, so the board list, the change set and the ledger all carry its name, never the person's.

use serde::de::DeserializeOwned;
use serde_json::Value;

use super::factory_edit::{self, BoardRequest, ChangeRequest, UndoRequest};
use super::factory_line;
use super::factory_setup::{self, CreateRequest, Refused};
use super::factory_staff::{self, StaffRequest};
use super::kanban::Actor;
use super::AppState;

/// The actions this module runs; the route tries it after the gate actions.
pub(crate) const ACTIONS: &[&str] = &["templates", "template", "create", "change", "retire", "undo", "ledger", "export", "line", "bottlenecks", "boards", "staff"];

/// Run one setup action for the agent `who` (uid, slug). `None` when `action` is not one of them.
pub(crate) async fn act(state: &AppState, who: (&str, &str), action: &str, body: &Value) -> Option<Result<Value, String>> {
    if !ACTIONS.contains(&action) {
        return None;
    }
    if action == "staff" {
        // Seating an agent writes its seat through `Agents set_seat`'s own route, which is async.
        return Some(match parse::<StaffRequest>(body, action) {
            Ok(req) => factory_staff::staff(state, who, req).await.map_err(|e| why(&e)),
            Err(e) => Err(why(&e)),
        });
    }
    let actor = Actor::agent(who.1).with_uid(who.0);
    let seats = matches!(action, "retire" | "undo");
    let (s, action, body) = (state.clone(), action.to_string(), body.clone());
    let done = tokio::task::spawn_blocking(move || run(&s, &actor, &action, &body)).await;
    if seats {
        // Retire and undo can change agents' seats: the panes that show them are refreshed, as after `Agents set_seat`.
        crate::server::agent_handlers::seat::refresh_pane_seats(state).await;
    }
    Some(done.unwrap_or_else(|e| Err(format!("factory: {e}"))))
}

fn run(state: &AppState, actor: &Actor, action: &str, body: &Value) -> Result<Value, String> {
    let out = match action {
        "templates" => Ok(factory_setup::templates()),
        "template" => factory_setup::template(&text(body, "id")),
        "create" => parse::<CreateRequest>(body, action).and_then(|r| factory_setup::create(state, actor, r)),
        "change" => parse::<ChangeRequest>(body, action).and_then(|r| factory_edit::change(state, actor, r)),
        "undo" => parse::<UndoRequest>(body, action).and_then(|r| factory_edit::undo(state, actor, r)),
        "retire" => parse::<BoardRequest>(body, action).and_then(|r| factory_edit::retire(state, actor, &r.board)),
        "export" => parse::<BoardRequest>(body, action).and_then(|r| factory_edit::export(state, actor, &r.board)),
        "line" => factory_line::line(state, actor, &text(body, "board")),
        "bottlenecks" => factory_line::bottlenecks(state, actor, &text(body, "board"), body.get("limit").and_then(Value::as_u64).map(|n| n as usize)),
        "boards" => factory_line::boards(state, actor),
        _ => factory_setup::ledger(state, actor, &text(body, "board")),
    };
    out.map_err(|e| why(&e))
}

fn text(body: &Value, key: &str) -> String {
    body.get(key).and_then(Value::as_str).map(str::trim).unwrap_or_default().to_string()
}

/// The call's own arguments, as the request type: a field of the wrong shape is refused by name.
fn parse<T: DeserializeOwned>(body: &Value, action: &str) -> Result<T, Refused> {
    serde_json::from_value(body.clone()).map_err(|e| Refused::new(format!("INVALID_ARG: Factory {action}: {e}")))
}

/// What the route sends back: a refused plan (it has reasons) and a bad argument are the caller's to fix, a board it
/// cannot see is not found, and anything else is a conflict with the state of the factory.
fn why(e: &Refused) -> String {
    let text = e.text();
    if text.starts_with("INVALID_ARG:") {
        text
    } else if !e.reasons.is_empty() || text.contains("is not one of") || text.starts_with("give a ") || text.starts_with("the plan is not readable") {
        format!("INVALID_ARG: {text}")
    } else if text.starts_with("no board named") || text.starts_with("no template") {
        format!("NOT_FOUND: {text}")
    } else {
        text
    }
}

#[cfg(test)]
#[path = "factory_actions_tests.rs"]
mod tests;
