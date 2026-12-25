// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `POST /api/v1/vault/add_code`: an agent brings authenticator keys into the Vault from a file in its own workspace
//! (docs/specs/SPEC_VAULT_AUTHENTICATOR_CODES_AND_PASSKEYS_2026_12_16.md §3.2). The file is read here, inside srv, with no
//! window: a picture with QR codes, a text file of `otpauth://` links, an Aegis or 2FAS backup as plain JSON. The agent never
//! gives or is given a key; the answer lists each account's issuer, name and what happened. Nobody is asked: the pace and the
//! history line (the agent and its reason) are the record. A file is deleted only when every code in it is saved. A picture is decoded off
//! the async workers with a time cap, so a picture that makes the decoder slow can't hold a handler.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::json;

use super::browser_uploads::{agent_workspace, check_upload_paths, container_workspace, map_container_paths, read_upload_files};
use super::vault_handlers::{asking_agent, publish};
use super::AppState;
use crate::backend::vault::code_add::{self, Ask, Outcome, Place};
use crate::backend::vault::{code_files, history, pace, qr_read};

type Auth = Option<agentmux_common::api_types::UiAutomationAuth>;

/// The longest a picture or file may take to read.
const READ_CAP: Duration = Duration::from_secs(15);
/// How long a kept file is remembered for its token (the token itself is kept 15 minutes).
const FILE_KEPT_MS: i64 = 20 * 60 * 1000;

/// What is remembered of a file whose accounts a token holds, so the call that places the last of them can delete it: when,
/// the path, and the accounts of the file that were not saved (it still needs the file, whatever the token does).
type Kept = (i64, PathBuf, Vec<String>);

static FILES: LazyLock<Mutex<HashMap<String, Kept>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn files() -> MutexGuard<'static, HashMap<String, Kept>> {
    FILES.lock().unwrap_or_else(|p| p.into_inner())
}

fn error(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": message.into() }))).into_response()
}

#[derive(Debug, Deserialize)]
pub(crate) struct AddCodeBody {
    /// A file in the agent's own workspace.
    #[serde(default)]
    file: Option<String>,
    #[serde(default)]
    entry: Option<String>,
    #[serde(default)]
    site: Option<String>,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    place: Vec<Place>,
    #[serde(default)]
    duplicate: bool,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    auth: Auth,
}

/// The bytes of `path` (relative to the agent's workspace, or inside it) and the path they were read from, as the host sees it.
/// Only the agent's own workspace: where srv launched a host agent, or the folder behind a container agent's `/workspace`.
async fn workspace_file(pane: &str, path: &str) -> Result<(PathBuf, Vec<u8>), String> {
    let host = agent_workspace(pane);
    let in_container = host.is_none();
    let workspace = host.or_else(|| container_workspace(pane)).ok_or("this reads only a file in an agent's own workspace, and this agent has none (no launch directory)")?;
    let asked = if in_container { map_container_paths(&workspace, &[path.to_string()])? } else { vec![path.to_string()] };
    let read = tokio::task::spawn_blocking(move || {
        let checked = check_upload_paths(&workspace, &asked)?;
        let mut files = read_upload_files(&workspace, &checked)?;
        let file = files.pop().ok_or("no such file")?;
        Ok::<_, String>((PathBuf::from(&checked[0]), file.bytes))
    })
    .await;
    match read {
        Ok(Ok(found)) => Ok(found),
        // A container agent is told nothing of the host's folders.
        Ok(Err(_)) if in_container => Err(format!("no such file in /workspace: {path}")),
        Ok(Err(e)) => Err(e),
        Err(_) => Err("reading the file failed".to_string()),
    }
}

/// The accounts in `bytes`, read off the async workers within [`READ_CAP`]. Whatever goes wrong inside the reader is only
/// "couldn't read the code" to the agent.
async fn read_accounts(bytes: Vec<u8>) -> Result<Vec<crate::backend::vault::code_import::Parsed>, String> {
    if bytes.len() > qr_read::MAX_BYTES {
        return Err(format!("that file is over {} MB", qr_read::MAX_BYTES / (1024 * 1024)));
    }
    match tokio::time::timeout(READ_CAP, tokio::task::spawn_blocking(move || code_files::read(&bytes))).await {
        Ok(Ok(read)) => read,
        _ => Err(qr_read::COULDNT.to_string()),
    }
}

