// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Message inbox` and `Message peek` — the tmux support spec §7.2 and
//! §7.5, which agents that live in a tmux pane pull through their own tool
//! instead of having a message typed into the pane.
//!
//! The inbox is `db_jekt_held`: every message not written to a ready process
//! already waits there, with the trust verdict it was accepted with. Reading a
//! message marks it read and it is kept for its 24 h expiry; a read message is
//! never replayed into a conversation and `inbox`/`peek` no longer return it.
//! The mark happens only after the answer has been written (the local endpoint)
//! or acknowledged by the reader (the MCP path), so a lost answer leaves the
//! message unread and a retry returns the same rows. `peek` never marks.
//!
//! A message whose marker is `ESCALATE=required` is never released here: it is
//! returned as its marker, with srv's fixed line in place of the body and its
//! file list, and kept unmarked for the person's decision (the card is P4b).
//!
//! `POST /agentmux/reactive/inbox` reads, `POST /agentmux/reactive/inbox/ack`
//! marks what the reader has; the `agentmux jekt inbox` CLI reaches the same
//! core through the per-user local endpoint (`jekt_endpoint`), where the
//! presented token names the agent.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;
use serde_json::{json, Value};

use super::caller::Caller;
use super::AppState;
use crate::backend::reactive::held_request::{held_marker_of, held_requires_stop, request_from_held};
use crate::backend::storage::jekt_held::HELD_PER_TARGET;
use crate::backend::worker_notes::HeldEnd;

/// The most ids one acknowledgement may name (a target's whole inbox).
const MAX_ACK: usize = HELD_PER_TARGET as usize;
/// A message id is short; a longer string is not one.
const MAX_MSGID: usize = 128;

/// One waiting message: the id the sender was told, whether reading it released it, and
/// the exact `[JEKT:...]` block a delivery would have rendered.
#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct InboxMessage {
    pub msgid: String,
    /// `unread` (released, waiting to be marked read), or `waiting for the person`.
    pub status: &'static str,
    pub marker: String,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct Inbox {
    pub count: usize,
    pub messages: Vec<InboxMessage>,
}

/// `uid`'s unread waiting messages, oldest first. An `inbox` read claims what it returns for the
/// reader (so the replay cannot take one before the ack) and marks nothing; `peek` claims nothing.
pub(crate) async fn inbox(state: &AppState, uid: &str, peek: bool) -> Result<Inbox, String> {
    let mstore = state.mstore.clone();
    let uid = uid.to_string();
    let now = agentmux_common::time::now_ms();
    let limit = HELD_PER_TARGET as usize;
    let rows = tokio::task::spawn_blocking(move || {
        if peek {
            mstore.jekt_held_unread_for_target(&uid, limit, now)
        } else {
            // Claimed in the same transaction as the read: the replay cannot claim one between this
            // answer and the reader's acknowledgement.
            mstore.jekt_held_claim_unread_for_inbox(&uid, limit, now)
        }
    })
    .await
    .map_err(|e| format!("could not read the inbox: {e}"))?
    .map_err(|e| format!("could not read the inbox: {e}"))?;

    let mut messages = Vec::with_capacity(rows.len());
    for row in &rows {
        // A job's message is handed out only when the replay would send it, and as the replay would.
        let mut proven = request_from_held(row);
        if !peek {
            super::job_actions::given_back(state, row);
        }
        let go = match super::job_actions::held_send(state, row) {
            crate::backend::cron::HeldSend::Go => super::job_actions::prove_from_schedule(state, row, &mut proven),
            crate::backend::cron::HeldSend::Wait => false,
            crate::backend::cron::HeldSend::Dropped => continue,
        };
        if !go {
            if !peek {
                let (mstore, id) = (state.mstore.clone(), row.request_id.clone());
                let _ = tokio::task::spawn_blocking(move || mstore.jekt_held_release_claim(&id)).await;
            }
            continue;
        }
        // A withheld message releases nothing, not even its file list, so its files are not prepared.
        let withheld = held_requires_stop(row);
        if withheld && !peek {
            // It is not handed to the reader, so it is not claimed either: give the claim back so it
            // stays available for the person's decision (and a later inbox shows it again).
            let mstore = state.mstore.clone();
            let id = row.request_id.clone();
            let _ = tokio::task::spawn_blocking(move || mstore.jekt_held_release_claim(&id)).await;
        }
        let files = if withheld {
            None
        } else {
            // The file list is prepared as the replay prepares it, then given back: reading a message
            // must not charge the agent's next turn for files it has not been sent yet. A pull gets no
            // inline content (the marker is text only), so the list never says it was shown.
            let mut req = proven.clone();
            super::jekt_files::prepare_for_pull(&mut req).await;
            super::jekt_files::settle(&req, false);
            req.files_delivery
        };
        let held = held_marker_of(proven, row, files.as_ref());
        let status = if held.requires_stop { "waiting for the person" } else { "unread" };
        messages.push(InboxMessage { msgid: row.request_id.clone(), status, marker: held.marker });
    }
    Ok(Inbox { count: messages.len(), messages })
}

