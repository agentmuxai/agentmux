// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The routes behind `Desktop` (docs/specs/SPEC_DESKTOP_DRIVING_2026_10_20.md
//! §5.4–5.10, §6). srv is the single gate: the MCP tool asks `authorize`
//! before it looks at or touches a native app, and srv answers from the
//! grants, the blocklist, the limits and the Stop flag in
//! `backend::desktop_gate`. The user's answers (a prompt, Stop) come only
//! through the host (`/api/v1/host/desktop_request`, `/desktop_stop`), which
//! agents can't impersonate.

use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use agentmux_common::time::now_ms_u64;
use agentmux_common::api_types::{
    DesktopAuthorizeRequest, DesktopPolicyRequest, DesktopRecordRequest, DesktopReleaseRequest, DesktopWindowRef,
};

use crate::backend::desktop_gate::{self as gate, Check, DesktopEvent};
use crate::backend::rpc_types::*;
use crate::backend::wconfig::SettingsType;
use crate::server::AppState;

use super::desktop_group::{self as group, Settled};
use super::takeover;
use super::*;

/// Actions `authorize` is asked about.
const ACTIONS: &[&str] = &["look", "click", "scroll", "drag", "type", "key", "wait"];

static ASKING: Mutex<Option<crate::backend::user_attention::Asking>> = Mutex::new(None);

/// What a desktop-control request was filed for, by the request's id: the agent, its pane, the app
/// and the minutes, which the countdown's end turns into the grant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GrantTarget {
    /// The asking agent's uid, to leave out one that withdrew its ask.
    pub uid: String,
    pub agent: String,
    pub block_id: String,
    pub app: String,
    pub minutes: u64,
}

static TARGETS: Mutex<Vec<(String, GrantTarget)>> = Mutex::new(Vec::new());

/// The most targets remembered at once.
const MAX_TARGETS: usize = 64;

/// Remember that `request_id` was asked for by this agent in this pane. Agents that join the
/// request each leave their own, so each gets its grant when the countdown ends.
pub(crate) fn remember_target(request_id: &str, target: GrantTarget) {
    let mut t = TARGETS.lock().unwrap_or_else(|e| e.into_inner());
    // A request that ended without running (denied, vetoed, withdrawn) leaves no use for its entries.
    t.retain(|(id, _)| crate::backend::sensitive_requests::registry().get(id).is_some_and(|r| r.status.is_open()));
    if t.iter().any(|(id, x)| id == request_id && x.agent == target.agent && x.block_id == target.block_id) {
        return;
    }
    if t.len() >= MAX_TARGETS {
        t.remove(0);
    }
    t.push((request_id.to_string(), target));
}

/// The person pressed Stop on the agent in `block_id`: nothing already asked for may bring its
/// access back.
pub(super) fn forget_pane(block_id: &str) {
    TARGETS.lock().unwrap_or_else(|e| e.into_inner()).retain(|(_, t)| t.block_id != block_id);
}

/// Everything remembered for `request_id`, taken.
pub(crate) fn take_targets(request_id: &str) -> Vec<GrantTarget> {
    let mut t = TARGETS.lock().unwrap_or_else(|e| e.into_inner());
    let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut *t).into_iter().partition(|(id, _)| id == request_id);
    *t = rest;
    mine.into_iter().map(|(_, x)| x).collect()
}

/// The open request this agent already asked for to control `app` from this pane, if it still waits.
/// Asking again while it does answers the same, without a new audit row for each call.
fn open_ask(uid: &str, agent: &str, block_id: &str, app: &str) -> Option<String> {
    let t = TARGETS.lock().unwrap_or_else(|e| e.into_inner());
    t.iter()
        .filter(|(_, x)| x.uid == uid && x.agent == agent && x.block_id == block_id && x.app == app)
        .map(|(id, _)| id)
        .find(|id| crate::backend::sensitive_requests::registry().get(id).is_some_and(|r| r.status.is_open() && r.asked_by(uid)))
        .cloned()
}