/// `POST /api/v1/vault/add_code`
pub(crate) async fn handle_vault_add_code(State(state): State<AppState>, caller: Option<axum::Extension<super::caller::Caller>>, Json(body): Json<AddCodeBody>) -> Response {
    let (agent, pane) = asking_agent(&state, caller.as_deref(), body.auth.as_ref());
    let Some(pane) = pane else {
        return error(StatusCode::FORBIDDEN, "add_code needs to know which agent asks (its token or its signed identity, neither of which verified): the Vault records who added each key; respawn the agent if it has neither");
    };
    if let Err(why) = history::require_reason(body.reason.as_deref()) {
        return error(StatusCode::BAD_REQUEST, why);
    }
    let file = body.file.as_deref().map(str::trim).filter(|f| !f.is_empty()).map(str::to_string);
    if file.is_some() == body.token.as_deref().is_some_and(|t| !t.trim().is_empty()) {
        return error(StatusCode::BAD_REQUEST, "give a file in your workspace (file) to read keys from, or the token of an earlier answer (token) with place: not both, and not neither");
    }
    // The pace is spent per login made or changed, as the file is worked through: a file of many accounts is many writes.
    match add(&state, &agent, &pane, file, body).await {
        Ok(response) | Err(response) => response,
    }
}

/// Reads, adds, asks for the held sites and deletes the spent file. The answer, and whether anything in the Vault changed.
async fn add(state: &AppState, agent: &str, pane: &str, file: Option<String>, body: AddCodeBody) -> Result<Response, Response> {
    let read = match &file {
        Some(path) => Some(workspace_file(pane, path).await.map_err(|e| error(StatusCode::BAD_REQUEST, e))?),
        None => None,
    };
    let (path, found) = match read {
        Some((path, bytes)) => (Some(path), Some(read_accounts(bytes).await.map_err(|e| error(StatusCode::BAD_REQUEST, e))?)),
        None => (None, None),
    };
    let uid = state.reactive_handler.get_agent(agent).and_then(|a| a.uid);
    let own_profile = uid.as_deref().map(|uid| format!("profile:{}", crate::backend::browser_profiles_store::agent_profile_id(uid)));
    let reason = history::require_reason(body.reason.as_deref()).unwrap_or_default();
    let token_in = body.token.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(str::to_string);
    let ask = Ask { agent: agent.to_string(), reason: reason.clone(), own_profile: own_profile.clone(), entry: body.entry, site: body.site, username: body.username, label: body.label, token: body.token, place: body.place, duplicate: body.duplicate, page: None };
    let store = state.identity_store.clone();
    let who = agent.to_string();
    let outcome = tokio::task::spawn_blocking(move || {
        let mut spent: Vec<pace::Act> = Vec::new();
        let mut spend = |act: pace::Act| {
            pace::admit(&who, std::slice::from_ref(&act))?;
            spent.push(act);
            Ok(())
        };
        let outcome = code_add::run(&store, found, &ask, &mut spend);
        // A call that failed as a whole made nothing: what it spent is given back.
        if outcome.is_err() {
            pace::refund(&who, &spent);
        }
        outcome
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()));
    let outcome = outcome.map_err(|e| error(StatusCode::BAD_REQUEST, e))?;
    let changed = outcome.changed();
    if changed {
        publish(state);
    }
    // A call that places accounts a token holds deletes the file those accounts came from, when it places the last of them.
    let (path, mut not_saved) = match path {
        Some(path) => (Some(path), Vec::new()),
        None => match token_in.as_ref().and_then(|t| files().get(t).map(|(_, p, before)| (p.clone(), before.clone()))) {
            Some((path, before)) => (Some(path), before),
            None => (None, Vec::new()),
        },
    };
    not_saved.extend(outcome.not_saved());
    let deleted = match path.clone().filter(|_| outcome.file_is_spent() && not_saved.is_empty()) {
        Some(path) => tokio::task::spawn_blocking(move || std::fs::remove_file(path).is_ok()).await.unwrap_or(false),
        None => false,
    };
    remember_file(token_in.as_deref(), outcome.token.as_deref(), path.as_ref().filter(|_| !deleted), &not_saved);
    let note = hold_sites(state, agent, uid.as_deref().unwrap_or_default(), &outcome, &reason, own_profile).await;
    Ok(Json(answer(&outcome, path.is_some().then_some(not_saved.as_slice()), deleted, note)).into_response())
}

