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
use crate::backend::turn_gate::{self, GateMode, Row, Verdict};
use crate::backend::turn_gate_panel;

/// How much of a refused call's body is read to tell it from another: a larger one is refused without a line on the panel.
const MAX_BODY: usize = 1024 * 1024;

/// The mode the setting `turn_gate` says.
pub(super) fn mode(state: &AppState) -> GateMode {
    GateMode::from_setting(state.config_watcher.get_full_config().settings.extra.get(turn_gate::SETTING))
}

/// Start the gate: the marks kept across a restart, and the panel announced to the windows while the setting is `enforce`.
pub(crate) fn start(state: &AppState) {
    turn_gate::open(crate::backend::base::get_mux_data_dir().join("turn_gate_marks.json"));
    let state = state.clone();
    turn_gate_panel::attach(state.broker.clone(), move || mode(&state) == GateMode::Enforce);
}

pub(super) async fn gate(State(state): State<AppState>, req: Request<Body>, next: Next) -> Response {
    run(mode(&state), &state, req, next).await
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
    let (parts, body) = req.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, MAX_BODY).await else {
        return if enforcing { needs_person() } else { StatusCode::PAYLOAD_TOO_LARGE.into_response() };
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

/// Whether no row can fit a call of this route, whatever its body says.
fn classify_is_free(method: &str, path: &str) -> bool {
    turn_gate::classify(method, path) == Row::Free && !turn_gate::needs_body(method, path)
}

#[cfg(test)]
#[path = "tests/turn_gate_layer_tests.rs"]
mod tests;