/// The targets of agents that still ask: one that withdrew while the others' request went on is
/// left out.
fn still_asking(targets: Vec<GrantTarget>, request: Option<&crate::backend::sensitive_requests::Request>) -> Vec<GrantTarget> {
    let askers = request.map(|r| r.askers()).unwrap_or_default();
    targets.into_iter().filter(|t| askers.contains(&t.uid.as_str())).collect()
}

/// The grants a countdown that ended unvetoed makes (one for each agent that asked), and the audit
/// lines saying who approved them.
pub(crate) fn grant_after_countdown(state: &AppState, request_id: &str, approver: Option<&str>) -> Result<(), String> {
    let targets = take_targets(request_id);
    if targets.is_empty() {
        return Err("the app this request was for is no longer known; ask again".to_string());
    }
    // The person's master switch and their Stop still win: nothing is granted while it is off.
    if !policy(state).enabled {
        return Err(OFF.to_string());
    }
    let targets = still_asking(targets, crate::backend::sensitive_requests::registry().get(request_id).as_ref());
    if targets.is_empty() {
        return Err("everyone who asked has withdrawn or been stopped".to_string());
    }
    for t in targets {
        gate::with_gate(|g| g.grant(&t.agent, &t.block_id, &t.app, Some(t.minutes), now_ms_u64()));
        gate::audit(&json!({
            "ts_ms": now_ms_u64(),
            "agent": t.agent,
            "app": t.app,
            "action": "grant",
            "decision": "granted",
            "details": { "by": approver.map_or_else(|| "no super agent".to_string(), |a| crate::backend::rpc::actor::Actor::Agent(a.to_string()).label()), "minutes": t.minutes, "request": request_id },
        }));
    }
    publish(state);
    Ok(())
}

pub fn register(engine: &Arc<WshRpcEngine>, _state: &AppState) {
    engine.register_typed(COMMAND_APP_DESKTOP, move |_req: Option<NoArgsReq>, _ctx| async move {
        Ok::<_, String>(snapshot())
    });
}

fn snapshot() -> DesktopEvent {
    let mut event = gate::with_gate(|g| g.event(now_ms_u64()));
    event.takeover = takeover::view();
    event
}

/// Tell every window what is waiting and what is granted, and ask for the
/// user's attention while a prompt is open.
pub(super) fn publish(state: &AppState) {
    let event = snapshot();
    let mut asking = ASKING.lock().unwrap_or_else(|e| e.into_inner());
    *asking = event.requests.first().map(|r| {
        crate::backend::user_attention::Asking::start(
            &state.broker,
            &state.mstore,
            "",
            "desktop",
            &match r.takeover {
                Some(_) => format!("{} asks for full control of this computer", r.agent),
                None => format!("{} asks to control {}", r.agent, r.app),
            },
        )
    });
    drop(asking);
    state.broker.publish_event::<crate::backend::mps_events::AppDesktop>(&event, vec![], 0);
}

/// The uid of the agent that is calling: from its token, else from the running agent of that name.
fn asker_uid(caller: Option<&axum::Extension<crate::server::caller::Caller>>, agent: &str) -> String {
    caller
        .map(|c| &c.0)
        .and_then(crate::server::caller::Caller::uid)
        .map(str::to_string)
        .or_else(|| crate::backend::reactive::get_global_handler().get_agent(agent).and_then(|r| r.uid))
        .unwrap_or_default()
}

/// A request of a call that asked for several apps has ended. Records how, and returns whether the
/// request belongs to such a call, so its own note is not sent: when the last one ends, the agent is
/// told once about all of them.
pub(crate) fn settled(request: &crate::backend::sensitive_requests::Request, outcome: Settled) -> bool {
    // A request that another agent joined, or that the call's agent withdrew, sends its own note to every asker.
    let (held, done) = group::settle_member(&request.id, outcome, &request.askers(), &group::request_is_open);
    if let Some((block_id, said)) = done {
        tell(&block_id, &said);
    }
    held
}

/// Whether the notes about this request's progress (approved, counting down) are left out, because
/// its call asked for several apps and says it once at the end.
pub(crate) fn holds_progress_notes(request: &crate::backend::sensitive_requests::Request) -> bool {
    group::holds(request)
}

