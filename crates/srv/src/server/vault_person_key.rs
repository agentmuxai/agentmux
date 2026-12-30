// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The DeepSeek key, from the person's own browser where no desktop host is connected (task #49948).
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
//! There are two ways in, with the same three operations and the same limits, and both are the person's alone:
//!
//! - the `vault.deepseek_key` command, over the page's own connection, once that connection is proven to be the
//!   person's window (`RpcContext::operator_only`). This is what a page uses.
//! - `POST /api/v1/person/vault_key`, a `PersonSession` route: the confirmed browser session's cookie and token, and
//!   the page's same-origin word (`local_session_routes::require_person`). Kept for a page loaded before the command
//!   existed; remove it one release after the command first ships.
//!
//! The instance key every agent holds — alone, or beside a good session — is refused both ways, so no agent can plant or
//! read a key through them.
//!
//! The key is typed in the person's page and written straight into the Vault. It is never logged, never echoed in an
//! answer or an error, and never put in a transcript or an agent's environment. The copies this module holds are wiped:
//! the key moves into a [`Zeroizing`] as the request is read, and the entry's own parts zeroize themselves when they
//! are dropped (`vault::seal::Parts`). The buffers it arrived in (the HTTP body, or the connection's parsed call, which
//! the engine copies for its record) are freed without being wiped.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::{RpcContext, COMMAND_VAULT_DEEPSEEK_KEY};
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

/// What a page sends. Nothing else is read. It holds the key, so it is deliberately neither `Debug` nor `Serialize`.
#[derive(Default)]
struct KeyBody {
    /// `save` (the key), `decline` (the request, no key), or `request` (read the pending request back).
    op: String,
    key: Zeroizing<String>,
    request_id: String,
}

/// Why nothing was done. The words are always fixed: an answer never quotes what was sent.
type Refusal = (StatusCode, &'static str);
type Outcome = Result<Value, Refusal>;

const NOT_ACCEPTED: Refusal = (StatusCode::BAD_REQUEST, "not accepted");
const TOO_LARGE: Refusal = (StatusCode::PAYLOAD_TOO_LARGE, "that is more than a key");
const TOO_SOON: Refusal = (StatusCode::TOO_MANY_REQUESTS, "a moment, then try again");
const BEING_SAVED: Refusal = (StatusCode::CONFLICT, "that key is being saved");
const NOT_SAVED: Refusal = (StatusCode::INTERNAL_SERVER_ERROR, "the Vault could not save the key");

/// The page's three fields, moved out of the parsed request: the key into [`Zeroizing`] before anything can refuse the
/// rest. A field left out is empty; `None` for another field, a value that is not text, or no object at all.
fn read_body(value: Value) -> Option<KeyBody> {
    let Value::Object(mut fields) = value else { return None };
    let key = match fields.remove("key") {
        None => Some(Zeroizing::new(String::new())),
        Some(Value::String(key)) => Some(Zeroizing::new(key)),
        Some(_) => None,
    };
    let mut text = |name: &str| match fields.remove(name) {
        None => Some(String::new()),
        Some(Value::String(text)) => Some(text),
        Some(_) => None,
    };
    let (op, request_id) = (text("op"), text("request_id"));
    if !fields.is_empty() {
        return None;
    }
    Some(KeyBody { op: op?, key: key?, request_id: request_id? })
}

fn respond(outcome: Outcome) -> Response {
    match outcome {
        Ok(data) => (StatusCode::OK, Json(json!({ "ok": true, "data": data }))).into_response(),
        Err((status, why)) => (status, Json(json!({ "ok": false, "error": why }))).into_response(),
    }
}

/// The requests being answered now, by id. A request stays waiting until its key is written, so without this a second Save
/// while a slow first write is still running would make a second entry.
static ANSWERING: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// One request held while it is answered, and let go when this is dropped, however that comes about.
struct Held(String);

impl Held {
    fn take(request_id: &str) -> Result<Held, Refusal> {
        if !ANSWERING.lock().unwrap_or_else(|e| e.into_inner()).insert(request_id.to_string()) {
            return Err(BEING_SAVED);
        }
        Ok(Held(request_id.to_string()))
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        ANSWERING.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.0);
    }
}

/// The last write taken: one at a time, so a page cannot make the Vault write in a loop.
static LAST: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();

// The tests write many entries; only the gate's own test turns this on, and only for its own thread: the tests of one
// program run side by side. Production always has the gate.
#[cfg(test)]
thread_local! {
    static GATE_ENABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Takes the write's slot, or says a page asked twice inside the gap. Called only once the body is known to be a write
/// that will happen (`save` or `decline`), so a refused attempt never makes the person's correction wait.
fn too_soon() -> bool {
    #[cfg(test)]
    if !GATE_ENABLED.get() {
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
        return respond(Err(TOO_LARGE));
    }
    let Some(body) = serde_json::from_slice::<Value>(&body).ok().and_then(read_body) else {
        return respond(Err(NOT_ACCEPTED));
    };
    respond(act(&state, body).await)
}

/// The `vault.deepseek_key` command, on one connection: the person's window only, asked at every call.
pub(crate) fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    // The request is taken as raw JSON and read here: a typed request's parse error would quote a wrongly typed value.
    engine.register_typed(COMMAND_VAULT_DEEPSEEK_KEY, move |data: Value, ctx: RpcContext| {
        let state = state.clone();
        async move {
            ctx.operator_only("only the person gives an agent's key, or declines to")?;
            over_the_connection(&state, data).await.map_err(|(_, why)| why.to_string())
        }
    });
}

