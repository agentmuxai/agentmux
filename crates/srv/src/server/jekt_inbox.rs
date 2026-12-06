// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Message inbox` and `Message peek` — the tmux support spec §7.2 and
//! §7.5, which agents that live in a tmux pane pull through their own tool
//! instead of having a message typed into the pane.
//!
//! The inbox is `db_jekt_held`: every message not written to a ready process
//! already waits there, with the trust verdict it was accepted with. Reading a
//! message consumes it (it is marked read by leaving the inbox), so the replay
//! cannot later deliver one this call handed over; `peek` shows the same rows
//! and consumes nothing. A message whose marker is `ESCALATE=required` is never
//! released here: it is returned as its marker, with srv's fixed line in place
//! of the body, and kept for the person's decision (the card is P4b).
//!
//! `POST /agentmux/reactive/inbox` is the MCP `Message` action's path; the
//! `agentmux jekt inbox` CLI reaches the same core through the per-user local
//! endpoint (`jekt_endpoint`), where the presented token names the agent.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;
use serde_json::{json, Value};

use super::caller::Caller;
use super::AppState;
use crate::backend::reactive::held_request::{held_marker, held_requires_stop, request_from_held};
use crate::backend::storage::jekt_held::HELD_PER_TARGET;

/// One waiting message: the id the sender was told, whether reading it released it, and
/// the exact `[JEKT:...]` block a delivery would have rendered.
#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct InboxMessage {
    pub msgid: String,
    /// `read` (this call consumed it), `unread` (a peek), or `waiting for the person`.
    pub status: &'static str,
    pub marker: String,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct Inbox {
    pub count: usize,
    pub messages: Vec<InboxMessage>,
}

/// `uid`'s waiting messages, oldest first. `peek` reads without marking anything read.
pub(crate) async fn inbox(state: &AppState, uid: &str, peek: bool) -> Result<Inbox, String> {
    let mstore = state.mstore.clone();
    let uid = uid.to_string();
    let now = agentmux_common::time::now_ms();
    let limit = HELD_PER_TARGET as usize;
    let rows = tokio::task::spawn_blocking(move || {
        if peek {
            mstore.jekt_held_unread_for_target(&uid, limit, now)
        } else {
            // The withheld rows are the ones whose marker says ESCALATE=required, decided exactly as
            // a delivery decides it; they stay in the inbox for the person's decision.
            mstore.jekt_held_take_unless(&uid, limit, now, held_requires_stop)
        }
    })
    .await
    .map_err(|e| format!("could not read the inbox: {e}"))?
    .map_err(|e| format!("could not read the inbox: {e}"))?;

    let mut messages = Vec::with_capacity(rows.len());
    for row in &rows {
        // A withheld message releases nothing, not even its file list, so its files are not prepared.
        let withheld = held_requires_stop(row);
        let files = if withheld {
            None
        } else {
            // The file list is prepared as the replay prepares it, then given back: reading a message
            // must not charge the agent's next turn for files it has not been sent yet.
            let mut req = request_from_held(row);
            super::jekt_files::prepare(&mut req).await;
            super::jekt_files::settle(&req, false);
            req.files_delivery
        };
        let held = held_marker(row, files.as_ref());
        let status = if held.requires_stop {
            "waiting for the person"
        } else if peek {
            "unread"
        } else {
            "read"
        };
        messages.push(InboxMessage { msgid: row.request_id.clone(), status, marker: held.marker });
    }
    Ok(Inbox { count: messages.len(), messages })
}

/// `POST /agentmux/reactive/inbox` — the caller's own inbox; `{"peek": true}` reads without
/// marking. Behind `agent_only::require_agent_token`, so the token names the agent.
pub(crate) async fn handle_inbox(State(state): State<AppState>, caller: Option<axum::Extension<Caller>>, Json(body): Json<Value>) -> Response {
    let Some(uid) = caller.as_deref().and_then(Caller::uid).map(str::to_string) else {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "ok": false, "error": "Message inbox acts for an agent: the request must carry that agent's token" })),
        )
            .into_response();
    };
    let peek = body.get("peek").and_then(Value::as_bool).unwrap_or(false);
    match inbox(&state, &uid, peek).await {
        Ok(inbox) => Json(json!({ "ok": true, "count": inbox.count, "messages": inbox.messages })).into_response(),
        Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "ok": false, "error": error }))).into_response(),
    }
}

#[cfg(test)]
#[path = "tests/jekt_inbox_tests.rs"]
mod tests;
