// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The turn gate on the routes an agent's tools call (docs/specs/SPEC_SENSITIVE_JEKT_TURN_GATE_2026_11_26.md): a call of a marked agent
//! to a gated route is refused (`enforce`) or counted (`shadow`, the default). The agent is the one its token names, so the gate sits
//! where the agent cannot change it, never in the MCP server.
//!
//! Layered inside `caller_middleware`, which names the caller. A request that names no agent is not decided here.

use axum::body::Body;
use axum::extract::State;
use axum::http::{Request, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use super::caller::Caller;
use super::AppState;
use crate::backend::reactive::types::InjectionRequest;
use crate::backend::turn_gate::{self, GateMode, Row, Verdict};
use crate::backend::{turn_gate_panel, turn_gate_send};

/// How much of a gated call's body is read to show it to the person: a call with more is refused as too large to be shown.
const MAX_BODY: usize = 1024 * 1024;
/// How much of a body is read to tell what a route's call is, when the body says (the routes take small JSON; a larger one is refused as it was before).
const MAX_CLASSIFY_BODY: usize = 64 * 1024 * 1024;

/// The mode the setting `turn_gate` says.
pub(super) fn mode(state: &AppState) -> GateMode {
    let mode = GateMode::from_setting(state.config_watcher.get_full_config().settings.extra.get(turn_gate::SETTING));
    turn_gate::note_mode(mode);
    mode
}

/// Whether no agent is registered in the block and the store has no such block. A store that can't be read says nothing is gone.
fn block_is_gone(state: &AppState, block_id: &str) -> bool {
    state.reactive_handler.get_agent_by_block(block_id).is_none() && matches!(state.mstore.get::<crate::backend::obj::Block>(block_id), Ok(None))
}

/// Start the gate: the marks kept across a restart, and who is marked announced to the windows while the setting is `shadow` or `enforce`
/// (the panel itself is drawn only under `enforce`).
pub(crate) fn start(state: &AppState) {
    turn_gate::open(crate::backend::base::get_mux_data_dir().join("turn_gate_marks.json"));
    // The messages that wait on the person go to the receiving agent's lead first, and to the person when it does not answer.
    crate::backend::leader_waiting::install(state.mstore.clone());
    crate::backend::leader_waiting::attach_desk(Box::new(super::lead_desk::Desk(state.clone())));
    static TIMER: std::sync::Once = std::sync::Once::new();
    match tokio::runtime::Handle::try_current() {
        Ok(runtime) => TIMER.call_once(|| {
            let store = state.mstore.clone();
            let swept = state.clone();
            runtime.spawn(async move {
                loop {
                    tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                    let gate = swept.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        turn_gate::expire_marks(mode(&gate), agentmux_common::time::now_ms_u64(), |block| block_is_gone(&gate, block))
                    })
                    .await;
                    let store = store.clone();
                    let _ = tokio::task::spawn_blocking(move || crate::backend::leader_waiting::tick(&store)).await;
                }
            });
        }),
        Err(_) => tracing::warn!("leader confirm: no runtime to run the 30-minute timer on: a waiting message would not go to the person"),
    }
    crate::backend::jekt_wait_panel::attach(state.broker.clone());
    let state = state.clone();
    turn_gate_panel::attach(state.broker.clone(), move || mode(&state) != GateMode::Off);
}

pub(super) async fn gate(State(state): State<AppState>, req: Request<Body>, next: Next) -> Response {
    run(mode(&state), &state, req, next).await
}

/// A gated call too large to put on the panel: it cannot be shown to the person, so it cannot be allowed here.
fn too_large_to_show() -> Response {
    let said = "needs_person: this call is too large to be shown to the person, so it cannot be allowed one call at a time; the person can ask to do it themselves";
    (StatusCode::FORBIDDEN, axum::Json(serde_json::json!({ "error": said, "needs_person": true }))).into_response()
}

fn needs_person() -> Response {
    (StatusCode::FORBIDDEN, axum::Json(serde_json::json!({ "error": turn_gate::NEEDS_PERSON, "needs_person": true }))).into_response()
}

