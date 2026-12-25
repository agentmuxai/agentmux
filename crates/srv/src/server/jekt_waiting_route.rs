// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Message verify`, `confirm`, `dismiss` and `raise`: the receiving agent's lead answers a message that waits on the person
//! (`SPEC_SENSITIVE_CONFIRM_TO_LEADER_2026_12_20.md`). Four routes, one handler: the path says what is asked, the body names the message
//! (`{"msgid": "..."}`), and the token names the lead. `verify` with no id lists what holds a mark on the caller and the agents it
//! leads. The rule is `backend::leader_waiting`; nothing here decides. An id that waits on another computer, as that computer
//! told this one, is answered there (`server::lead_remote`).
//!
//! Only an agent's own token is accepted: the person decides in the window (the card), and the instance key never stands in for a lead.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use super::caller::Caller;
use super::AppState;
use crate::backend::lead_remote;
use crate::backend::leader_waiting::{self, Act, Live, NOT_FOUND};

/// `POST /agentmux/reactive/waiting/verify`
pub(crate) async fn handle_verify(state: State<AppState>, caller: Option<axum::Extension<Caller>>, body: Json<Value>) -> Response {
    answer(state, caller, body, Act::Verify).await
}

/// `POST /agentmux/reactive/waiting/confirm`
pub(crate) async fn handle_confirm(state: State<AppState>, caller: Option<axum::Extension<Caller>>, body: Json<Value>) -> Response {
    answer(state, caller, body, Act::Confirm).await
}

/// `POST /agentmux/reactive/waiting/dismiss`
pub(crate) async fn handle_dismiss(state: State<AppState>, caller: Option<axum::Extension<Caller>>, body: Json<Value>) -> Response {
    answer(state, caller, body, Act::Dismiss).await
}

/// `POST /agentmux/reactive/waiting/raise`
pub(crate) async fn handle_raise(state: State<AppState>, caller: Option<axum::Extension<Caller>>, body: Json<Value>) -> Response {
    answer(state, caller, body, Act::Raise).await
}

async fn answer(State(state): State<AppState>, caller: Option<axum::Extension<Caller>>, Json(body): Json<Value>, act: Act) -> Response {
    let Some(uid) = caller.as_deref().and_then(Caller::uid).map(str::to_string) else {
        return refuse(StatusCode::FORBIDDEN, "Message verify, confirm, dismiss and raise act for a lead: the request must carry that agent's token");
    };
    let msgid = body.get("msgid").and_then(Value::as_str).unwrap_or("").to_string();
    let mstore = state.mstore.clone();
    let now = agentmux_common::time::now_secs() as i64;
    let (who, id) = (uid.clone(), msgid.trim().to_string());
    let done = tokio::task::spawn_blocking(move || leader_waiting::act(&mstore, &Live(&mstore), &uid, act, &msgid, now)).await;
    // A message here is answered here; only an id that is none of this caller's here is looked for on another computer.
    let done = match done {
        Ok(Err(why)) if why == NOT_FOUND => match lead_remote::find(&who, &id) {
            Some(kept) => Ok(super::lead_remote::ask(&state, &kept, act).await),
            None => Ok(Err(why)),
        },
        other => other,
    };
    match done {
        Ok(Ok(text)) => Json(json!({ "ok": true, "text": text })).into_response(),
        Ok(Err(why)) => refuse(StatusCode::CONFLICT, &why),
        Err(e) => refuse(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

fn refuse(status: StatusCode, why: &str) -> Response {
    (status, Json(json!({ "ok": false, "error": why }))).into_response()
}
