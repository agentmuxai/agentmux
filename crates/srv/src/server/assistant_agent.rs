// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The routes of the `Assistants` tool (docs/specs/SPEC_CONNECT_AN_ASSISTANT_REMOTE_MCP_2026_12_15.md, D7): an agent lists the
//! assistants the person has connected and pauses, resumes or ends one, narrows what one may do, and asks for it to be given
//! more.
//!
//!   POST /api/v1/assistants/{list,pause,resume,revoke,scopes,ask_scopes,leader,answer_here}  { agent_id, id?, scopes?, leader? }
//!
//! The agent's token decides who acts and the record names it. What makes a connection do less, an agent may do; what gives it
//! more is the person's consent, as on the page they connected it from, so `scopes` refuses a wider set (with what to do
//! instead) and `ask_scopes` only puts a request on the connection's row for the person to allow or dismiss. The rule is in
//! `assistant::manage`, one place for the window and for this route.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use super::assistant::{act, ask_scopes, list, set_leader, set_scopes, Who};
use super::caller::Caller;
use super::zoom::refuse;
use super::AppState;

const ACTIONS: &[&str] = &["list", "pause", "resume", "revoke", "scopes", "ask_scopes", "leader", "answer_here"];

/// The connection id a call names, trimmed.
fn id_of(body: &Value) -> String {
    body.get("id").and_then(Value::as_str).unwrap_or_default().trim().to_string()
}

/// The scopes a call names: a list of words, or none (a missing or odd list is an empty one, and srv refuses an empty one).
fn scopes_of(body: &Value) -> Vec<String> {
    body.get("scopes").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
}

/// A refusal srv words as `CODE: sentence` as the tool's `{ok:false, error, message}`.
fn refusal(e: &str) -> Response {
    let (code, message) = e.split_once(": ").unwrap_or(("FAILED", e));
    refuse(&code.to_ascii_lowercase(), message, json!({}))
}

pub(crate) async fn handle_assistants(
    State(state): State<AppState>,
    caller: Option<axum::Extension<Caller>>,
    Path(action): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let forbid = |e: &str| (StatusCode::FORBIDDEN, Json(json!({ "error": e }))).into_response();
    let Some(uid) = caller.as_deref().and_then(Caller::uid).map(str::to_string) else {
        return forbid("FORBIDDEN: this acts for an agent, so the request must carry that agent's token");
    };
    if !ACTIONS.contains(&action.as_str()) {
        return refuse("bad_request", format!("Assistants: unknown action {action:?}; use {}", ACTIONS.join(", ")), json!({}));
    }
    let claimed = body.get("agent_id").and_then(Value::as_str).unwrap_or_default().trim().to_string();
    let slug = {
        let mstore = state.mstore.clone();
        tokio::task::spawn_blocking(move || super::actor::proven_slug(&mstore, &uid, &claimed)).await.ok().flatten()
    };
    let Some(slug) = slug else {
        return forbid("FORBIDDEN: the token's agent doesn't answer to that agent_id");
    };
    let who = Who::Agent(format!("agent:{slug}"));
    let id = id_of(&body);
    let done = match action.as_str() {
        "list" => {
            return match list(&state, false).await {
                Ok(l) => Json(json!({ "ok": true, "address": l.mcp_url, "assistants": l.assistants })).into_response(),
                Err(e) => refusal(&e),
            };
        }
        "scopes" => set_scopes(&state, &who, &id, &scopes_of(&body)).await,
        "ask_scopes" => ask_scopes(&state, &who, &id, &scopes_of(&body)).await,
        "leader" => set_leader(&state, &who, &id, body.get("leader").and_then(Value::as_str).unwrap_or_default()).await,
        other => act(&state, &who, &id, other).await,
    };
    match done {
        Ok(d) => Json(json!({ "ok": true, "by": d.by })).into_response(),
        Err(e) => refusal(&e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_id_and_the_scopes_are_read_from_the_body_and_only_as_words() {
        let body = json!({ "id": "  conn_x ", "scopes": ["tasks", 3, "status", null] });
        assert_eq!(id_of(&body), "conn_x");
        assert_eq!(scopes_of(&body), vec!["tasks".to_string(), "status".to_string()]);
        assert!(scopes_of(&json!({ "scopes": "tasks" })).is_empty());
        assert_eq!(id_of(&json!({})), "");
    }

    #[test]
    fn a_refusal_keeps_srv_s_code_and_sentence() {
        let r = refusal("FORBIDDEN: only the person does that");
        assert_eq!(r.status(), StatusCode::OK);
    }
}
