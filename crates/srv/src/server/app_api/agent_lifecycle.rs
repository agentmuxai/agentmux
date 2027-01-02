// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Agents start`, `stop`, `detach` and `delete` (`POST /api/v1/agent/{start,stop,detach,delete}`): an agent runs, stops,
//! leaves its pane or is deleted without the operator's window (a stop of another agent keeps its override window)
//! (docs/specs/SPEC_ALWAYS_AVAILABLE_AGENTS_2026_10_27.md §5.1). Each acts as the agent its token
//! names; a request without one is refused, so a change is never attributed to the operator, and
//! each one, and each refusal, is recorded in the audit log under the calling agent.
//!
//! - start: `agent_attach::start_agent`, the one start path (admission, the spawn gate and the lease
//!   apply), after the per-sender start limit (`start_rate`). Running already is not a start.
//! - stop: `agent_teardown::stop`, which also records the agent as wanted stopped. Not your own
//!   agent: `Stop` `self` is the way to end yourself. Another agent's stop waits for the person's
//!   10 s override window, like `Stop agents` (`fleet_stop_keep_pane_with_override`); a worker the
//!   caller opened is stopped at once.
//! - detach: the agent's pane closes and its block is parked, whatever `agents:always_available`
//!   says (the setting decides what closing a pane does; this is the explicit action).
//! - delete: only an agent the caller made (`Agents create`, or a worker it spawned), only when it is stopped
//!   and has no open pane, never the caller itself; the same deletion the window's Delete does.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::server::agent_runtime::{self, AgentRuntime, AgentRuntimeState};
use crate::server::caller::Caller;
use crate::server::state::AppState;

#[derive(Debug, Deserialize)]
pub(crate) struct LifecycleRequest {
    /// The agent's id, slug or name.
    pub(super) agent: String,
}

impl LifecycleRequest {
    /// A request naming the agent `agent` (an id, slug or name).
    pub(super) fn of(agent: &str) -> Self {
        Self { agent: agent.to_string() }
    }
}

#[derive(Debug)]
pub(super) struct Refusal {
    pub(super) status: StatusCode,
    pub(super) message: String,
}

pub(super) fn refuse(status: StatusCode, message: impl Into<String>) -> Refusal {
    Refusal { status, message: message.into() }
}

/// The agent making the request.
#[derive(Clone)]
pub(super) struct Actor {
    uid: String,
    slug: String,
    /// A person at this computer acting through the agent named here (the moved agent's leader, or the agent itself when
    /// it has none): the agent whose key signs what is sent on, never the one who asked. A person is not the agent, so the
    /// agent-only refusals ("not yourself", "only your leader") do not apply to them.
    person: bool,
}

impl Actor {
    pub(super) fn uid(&self) -> &str {
        &self.uid
    }

    pub(super) fn slug(&self) -> &str {
        &self.slug
    }

    /// Whether a person at this computer asked, acting through this agent.
    pub(super) fn is_person(&self) -> bool {
        self.person
    }

    /// Who the Audit names as the source of this actor's act: a person's own act is theirs ("you"), not that of the
    /// agent it goes through. AgentMux's own ([`Self::system`]) is under its own name.
    pub(super) fn audit_source(&self) -> &str {
        if self.is_the_person() { "you" } else { &self.slug }
    }

    /// The note of that Audit line: who acted, with the agent a person acted through named as such.
    pub(super) fn audit_note(&self, note: &str) -> String {
        let through = if self.is_the_person() { "the person, through " } else { "" };
        format!("{through}{} (uid {}): {note}", self.slug, self.uid)
    }

    fn is_the_person(&self) -> bool {
        self.person && !self.uid.starts_with("system:")
    }

    /// AgentMux itself acting on a person's behalf under a rule they can see and stop (a retirement whose countdown ran out):
    /// not an agent, so the agent-only refusals and the other-agent stop window do not apply.
    pub(super) fn system(label: &str) -> Self {
        Self { uid: format!("system:{label}"), slug: label.to_string(), person: true }
    }

    /// An agent on another machine (`slug@machine`), by the same name `run_remote` records.
    pub(super) fn remote(who: &str) -> Self {
        Self { uid: format!("remote:{who}"), slug: who.to_string(), person: false }
    }
}

