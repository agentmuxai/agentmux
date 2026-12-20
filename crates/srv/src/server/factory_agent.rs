// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The routes of the `Factory` tool (the Factory MuxAPI spec): an agent sets up, changes, retires and undoes a factory, marks
//! and clears the gates of its flow and watches them.
//!
//!   POST /api/v1/factory/{gate_mark,gate_clear,watch,unwatch}  { agent_id, board?, task?, gate?, state?, note?, evidence?, quote_of?, on?, minutes?, wake? }
//!   POST /api/v1/factory/{templates,template,create,change,retire,undo,ledger,export}  { agent_id, id?, template?, plan?, name?, slug?, agents?, staff?, board?, patch?, stages_rev?, change_set? }
//!
//! The agent's token decides who acts; the body's `agent_id` must be a name that agent answers to. Every mark is recorded as that
//! agent, never as the person. What the actions do is in `app_api/factory_gates.rs` (gates) and `app_api/factory_actions.rs` (setup).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use super::caller::Caller;
use super::AppState;

pub(crate) async fn handle_factory(
    State(state): State<AppState>,
    caller: Option<axum::Extension<Caller>>,
    Path(action): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let forbid = |e: &str| (StatusCode::FORBIDDEN, Json(json!({ "error": e }))).into_response();
    let Some(uid) = caller.as_deref().and_then(Caller::uid).map(str::to_string) else {
        return forbid("FORBIDDEN: this acts for an agent, so the request must carry that agent's token");
    };
    let claimed = body.get("agent_id").and_then(Value::as_str).unwrap_or_default().trim().to_string();
    let mstore = state.mstore.clone();
    let proven = {
        let uid = uid.clone();
        tokio::task::spawn_blocking(move || super::actor::proven_slug(&mstore, &uid, &claimed)).await.ok().flatten()
    };
    let Some(slug) = proven else {
        return forbid("FORBIDDEN: the token's agent doesn't answer to that agent_id");
    };
    let answer = match super::app_api::factory_gates::act(&state, (&uid, &slug), &action, &body).await {
        Some(done) => Some(done),
        None => super::app_api::factory_actions::act(&state, (&uid, &slug), &action, &body).await,
    };
    match answer {
        None => (StatusCode::NOT_FOUND, Json(json!({ "error": format!("NOT_FOUND: Factory has no action `{action}`") }))).into_response(),
        Some(Ok(v)) => Json(v).into_response(),
        Some(Err(e)) => {
            let code = match e.split(':').next().unwrap_or("") {
                "INVALID_ARG" => StatusCode::BAD_REQUEST,
                "NOT_FOUND" => StatusCode::NOT_FOUND,
                "FORBIDDEN" => StatusCode::FORBIDDEN,
                _ => StatusCode::CONFLICT,
            };
            (code, Json(json!({ "error": e }))).into_response()
        }
    }
}