/// Keeps the path of a file whose accounts still wait under `now_token`, and forgets the one a spent token had.
fn remember_file(spent_token: Option<&str>, now_token: Option<&str>, path: Option<&PathBuf>, not_saved: &[String]) {
    let at = agentmux_common::time::now_ms();
    let mut kept = files();
    kept.retain(|_, (when, ..)| at - *when < FILE_KEPT_MS);
    if let Some(old) = spent_token.filter(|t| Some(*t) != now_token) {
        kept.remove(old);
    }
    if let (Some(token), Some(path)) = (now_token, path) {
        kept.insert(token.to_string(), (at, path.clone(), not_saved.to_vec()));
    }
}

/// Files each new login's held site as a sensitive request; says what became of them.
async fn hold_sites(state: &AppState, agent: &str, uid: &str, outcome: &Outcome, reason: &str, own_profile: Option<String>) -> Option<String> {
    let mut notes: Vec<String> = Vec::new();
    for updated in &outcome.held {
        notes.push(super::vault_place_hold::file(state, agent, uid, updated, reason, own_profile.clone()).await);
    }
    notes.dedup();
    (!notes.is_empty()).then(|| notes.join("; "))
}

/// `file` is `Some` when a file is in play, with the accounts of it that were not saved.
fn answer(outcome: &Outcome, file: Option<&[String]>, deleted: bool, note: Option<String>) -> serde_json::Value {
    let waiting = outcome.items.iter().filter(|i| i.outcome == "not placed").count();
    let mut out = json!({ "accounts": outcome.items });
    if let Some(token) = &outcome.token {
        out["token"] = json!(token);
        out["waiting"] = json!(waiting);
        out["token_note"] = json!("the accounts that are not placed wait 15 minutes for you: call add_code again with this token and place (each entry: the account's id and a login, or a site and user name for a code-only login)");
    }
    if let Some(not_saved) = file {
        out["file_deleted"] = json!(deleted);
        if !not_saved.is_empty() {
            out["not_saved"] = json!(not_saved);
        }
        if !deleted {
            // Only a file with every code saved is ever said to be removable.
            out["file_note"] = json!(if !not_saved.is_empty() {
                "the file is kept: not every code in it was saved (see not_saved), and it may be their only copy"
            } else if outcome.file_is_spent() {
                "the file could not be deleted: remove it yourself"
            } else {
                "the file is kept until every account in it is placed"
            });
        }
    }
    if let Some(note) = note {
        out["note"] = json!(note);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::vault::code_add::Item;

    fn outcome(how: &'static str) -> Outcome {
        let item = Item { id: "a0".into(), issuer: "Acme".into(), account: "me".into(), outcome: how, entry: String::new(), label: String::new(), why: String::new(), matches: Vec::new() };
        Outcome { items: vec![item], ..Outcome::default() }
    }

    /// The last call of a token places everything it holds, and an earlier call of the same file left a code out.
    #[test]
    fn a_file_kept_for_a_code_that_was_not_saved_is_never_said_to_be_removable() {
        let before = ["Old: x (counter-based codes (HOTP) are not supported)".to_string()];
        let said = answer(&outcome("added"), Some(&before), false, None);
        let note = said["file_note"].as_str().unwrap_or_default();
        assert!(note.contains("not every code") && !note.contains("remove it"), "{note}");
        assert_eq!(said["not_saved"][0], before[0]);
    }

    #[test]
    fn a_spent_file_that_would_not_go_is_the_agents_to_remove_and_a_waiting_account_keeps_it() {
        let note = |how| answer(&outcome(how), Some(&[]), false, None)["file_note"].as_str().unwrap_or_default().to_string();
        assert!(note("added").contains("remove it yourself"));
        assert!(note("not placed").contains("placed"));
    }
}