pub(super) fn actor_of(state: &AppState, caller: Option<&Caller>, action: &str) -> Result<Actor, Refusal> {
    let Some(uid) = caller.and_then(Caller::uid) else {
        return Err(refuse(
            StatusCode::UNAUTHORIZED,
            format!("no agent token: Agents {action} acts as the calling agent; the operator uses the Fleet pane or My Agents"),
        ));
    };
    let def = state
        .mstore
        .agent_def_get(uid)
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents {action}: {e}")))?
        .ok_or_else(|| refuse(StatusCode::UNAUTHORIZED, "the agent token names no agent on this machine"))?;
    Ok(Actor { uid: uid.to_string(), slug: def.slug, person: false })
}

/// Who acts: the calling agent, or, for a request that carries no agent token (the person at the UI), that person acting through
/// the agent named: its leader, or the agent itself when it has none (the agent whose key signs what is sent to another computer).
/// A person must name the agent.
pub(super) fn acting(state: &AppState, caller: Option<&Caller>, action: &str, named: Option<&str>) -> Result<Actor, Refusal> {
    if caller.and_then(Caller::uid).is_some() {
        return actor_of(state, caller, action);
    }
    let named = named.map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| refuse(StatusCode::BAD_REQUEST, format!("INVALID_ARG: agent is empty; a person names the agent to {action}")))?;
    let uid = crate::backend::agent_resolve::resolve_agent_named(&state.mstore, named)
        .map_err(|e| refuse(StatusCode::NOT_FOUND, format!("no agent '{named}' on this machine: {e}")))?;
    let lead = crate::backend::agent_seat::primary_lead_of(&state.mstore, &uid);
    let through = lead.as_deref().and_then(|l| state.mstore.agent_def_get(l).ok().flatten()).or_else(|| state.mstore.agent_def_get(&uid).ok().flatten());
    let def = through.ok_or_else(|| refuse(StatusCode::NOT_FOUND, "no such agent on this machine"))?;
    Ok(Actor { uid: def.id, slug: def.slug, person: true })
}

/// The agent named, as its runtime row: an id, slug or name of an agent created on this machine.
/// A template is not an agent.
pub(super) fn target_of(state: &AppState, named: &str) -> Result<AgentRuntime, Refusal> {
    let named = named.trim();
    if named.is_empty() {
        return Err(refuse(StatusCode::BAD_REQUEST, "INVALID_ARG: agent is empty; give an agent's id or slug (Agents list)"));
    }
    let uid = crate::backend::agent_resolve::resolve_agent_named(&state.mstore, named)
        .map_err(|e| refuse(StatusCode::NOT_FOUND, format!("no agent '{named}' on this machine: {e}")))?;
    agent_runtime::list(state, agentmux_common::time::now_ms_u64())
        .into_iter()
        .find(|r| r.agent_id == uid)
        .ok_or_else(|| refuse(StatusCode::NOT_FOUND, format!("TEMPLATE_NOT_OPENABLE: '{named}' is not an agent created on this machine")))
}

/// Whether a start has nothing to do. A turn in flight is a process, whatever was recorded. In the states
/// that do not say (idle, and limited or signed out, which show over an ended process) the explicit
/// stop settles it: a subprocess agent that was stopped reads `idle` because its process exits between
/// turns, and a stop is not undone until a start or a message sets it running again.
pub(super) fn is_running(row: &AgentRuntime) -> bool {
    match row.state {
        AgentRuntimeState::Stopped | AgentRuntimeState::Error => false,
        AgentRuntimeState::Starting | AgentRuntimeState::Working | AgentRuntimeState::WaitingOnUser => true,
        AgentRuntimeState::Idle | AgentRuntimeState::Limited | AgentRuntimeState::SignedOut => {
            row.desired == agent_runtime::AgentDesiredState::Running
        }
    }
}

/// Whether a stop has anything to stop: any state with a process may be one, so the teardown decides,
/// not the recorded intent (a message to a stopped agent can run it again without clearing that).
pub(super) fn may_have_process(row: &AgentRuntime) -> bool {
    !matches!(row.state, AgentRuntimeState::Stopped | AgentRuntimeState::Error)
}