/// [`gate`] in `mode`.
async fn run(mode: GateMode, state: &AppState, req: Request<Body>, next: Next) -> Response {
    let Some(Caller::Agent { uid }) = req.extensions().get::<Caller>().cloned() else {
        return next.run(req).await;
    };
    // A route on no row is free: decided before anything is looked up.
    if mode == GateMode::Off || classify_is_free(req.method().as_str(), req.uri().path()) {
        return next.run(req).await;
    }
    // An agent that no message marked is never refused.
    let Some(block_id) = super::availability_view::block_of_uid(state.reactive_handler, &uid).filter(|b| turn_gate::mark_of(b).is_some()) else {
        return next.run(req).await;
    };
    let enforcing = mode == GateMode::Enforce;
    // The body is read when the person is to be asked about the call, or when the route's calls are told apart by it.
    if !enforcing && !turn_gate::needs_body(req.method().as_str(), req.uri().path()) {
        if let Verdict::Refuse { row, mark, enforced } = turn_gate::check(mode, &block_id, req.method().as_str(), req.uri().path(), &[]) {
            turn_gate::note_refusal(row, &mark, enforced);
        }
        return next.run(req).await;
    }
    // A call gated by its route is shown to the person with a body of any size up to the cap; a route told by its body is read whole.
    let by_route = turn_gate::classify(req.method().as_str(), req.uri().path()) != Row::Free;
    let (parts, body) = req.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, if by_route { MAX_BODY } else { MAX_CLASSIFY_BODY }).await else {
        return if by_route { too_large_to_show() } else { StatusCode::PAYLOAD_TOO_LARGE.into_response() };
    };
    let (method, path) = (parts.method.as_str().to_string(), parts.uri.path().to_string());
    let Verdict::Refuse { row, mark, enforced } = turn_gate::check(mode, &block_id, &method, &path, &bytes) else {
        return next.run(Request::from_parts(parts, Body::from(bytes))).await;
    };
    turn_gate::note_refusal(row, &mark, enforced);
    if !enforced {
        return next.run(Request::from_parts(parts, Body::from(bytes))).await;
    }
    // The person may have allowed this very call: the same method, route and body, once.
    let digest = turn_gate_panel::call_digest(&method, &path, &bytes);
    if turn_gate_panel::take_grant(&block_id, &digest, agentmux_common::time::now_ms_u64()) {
        return next.run(Request::from_parts(parts, Body::from(bytes))).await;
    }
    turn_gate_panel::refused(&block_id, row, &turn_gate_panel::summarize(&path, &bytes), &digest);
    needs_person()
}

/// What an agent's harness hook asks: may this agent make this call of its own tool now.
#[derive(serde::Deserialize)]
pub(crate) struct CheckRequest {
    tool: String,
    /// The hook's identifier of the call's input, so an allow binds to that call and no other.
    #[serde(default)]
    digest: String,
    /// The call in words for the person, which the hook wrote from the call's input.
    #[serde(default)]
    summary: String,
}

/// `POST /api/v1/agent/turn-gate/check`: the PreToolUse hook of an agent's own tools (a shell, a write, a fetch) asks the gate the question
/// the routes answer for the MuxAPI calls. The answer always says whether the gate is on `enforce`, so a hook that later gets no answer knows
/// whether to refuse.
pub(crate) async fn handle_check(State(state): State<AppState>, caller: Option<axum::Extension<Caller>>, axum::Json(req): axum::Json<CheckRequest>) -> Response {
    let mode = mode(&state);
    let enforcing = mode == GateMode::Enforce;
    let block_id = caller.as_deref().and_then(Caller::uid).and_then(|uid| super::availability_view::block_of_uid(state.reactive_handler, uid));
    let digest: String = req.digest.chars().take(128).collect();
    let (refused, reason) = match block_id {
        Some(block_id) => (
            turn_gate::check_harness(mode, &block_id, &req.tool, &digest, &turn_gate_panel::clean_words(&req.summary), agentmux_common::time::now_ms_u64()),
            turn_gate::NEEDS_PERSON,
        ),
        None => (turn_gate::unplaced_harness(mode, &req.tool), turn_gate::UNPLACED),
    };
    let body = if refused {
        serde_json::json!({ "verdict": "refuse", "enforcing": enforcing, "reason": reason })
    } else {
        serde_json::json!({ "verdict": "allow", "enforcing": enforcing })
    };
    axum::Json(body).into_response()
}