/// Tell the agent in pane `block_id` something, as an `[AgentMux]` note.
pub(super) fn tell(block_id: &str, text: &str) {
    let handler = crate::backend::reactive::get_global_handler();
    let Some(target) = handler
        .list_agents()
        .into_iter()
        .find(|r| r.block_id == block_id)
        .map(|r| r.uid.unwrap_or(r.agent_id))
    else {
        return;
    };
    let _ = handler.deliver_system_note(&target, text);
}

pub(super) struct Policy {
    pub(super) enabled: bool,
    pub(super) added: Vec<String>,
    pub(super) allowed: Vec<String>,
    grant_minutes: u64,
}

fn names(settings: &SettingsType, key: &str) -> Vec<String> {
    settings
        .extra
        .get(key)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default()
}

pub(super) fn policy(state: &AppState) -> Policy {
    let settings = state.config_watcher.get_settings();
    Policy {
        enabled: settings.extra.get(gate::SETTING_ENABLED).and_then(Value::as_bool).unwrap_or(false),
        added: names(&settings, gate::SETTING_BLOCKLIST),
        allowed: names(&settings, gate::SETTING_ALLOWLIST),
        grant_minutes: settings
            .extra
            .get(gate::SETTING_GRANT_MINUTES)
            .and_then(Value::as_u64)
            .filter(|m| (1..=24 * 60).contains(m))
            .unwrap_or(gate::DEFAULT_GRANT_MINUTES),
    }
}

pub(super) const OFF: &str = "Desktop driving is off. The user turns it on in Settings > Agents > Desktop driving; until they do, nothing is captured or controlled.";

pub(super) fn caller_block(
    state: &AppState,
    caller: Option<&axum::Extension<crate::server::caller::Caller>>,
    auth: &agentmux_common::api_types::UiAutomationAuth,
) -> Result<String, Response> {
    crate::server::ui_handlers::verified_block_id(state, caller.map(|c| &c.0), auth)
        .map_err(|e| (StatusCode::UNAUTHORIZED, Json(json!({ "error": e }))).into_response())
}

fn audit_line(agent: &str, w: &DesktopWindowRef, action: &str, decision: &str, extra: Value) {
    gate::audit(&json!({
        "ts_ms": now_ms_u64(),
        "agent": agent,
        "app": gate::app_key(&w.app),
        "window": w.id,
        "action": action,
        "decision": decision,
        "details": extra,
    }));
}

fn reply(status: &str, message: &str) -> Response {
    Json(json!({ "status": status, "message": message })).into_response()
}

/// `POST /api/v1/agent/desktop/policy`: whether `Desktop` is on, and each
/// listed window's state (`blocked` with a reason, or `granted`).
pub(crate) async fn handle_policy(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<DesktopPolicyRequest>,
) -> Response {
    let block_id = match caller_block(&state, caller.as_ref(), &req.auth) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let p = policy(&state);
    let agent = req.auth.agent_id.as_str();
    let now = now_ms_u64();
    let windows: Vec<Value> = req
        .windows
        .iter()
        .map(|w| {
            let blocked = gate::blocked_reason(&w.app, &w.title, &p.added, &p.allowed);
            let granted = blocked.is_none() && gate::with_gate(|g| g.has_grant(agent, &block_id, &gate::app_key(&w.app), now));
            // The skill for this app, if the catalog has one: a pointer for the agent to read, never a grant.
            let skill = crate::backend::computer_use_skill::skill_for_executable(&state.identity_store, "windows", &w.app);
            json!({ "id": w.id, "blocked": blocked, "granted": granted, "skill": skill })
        })
        .collect();
    Json(json!({ "enabled": p.enabled, "windows": windows })).into_response()
}

/// The call has asked for all it will: its pane gets the one note for the group.
fn seal_call(group_id: Option<&str>, uid: &str, block_id: &str) -> Response {
    let Some(call) = group_id.filter(|c| !c.is_empty() && c.len() <= 64) else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "seal needs the call's group id" }))).into_response();
    };
    if let Some((pane, said)) = group::seal(&group::key(uid, block_id, call), &group::request_is_open) {
        tell(&pane, &said);
    }
    reply("sealed", "")
}

