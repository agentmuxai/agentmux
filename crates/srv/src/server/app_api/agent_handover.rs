// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The hand-over state of an agent that was saved to move (SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER section 5, step C of the
//! build): `Agents bring_back` clears the mark that keeps it from starting here, `Agents move_status` says where it stands.
//!
//! The mark itself (`handed_over`, later `moved`) is on the agent's shared definition record, and the one admission gate
//! every start passes through refuses an agent that carries it (`agent_admission::handed_over_refusal`). It is set by
//! `Agents export` with `hand_over: true` (a move by file) and, from the transfer step on, by the move itself.
//!
//! **Who may ask:** the agent itself, or the agent that leads it. Every call, and every refusal, is audited under the caller.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};

use super::agent_lifecycle::{acting, refuse, Actor, Refusal};
use crate::backend::storage::AgentDefinition;
use crate::registry::Handover;
use crate::server::caller::Caller;
use crate::server::state::AppState;

const AUDIT_BRING_BACK: &str = "agent.bring_back";
const AUDIT_STATUS: &str = "agent.move_status";

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct HandoverRequest {
    /// The agent's id, slug or name (default: the caller's own).
    #[serde(default)]
    pub(super) agent: Option<String>,
    /// `bring_back` of an agent marked `moved`: start it here although it may be live where it went.
    #[serde(default)]
    pub(super) force: bool,
}

/// What a person reads about a mark: where it stands and the way out.
fn describe(mark: &Handover) -> Value {
    let way_out = match mark.state.as_str() {
        Handover::HANDED_OVER => "Agents bring_back clears the mark and the agent can be started here again.",
        Handover::MOVED => "It lives on the other computer now. Agents bring_back with force: true starts it here anyway, which is safe only when it is not running there.",
        _ => "Agents bring_back clears the mark.",
    };
    json!({
        "state": mark.state,
        "to": mark.to,
        "at_ms": mark.at_ms,
        "manifest_hash": mark.manifest_hash,
        "way_out": way_out,
    })
}

/// The agent named (default: the caller), when the caller is it or leads it.
pub(super) fn target_for(state: &AppState, actor: &Actor, named: Option<&str>, action: &str) -> Result<AgentDefinition, Refusal> {
    let asked = named.map(str::trim).filter(|n| !n.is_empty()).unwrap_or_else(|| actor.uid());
    let uid = crate::backend::agent_resolve::resolve_agent_named(&state.mstore, asked).map_err(|e| refuse(StatusCode::NOT_FOUND, format!("no agent '{asked}' on this machine: {e}")))?;
    let target = state
        .mstore
        .agent_def_get(&uid)
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents {action}: {e}")))?
        .ok_or_else(|| refuse(StatusCode::NOT_FOUND, "no such agent on this machine"))?;
    let leads = crate::backend::agent_seat::lead_relation(&state.mstore, actor.uid(), &target.id).is_primary();
    if !actor.is_person() && target.id != actor.uid() && !leads {
        return Err(refuse(StatusCode::FORBIDDEN, format!("Agents {action} is for your own agent or one you lead; {} is neither.", target.name)));
    }
    Ok(target)
}

/// The mark of `target`: none, or an error when its record cannot be read (never taken for "none").
fn mark_of(state: &AppState, target: &AgentDefinition) -> Result<Option<Handover>, Refusal> {
    state.mstore.agent_handover_get(&target.id).map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("{e}")))
}

pub(super) fn bring_back(state: &AppState, actor: &Actor, req: &HandoverRequest) -> Result<Value, Refusal> {
    let target = target_for(state, actor, req.agent.as_deref(), "bring_back")?;
    // Clearing the mark under an export that is still stopping the agent and building its file would let the agent start
    // again and the export report a success: wait for it to finish (or fail), then bring back.
    if super::agent_export::hand_over_in_flight(&target.id) || super::agent_move::move_in_flight(&target.id) {
        return Err(refuse(StatusCode::CONFLICT, format!("{} is being handed over right now: try again when that has finished.", target.name)));
    }
    let Some(mark) = mark_of(state, &target)? else {
        return Ok(json!({ "agent": target.name, "agent_id": target.id, "brought_back": false, "note": "it is not handed over: nothing to bring back" }));
    };
    if mark.state == Handover::RETIRED {
        return Err(refuse(StatusCode::CONFLICT, format!("{} is retired: Agents retire_restore shows it again and clears the mark.", target.name)));
    }
    if mark.state == Handover::MOVED && !req.force {
        return Err(refuse(
            StatusCode::CONFLICT,
            format!(
                "{} moved to {} and may be running there; starting it here as well would give it two lives. If it is not running there, bring it back anyway with force: true.",
                target.name,
                if mark.to.is_empty() { "another computer" } else { mark.to.as_str() },
            ),
        ));
    }
    state
        .mstore
        .agent_handover_set(&target.id, None)
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents bring_back: the mark could not be cleared: {e}")))?;
    state.broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0);
    let paused = crate::server::cron_authority::paused_jobs_of(state, &target.id, &target.slug);
    let paused_json: Vec<Value> = paused.iter().map(|(id, name, reason)| json!({ "id": id, "name": name, "reason": reason })).collect();
    let paused_note = if paused.is_empty() {
        String::new()
    } else {
        let jobs: Vec<String> = paused.iter().map(|(id, name, reason)| format!("{name} [{id}]: {reason}")).collect();
        format!("; {} scheduled job(s) stay paused ({}); resume them with Schedule resume", paused.len(), jobs.join(", "))
    };
    Ok(json!({
        "agent": target.name,
        "agent_id": target.id,
        "brought_back": true,
        "was": describe(&mark),
        "paused_jobs": paused_json,
        "note": format!("the mark is cleared; the agent starts here again when someone starts it or sends it a message. A copy that was imported elsewhere from its file is a separate agent there and is not touched.{paused_note}"),
    }))
}