pub(super) fn audit(state: &AppState, actor: &Actor, action: &str, target: &str, block_id: &str, ok: bool, error: Option<&str>, note: &str) -> String {
    let request_id = uuid::Uuid::new_v4().to_string();
    let reason = format!("agent-initiated {action} by {} (uid {}): {note}", actor.slug, actor.uid);
    tracing::info!(action, target, ok, "{reason}");
    state.reactive_handler.log_fleet_action_audit(Some(&actor.slug), target, block_id, action, ok, error, &request_id, Some(&reason));
    request_id
}

/// What the answer says about the agent now: its state (re-read after the change).
pub(super) fn row_json(state: &AppState, agent_id: &str) -> Value {
    agent_runtime::list(state, agentmux_common::time::now_ms_u64())
        .into_iter()
        .find(|r| r.agent_id == agent_id)
        .map(|r| json!({ "state": r.state, "desired": r.desired, "block_id": r.block_id }))
        .unwrap_or(Value::Null)
}

/// An agent that is running but shown `signed_out` or `limited`: its lead or the super seat clears the stale state with a start (#50884).
/// What is cleared, and what the answer says about it.
async fn clear_stale_state(state: &AppState, actor: &Actor, target: &AgentRuntime) -> (Option<&'static str>, String) {
    use AgentRuntimeState as S;
    if !matches!(target.state, S::Limited | S::SignedOut) {
        return (None, "already running".to_string());
    }
    let shown = if target.state == S::Limited { "limited" } else { "signed_out" };
    let Some(block_id) = target.block_id.clone() else { return (None, format!("already running, shown {shown}, with no pane of its own to clear")) };
    if !actor.person && !crate::server::account_episodes::clear_stale::may_clear(state, &actor.uid, &target.agent_id) {
        return (None, format!("already running, shown {shown}: only its lead or the super seat clears that with a start"));
    }
    let blocking = state.clone();
    let cleared = tokio::task::spawn_blocking(move || crate::server::account_episodes::clear_stale::clear(&blocking, &block_id)).await.ok().flatten();
    match cleared {
        Some(c) => {
            audit(state, actor, "clear_stale_state", &target.name, target.block_id.as_deref().unwrap_or(""), true, None, &format!("cleared a stale {} state", c.word()));
            (Some(c.word()), format!("cleared a stale {} state: held messages are replayed and its next turn finds out whether the cause is still there (if it is, the state comes back)", c.word()))
        }
        None => (None, format!("already running, shown {shown}: it holds no failure of its own to clear (a pane waiting for a sign-in clears when the sign-in completes)")),
    }
}

async fn start(state: &AppState, actor: &Actor, req: &LifecycleRequest) -> Result<Value, Refusal> {
    let blocking = state.clone();
    let named = req.agent.clone();
    let target = tokio::task::spawn_blocking(move || target_of(&blocking, &named))
        .await
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents start: {e}")))??;
    // Asked to start: what waits after a failed try is tried again.
    crate::backend::reactive::start_wait::end_for_agent(&target.agent_id);
    // Running already is not a start: it costs nothing, so it does not use the sender's minute.
    if is_running(&target) {
        let (cleared, note) = clear_stale_state(state, actor, &target).await;
        return Ok(json!({
            "agent": target.name, "agent_id": target.agent_id, "started": false, "cleared": cleared,
            "note": note, "runtime": { "state": target.state, "desired": target.desired, "block_id": target.block_id },
        }));
    }
    crate::server::start_rate::allow(state, &actor.uid).map_err(|e| refuse(StatusCode::TOO_MANY_REQUESTS, e))?;
    let block_id = crate::server::app_api::agent_attach::start_agent(state, &target.agent_id)
        .await
        .map_err(|e| refuse(StatusCode::CONFLICT, format!("Agents start {}: {e}", target.name)))?;
    Ok(json!({
        "agent": target.name, "agent_id": target.agent_id, "started": true, "block_id": block_id,
        "note": "running with no pane; Agents open shows it, Agents stop ends it",
        "runtime": row_json(state, &target.agent_id),
    }))
}