/// `POST /api/v1/agent/desktop/authorize`: may this agent do `action` on that
/// window now? Waits while the user is asked.
pub(crate) async fn handle_authorize(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<DesktopAuthorizeRequest>,
) -> Response {
    let block_id = match caller_block(&state, caller.as_ref(), &req.auth) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let agent = req.auth.agent_id.clone();
    let w = &req.window;
    if req.action == "seal" {
        return seal_call(req.group.as_deref(), &asker_uid(caller.as_ref(), &agent), &block_id);
    }
    if !ACTIONS.contains(&req.action.as_str()) {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": format!("unknown desktop action {:?}", req.action) }))).into_response();
    }
    let p = policy(&state);
    if !p.enabled {
        return reply("refused", OFF);
    }
    if let Some(why) = gate::blocked_reason(&w.app, &w.title, &p.added, &p.allowed) {
        audit_line(&agent, w, &req.action, "refused:blocked", json!({ "why": why }));
        return reply("refused", &format!("{} can't be controlled: {why}.", gate::app_key(&w.app)));
    }
    let app = gate::app_key(&w.app);
    // While anyone holds full control nothing is asked: the person couldn't answer.
    if let Some(held) = takeover::authorize(&agent, &block_id, &app).await {
        return match held {
            Ok(mark) => Json(json!({ "status": "allow", "grant_id": "takeover", "mark": mark, "message": "" })).into_response(),
            Err(why) => reply("refused", &why),
        };
    }
    // At most a few spins, while TooFast waits half a second. Ask never waits
    // for the user here: the call answers `pending` at once, so the agent stays
    // free for the user's messages, and the answer comes as an [AgentMux] note.
    for _ in 0..8 {
        match gate::with_gate(|g| g.check(&agent, &block_id, &app, now_ms_u64())) {
            Check::Allow { grant_id } => {
                return Json(json!({ "status": "allow", "grant_id": grant_id, "message": "" })).into_response();
            }
            Check::Stopped => {
                audit_line(&agent, w, &req.action, "stopped", Value::Null);
                return reply("stopped", "The user pressed Stop. Don't carry on with this app; ask them what they want.");
            }
            Check::Denied => {
                audit_line(&agent, w, &req.action, "denied", Value::Null);
                return reply("denied", &format!("The user said no to controlling {app}. Don't ask again this session."));
            }
            Check::TooFast { wait_ms } => tokio::time::sleep(std::time::Duration::from_millis(wait_ms)).await,
            Check::Ask => {
                // Asked for like any sensitive operation: the super agent decides and the person
                // can veto the countdown. Asking again for the same thing joins the open request.
                let uid = asker_uid(caller.as_ref(), &agent);
                if uid.is_empty() {
                    return reply("refused", "This needs the agent's own token to ask for.");
                }
                // The grant is for the app, not a window, so the request is too: asking again for
                // another window, or after its title changed, joins it. The title is only context.
                if let Some(open) = open_ask(&uid, &agent, &block_id, &app) {
                    // Another window of an app this call already asked for: its answer is in the call's one note.
                    let in_call = req.group.as_deref().is_some_and(|call| group::in_group(&group::key(&uid, &block_id, call), &open));
                    let message = pending_message(&app, if in_call { "it is already asked for in this call" } else { "it is already asked for" });
                    return Json(json!({ "status": "pending", "message": message, "grouped": in_call })).into_response();
                }
                let title: String = w.title.chars().take(80).collect();
                let facts = grant_facts(&agent, &app, p.grant_minutes);
                let reason = format!("control {app} (window: {title}) for the user");
                return match crate::server::sensitive_handlers::file_request(&state, &uid, &agent, "desktop_control_grant", &facts, &reason).await {
                    Ok(filed) => {
                        let id = filed["id"].as_str().unwrap_or_default().to_string();
                        remember_target(&id, GrantTarget { uid: uid.clone(), agent: agent.clone(), block_id: block_id.clone(), app: app.clone(), minutes: p.grant_minutes });
                        audit_line(&agent, w, &req.action, "asked", json!({ "request": id }));
                        let review = filed["review"].as_str().unwrap_or("");
                        // A request another agent already asked for, and that this one joined, keeps its notes to
                        // every asker: it is not part of this call's group.
                        let joined = filed["joined"].as_bool() == Some(true);
                        let added = req.group.as_deref().filter(|_| !joined).map(|call| {
                            let key = group::key(&uid, &block_id, call);
                            let added = group::add(&key, &block_id, &id, &app);
                            (key, added)
                        });
                        let grouped = added.as_ref().is_some_and(|(_, a)| a.grouped());
                        if let Some((key, group::Added::Created)) = added {
                            start_group_deadline(state.clone(), key);
                        }
                        let message = if grouped { grouped_pending_message(&app, review) } else { pending_message(&app, review) };
                        Json(json!({ "status": "pending", "message": message, "grouped": grouped })).into_response()
                    }
                    Err(e) => reply("refused", &e),
                };
            }
        }
    }
    reply("refused", "Couldn't get a slot to act; try again.")
}