/// Whether `target` is one of the sender's leads (primary or further), or a lead of one of those, up the seats. Where a
/// pane answers to the name, the agent asked about is that pane's, by its UID and id.
fn is_lead_of(state: &AppState, sender_uid: &str, target: &str) -> bool {
    let defined = |name: &str| super::reactive::defined_here(&state.mstore, name);
    let (name, target_uid) = match super::jekt_hold::pane_uid(state, target) {
        Some(pane) => (defined(&pane).map_or_else(|| pane.clone(), |(_, slug)| slug), Some(pane)),
        None => (target.to_string(), defined(target).map(|(uid, _)| uid)),
    };
    turn_gate_send::leads_include(sender_uid, &name, target_uid.as_deref(), |id| crate::backend::agent_seat::effective_seat_by_id(&state.mstore, id).map(|seat| crate::backend::agent_seat::all_leads(&seat).map(str::to_string).collect()).unwrap_or_default())
}

/// A message of a marked agent that the gate holds (`enforce`) or counts (`shadow`), asked where the signed send is accepted, the one place
/// that knows the sender's token: the answer to give instead of sending it, or none when it goes. A message to its lead, to the front door
/// or to an agent that has messaged it goes; so does anything the person allowed once.
pub(super) fn hold_send(state: &AppState, caller_uid: &str, req: &InjectionRequest) -> Option<serde_json::Value> {
    hold_send_in(mode(state), state, caller_uid, req)
}

/// [`hold_send`] in `mode`.
fn hold_send_in(mode: GateMode, state: &AppState, caller_uid: &str, req: &InjectionRequest) -> Option<serde_json::Value> {
    if mode == GateMode::Off || caller_uid.is_empty() || req.forward_hops > 0 {
        return None;
    }
    let block_id = super::availability_view::block_of_uid(state.reactive_handler, caller_uid)?;
    let mark = turn_gate::mark_of(&block_id)?;
    let files: Vec<&str> = req.files.iter().flatten().map(|f| f.name.as_str()).collect();
    let facts = turn_gate_send::Facts { target: &req.target_agent, files: !files.is_empty(), carries_work: turn_gate_send::carries_work(req), is_lead: is_lead_of(state, caller_uid, &req.target_agent) };
    let now = agentmux_common::time::now_ms_u64();
    let row = turn_gate_send::row_of(&block_id, &facts, now)?;
    turn_gate::note_refusal(row, &mark, mode == GateMode::Enforce);
    if mode != GateMode::Enforce {
        return None;
    }
    // What the person allows is this send: the same words to the same agent with the same files.
    let call = serde_json::json!({ "target": req.target_agent, "message": req.message, "files": files });
    let digest = turn_gate_panel::call_digest("POST", turn_gate_send::SEND_ROUTE, call.to_string().as_bytes());
    if turn_gate_panel::take_grant(&block_id, &digest, now) {
        return None;
    }
    let shown = format!("send to {} with {} file(s)", req.target_agent, files.len());
    turn_gate_panel::refused(&block_id, row, &turn_gate_panel::clean_words(&shown), &digest);
    Some(serde_json::json!({ "success": false, "refused": true, "needs_person": true, "error": turn_gate::NEEDS_PERSON, "request_id": req.request_id.clone().unwrap_or_default() }))
}

/// Whether no row can fit a call of this route, whatever its body says.
fn classify_is_free(method: &str, path: &str) -> bool {
    turn_gate::classify(method, path) == Row::Free && !turn_gate::needs_body(method, path)
}

#[cfg(test)]
#[path = "tests/turn_gate_layer_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/turn_gate_send_hold_tests.rs"]
mod send_tests;