/// Whether `caller` stopping `target` waits for the person's override window: always, except for
/// itself and for a worker it opened (`agent_spawn::worker_of`).
pub(crate) fn needs_window(mstore: &crate::backend::storage::store::Store, caller: &str, target: &str) -> bool {
    target != caller && crate::server::app_api::agent_spawn::worker_of(mstore, target).as_deref() != Some(caller)
}

pub(super) async fn stop(state: &AppState, actor: &Actor, req: &LifecycleRequest) -> Result<Value, Refusal> {
    let blocking = state.clone();
    let named = req.agent.clone();
    let target = tokio::task::spawn_blocking(move || target_of(&blocking, &named))
        .await
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents stop: {e}")))??;
    if !actor.person && target.agent_id == actor.uid {
        return Err(refuse(
            StatusCode::CONFLICT,
            "SELF_STOP: that is you. Stop with action \"self\" ends your own agent, with the person's window to keep you",
        ));
    }
    let Some(block_id) = target.block_id.clone() else {
        return Ok(json!({ "agent": target.name, "agent_id": target.agent_id, "stopped": false, "note": "already stopped: it has no process" }));
    };
    // No controller is no process to end (a signed-out agent's launch was refused, a stopped one's registration lingers): the
    // stop is the wanted state alone, and answers at once rather than waiting out a window for a teardown that finds nothing.
    if !may_have_process(&target) || crate::backend::blockcontroller::get_controller(&block_id).is_none() {
        crate::server::app_api::agent_attach::set_desired(state, &block_id, crate::server::app_api::agent_attach::DESIRED_STOPPED);
        return Ok(json!({ "agent": target.name, "agent_id": target.agent_id, "stopped": false, "block_id": block_id, "note": "already stopped" }));
    }
    // Another agent's stop waits for its user's override window; the agent's own worker is the
    // leader's to end.
    if !actor.person && needs_window(&state.mstore, &actor.uid, &target.agent_id) {
        let (now, pending) =
            crate::server::app_api::fleet::fleet_stop_keep_pane_with_override(state, &actor.slug, vec![block_id.clone()], None, None).await;
        if let Some(v) = pending.into_iter().next() {
            return Ok(json!({
                "agent": target.name, "agent_id": target.agent_id, "stopped": false, "block_id": block_id, "pending": v,
                "note": format!("its user has {} seconds to keep it running; it stops after that unless they do", crate::sagas::pending_shutdown::OVERRIDE_WINDOW.as_secs()),
                "runtime": row_json(state, &target.agent_id),
            }));
        }
        if let Some(failed) = now.failed.first() {
            return Err(refuse(StatusCode::CONFLICT, format!("Agents stop {}: {}", target.name, failed.error)));
        }
    } else {
        // `person` is also true for AgentMux acting by its own rule, which is nobody's Stop.
        if actor.is_the_person() {
            crate::server::job_actions::person_stopped(state, &block_id);
        } else if !actor.person {
            crate::backend::user_stop::note_agent_stop(&block_id, &actor.slug);
        }
        crate::sagas::agent_teardown::stop(state, &block_id, true, None)
            .await
            .map_err(|e| refuse(StatusCode::CONFLICT, format!("Agents stop {}: {e}", target.name)))?;
    }
    Ok(json!({
        "agent": target.name, "agent_id": target.agent_id, "stopped": true, "block_id": block_id,
        "note": "stopped by an agent and wanted stopped: a restart does not resume it; Agents start or a message starts it again",
        "runtime": row_json(state, &target.agent_id),
    }))
}

