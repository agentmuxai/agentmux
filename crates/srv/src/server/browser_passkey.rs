// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Browser` `passkey`: an agent signs in to a site with a passkey kept in the Vault, or registers one on an account
//! (docs/specs/SPEC_VAULT_AUTHENTICATOR_CODES_AND_PASSKEYS_2026_12_16.md §5).
//!
//! A passkey is used in steps the agent asks for, never as a standing capability:
//! - `signin` (with `entry` when the page could take more than one): srv finds the passkeys the pane's profile may use on the
//!   page's exact site, asks as for any use (the agent's reason is enough unless the person keeps the passkey behind a card),
//!   and hands the credential to the browser host, which holds it in a virtual authenticator for 30 seconds. The agent
//!   then clicks the site's own "sign in with a passkey" control.
//! - `register` (with `entry`, the login of the account): the host's authenticator keeps the credential the page makes for 120
//!   seconds and srv seals it as a new passkey entry. It asks the person unless the login is tagged `test-account`.
//! - `result`: how the step ended, once it has.
//!
//! A step ends by itself on the first credential made or asked for, or when its time runs out, and the authenticator is
//! removed: between steps a page finds nothing that answers. The key goes from the Vault to the host and nowhere else; the
//! agent is told which passkey was used or saved and what became of the step, never a key or an id.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::watch;

use agentmux_common::api_types::UiAutomationAuth;

use super::browser_actions::{note, How, Kind};
use super::browser_signin::{profile_of, NO_PERSONAL};
use super::ui_handlers::{err_response, proxy_value, target_block_id};
use super::AppState;
use crate::backend::vault::passkeys::{self, Registered, Where};
use crate::backend::vault::signins::PERSONAL;
use crate::backend::vault::uses::{Ended, UseRequest};
use crate::backend::vault::{self, login_tags, pace, record_line, Line};

const ANSWER_WAIT: Duration = Duration::from_secs(10 * 60);
const HOST_WAIT: Duration = Duration::from_secs(30);
/// How long the host holds the authenticator, per step.
const SIGNIN_SECONDS: u64 = 30;
const REGISTER_SECONDS: u64 = 120;
/// How long `result` waits for a step the host ends within [`REGISTER_SECONDS`].
const RESULT_WAIT: Duration = Duration::from_secs(REGISTER_SECONDS + 30);

#[derive(Debug, Deserialize)]
pub(crate) struct PasskeyRequest {
    auth: UiAutomationAuth,
    #[serde(default)]
    pane: Option<String>,
    /// `signin`, `register` or `result`.
    #[serde(default)]
    mode: Option<String>,
    /// For `signin`: the passkey, when the page could take more than one. For `register`: the login of the account.
    #[serde(default)]
    entry: Option<String>,
    /// Why the agent asks: one line of 8 to 300 characters, required for a step.
    #[serde(default)]
    reason: Option<String>,
}

/// How a step ended, as the agent is told: what it was, and whether it did what it was for.
type Told = Value;

/// The step armed on each pane, until its result is collected.
static STEPS: LazyLock<Mutex<HashMap<String, watch::Receiver<Option<Told>>>>> = LazyLock::new(Default::default);

/// What a step is about, settled before anything is asked.
struct Ctx {
    block_id: String,
    agent: String,
    agent_pane: String,
    profile: String,
    origin: String,
    reason: String,
}

/// What the step needs to finish, whichever way it ends.
struct Step {
    ctx: Ctx,
    register: bool,
    /// The passkey used, or the login registered on.
    entry: String,
    label: String,
    /// The user name of the login, for a new passkey's name.
    user: String,
    /// The passkey's use was counted against its pace, and is given back if nothing came of the step.
    counted_at: Option<i64>,
}

fn told(ok: bool, text: impl Into<String>) -> Told {
    json!({ "ok": ok, "text": text.into() })
}

/// The page's own origin, from the host: a passkey is for a secure site.
async fn page_origin(state: &AppState, block_id: &str) -> Result<String, Response> {
    let v = proxy_value(state, "page_url", json!({ "block_id": block_id }), HOST_WAIT).await.map_err(|(c, e)| err_response(c, e))?;
    let url = v.get("url").and_then(Value::as_str).unwrap_or("");
    let origin = agentmux_common::allowed_origins::target_origin(url).unwrap_or_default();
    let secure = origin.starts_with("https://") || passkeys::host_of(&origin).is_some_and(|h| h == "localhost");
    if !secure {
        return Err(err_response(StatusCode::BAD_REQUEST, "a passkey is used on a secure (https) site, and this page isn't one: nothing was armed".into()));
    }
    Ok(origin)
}

