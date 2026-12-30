// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Vault` `rotate`: a new value for an entry, set at its service by a command,
//! without anyone seeing it
//! (docs/specs/SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md §4.4).
//!
//! 1. srv generates a new value as a **pending** version that nothing is given yet;
//! 2. runs `set` with it in `NEW_SECRET` and the current value in `OLD_SECRET`;
//! 3. runs `verify`, if given, with it in `NEW_SECRET`;
//! 4. on success makes it the entry's value (the old one kept 7 days); on any
//!    failure keeps the old one and the pending one, marked with the step that
//!    failed: if `set` succeeded and `verify` didn't, the service may already
//!    hold the new value, so nothing is thrown away.
//!
//! The person approves the rotation once, naming `set` and `verify` and saying
//! the value at the service changes; "Always" covers those two command lines for
//! this agent and entry. The commands run like `Terminal` `run` with secrets (in
//! the agent's folder, output cleaned of both values), approved with the rotation.

use std::collections::HashMap;
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use agentmux_common::api_types::{ShellCreateRequest, UiAutomationAuth};

use crate::backend::vault::uses::{Ended, UseRequest};
use crate::backend::vault::{self, generate, versions, GENERATED_KINDS};

use super::AppState;

/// The activity's action for a rotation.
pub(crate) const ROTATED: &str = "rotated";
/// How long `set` or `verify` may run.
const COMMAND_WAIT: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Deserialize)]
pub(crate) struct RotateBody {
    #[serde(default)]
    auth: Option<UiAutomationAuth>,
    id: String,
    set: String,
    #[serde(default)]
    verify: Option<String>,
    #[serde(default)]
    cwd: Option<String>,
    /// Why the agent rotates it: one line of 8 to 300 characters, required.
    #[serde(default)]
    reason: Option<String>,
    /// How the new value is made, as for `generate` (20 characters by default).
    #[serde(default)]
    rules: generate::RulesRequest,
}

fn error(code: StatusCode, why: impl Into<String>) -> Response {
    (code, Json(json!({ "error": why.into() }))).into_response()
}

/// The grant "Always" gives: this agent may rotate the entry with these two
/// command lines without asking again.
pub(crate) fn grant_key(agent: &str, set: &str, verify: &str) -> String {
    format!("rotate:{agent}:{set}\n{verify}")
}

/// What the approval prompt shows as the command.
fn shown_commands(set: &str, verify: &str) -> String {
    if verify.is_empty() {
        format!("set: {set}")
    } else {
        format!("set: {set}\nverify: {verify}")
    }
}