async fn detach(state: &AppState, req: &LifecycleRequest) -> Result<Value, Refusal> {
    let blocking = state.clone();
    let named = req.agent.clone();
    let (target, found) = tokio::task::spawn_blocking(move || {
        let target = target_of(&blocking, &named)?;
        let found = crate::server::app_api::agent_block::find_agent_block_by_uid(&blocking.mstore, &target.agent_id)
            .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, e))?;
        Ok::<_, Refusal>((target, found))
    })
    .await
    .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents detach: {e}")))??;
    let Some(found) = found else {
        return Err(refuse(StatusCode::NOT_FOUND, format!("{} has no pane or parked block to detach: Agents start runs it with none", target.name)));
    };
    let block_id = found.block.oid.clone();
    if found.tab_id.is_none() {
        return Ok(json!({ "agent": target.name, "agent_id": target.agent_id, "detached": false, "block_id": block_id, "note": "already detached: no pane shows it" }));
    }
    // Detach parks or it does nothing: a block that cannot be parked is left running, never closed.
    if !crate::sagas::park_agents::is_parkable(state, &block_id) {
        return Err(refuse(
            StatusCode::CONFLICT,
            format!("Agents detach {}: its block is not an agent pane that can be parked; it is left as it is", target.name),
        ));
    }
    // This agent's block alone: a pane that stacks other tabs keeps them.
    let opts = crate::sagas::close_pane::CloseOpts { frontend_waits: true, park_agents: true };
    crate::sagas::close_pane::run_with(state, vec![block_id.clone()], opts)
        .await
        .map_err(|e| refuse(StatusCode::CONFLICT, format!("Agents detach {}: {e}", target.name)))?;
    // Parked means the agent's block exists, in no tab. Anything else is not a detach, whatever the saga said.
    let parked = crate::server::app_api::agent_block::find_agent_block_by_uid(&state.mstore, &target.agent_id)
        .ok()
        .flatten()
        .is_some_and(|b| b.tab_id.is_none());
    if !parked {
        return Err(refuse(StatusCode::CONFLICT, format!("Agents detach {}: its block is not parked", target.name)));
    }
    Ok(json!({
        "agent": target.name, "agent_id": target.agent_id, "detached": true, "block_id": block_id,
        "note": "the pane is gone and the agent keeps running; Agents open shows it again",
        "runtime": row_json(state, &target.agent_id),
    }))
}

/// `delete`: the agent definition goes, with its panes (visible or parked) and container storage. Only for the agent
/// that made it, and only once it is stopped: a running agent is stopped first (`Agents stop`), which for another
/// agent's agent is the person's call.
async fn delete(state: &AppState, actor: &Actor, req: &LifecycleRequest) -> Result<Value, Refusal> {
    let blocking = state.clone();
    let named = req.agent.clone();
    let target = tokio::task::spawn_blocking(move || target_of(&blocking, &named))
        .await
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents delete: {e}")))??;
    if target.agent_id == actor.uid {
        return Err(refuse(StatusCode::CONFLICT, "SELF_DELETE: that is you; an agent cannot delete itself"));
    }
    if crate::server::app_api::agent_spawn::creator_of(&state.mstore, &target.agent_id).as_deref() != Some(actor.uid.as_str()) {
        return Err(refuse(
            StatusCode::FORBIDDEN,
            format!("NOT_YOURS: {} was not made by you (Agents create, or a worker you spawned); only its maker, or the operator in My Agents, can delete it", target.name),
        ));
    }
    if may_have_process(&target) {
        return Err(refuse(StatusCode::CONFLICT, format!("RUNNING: {} is not stopped; Agents stop it first, then delete it", target.name)));
    }
    // Read before the definition goes: the folder is named by it.
    let kept = state.mstore.agent_def_get(&target.agent_id).ok().flatten().as_ref().and_then(kept_workspace);
    crate::server::agent_handlers::delete_agent_definition(state, &target.agent_id, "Agents delete")
        .await
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(delete_answer(&target.name, &target.agent_id, kept))
}

/// The folder an agent worked in, when it is on this machine. A delete leaves it: it may hold work that
/// was never pushed, and deleting an agent is not a reason to lose it. With whether it is the default one of
/// its name: a new agent of that name that agents open gets it again, clone and all, unless its owner removes
/// it first.
fn kept_workspace(def: &crate::backend::storage::AgentDefinition) -> Option<(std::path::PathBuf, bool)> {
    // Where the agent was launched, by the launch path's own rule (a blank folder is named from the agent's name).
    let folder = crate::backend::base::expand_home_dir_safe(super::agent_open_steps::agent_work_dir(def).trim());
    let of_the_name = crate::backend::base::expand_home_dir_safe(&crate::backend::storage::agents::default_agent_working_dir(&def.name));
    let shared = folder == of_the_name;
    folder.is_dir().then_some((folder, shared))
}