/// What a desktop-control request is about. The agent is one of the facts, so each agent's ask is a request of its
/// own: the super agent and the person decide on the agent they are told about.
fn grant_facts(agent: &str, app: &str, minutes: u64) -> std::collections::BTreeMap<String, String> {
    std::collections::BTreeMap::from([("agent".to_string(), agent.to_string()), ("scope".to_string(), format!("{app} for {minutes} minutes"))])
}

/// What a call that asked answers.
fn pending_message(app: &str, review: &str) -> String {
    format!(
        "Asked for permission to control {app} as a sensitive operation ({review}); nothing was done yet. If the \
         super agent approves, the person sees a countdown and can veto it. Don't wait for it: carry on with other \
         work or end your turn. An [AgentMux] note brings the answer, then call Desktop again."
    )
}

/// End a call's group when its time is up, so a request that ends in a way nothing reported can't
/// hold its agent's notes back: the agent is told what is known, and what is still waiting sends its
/// own note.
fn start_group_deadline(_state: AppState, key: String) {
    tokio::spawn(async move {
        tokio::time::sleep(group::GROUP_TTL).await;
        if let Some((block_id, said)) = group::flush(&key, &group::request_is_open) {
            tell(&block_id, &said);
        }
    });
}

/// What a call that asked for several apps answers for each app that had to be asked.
fn grouped_pending_message(app: &str, review: &str) -> String {
    format!("Asked for permission to control {app} as a sensitive operation ({review}); nothing was done yet.")
}

/// `POST /api/v1/agent/desktop/record`: what an authorized action did.
pub(crate) async fn handle_record(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<DesktopRecordRequest>,
) -> Response {
    if let Err(r) = caller_block(&state, caller.as_ref(), &req.auth) {
        return r;
    }
    gate::audit(&json!({
        "ts_ms": now_ms_u64(),
        "agent": req.auth.agent_id,
        "app": gate::app_key(&req.window.app),
        "window": req.window.id,
        "action": req.action,
        "grant": req.grant_id,
        "result": req.result,
        "details": req.details,
    }));
    publish(&state);
    // A grant's `active` ("Driving", not "May drive") is decided when the event
    // is published, so publish again once it lapses; nothing else would until
    // the next action (#5334). Extra ones from a burst of
    // actions are harmless: each reads the gate as it is then.
    let later = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(gate::DRIVING_SHOWN_MS + 250)).await;
        publish(&later);
    });
    Json(json!({ "ok": true })).into_response()
}

/// `POST /api/v1/agent/desktop/release`: the agent gives its grant back.
pub(crate) async fn handle_release(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<DesktopReleaseRequest>,
) -> Response {
    let block_id = match caller_block(&state, caller.as_ref(), &req.auth) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let app = gate::app_key(&req.window.app);
    let released = gate::with_gate(|g| g.release(&req.auth.agent_id, &block_id, &app));
    if released {
        audit_line(&req.auth.agent_id, &req.window, "release", "released", Value::Null);
        publish(&state);
    }
    Json(json!({ "released": released })).into_response()
}

