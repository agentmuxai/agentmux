// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The route of the `Notify` tool: an agent sends a note to the person's phone.
//!
//!   POST /agentmux/notify  { action: "send", title, body?, priority?, thread? }
//!
//! Only an agent can send: the request must carry the token this srv minted for it. The note is attributed to that
//! token's agent, as `<agent>@<this computer>`; nothing in the body can name the sender, and a body that tries to
//! (an `agent_id`, a `from`) is not read for it. The words are sealed to each of the person's phones here
//! (`muxbus::push_notify`), so what leaves this computer is ciphertext.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use super::caller::Caller;
use super::AppState;
use crate::muxbus::push_notify::{send_note, NotifyRequest};

fn text(body: &Value, key: &str) -> String {
    body.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

/// What the call asks, checked, or the sentence to refuse it with.
fn request_of(body: &Value) -> Result<NotifyRequest, String> {
    let action = text(body, "action");
    if !action.is_empty() && action.trim() != "send" {
        return Err(format!("Notify: unknown action {:?}; use send", action.trim()));
    }
    let thread = body.get("thread").and_then(Value::as_str);
    NotifyRequest::from_args(&text(body, "title"), &text(body, "body"), &text(body, "priority"), thread)
}

pub(crate) async fn handle_notify(State(state): State<AppState>, caller: Option<axum::Extension<Caller>>, Json(body): Json<Value>) -> Response {
    let Some(uid) = caller.as_deref().and_then(Caller::uid).map(str::to_string) else {
        return (StatusCode::FORBIDDEN, Json(json!({ "error": "FORBIDDEN: only an agent can send a notification, so the request must carry that agent's token" }))).into_response();
    };
    let mstore = state.mstore.clone();
    let row = tokio::task::spawn_blocking(move || mstore.agent_names_by_id(&uid)).await.ok().and_then(Result::ok).flatten();
    let Some(row) = row else {
        return (StatusCode::FORBIDDEN, Json(json!({ "error": "FORBIDDEN: the token's agent is not known here" }))).into_response();
    };
    let req = match request_of(&body) {
        Ok(r) => r,
        Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    };
    Json(send_note(&row.slug, &req).await).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::tests::{test_state, token_for};
    use axum::body::to_bytes;

    async fn call(state: &AppState, caller: Option<Caller>, body: Value) -> (StatusCode, Value) {
        let resp = handle_notify(State(state.clone()), caller.map(axum::Extension), Json(body)).await;
        let status = resp.status();
        let bytes = to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    #[tokio::test]
    async fn a_request_with_no_agent_token_is_refused() {
        let state = test_state();
        let (status, body) = call(&state, None, json!({ "action": "send", "title": "hi" })).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(body["error"].as_str().unwrap().contains("agent's token"));
        let (status, _) = call(&state, Some(Caller::Unattributed), json!({ "title": "hi" })).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn a_token_that_names_no_known_agent_is_refused() {
        let state = test_state();
        let (status, _) = call(&state, Some(Caller::Agent { uid: "uid-nobody".into() }), json!({ "title": "hi" })).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn an_agent_with_a_token_gets_an_answer_and_a_bad_call_a_400() {
        let state = test_state();
        let _ = token_for(&state, "notifier");
        let me = Some(Caller::Agent { uid: "uid-notifier".into() });
        // No sign-in in a test: the agent is told so, as an answer and not an error.
        let (status, body) = call(&state, me.clone(), json!({ "action": "send", "title": "PR ready", "body": "go", "priority": "urgent" })).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!((body["ok"].as_bool(), body["delivered_to"].as_u64(), body["held"].as_str()), (Some(false), Some(0), Some("signed_out")));
        let (status, body) = call(&state, me.clone(), json!({ "action": "send", "title": "" })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body["error"].as_str().unwrap().contains("title is required"));
        let (status, body) = call(&state, me.clone(), json!({ "action": "ask", "title": "x" })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body["error"].as_str().unwrap().contains("unknown action"));
        let (status, body) = call(&state, me, json!({ "title": "token", "body": "ghp_abcdefghijklmnopqrstuvwxyz0123456789" })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body["error"].as_str().unwrap().contains("looks like a secret"));
    }

    #[test]
    fn the_body_cannot_name_the_sender() {
        // `agent_id` and `from` are not fields of a request: only the title, body, priority and thread are read.
        let req = request_of(&json!({ "title": "t", "agent_id": "someone-else", "from": "operator@desk" })).unwrap();
        assert_eq!(req.title, "t");
    }
}