/// Who asks, for which pane and which page, before any passkey is looked at.
async fn context(state: &AppState, caller: Option<&crate::server::caller::Caller>, req: &PasskeyRequest, reason: String) -> Result<Ctx, Response> {
    let block_id = target_block_id(state, caller, &req.auth, req.pane.as_deref()).map_err(|(c, e)| err_response(c, e))?;
    let agent: String = req.auth.agent_id.chars().take(64).collect();
    let Some(block) = state.mstore.get::<crate::backend::obj::Block>(&block_id).ok().flatten() else {
        return Err(err_response(StatusCode::NOT_FOUND, format!("no pane {block_id}")));
    };
    let (profile, _incognito) = profile_of(&block);
    let agent_pane = super::vault_ask::agent_pane(state, caller, &req.auth);
    if profile == PERSONAL && super::browser_identity::in_container(state, &agent_pane) {
        return Err(err_response(StatusCode::FORBIDDEN, NO_PERSONAL.to_string()));
    }
    let origin = page_origin(state, &block_id).await?;
    Ok(Ctx { block_id, agent, agent_pane, profile, origin, reason })
}

fn noted(state: &AppState, ctx: &Ctx, how: How) {
    note(&ctx.block_id, &ctx.agent, Kind::Fill).detail("a passkey from the Vault").how(how).record(state);
}

/// Asks as every use of a Vault entry is asked: a plain use goes ahead on the agent's reason, anything else asks the person.
/// `Ok` when it may go ahead; the refusal is recorded and told.
async fn ask(state: &AppState, ctx: &Ctx, step: &Step, request: UseRequest, headline: &str) -> Result<(), Response> {
    let (ended, _) = super::vault_ask::ask(state, &ctx.block_id, request, ANSWER_WAIT, headline).await;
    if matches!(ended, Ended::Once | Ended::WentAhead | Ended::Always) {
        return Ok(());
    }
    let why = ended.refusal("nothing was armed");
    if ended != Ended::NeedsReason || pace::may_note_refusal(&ctx.agent) {
        record_line(&state.identity_store, Line { entry_id: &step.entry, label: &step.label, actor: &ctx.agent, action: passkeys::USED, target: &ctx.origin, outcome: ended.outcome(), reason: &ctx.reason });
        super::vault_handlers::publish(state);
    }
    let (how, code) = match ended {
        Ended::NoAnswer => (How::TimedOut, StatusCode::REQUEST_TIMEOUT),
        Ended::NeedsReason | Ended::WrongPlace | Ended::Off | Ended::OverPace(_) => (How::Refused(why.clone()), StatusCode::FORBIDDEN),
        _ => (How::Declined, StatusCode::FORBIDDEN),
    };
    noted(state, ctx, how);
    Err(err_response(code, why))
}

fn use_request(ctx: &Ctx, step: &Step, field: &str) -> UseRequest {
    UseRequest {
        id: uuid::Uuid::new_v4().to_string(),
        agent: ctx.agent.clone(),
        block_id: ctx.agent_pane.clone(),
        entry_id: step.entry.clone(),
        entry_label: step.label.clone(),
        what: if step.register { "passkey registration".to_string() } else { "passkey sign-in".to_string() },
        origin: ctx.origin.clone(),
        field: field.to_string(),
        agent_reason: ctx.reason.clone(),
        requested_ms: agentmux_common::time::now_ms_u64(),
        ..Default::default()
    }
}