async fn over_the_connection(state: &AppState, data: Value) -> Outcome {
    let body = read_body(data).ok_or(NOT_ACCEPTED)?;
    if body.op.len() + body.key.len() + body.request_id.len() > MAX_BODY_BYTES {
        return Err(TOO_LARGE);
    }
    act(state, body).await
}

async fn act(state: &AppState, body: KeyBody) -> Outcome {
    match body.op.as_str() {
        "save" | "" => save(state, body).await,
        "decline" => decline(state, &body.request_id),
        "request" => pending_answer(),
        _ => Err(NOT_ACCEPTED),
    }
}

/// The answer of the `request` op: every DeepSeek key request still waiting, one per agent (a request is deduplicated
/// per agent, so two agents waiting for a key are two records), or none.
fn pending_answer() -> Outcome {
    Ok(json!({ "requests": pending_key_requests() }))
}

/// Whether a request for `kind` and `label` is the DeepSeek key's: the one a page with no host can answer.
pub(super) fn is_the_key(kind: &str, label: &str) -> bool {
    kind == "api-key" && label == crate::backend::dsh_balance::KEY_LABEL
}

/// The agent's request this route may answer: the DeepSeek key's, and no other.
fn is_the_key_request(request: &requests::VaultRequest) -> bool {
    is_the_key(&request.kind, &request.label)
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
fn request_ok(request_id: &str) -> Result<(), Refusal> {
    if request_id.is_empty() {
        return Ok(());
    }
    match requests::requests().get(request_id) {
        None => Err((StatusCode::NOT_FOUND, "that request is not waiting")),
        Some(request) if !is_the_key_request(&request) => Err((StatusCode::CONFLICT, "this request needs the AgentMux desktop app")),
        Some(_) => Ok(()),
    }
}

/// The key into the Vault, and the agent's request answered when one is named.
async fn save(state: &AppState, body: KeyBody) -> Outcome {
    let KeyBody { key, request_id, .. } = body;
    // Held from before the request is looked at until it is answered.
    let held = if request_id.is_empty() { None } else { Some(Held::take(&request_id)?) };
    request_ok(&request_id)?;
    let entry = entry_from(key.as_str()).ok_or((StatusCode::BAD_REQUEST, "a key is one line of at most 512 characters"))?;
    if too_soon() {
        return Err(TOO_SOON);
    }
    // A task of its own: once started, the write runs on to the request's answer even if the caller has gone, so no request
    // is left waiting with its key already saved.
    let state = state.clone();
    tokio::spawn(async move {
        let _held = held;
        write(&state, entry, request_id).await
    })
    .await
    .unwrap_or(Err(NOT_SAVED))
}

/// [`save`]'s write, and the answer to the request it was for.
async fn write(state: &AppState, entry: NewEntry, request_id: String) -> Outcome {
    let store = state.identity_store.clone();
    let written = tokio::task::spawn_blocking(move || vault::create_in(&store, entry, PERSONAL_VAULT)).await;
    let id = match written {
        Ok(Ok(id)) => id,
        Ok(Err(why)) => {
            tracing::warn!(error = %why, "vault: the key from the person's page was not saved");
            return Err((StatusCode::CONFLICT, "the Vault could not save the key"));
        }
        Err(_) => return Err(NOT_SAVED),
    };
    if !request_id.is_empty() {
        if let Some(request) = requests::requests().get(&request_id) {
            vault::record(&state.identity_store, &id, &request.label, vault::PERSON, requests::FILLED, &request.agent, "done");
        }
        requests::requests().answer(&request_id, requests::Answer::Created(id.clone()));
    }
    crate::server::vault_handlers::publish(state);
    Ok(json!({ "id": id }))
}

/// The agent's request answered, with no key.
fn decline(state: &AppState, request_id: &str) -> Outcome {
    if request_id.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "which request?"));
    }
    let _held = Held::take(request_id)?;
    request_ok(request_id)?;
    if too_soon() {
        return Err(TOO_SOON);
    }
    if let Some(request) = requests::requests().get(request_id) {
        vault::record(&state.identity_store, "", &request.label, vault::PERSON, "declined a request", &request.agent, "declined");
    }
    requests::requests().answer(request_id, requests::Answer::Declined);
    crate::server::vault_handlers::publish(state);
    Ok(json!({ "declined": true }))
}

#[cfg(test)]
#[path = "vault_person_key_tests.rs"]
mod tests;
