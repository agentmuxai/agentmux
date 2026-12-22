// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The DeepSeek key, from the person's own browser on a Headless instance (task #49948).
//!
//! Everything the Vault pane does goes through the host (`POST /api/v1/host/vault`, which needs the host's IPC token),
//! and a Headless install has no host: without this route a person on Headless cannot give a DeepSeek agent its key at
//! all — the pane's card is not offered there and the Vault pane refuses every call. This route is deliberately narrow,
//! and nothing more:
//!
//! - `save` creates the Vault's DeepSeek API key entry, the label and kind the DeepSeek Harness signs in with
//!   (`dsh_balance::KEY_LABEL`), through the same write the desktop pane makes (`vault::create_in`), so the Vault's own
//!   history records it as the person's; when the body names the agent's request for that key, it answers it;
//! - `decline` answers that request with no key;
//! - `request` reads back every agent's pending request for that key — their records (agent, kind, label, why, id), never
//!   an entry and never a value — so a page that opens or reloads while one is waiting still shows its card, and two
//!   DeepSeek agents waiting at once each get one (task #49949).
//!
//! It cannot list, read, change or delete an entry, and it cannot create an entry of another kind or label.
//!
//! It is a `PersonSession` route: the confirmed browser session's cookie and token, and the page's same-origin word
//! (`local_session_routes::require_person`). The instance key every agent holds — alone, or beside a good session — is
//! refused, so no agent can plant or read a key through it.
//!
//! The key is typed in the person's page and written straight into the Vault. It is never logged, never echoed in an
//! answer, never put in a transcript or an agent's environment, and srv holds it only for the write: it arrives in
//! [`KeyBody`], moves into a [`Zeroizing`], and the entry's own parts zeroize themselves when they are dropped
//! (`vault::seal::Parts`).

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};
use zeroize::Zeroizing;

use crate::backend::storage::vault::PERSONAL_VAULT;
use crate::backend::vault::seal::Parts;
use crate::backend::vault::{self, requests, NewEntry};
use crate::server::local_session::SessionId;
use crate::server::local_session_routes::require_person;
use crate::server::AppState;

/// The longest a key may be. A DeepSeek key is short; this is room for a longer one, not for a file.
const MAX_KEY_CHARS: usize = 512;
/// The most the body may be: the key, an op, a request id, and the JSON around them.
const MAX_BODY_BYTES: usize = 4096;
/// One write this often, whichever page asks: a retry waits this long, and a page cannot make the Vault write in a loop.
const MIN_GAP: Duration = Duration::from_secs(2);

/// What a page sends. Nothing else is read.
#[derive(Deserialize, Default)]
struct KeyBody {
    /// `save` (the key), `decline` (the request, no key), or `request` (read the pending request back).
    #[serde(default)]
    op: String,
    #[serde(default)]
    key: String,
    #[serde(default)]
    request_id: String,
}

fn no(status: StatusCode, why: &str) -> Response {
    (status, Json(json!({ "ok": false, "error": why }))).into_response()
}

fn done(value: Value) -> Response {
    (StatusCode::OK, Json(json!({ "ok": true, "data": value }))).into_response()
}

/// The last write taken: one at a time, so a page cannot make the Vault write in a loop.
static LAST: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();

/// The tests write many entries; only the gate's own test turns this on. Production always has the gate.
#[cfg(test)]
pub(crate) static GATE_ENABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Takes the write's slot, or says a page asked twice inside the gap. Called only once the body is known to be a write
/// that will happen (`save` or `decline`), so a refused attempt never makes the person's correction wait.
fn too_soon() -> bool {
    #[cfg(test)]
    if !GATE_ENABLED.load(std::sync::atomic::Ordering::Relaxed) {
        return false;
    }
    let mut last = LAST.get_or_init(|| Mutex::new(None)).lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    if last.is_some_and(|at| now.duration_since(at) < MIN_GAP) {
        return true;
    }
    *last = Some(now);
    false
}

/// `POST /api/v1/person/vault_key`: the DeepSeek key, the agent's request for it answered or declined, or that request
/// read back.
pub(crate) async fn handle_person_vault_key(
    State(state): State<AppState>,
    session: Option<Extension<SessionId>>,
    body: Bytes,
) -> Response {
    if let Err(refused) = require_person(session.as_ref().map(|s| &s.0)) {
        return refused;
    }
    if body.len() > MAX_BODY_BYTES {
        return no(StatusCode::PAYLOAD_TOO_LARGE, "that is more than a key");
    }
    let Ok(body) = serde_json::from_slice::<KeyBody>(&body) else {
        return no(StatusCode::BAD_REQUEST, "not accepted");
    };
    match body.op.as_str() {
        "save" | "" => save(&state, body).await,
        "decline" => decline(&state, &body.request_id),
        "request" => pending_answer(),
        _ => no(StatusCode::BAD_REQUEST, "not accepted"),
    }
}