/// The entry `id` an agent asks to rotate. Before anything is asked or written, one in a Vault the
/// agent may not use is refused as one that is not there.
fn rotatable_entry(state: &AppState, id: &str, agent: &str) -> Result<crate::backend::storage::vault::VaultRow, Response> {
    let none = || error(StatusCode::BAD_REQUEST, format!("no Vault entry {id:?}: Vault's list action shows the entries"));
    let row = state.identity_store.vault_get(id).map_err(|e| error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?.ok_or_else(none)?;
    match vault::vaults::entry_row_usable(&state.identity_store, &row.vault_id, Some(agent)) {
        Ok(true) => match vault::linked::takes_no_value(&row, "rotate the key where it lives, then record the date with update (rotated)") {
            Some(refusal) => Err(error(StatusCode::BAD_REQUEST, refusal)),
            None => Ok(row),
        },
        Ok(false) => Err(none()),
        Err(e) => Err(error(StatusCode::INTERNAL_SERVER_ERROR, e)),
    }
}

/// The person's question about rotating `row`: both commands, that its value changes, and what the agent says it is for.
fn rotation_request(agent: &str, row: &crate::backend::storage::vault::VaultRow, command: String, cwd: String, agent_reason: &str) -> UseRequest {
    UseRequest {
        id: uuid::Uuid::new_v4().to_string(),
        agent: agent.to_string(),
        entry_id: row.id.clone(),
        entry_label: row.label.clone(),
        what: "value".to_string(),
        origin: String::new(),
        field: "NEW_SECRET, OLD_SECRET".to_string(),
        offer_always: true,
        reason: "rotating changes this entry's value at the service: the commands give it a new value AgentMux makes".to_string(),
        agent_reason: agent_reason.to_string(),
        kind: row.kind.clone(),
        command,
        cwd,
        replaces: true,
        requested_ms: agentmux_common::time::now_ms_u64(),
        ..Default::default()
    }
}

/// The pane of the agent asking, proven. A rotation runs its `set` and `verify` commands on the host, which a container
/// agent can't do (`/api/v1/shell/` is refused to it for the same reason), so one is refused before the person is asked.
fn host_pane(state: &AppState, caller: Option<&super::caller::Caller>, auth: &UiAutomationAuth) -> Result<String, Response> {
    let pane = super::ui_handlers::verified_block_id(state, caller, auth)
        .map_err(|e| error(StatusCode::FORBIDDEN, format!("rotate needs to know which agent asks (its token or its signed identity): {e}")))?;
    if super::browser_identity::in_container(state, &pane) {
        return Err(error(StatusCode::FORBIDDEN, "rotate runs its commands on the host, which a container agent can't do: ask the person to rotate it, or a native agent"));
    }
    Ok(pane)
}

/// A rotation request that passed every check made before the person is asked.
struct Checked {
    auth: UiAutomationAuth,
    block_id: String,
    agent: String,
    reason: String,
    set: String,
    verify: String,
    row: crate::backend::storage::vault::VaultRow,
    rules: generate::Rules,
}

/// The checks before the person is asked: who asks, why, what to set, and the entry. `Err` is the answer to send.
fn check_rotation(state: &AppState, caller: Option<&super::caller::Caller>, body: &RotateBody) -> Result<Checked, Response> {
    let Some(auth) = body.auth.clone() else {
        return Err(error(StatusCode::FORBIDDEN, "rotate needs to know which agent asks (its token or its signed identity)"));
    };
    let block_id = host_pane(state, caller, &auth)?;
    let agent: String = auth.agent_id.chars().take(64).collect();
    let reason = vault::history::require_reason(body.reason.as_deref()).map_err(|e| error(StatusCode::BAD_REQUEST, e))?;
    let (set, verify) = (body.set.trim().to_string(), body.verify.as_deref().unwrap_or("").trim().to_string());
    if set.is_empty() {
        return Err(error(StatusCode::BAD_REQUEST, "rotate needs set: the command that gives the service the new value (NEW_SECRET)"));
    }
    let row = rotatable_entry(state, &body.id, &agent)?;
    if !GENERATED_KINDS.iter().any(|(k, _)| *k == row.kind) {
        return Err(error(StatusCode::BAD_REQUEST, format!("{} is a {}: only an API key, a login's password or a note can be rotated", row.label, row.kind)));
    }
    let rules = generate::rules(&body.rules).map_err(|e| error(StatusCode::BAD_REQUEST, e))?;
    Ok(Checked { auth, block_id, agent, reason, set, verify, row, rules })
}

/// The person approves the rotation once: both commands, and that the value changes. `Ok` is whether the person
/// let it go ahead without a prompt of its own; `Err` is the refusal to send, which is recorded.
async fn approve_rotation(state: &AppState, c: &Checked, cwd: Option<&str>) -> Result<bool, Response> {
    let key = grant_key(&c.agent, &c.set, &c.verify);
    let (store, id) = (state.identity_store.clone(), c.row.id.clone());
    let (k, who) = (key.clone(), c.agent.clone());
    let granted = tokio::task::spawn_blocking(move || vault::agent_off::yes_stands(&store, &who, &id, &k)).await.unwrap_or(false);
    if granted {
        return Ok(false);
    }
    let mut request = rotation_request(&c.agent, &c.row, shown_commands(&c.set, &c.verify), cwd.unwrap_or_default().to_string(), &c.reason);
    request.standing.push(super::vault_ask::grant(&c.row.id, &c.row.label, &key, c.row.created_at, c.row.updated_at));
    match super::shell_secrets::ask(state, &c.block_id, request, &format!("{} wants to rotate {}", c.agent, c.row.label)).await {
        Ended::Once => Ok(false),
        Ended::WentAhead => Ok(true),
        Ended::Always => {
            let (store, id, created, updated) = (state.identity_store.clone(), c.row.id.clone(), c.row.created_at, c.row.updated_at);
            let _ = tokio::task::spawn_blocking(move || store.vault_grant_add_unchanged(&id, &key, agentmux_common::time::now_ms(), created, updated)).await;
            Ok(false)
        }
        ended => {
            let outcome = ended.outcome();
            vault::record_line(&state.identity_store, vault::Line { entry_id: &c.row.id, label: &c.row.label, actor: &c.agent, action: ROTATED, target: &clip(&c.set), outcome, reason: &c.reason });
            super::vault_handlers::publish(state);
            Err(error(StatusCode::FORBIDDEN, format!("the person didn't allow it ({outcome}): nothing was changed")))
        }
    }
}

/// `POST /api/v1/vault/rotate`.
pub(crate) async fn handle_vault_rotate(State(state): State<AppState>, caller: Option<axum::Extension<super::caller::Caller>>, Json(body): Json<RotateBody>) -> Response {
    let checked = match check_rotation(&state, caller.as_deref(), &body) {
        Ok(c) => c,
        Err(refused) => return refused,
    };
    let went_ahead = match approve_rotation(&state, &checked, body.cwd.as_deref()).await {
        Ok(w) => w,
        Err(refused) => return refused,
    };
    let Checked { auth, block_id, agent, reason, set, verify, row, rules } = checked;

    // 1. The new value, pending.
    let value = match generate::generate(&rules) {
        Ok(v) => v,
        Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let (store, id, a) = (state.identity_store.clone(), row.id.clone(), agent.clone());
    let rotation = match tokio::task::spawn_blocking(move || versions::start_rotation(&store, &id, &value, &a)).await {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => return error(StatusCode::CONFLICT, e),
        Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };
    super::vault_handlers::publish(&state);

    // 2. set, with the pending value and the current one.
    let cwd = body.cwd.as_deref();
    let pending = format!("{}@pending", row.id);
    let set_env = HashMap::from([("NEW_SECRET".to_string(), pending.clone()), ("OLD_SECRET".to_string(), row.id.clone())]);
    let set_ran = run(&state, caller.as_deref(), &block_id, &auth, &agent, &set, cwd, set_env, &reason).await;
    // 3. verify, with the pending value.
    let verify_ran = match (&set_ran, verify.is_empty()) {
        (Ok(r), false) if r.ok() => Some(run(&state, caller.as_deref(), &block_id, &auth, &agent, &verify, cwd, HashMap::from([("NEW_SECRET".to_string(), pending)]), &reason).await),
        _ => None,
    };
    // A set that never started gave no service the value: it is dropped, not kept.
    // One that started and was stopped, or lost, may have: it is kept (step 2).
    if let Err(RunError { started: false, why }) = &set_ran {
        let (store, r) = (state.identity_store.clone(), rotation);
        let _ = tokio::task::spawn_blocking(move || versions::abandon_rotation(&store, &r)).await;
        vault::record_line(&state.identity_store, vault::Line { entry_id: &row.id, label: &row.label, actor: &agent, action: ROTATED, target: &clip(&set), outcome: "failed: set couldn't start", reason: &reason });
        super::vault_handlers::publish(&state);
        return Json(json!({
            "id": row.id,
            "label": row.label,
            "rotated": false,
            "failed_step": 2,
            "set": ran_json(&set_ran),
            "note": format!("set couldn't start ({why}), so nothing changed: the entry keeps its value and the new one was dropped."),
        }))
        .into_response();
    }
    let failed = step_failed(&set_ran, verify_ran.as_ref());

    // 4. Current on success; kept, marked, on failure.
    let (store, id, a) = (state.identity_store.clone(), row.id.clone(), agent.clone());
    let finished = tokio::task::spawn_blocking(move || versions::finish_rotation(&store, &id, &rotation, failed.map_or(Ok(()), Err), &a))
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
    let outcome = match (&failed, &finished) {
        (None, Ok(())) => "done".to_string(),
        (Some(step), _) => format!("failed at step {step}"),
        (None, Err(_)) => "failed: the entry changed meanwhile".to_string(),
    };
    vault::record_line(&state.identity_store, vault::Line { entry_id: &row.id, label: &row.label, actor: &agent, action: ROTATED, target: &clip(&set), outcome: &outcome, reason: &reason });
    super::vault_handlers::publish(&state);

    let rotated = failed.is_none() && finished.is_ok();
    let note = match (failed, &finished) {
        (None, Ok(())) => "Rotated: the entry holds the new value; the old one is kept 7 days (Terminal run can name it as id@previous).".to_string(),
        (Some(2), _) => "set failed, so the entry keeps its old value. The new one is kept 7 days as a version, marked \"rotation failed at step 2\", in case the service took it anyway.".to_string(),
        (Some(_), _) => "verify failed after set succeeded: the service may already hold the new value. The entry keeps its old value, and the new one is kept 7 days as a version, marked \"rotation failed at step 3\"; the person can put it in from the Vault pane.".to_string(),
        (None, Err(e)) => e.clone(),
    };
    let ran = (ran_json(&set_ran), verify_ran.as_ref().map(ran_json));
    let out = json!({ "id": row.id, "label": row.label, "rotated": rotated, "failed_step": failed, "set": ran.0, "verify": ran.1, "note": note });
    Json(super::vault_ask::with_approval(out, went_ahead)).into_response()
}

/// What a command did: its exit code and its last lines, already cleaned of the
/// values it was given.
#[derive(Debug)]
struct Ran {
    exit_code: Option<i32>,
    output: Vec<String>,
}

impl Ran {
    fn ok(&self) -> bool {
        self.exit_code == Some(0)
    }
}

/// Why a command has no exit code: it never started (nothing ran), or it started
/// and was stopped or lost track of (it may have done its work).
#[derive(Debug)]
struct RunError {
    started: bool,
    why: String,
}

/// The step a rotation failed at: 2 when `set` didn't succeed (it exited non-zero,
/// or was stopped or lost after it started), 3 when `verify` didn't; `None` when
/// both succeeded.
fn step_failed(set: &Result<Ran, RunError>, verify: Option<&Result<Ran, RunError>>) -> Option<u8> {
    if !set.as_ref().is_ok_and(Ran::ok) {
        return Some(2);
    }
    match verify {
        Some(v) if !v.as_ref().is_ok_and(Ran::ok) => Some(3),
        _ => None,
    }
}

fn ran_json(r: &Result<Ran, RunError>) -> Value {
    match r {
        Ok(r) => json!({ "exit_code": r.exit_code, "output": r.output }),
        Err(e) => json!({ "error": e.why, "started": e.started }),
    }
}

fn clip(s: &str) -> String {
    let mut out: String = s.chars().take(160).collect();
    if s.chars().count() > 160 {
        out.push('…');
    }
    out
}

/// Runs `cmd` as `Terminal` `run` would with `secrets`, approved with the
/// rotation, and waits for it to end.
#[allow(clippy::too_many_arguments)]
async fn run(
    state: &AppState,
    caller: Option<&super::caller::Caller>,
    block_id: &str,
    auth: &UiAutomationAuth,
    agent: &str,
    cmd: &str,
    cwd: Option<&str>,
    secrets: HashMap<String, String>,
    reason: &str,
) -> Result<Ran, RunError> {
    let not_started = |why: String| RunError { started: false, why };
    let req: ShellCreateRequest = serde_json::from_value(json!({
        "agent_block_id": block_id,
        "cmd": cmd,
        "cwd": cwd,
        "title": format!("rotate: {}", clip(cmd)),
        "auth": auth,
        "secrets": &secrets,
        "reason": reason,
    }))
    .map_err(|e| not_started(e.to_string()))?;
    let approved = super::shell_secrets::Preapproved { env: secrets };
    let resp = super::http_shell::create_shell(state.clone(), caller, req, Some(&approved)).await;
    let status = resp.status();
    // A success means the shell was spawned: from here on it may have run.
    let lost = |why: String| RunError { started: status.is_success(), why };
    let body = axum::body::to_bytes(resp.into_body(), 1 << 20).await.map_err(|e| lost(e.to_string()))?;
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    if !status.is_success() {
        return Err(not_started(v.get("error").and_then(Value::as_str).unwrap_or("the command couldn't start").to_string()));
    }
    let shell_id = v.get("shell_id").and_then(Value::as_str).ok_or_else(|| lost("srv lost track of the command".to_string()))?.to_string();
    let deadline = tokio::time::Instant::now() + COMMAND_WAIT;
    loop {
        if let Some(s) = state.shell_sessions.get_status_if_known(&shell_id).filter(|s| !s.running) {
            let output = s.tail.map(|t| t.lock().iter().cloned().collect()).unwrap_or_default();
            return Ok(Ran { exit_code: s.exit_code, output });
        }
        if tokio::time::Instant::now() >= deadline {
            state.shell_sessions.stop(&shell_id);
            return Err(RunError { started: true, why: format!("{} was still running after {} minutes, so it was stopped", clip(cmd), COMMAND_WAIT.as_secs() / 60) });
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

#[cfg(test)]
#[path = "vault_rotate_tests.rs"]
mod tests;