/// `Agents delete`'s answer: what went, and that the workspace folder did not (with where it is).
fn delete_answer(name: &str, agent_id: &str, kept: Option<(std::path::PathBuf, bool)>) -> Value {
    const GONE: &str = "the agent's definition, its parked block and its container storage are gone; this cannot be undone";
    match kept {
        Some((folder, shared)) => {
            let again = if shared { " A new agent given the same name uses it again, clone included." } else { "" };
            let folder = folder.to_string_lossy().replace('\\', "/");
            json!({
                "agent": name, "agent_id": agent_id, "deleted": true,
                "workspace_kept": true, "workspace": folder,
                "note": format!("{GONE}. Its workspace folder {folder} is kept, because it may hold work that was never pushed; remove it yourself when it does not.{again}"),
            })
        }
        None => json!({ "agent": name, "agent_id": agent_id, "deleted": true, "workspace_kept": false, "note": GONE }),
    }
}

async fn run(state: &AppState, caller: Option<&Caller>, action: &str, req: LifecycleRequest) -> Result<Value, Refusal> {
    let actor = actor_of(state, caller, action)?;
    run_as(state, actor, action, req).await
}

/// `start` or `stop` of `agent` for an agent on another machine (`remote_ops::agent_ops`): the same
/// code a local call runs, with `who` (`slug@machine`) as the actor. Such a caller owns no worker here,
/// so a stop of another agent always waits for the person's override window.
pub(crate) async fn run_remote(state: &AppState, who: &str, action: &str, agent: &str) -> Result<Value, (StatusCode, String)> {
    let actor = Actor { uid: format!("remote:{who}"), slug: who.to_string(), person: false };
    run_as(state, actor, action, LifecycleRequest { agent: agent.to_string() }).await.map_err(|r| (r.status, r.message))
}

async fn run_as(state: &AppState, actor: Actor, action: &str, req: LifecycleRequest) -> Result<Value, Refusal> {
    let outcome = match action {
        "start" => start(state, &actor, &req).await,
        "stop" => stop(state, &actor, &req).await,
        "delete" => delete(state, &actor, &req).await,
        _ => detach(state, &req).await,
    };
    let audit_action = format!("agent.{action}");
    match outcome {
        Ok(mut body) => {
            let block_id = body["block_id"].as_str().unwrap_or_default().to_string();
            let target = body["agent_id"].as_str().unwrap_or_default().to_string();
            let note = body["note"].as_str().unwrap_or_default().to_string();
            body["audit_id"] = json!(audit(state, &actor, &audit_action, &target, &block_id, true, None, &note));
            Ok(body)
        }
        Err(refusal) => {
            audit(state, &actor, &audit_action, req.agent.trim(), "", false, Some(&refusal.message), "refused");
            Err(refusal)
        }
    }
}

async fn answer(state: AppState, caller: Option<Extension<Caller>>, action: &str, req: LifecycleRequest) -> Response {
    let caller = caller.map(|Extension(c)| c);
    match run(&state, caller.as_ref(), action, req).await {
        Ok(body) => Json(body).into_response(),
        Err(r) => (r.status, Json(json!({ "error": r.message }))).into_response(),
    }
}

pub(crate) async fn handle_agent_start(State(state): State<AppState>, caller: Option<Extension<Caller>>, Json(req): Json<LifecycleRequest>) -> Response {
    answer(state, caller, "start", req).await
}

pub(crate) async fn handle_agent_stop(State(state): State<AppState>, caller: Option<Extension<Caller>>, Json(req): Json<LifecycleRequest>) -> Response {
    answer(state, caller, "stop", req).await
}

pub(crate) async fn handle_agent_detach(State(state): State<AppState>, caller: Option<Extension<Caller>>, Json(req): Json<LifecycleRequest>) -> Response {
    answer(state, caller, "detach", req).await
}

pub(crate) async fn handle_agent_delete(State(state): State<AppState>, caller: Option<Extension<Caller>>, Json(req): Json<LifecycleRequest>) -> Response {
    answer(state, caller, "delete", req).await
}

#[cfg(test)]
#[path = "tests/agent_lifecycle_tests.rs"]
mod tests;