/// The answer of the `request` op: every DeepSeek key request still waiting, one per agent (a request is deduplicated
/// per agent, so two agents waiting for a key are two records), or none.
fn pending_answer() -> Response {
    done(json!({ "requests": pending_key_requests() }))
}

/// The agent's request this route may answer: the DeepSeek key's, and no other.
fn is_the_key_request(request: &requests::VaultRequest) -> bool {
    request.kind == "api-key" && request.label == crate::backend::dsh_balance::KEY_LABEL
}

/// Every DeepSeek key request still waiting, one per agent. All of them, not the first: two DeepSeek agents on the same
/// machine may both be waiting, and each pane needs its own card (task #49949). Their records only: no entry and no value.
fn pending_key_requests() -> Vec<requests::VaultRequest> {
    requests::requests().list().into_iter().filter(is_the_key_request).collect()
}

/// The entry a key makes: the DeepSeek key's label and kind, and nothing the page chose. `None` instead of an entry
/// when the key is not one. The key goes straight into the entry's own parts, which zeroize when they are dropped.
fn entry_from(key: &str) -> Option<NewEntry> {
    let key = key.trim();
    if key.is_empty() || key.chars().count() > MAX_KEY_CHARS || key.chars().any(char::is_control) {
        return None;
    }
    let mut parts = Parts::default();
    parts.0.insert("value".to_string(), key.to_string());
    Some(NewEntry {
        kind: "api-key".to_string(),
        label: crate::backend::dsh_balance::KEY_LABEL.to_string(),
        fields: BTreeMap::new(),
        tags: Vec::new(),
        parts,
    })
}

/// `Ok(())` when the request the body names is the one this route may answer: an agent's request for the DeepSeek key.
fn request_ok(request_id: &str) -> Result<(), Response> {
    if request_id.is_empty() {
        return Ok(());
    }
    match requests::requests().get(request_id) {
        None => Err(no(StatusCode::NOT_FOUND, "that request is not waiting")),
        Some(request) if !is_the_key_request(&request) => Err(no(StatusCode::CONFLICT, "this request needs the AgentMux desktop app")),
        Some(_) => Ok(()),
    }
}

/// The key into the Vault, and the agent's request answered when one is named.
async fn save(state: &AppState, body: KeyBody) -> Response {
    let KeyBody { key, request_id, .. } = body;
    let key = Zeroizing::new(key);
    if let Err(refused) = request_ok(&request_id) {
        return refused;
    }
    let Some(entry) = entry_from(key.as_str()) else {
        return no(StatusCode::BAD_REQUEST, "a key is one line of at most 512 characters");
    };
    if too_soon() {
        return no(StatusCode::TOO_MANY_REQUESTS, "a moment, then try again");
    }
    let store = state.identity_store.clone();
    let written = tokio::task::spawn_blocking(move || vault::create_in(&store, entry, PERSONAL_VAULT)).await;
    let id = match written {
        Ok(Ok(id)) => id,
        Ok(Err(why)) => return no(StatusCode::CONFLICT, &why),
        Err(e) => return no(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    };
    if !request_id.is_empty() {
        if let Some(request) = requests::requests().get(&request_id) {
            vault::record(&state.identity_store, &id, &request.label, vault::PERSON, requests::FILLED, &request.agent, "done");
        }
        requests::requests().answer(&request_id, requests::Answer::Created(id.clone()));
    }
    crate::server::vault_handlers::publish(state);
    done(json!({ "id": id }))
}

/// The agent's request answered, with no key.
fn decline(state: &AppState, request_id: &str) -> Response {
    if request_id.is_empty() {
        return no(StatusCode::BAD_REQUEST, "which request?");
    }
    if let Err(refused) = request_ok(request_id) {
        return refused;
    }
    if too_soon() {
        return no(StatusCode::TOO_MANY_REQUESTS, "a moment, then try again");
    }
    if let Some(request) = requests::requests().get(request_id) {
        vault::record(&state.identity_store, "", &request.label, vault::PERSON, "declined a request", &request.agent, "declined");
    }
    requests::requests().answer(request_id, requests::Answer::Declined);
    crate::server::vault_handlers::publish(state);
    done(json!({ "declined": true }))
}

#[cfg(test)]
#[path = "vault_person_key_tests.rs"]
mod tests;