/// `POST /api/v1/ui/browser/passkey`.
pub(crate) async fn handle_passkey(State(state): State<AppState>, caller: Option<axum::Extension<crate::server::caller::Caller>>, Json(req): Json<PasskeyRequest>) -> Response {
    let mode = req.mode.as_deref().map(|m| m.trim().to_ascii_lowercase()).unwrap_or_default();
    if mode == "result" {
        return result(&state, caller.as_deref(), &req).await;
    }
    if !matches!(mode.as_str(), "signin" | "register") {
        return err_response(StatusCode::BAD_REQUEST, "mode is signin (use a saved passkey), register (make one on an account) or result (how the step ended)".into());
    }
    let reason = match vault::history::require_reason(req.reason.as_deref()) {
        Ok(r) => r,
        Err(e) => return err_response(StatusCode::BAD_REQUEST, e),
    };
    let ctx = match context(&state, caller.as_deref(), &req, reason).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    if STEPS.lock().get(&ctx.block_id).is_some_and(|rx| rx.borrow().is_none()) {
        return err_response(StatusCode::CONFLICT, "a passkey step is already armed on this pane: call mode result for it first".into());
    }
    let started = if mode == "register" { start_register(&state, ctx, req.entry.as_deref()).await } else { start_signin(&state, ctx, req.entry.as_deref()).await };
    match started {
        Ok(armed) => (StatusCode::OK, Json(armed)).into_response(),
        Err(refused) => refused,
    }
}

/// What the agent is told once a step is armed.
fn armed_note(register: bool, label: &str, seconds: u64) -> Value {
    let what = if register {
        format!("Armed for {seconds} seconds: click the site's own button that creates a passkey now, then call Browser passkey with mode result. The passkey will be saved in the Vault; you never see its key.")
    } else {
        format!("Armed for {seconds} seconds with the passkey {label}: click the site's own sign-in-with-a-passkey button now, then call Browser passkey with mode result to see whether the site asked for it. You never see its key.")
    };
    json!({ "ok": true, "data": { "armed": true, "seconds": seconds, "note": what } })
}