/// Mark the caller's messages read (the ones it has just been given). A message that is
/// `ESCALATE=required` is not in the reader's hands, so it is never marked; the ids are checked
/// against `uid`'s own inbox in the store.
pub(crate) async fn mark_read(state: &AppState, uid: &str, msgids: Vec<String>) -> Result<usize, String> {
    let mstore = state.mstore.clone();
    let owner = uid.to_string();
    let now = agentmux_common::time::now_ms();
    let (marked, read) = tokio::task::spawn_blocking(move || {
        let uid = owner;
        // The client's own filter is not the guard: an id for a withheld message (or another agent's)
        // is refused here, so an agent cannot acknowledge away a message it was never given.
        let rows: Vec<_> = msgids
            .into_iter()
            .filter_map(|id| mstore.jekt_held_unread_get(&uid, &id).ok().flatten())
            // TRUST-36: Reading the inbox does not mark a stopped message as read.
            .filter(|row| !held_requires_stop(row))
            .collect();
        let released: Vec<String> = rows.iter().map(|row| row.request_id.clone()).collect();
        let marked = mstore.jekt_held_mark_read(&uid, &released, now)?;
        // Read through the inbox is received: the sender is told `delivered`, as for a message the replay delivers.
        for owed in rows.iter().flat_map(|row| row.all_owed()) {
            owed.send(crate::backend::jekt_receipts::State::Delivered);
        }
        // A held urgent resend that was read: the copies it replaced are told too.
        rows.iter().for_each(|row| crate::backend::jekt_receipts::resend_landed(&mstore, Some(&row.request_id)));
        let read: Vec<_> = rows.into_iter().map(|row| (row.is_digest(), row.attempts, row.request_id)).collect();
        Ok::<_, crate::backend::storage::StoreError>((marked, read))
    })
    .await
    .map_err(|e| format!("could not mark the inbox read: {e}"))?
    .map_err(|e| format!("could not mark the inbox read: {e}"))?;
    // A watcher told of a failed try hears that the message got there, this way too.
    for (digest, failed_tries, request_id) in read {
        super::jekt_held::tell_end(state, &request_id, uid, digest, HeldEnd::Delivered { failed_tries }).await;
    }
    Ok(marked)
}

/// `POST /agentmux/reactive/inbox` — the caller's own unread messages. Behind
/// `agent_only::require_agent_token`, so the token names the agent.
pub(crate) async fn handle_inbox(State(state): State<AppState>, caller: Option<axum::Extension<Caller>>, Json(body): Json<Value>) -> Response {
    let Some(uid) = caller.as_deref().and_then(Caller::uid).map(str::to_string) else {
        return forbidden();
    };
    let peek = body.get("peek").and_then(Value::as_bool).unwrap_or(false);
    match inbox(&state, &uid, peek).await {
        Ok(inbox) => Json(json!({ "ok": true, "count": inbox.count, "messages": inbox.messages })).into_response(),
        Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "ok": false, "error": error }))).into_response(),
    }
}

/// `POST /agentmux/reactive/inbox/ack` — `{"msgids": [...]}`: the reader has them. Only the
/// caller's own rows are marked; a refused or lost acknowledgement leaves them unread, so the next
/// read returns them again rather than losing the message.
pub(crate) async fn handle_ack(State(state): State<AppState>, caller: Option<axum::Extension<Caller>>, Json(body): Json<Value>) -> Response {
    let Some(uid) = caller.as_deref().and_then(Caller::uid).map(str::to_string) else {
        return forbidden();
    };
    let msgids: Vec<String> = body
        .get("msgids")
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty() && id.len() <= MAX_MSGID)
                .take(MAX_ACK)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if msgids.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": "ack needs \"msgids\": the ids of the messages the agent has" }))).into_response();
    }
    match mark_read(&state, &uid, msgids).await {
        Ok(marked) => Json(json!({ "ok": true, "marked": marked })).into_response(),
        Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "ok": false, "error": error }))).into_response(),
    }
}

fn forbidden() -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(json!({ "ok": false, "error": "Message inbox acts for an agent: the request must carry that agent's token" })),
    )
        .into_response()
}

#[cfg(test)]
#[path = "tests/jekt_inbox_tests.rs"]
mod tests;