#[derive(Debug, serde::Deserialize)]
pub(crate) struct HostDesktopStop {
    block_id: String,
}

fn host_only() -> Response {
    (StatusCode::FORBIDDEN, Json(json!({ "ok": false, "error": "only the AgentMux host can answer a desktop request" }))).into_response()
}

/// `POST /api/v1/host/desktop_request`: the user's answer to a prompt, relayed
/// by the CEF host with its own token. The instance auth key, which every
/// agent has, isn't enough.
pub(crate) async fn handle_host_request(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(body): Json<gate::DesktopAnswer>,
) -> Response {
    if !crate::server::ui_handlers::from_host(&state, &headers).await {
        return host_only();
    }
    let minutes = policy(&state).grant_minutes;
    match gate::with_gate(|g| g.answer(&body.id, body.choice, now_ms_u64(), minutes)) {
        Ok(full_control) => {
            if let Some(request) = full_control {
                takeover::answered(&state, &request, body.choice, body.host_pid);
            }
            publish(&state);
            Json(json!({ "ok": true })).into_response()
        }
        Err(e) => (StatusCode::CONFLICT, Json(json!({ "ok": false, "error": e }))).into_response(),
    }
}

/// `POST /api/v1/host/desktop_stop`: the user's Stop on the agent in a pane.
pub(crate) async fn handle_host_stop(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(body): Json<HostDesktopStop>,
) -> Response {
    if !crate::server::ui_handlers::from_host(&state, &headers).await {
        return host_only();
    }
    takeover::end_for_pane(&body.block_id, agentmux_takeover::rules::EndReason::Stopped);
    let revoked = gate::with_gate(|g| g.stop(&body.block_id));
    forget_pane(&body.block_id);
    publish(&state);
    gate::audit(&json!({ "ts_ms": now_ms_u64(), "action": "stop", "decision": "stopped", "block": body.block_id, "revoked": revoked }));
    tell(&body.block_id, "[AgentMux] The user pressed Stop on your desktop control. Your grants are gone; ask them before controlling an app again.");
    Json(json!({ "ok": true, "revoked": revoked })).into_response()
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use serde_json::json;
    use tower::ServiceExt;

    async fn post(app: &axum::Router, uri: &str, host_token: Option<&str>, body: serde_json::Value) -> (StatusCode, serde_json::Value) {
        let mut b = Request::builder()
            .uri(uri)
            .method("POST")
            .header("X-AuthKey", "test-secret-key")
            .header("Content-Type", "application/json");
        if let Some(token) = host_token {
            b = b.header("X-Host-Token", token);
        }
        let resp = app.clone().oneshot(b.body(Body::from(body.to_string())).unwrap()).await.unwrap();
        let status = resp.status();
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap_or_default())
    }

    async fn router() -> axum::Router {
        let state = crate::server::tests::test_state();
        *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port: 1, token: "host-ipc-token".into() });
        crate::server::build_router(state)
    }

    #[test]
    fn a_request_remembers_each_asker_once_and_forgets_requests_that_ended() {
        use crate::backend::sensitive_requests::registry;
        let now = agentmux_common::time::now_ms();
        let scope = |name: &str| -> std::collections::BTreeMap<String, String> { super::grant_facts("a", &format!("{name}-{}", uuid::Uuid::new_v4().simple()), 30) };
        let open = registry().request("u-d", "d", "desktop_control_grant", &scope("notepad"), "", now).unwrap().id;
        let t = super::GrantTarget { uid: "u-d".into(), agent: "a".into(), block_id: "b".into(), app: "notepad".into(), minutes: 30 };
        super::remember_target(&open, t.clone());
        super::remember_target(&open, t.clone());
        // An agent in another pane that joined the request is remembered too.
        let joiner = super::GrantTarget { uid: "u-j".into(), agent: "c".into(), block_id: "b2".into(), ..t.clone() };
        super::remember_target(&open, joiner.clone());
        let ended = registry().request("u-d", "d", "desktop_control_grant", &scope("word"), "", now).unwrap().id;
        super::remember_target(&ended, t.clone());
        registry().deny(&ended, "boss", "no", now).unwrap();
        super::remember_target("a-later-request", t.clone());
        assert_eq!(super::take_targets(&ended), vec![], "ended without running: forgotten");
        assert_eq!(super::take_targets(&open), vec![t, joiner], "each asker once, in order");
        assert_eq!(super::take_targets(&open), vec![], "used once");
    }

    #[test]
    fn an_agent_that_asks_again_while_its_request_waits_is_recognised() {
        use crate::backend::sensitive_requests::registry;
        let now = agentmux_common::time::now_ms();
        let scope = super::grant_facts("a", &format!("notepad-{}", uuid::Uuid::new_v4().simple()), 30);
        let id = registry().request("u-r", "r", "desktop_control_grant", &scope, "", now).unwrap().id;
        let t = super::GrantTarget { uid: "u-r".into(), agent: "r".into(), block_id: "repeat-pane".into(), app: "notepad".into(), minutes: 30 };
        assert_eq!(super::open_ask("u-r", "r", "repeat-pane", "notepad"), None, "nothing asked yet");
        super::remember_target(&id, t);
        assert_eq!(super::open_ask("u-r", "r", "repeat-pane", "notepad"), Some(id.clone()));
        assert_eq!(super::open_ask("u-r", "r", "repeat-pane", "word"), None, "another app is a new ask");
        assert_eq!(super::open_ask("u-r", "r", "other-pane", "notepad"), None, "another pane is a new ask");
        registry().deny(&id, "boss", "no", now).unwrap();
        assert_eq!(super::open_ask("u-r", "r", "repeat-pane", "notepad"), None, "an ended request is asked afresh");
    }

    #[test]
    fn pressing_stop_on_a_pane_forgets_what_was_asked_for_it() {
        use crate::backend::sensitive_requests::registry;
        let scope = super::grant_facts("a", &format!("notepad-{}", uuid::Uuid::new_v4().simple()), 30);
        let id = registry().request("u-d", "d", "desktop_control_grant", &scope, "", agentmux_common::time::now_ms()).unwrap().id;
        let t = super::GrantTarget { uid: "u-d".into(), agent: "a".into(), block_id: "stopped-pane".into(), app: "notepad".into(), minutes: 30 };
        let other = super::GrantTarget { uid: "u-d".into(), agent: "c".into(), block_id: "other-pane".into(), ..t.clone() };
        super::remember_target(&id, t);
        super::remember_target(&id, other.clone());
        super::forget_pane("stopped-pane");
        assert_eq!(super::take_targets(&id), vec![other], "only the stopped pane's ask is gone");
    }

    #[test]
    fn each_agents_ask_for_an_app_is_a_request_of_its_own() {
        let registry = crate::backend::sensitive_requests::Registry::new();
        let app = format!("notepad-{}", uuid::Uuid::new_v4().simple());
        let now = agentmux_common::time::now_ms();
        let file = |uid: &str, agent: &str| registry.request(uid, agent, "desktop_control_grant", &super::grant_facts(agent, &app, 30), "", now).unwrap();
        let first = file("u-a", "a");
        let second = file("u-b", "b");
        assert!(!second.joined && second.id != first.id, "the second agent's ask is reviewed and counted down under its own name");
        let summary = registry.get(&second.id).unwrap().summary;
        assert!(summary.contains("agent b"), "{summary}");
        assert!(file("u-a", "a").joined, "an agent asking again for the same app joins its own");
    }

    #[test]
    fn an_agent_that_withdrew_is_left_out_of_the_grant() {
        use crate::backend::sensitive_requests::registry;
        let now = agentmux_common::time::now_ms();
        let scope = super::grant_facts("a", &format!("notepad-{}", uuid::Uuid::new_v4().simple()), 30);
        let id = registry().request("u-first", "first", "desktop_control_grant", &scope, "", now).unwrap().id;
        registry().request("u-second", "second", "desktop_control_grant", &scope, "", now).unwrap();
        let mk = |uid: &str, block: &str| super::GrantTarget { uid: uid.into(), agent: uid.into(), block_id: block.into(), app: "notepad".into(), minutes: 30 };
        let both = vec![mk("u-first", "b1"), mk("u-second", "b2")];
        assert_eq!(super::still_asking(both.clone(), registry().get(&id).as_ref()), both, "both still ask");
        registry().cancel(&id, "u-first", now).unwrap();
        assert_eq!(super::still_asking(both.clone(), registry().get(&id).as_ref()), vec![mk("u-second", "b2")], "the one that withdrew is left out");
        assert_eq!(super::still_asking(both, None), vec![], "no request, no grant");
    }

    #[tokio::test]
    async fn nothing_is_granted_while_desktop_driving_is_off() {
        let state = crate::server::tests::test_state();
        let scope = super::grant_facts("a", &format!("notepad-{}", uuid::Uuid::new_v4().simple()), 30);
        let id = crate::backend::sensitive_requests::registry().request("u-d", "d", "desktop_control_grant", &scope, "", agentmux_common::time::now_ms()).unwrap().id;
        super::remember_target(&id, super::GrantTarget { uid: "u-d".into(), agent: "a".into(), block_id: "b".into(), app: "notepad".into(), minutes: 30 });
        let err = super::grant_after_countdown(&state, &id, Some("boss")).unwrap_err();
        assert!(err.contains("Desktop driving is off") && err.contains("Settings > Agents > Desktop driving"), "{err}");
        assert!(!crate::backend::desktop_gate::with_gate(|g| g.has_grant("a", "b", "notepad", agentmux_common::time::now_ms_u64())));
        let gone = super::grant_after_countdown(&state, &id, None).unwrap_err();
        assert!(gone.contains("no longer known"), "the targets were taken: {gone}");
    }

    // §5.4: the user's answer and Stop come only through the host. The
    // instance auth key, which every agent has, isn't enough.
    #[tokio::test]
    async fn only_the_host_can_answer_a_prompt_or_press_stop() {
        let app = router().await;
        for (uri, body) in [
            ("/api/v1/host/desktop_request", json!({ "id": "r1", "choice": "timed" })),
            ("/api/v1/host/desktop_stop", json!({ "block_id": "b1" })),
        ] {
            let (s, out) = post(&app, uri, None, body.clone()).await;
            assert_eq!(s, StatusCode::FORBIDDEN, "{uri}: {out}");
            let (s, _) = post(&app, uri, Some("not-the-token"), body).await;
            assert_eq!(s, StatusCode::FORBIDDEN, "{uri}");
        }
    }

    #[tokio::test]
    async fn the_host_gets_through_and_an_unknown_prompt_is_a_conflict() {
        let app = router().await;
        let (s, out) = post(&app, "/api/v1/host/desktop_request", Some("host-ipc-token"), json!({ "id": "nope", "choice": "timed" })).await;
        assert_eq!(s, StatusCode::CONFLICT, "{out}");
        let (s, out) = post(&app, "/api/v1/host/desktop_stop", Some("host-ipc-token"), json!({ "block_id": "no-such-pane" })).await;
        assert_eq!(s, StatusCode::OK, "{out}");
        assert_eq!(out["revoked"], 0);
    }

    // An agent whose signature doesn't check out never reaches the gate.
    #[tokio::test]
    async fn an_agent_route_without_a_valid_signature_is_refused() {
        let app = router().await;
        let window = json!({ "id": 1, "app": "notepad.exe", "title": "t" });
        for (uri, body) in [
            ("/api/v1/agent/desktop/authorize", json!({ "agent_id": "x", "ts_secs": 1, "sig": "bad", "action": "look", "window": window })),
            ("/api/v1/agent/desktop/policy", json!({ "agent_id": "x", "ts_secs": 1, "sig": "bad", "windows": [] })),
            ("/api/v1/agent/desktop/release", json!({ "agent_id": "x", "ts_secs": 1, "sig": "bad", "window": window })),
        ] {
            let (s, out) = post(&app, uri, None, body).await;
            assert_eq!(s, StatusCode::UNAUTHORIZED, "{uri}: {out}");
        }
    }
}
