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

/// The mode the setting `turn_gate` says.
fn mode(state: &AppState) -> GateMode {
    GateMode::from_setting(state.config_watcher.get_full_config().settings.extra.get(turn_gate::SETTING))
}

pub(super) async fn gate(State(state): State<AppState>, req: Request<Body>, next: Next) -> Response {
    run(mode(&state), &state, req, next).await
}

/// [`gate`] in `mode`.
async fn run(mode: GateMode, state: &AppState, req: Request<Body>, next: Next) -> Response {
    let Some(Caller::Agent { uid }) = req.extensions().get::<Caller>().cloned() else {
        return next.run(req).await;
    };
    // A route on no row is free: decided before anything is looked up.
    if classify_is_free(req.method().as_str(), req.uri().path()) {
        return next.run(req).await;
    }
    let Some(block_id) = super::availability_view::block_of_uid(state.reactive_handler, &uid) else {
        return next.run(req).await;
    };
    if let Verdict::Refuse { row, mark, enforced } = turn_gate::check(mode, &block_id, req.method().as_str(), req.uri().path()) {
        turn_gate::note_refusal(row, &mark, enforced);
        if enforced {
            return (StatusCode::FORBIDDEN, axum::Json(serde_json::json!({ "error": turn_gate::NEEDS_PERSON, "needs_person": true }))).into_response();
        }
    }
    next.run(req).await
}

fn classify_is_free(method: &str, path: &str) -> bool {
    turn_gate::classify(method, path) == Row::Free
}

#[cfg(test)]
#[path = "tests/turn_gate_layer_tests.rs"]
mod tests;