async fn start_signin(state: &AppState, ctx: Ctx, entry: Option<&str>) -> Result<Value, Response> {
    let (store, profile, origin, agent) = (state.identity_store.clone(), ctx.profile.clone(), ctx.origin.clone(), ctx.agent.clone());
    let offers = tokio::task::spawn_blocking(move || passkeys::offered_for_agent(&store, &profile, &origin, &agent))
        .await
        .unwrap_or_else(|e| Err(e.to_string()))
        .map_err(|e| err_response(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let offer = passkeys::choose(offers, entry).map_err(|e| {
        noted(state, &ctx, How::Refused(e.clone()));
        err_response(StatusCode::BAD_REQUEST, e)
    })?;
    let mut step = Step { ctx, register: false, entry: offer.id.clone(), label: offer.label.clone(), user: offer.username.clone(), counted_at: None };
    let mut request = use_request(&step.ctx, &step, &offer.username);
    request.kind = passkeys::KIND.to_string();
    request.passkey = true;
    request.reason = format!("{} hasn't used this passkey on {} before", step.ctx.agent, step.ctx.origin);
    let headline = format!("{} wants to sign in to {} with a passkey", step.ctx.agent, step.ctx.origin);
    ask(state, &step.ctx, &step, request, &headline).await?;
    let now = agentmux_common::time::now_ms();
    passkeys::use_pace().admit(&step.entry, now).map_err(|why| {
        record_line(&state.identity_store, Line { entry_id: &step.entry, label: &step.label, actor: &step.ctx.agent, action: passkeys::USED, target: &step.ctx.origin, outcome: "refused: pace", reason: &step.ctx.reason });
        noted(state, &step.ctx, How::Refused(why.clone()));
        err_response(StatusCode::TOO_MANY_REQUESTS, why)
    })?;
    step.counted_at = Some(now);
    let (store, id) = (state.identity_store.clone(), step.entry.clone());
    let loaded = match tokio::task::spawn_blocking(move || passkeys::load(&store, &id)).await.unwrap_or_else(|e| Err(e.to_string())) {
        Ok(l) => l,
        Err(e) => return Err(given_back(state, &step, StatusCode::INTERNAL_SERVER_ERROR, e)),
    };
    let body = json!({ "block_id": step.ctx.block_id, "mode": "signin", "credentials": [loaded.body], "seconds": SIGNIN_SECONDS });
    arm(state, step, body, SIGNIN_SECONDS).await
}

async fn start_register(state: &AppState, ctx: Ctx, entry: Option<&str>) -> Result<Value, Response> {
    let Some(entry) = entry.map(str::trim).filter(|e| !e.is_empty()) else {
        return Err(err_response(StatusCode::BAD_REQUEST, "name the login of the account the passkey is for (entry): Vault list shows the logins you may use".into()));
    };
    let (store, agent, id, profile) = (state.identity_store.clone(), ctx.agent.clone(), entry.to_string(), ctx.profile.clone());
    // Both before anyone is asked and before the browser makes a key: the login, and a Vault the key can be kept in.
    let row = tokio::task::spawn_blocking(move || passkeys::login_for(&store, &id, &agent).and_then(|row| passkeys::may_keep(&store, &profile, &agent).map(|()| row)))
        .await
        .unwrap_or_else(|e| Err(e.to_string()))
        .map_err(|e| err_response(StatusCode::BAD_REQUEST, e))?;
    if row.kind != "login" || !login_tags::own_origins(&row).iter().any(|o| vault::signins::same_site(o, &ctx.origin)) {
        let why = format!("{} is not a login saved for {}: a passkey is made only for an account whose login is saved for this site (record the site with Vault update first)", row.id, ctx.origin);
        noted(state, &ctx, How::Refused(why.clone()));
        return Err(err_response(StatusCode::BAD_REQUEST, why));
    }
    let user = vault::signins::fields_of(&row).get("username").cloned().unwrap_or_default();
    let test = login_tags::is_test_account(&row);
    let step = Step { ctx, register: true, entry: row.id.clone(), label: row.label.clone(), user, counted_at: None };
    let mut request = use_request(&step.ctx, &step, &vault::signins::mask(&step.user));
    request.kind = "login".to_string();
    // A passkey changes how the account can be signed into: the person is asked, unless the login is a throwaway test account.
    request.silence_is_no = !test;
    request.reason = if test { "a test account".to_string() } else { "a passkey is another way to sign in to this account, and the Vault would keep its key".to_string() };
    let headline = format!("{} wants to register a passkey on {}", step.ctx.agent, step.ctx.origin);
    ask(state, &step.ctx, &step, request, &headline).await?;
    pace::admit(&step.ctx.agent, &[pace::Act::New]).map_err(|why| {
        noted(state, &step.ctx, How::Refused(why.clone()));
        err_response(StatusCode::TOO_MANY_REQUESTS, why)
    })?;
    let body = json!({ "block_id": step.ctx.block_id, "mode": "register", "credentials": [], "seconds": REGISTER_SECONDS });
    arm(state, step, body, REGISTER_SECONDS).await
}

/// Gives back what a step that never armed had counted, and tells the agent why.
fn given_back(state: &AppState, step: &Step, code: StatusCode, why: String) -> Response {
    if let Some(at) = step.counted_at {
        passkeys::use_pace().refund(&step.entry, at);
    }
    if step.register {
        pace::refund(&step.ctx.agent, &[pace::Act::New]);
    }
    noted(state, &step.ctx, How::Refused(why.chars().take(160).collect()));
    err_response(code, why)
}

/// Arms the host, and leaves the step's end to a task that outlives this call.
async fn arm(state: &AppState, step: Step, body: Value, seconds: u64) -> Result<Value, Response> {
    // The question can wait minutes: the page is read again before the pane's authenticator is turned on.
    if !matches!(page_origin(state, &step.ctx.block_id).await, Ok(now) if now == step.ctx.origin) {
        let why = format!("the page left {} while the passkey step was being approved, so nothing was armed", step.ctx.origin);
        return Err(given_back(state, &step, StatusCode::CONFLICT, why));
    }
    if let Err((code, e)) = proxy_value(state, "passkey_arm", body, HOST_WAIT).await {
        return Err(given_back(state, &step, code, e));
    }
    noted(state, &step.ctx, How::Allowed);
    let out = armed_note(step.register, &step.label, seconds);
    let (tx, rx) = watch::channel(None);
    STEPS.lock().insert(step.ctx.block_id.clone(), rx);
    tokio::spawn(settle(state.clone(), step, tx));
    Ok(out)
}

/// The end of a step: what the host says became of it, kept in the Vault, and what the agent will be told.
async fn settle(state: AppState, step: Step, tx: watch::Sender<Option<Told>>) {
    let ended = proxy_value(&state, "passkey_wait", json!({ "block_id": step.ctx.block_id }), RESULT_WAIT).await;
    let outcome = match ended {
        Ok(v) => finish(&state, &step, &v).await,
        Err((_, e)) => told(false, format!("the browser lost the step ({e}): check the page, and whether the passkey was saved")),
    };
    let _ = tx.send(Some(outcome));
}

fn outcome_line(state: &AppState, step: &Step, outcome: &str) {
    record_line(&state.identity_store, Line { entry_id: &step.entry, label: &step.label, actor: &step.ctx.agent, action: passkeys::USED, target: &step.ctx.origin, outcome, reason: &step.ctx.reason });
    super::vault_handlers::publish(state);
}

async fn finish(state: &AppState, step: &Step, v: &Value) -> Told {
    let outcome = v.get("outcome").and_then(Value::as_str).unwrap_or("");
    match (outcome, step.register) {
        ("asserted", false) => {
            let count = v.get("sign_count").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()).unwrap_or(0);
            let (store, id) = (state.identity_store.clone(), step.entry.clone());
            let _ = tokio::task::spawn_blocking(move || passkeys::record_use(&store, &id, count)).await;
            outcome_line(state, step, "done: the site asked the passkey for a signature");
            told(true, format!("The site asked the passkey {} for a signature. Take a snapshot to see whether it signed you in.", step.label))
        }
        ("registered", true) => save(state, step, v.get("credential").unwrap_or(&Value::Null)).await,
        ("timeout", _) => {
            if let Some(at) = step.counted_at {
                passkeys::use_pace().refund(&step.entry, at);
            }
            if step.register {
                pace::refund(&step.ctx.agent, &[pace::Act::New]);
            }
            let what = if step.register { "the page made no passkey" } else { "the page didn't ask for the passkey" };
            if !step.register {
                outcome_line(state, step, "nothing happened: the page didn't ask for it");
            }
            told(false, format!("Nothing happened: {what} before the step's time ran out, and the authenticator was removed. Click the site's passkey button right after arming, or arm again."))
        }
        (_, _) => {
            let why = v.get("why").and_then(Value::as_str).unwrap_or("the step could not go on");
            if !step.register {
                outcome_line(state, step, "failed");
            }
            told(false, format!("The step ended without a result: {why}. Nothing was kept."))
        }
    }
}

/// Seals the credential the page made as a new passkey entry.
async fn save(state: &AppState, step: &Step, credential: &Value) -> Told {
    let made = match Registered::from_host(credential) {
        Ok(r) => r,
        Err(e) => return told(false, e),
    };
    let (store, agent, reason) = (state.identity_store.clone(), step.ctx.agent.clone(), step.ctx.reason.clone());
    let (origin, profile, label, user) = (step.ctx.origin.clone(), step.ctx.profile.clone(), step.label.clone(), step.user.clone());
    let saved = tokio::task::spawn_blocking(move || {
        let w = Where { origin: &origin, profile: &profile, login_label: &label, login_user: &user };
        passkeys::save_registered(&store, &agent, &reason, &w, &made)
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()));
    match saved {
        Ok((id, label)) => {
            super::vault_handlers::publish(state);
            told(true, format!("A passkey was saved in the Vault as {label} ({id}); you never see its key. Keep at least one other way into the account, such as its password with a one-time code key or a recovery code. Browser passkey with mode signin uses it."))
        }
        Err(e) => told(false, format!("the site made a passkey but it was not kept: {e}")),
    }
}

/// `mode: result`: how the step on this pane ended, waiting for it if it has not.
async fn result(state: &AppState, caller: Option<&crate::server::caller::Caller>, req: &PasskeyRequest) -> Response {
    let block_id = match target_block_id(state, caller, &req.auth, req.pane.as_deref()) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    let Some(mut rx) = STEPS.lock().get(&block_id).cloned() else {
        return err_response(StatusCode::NOT_FOUND, "no passkey step was armed on this pane: Browser passkey with mode signin or register arms one".into());
    };
    let waited = tokio::time::timeout(RESULT_WAIT, rx.wait_for(|t| t.is_some())).await;
    let out = match waited {
        Ok(Ok(t)) => t.clone().unwrap_or(Value::Null),
        _ => told(false, "the step didn't end in time"),
    };
    STEPS.lock().remove(&block_id);
    let ok = out.get("ok").and_then(Value::as_bool).unwrap_or(false);
    let text = out.get("text").and_then(Value::as_str).unwrap_or("").to_string();
    (StatusCode::OK, Json(json!({ "ok": true, "data": { "done": ok, "note": text } }))).into_response()
}

#[cfg(test)]
#[path = "browser_passkey_tests.rs"]
mod tests;