fn move_status(state: &AppState, actor: &Actor, req: &HandoverRequest) -> Result<Value, Refusal> {
    let target = target_for(state, actor, req.agent.as_deref(), "move_status")?;
    let mut status = match mark_of(state, &target)? {
        Some(mark) => json!({ "agent": target.name, "agent_id": target.id, "handed_over": true, "mark": describe(&mark) }),
        None => json!({ "agent": target.name, "agent_id": target.id, "handed_over": false, "note": "it is here, not handed over" }),
    };
    // A move that is running now: how far it is, and why it waits when it does.
    if let Some(moving) = super::agent_move::move_progress(&target.id) {
        status["note"] = moving["note"].clone();
        status["moving"] = moving;
    }
    Ok(status)
}

/// Marks `target` as moved to `to`: the destination answered that it is registered there. Final: the agent starts nowhere here
/// until `Agents bring_back` with `force`.
pub(super) fn mark_moved(state: &AppState, target: &AgentDefinition, to: &str, manifest_hash: &str) -> Result<(), String> {
    let mark = Handover { state: Handover::MOVED.to_string(), to: to.to_string(), at_ms: agentmux_common::time::now_ms(), manifest_hash: manifest_hash.to_string() };
    state.mstore.agent_handover_set(&target.id, Some(&mark)).map_err(|e| e.to_string())?;
    state.broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0);
    Ok(())
}

/// The mark on `target`, if any.
pub(super) fn current_mark(state: &AppState, target: &AgentDefinition) -> Result<Option<Handover>, Refusal> {
    mark_of(state, target)
}

/// Marks `target` handed over to `to` (a computer's name, or `a file`), with the hash of the manifest that was saved.
/// Called by `Agents export` with `hand_over: true`, after the file is written and verified.
pub(super) fn mark_handed_over(state: &AppState, target: &AgentDefinition, to: &str, manifest_hash: &str) -> Result<(), String> {
    let mark = Handover { state: Handover::HANDED_OVER.to_string(), to: to.to_string(), at_ms: agentmux_common::time::now_ms(), manifest_hash: manifest_hash.to_string() };
    state.mstore.agent_handover_set(&target.id, Some(&mark)).map_err(|e| e.to_string())?;
    state.broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0);
    Ok(())
}

fn audit(state: &AppState, actor: &Actor, action: &str, target: &str, ok: bool, error: Option<&str>, note: &str) {
    let request_id = uuid::Uuid::new_v4().to_string();
    let block_id = state.reactive_handler.block_for_uid(actor.uid()).unwrap_or_default();
    let reason = format!("{} (uid {}): {note}", actor.slug(), actor.uid());
    state.reactive_handler.log_fleet_action_audit(Some(actor.slug()), target, &block_id, action, ok, error, &request_id, Some(&reason));
}

async fn run(state: AppState, caller: Option<Caller>, action: &'static str, req: HandoverRequest) -> Result<Value, Refusal> {
    let actor = acting(&state, caller.as_ref(), action, req.agent.as_deref())?;
    let named = req.agent.clone().unwrap_or_else(|| actor.uid().to_string());
    let audit_action = if action == "bring_back" { AUDIT_BRING_BACK } else { AUDIT_STATUS };
    // A move that stopped may have been registered at the destination with only its answer lost: the destination is asked to
    // end that move, and the agent comes back only if it says it did.
    let kept = if action == "bring_back" { super::agent_move::release_kept_move(&state, &actor, &req).await } else { Ok(()) };
    let st = state.clone();
    let who = actor.clone();
    let outcome = tokio::task::spawn_blocking(move || if let Err(r) = kept { Err(r) } else if action == "bring_back" { bring_back(&st, &who, &req) } else { move_status(&st, &who, &req) })
        .await
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents {action}: {e}")))?;
    match outcome {
        // A window that watches a move it started asks every few seconds: the move has its own rows.
        Ok(body) if actor.is_person() && body.get("moving").is_some() => Ok(body),
        Ok(body) => {
            audit(&state, &actor, audit_action, &named, true, None, body["note"].as_str().unwrap_or(action));
            Ok(body)
        }
        Err(r) => {
            audit(&state, &actor, audit_action, &named, false, Some(&r.message), "refused");
            Err(r)
        }
    }
}

async fn answer(state: AppState, caller: Option<Extension<Caller>>, action: &'static str, req: HandoverRequest) -> Response {
    match run(state, caller.map(|Extension(c)| c), action, req).await {
        Ok(body) => Json(body).into_response(),
        Err(r) => (r.status, Json(json!({ "error": r.message }))).into_response(),
    }
}

pub(crate) async fn handle_agent_bring_back(State(state): State<AppState>, caller: Option<Extension<Caller>>, Json(req): Json<HandoverRequest>) -> Response {
    answer(state, caller, "bring_back", req).await
}

pub(crate) async fn handle_agent_move_status(State(state): State<AppState>, caller: Option<Extension<Caller>>, Json(req): Json<HandoverRequest>) -> Response {
    answer(state, caller, "move_status", req).await
}

#[cfg(test)]
#[path = "tests/agent_handover_tests.rs"]
mod tests;
