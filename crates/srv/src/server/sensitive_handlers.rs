// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The routes of the `Sensitive` tool (`SPEC_SUPER_AGENT_2026_10_25.md` §4): an
//! agent asks for a sensitive operation, the super agent approves or denies it,
//! and an approved one starts its countdown, which the person can veto.
//!
//!   POST /api/v1/sensitive/{request,approve,deny,cancel,status,list}  { agent_id, ... }
//!
//! The agent's token decides who acts; the body's `agent_id` must be a name that
//! agent answers to. Every message these send is from AgentMux, names the
//! requester, and says whose request it is: nothing in one is the operator's voice.

use std::collections::BTreeMap;
use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use super::caller::Caller;
use super::AppState;
use crate::backend::reactive::sanitize::quote_in_system_note;
use crate::backend::sensitive_ops;
use crate::backend::sensitive_requests::{self as requests, Request};
use crate::sagas::sensitive_fallback as fallback;
use crate::sagas::sensitive_window as window;
use agentmux_common::time::now_ms;

pub(crate) async fn handle_sensitive(
    State(state): State<AppState>,
    caller: Option<axum::Extension<Caller>>,
    Path(action): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let forbid = |e: &str| (StatusCode::FORBIDDEN, Json(json!({ "error": e }))).into_response();
    let Some(uid) = caller.as_deref().and_then(Caller::uid).map(str::to_string) else {
        return forbid("FORBIDDEN: this acts for an agent, so the request must carry that agent's token");
    };
    let claimed = text(&body, "agent_id");
    let mstore = state.mstore.clone();
    let proven = {
        let uid = uid.clone();
        tokio::task::spawn_blocking(move || super::actor::proven_slug(&mstore, &uid, &claimed)).await.ok().flatten()
    };
    let Some(slug) = proven else {
        return forbid("FORBIDDEN: the token's agent doesn't answer to that agent_id");
    };
    match act(&state, &uid, &slug, &action, &body).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => {
            let code = match e.split(':').next().unwrap_or("") {
                "FORBIDDEN" => StatusCode::FORBIDDEN,
                "INVALID_ARG" => StatusCode::BAD_REQUEST,
                "LIMIT" => StatusCode::TOO_MANY_REQUESTS,
                _ if e.starts_with("no request") => StatusCode::NOT_FOUND,
                _ => StatusCode::CONFLICT,
            };
            (code, Json(json!({ "error": e }))).into_response()
        }
    }
}

fn text(body: &Value, key: &str) -> String {
    body.get(key).and_then(Value::as_str).unwrap_or_default().trim().to_string()
}

/// The facts of a request: an object of strings.
fn facts_of(body: &Value) -> Result<BTreeMap<String, String>, String> {
    let Some(obj) = body.get("facts") else {
        return Ok(BTreeMap::new());
    };
    let obj = obj.as_object().ok_or("INVALID_ARG: facts is an object of text values")?;
    obj.iter()
        .map(|(k, v)| match v.as_str() {
            Some(s) => Ok((k.clone(), s.to_string())),
            None => Err(format!("INVALID_ARG: fact '{}' is text", k.chars().take(40).collect::<String>())),
        })
        .collect()
}

/// Do `action` for the agent, and leave an audit row for the steps of a request: the row names the
/// agent that did it, a refused approval or denial included.
async fn act(state: &AppState, uid: &str, slug: &str, action: &str, body: &Value) -> Result<Value, String> {
    let answers = matches!(action, "approve" | "deny" | "cancel");
    // Read first: a request that ends here no longer has its facts afterwards, and the audit row names some of them.
    let before = if answers { requests::registry().get(&text(body, "id")) } else { None };
    let result = act_inner(state, uid, slug, action, body).await;
    if answers {
        audit_result(state, slug, action, &text(body, "id"), before, &result);
    }
    result
}

/// An audit row for what `slug` did to the request `id`. A step refused before any request
/// existed has nothing to attach a row to. `before` is the request as it was before the step.
fn audit_result(state: &AppState, slug: &str, action: &str, id: &str, before: Option<requests::Request>, result: &Result<Value, String>) {
    let Some(mut request) = requests::registry().get(id) else { return };
    if let (true, Some(before)) = (request.facts.is_empty(), before) {
        request.facts = before.facts;
    }
    let outcome = match result {
        Ok(v) if action == "request" && v["joined"] == true => "joined".to_string(),
        Ok(_) => serde_json::to_value(request.status).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default(),
        Err(_) => "refused".to_string(),
    };
    window::audit_step(state, slug, &request, &format!("sensitive.{action}"), result.is_ok(), result.as_ref().err().map(String::as_str), &outcome);
}

/// File a request for `op` as the agent `uid`/`slug` and ask the super agent. The `Sensitive` tool's
/// `request`, and what the tools that did these things on their own now do instead.
pub(crate) async fn file_request(state: &AppState, uid: &str, slug: &str, op: &str, facts: &BTreeMap<String, String>, reason: &str) -> Result<Value, String> {
    file_request_with(state, uid, slug, op, facts, reason, Beside::default()).await
}

/// What AgentMux itself adds to a request, never the requester.
#[derive(Default)]
pub(crate) struct Beside<'a> {
    /// What the operation's runner needs beside the facts: exactly what will run. It is kept with the request.
    pub target: BTreeMap<String, String>,
    /// What AgentMux recorded about it, told to the super agent: one line of AgentMux's own words.
    pub evidence: Option<&'a str>,
}

/// [`file_request`], with what AgentMux itself adds to it.
pub(crate) async fn file_request_with(state: &AppState, uid: &str, slug: &str, op: &str, facts: &BTreeMap<String, String>, reason: &str, beside: Beside<'_>) -> Result<Value, String> {
    let filed = requests::registry().request_for(uid, slug, op, facts, &beside.target, reason, now_ms())?;
    let request = match requests::registry().look(&filed.id) {
        Ok(found) => found.ok_or("no request (it ended just now)")?,
        Err(e) if filed.joined => return Err(format!("you joined the open request {}, and it can't be read now: {e}", filed.id)),
        // Nobody was asked, and nobody watches it yet.
        Err(e) => return Err(format!("the request ended before anybody was asked: {}", window::could_not_read(&filed.id, e))),
    };
    let review = if filed.joined {
        "joined a request for the same thing that was already open".to_string()
    } else {
        fallback::watch(state, &filed.id);
        ask_the_super_agent(state, &request, beside.evidence)
    };
    let result = Ok(json!({ "id": filed.id, "joined": filed.joined, "status": request.status, "summary": request.summary, "review": review }));
    audit_result(state, slug, "request", &filed.id, None, &result);
    result
}

async fn act_inner(state: &AppState, uid: &str, slug: &str, action: &str, body: &Value) -> Result<Value, String> {
    let id = text(body, "id");
    match action {
        "request" => {
            let op = text(body, "op");
            // A request only srv builds from its own record is not one an agent files by hand.
            if let Some(how) = sensitive_ops::srv_built(&op) {
                return Err(format!("INVALID_ARG: {op}: {how}"));
            }
            // Nobody could approve it either: it would only wait, and end.
            if let Some(spec) = sensitive_ops::spec(&op).filter(|s| s.reviewed && !window::has_runner(s.op)) {
                return Err(format!("{} can't be run from here yet, so it can't be asked for", spec.label));
            }
            file_request(state, uid, slug, &op, &facts_of(body)?, &text(body, "reason")).await
        }
        "approve" => {
            require_super(state, uid)?;
            let request = must_get(&id)?;
            let spec = sensitive_ops::spec(&request.op).ok_or("INVALID_ARG: unknown operation")?;
            if !window::has_runner(&request.op) {
                return Err(format!("{} can't be run from here yet, so it isn't approved", spec.label));
            }
            requests::registry().approve(&id, slug, now_ms())?;
            let secs = spec.window_secs_for(&request.facts);
            let view = window::open_when_seen(state, &request, Duration::from_secs(secs))?;
            if !crate::server::app_api::desktop::holds_progress_notes(&request) {
                window::tell_askers(&request, &approved_note(&request, slug, secs, view.is_some()));
            }
            let mut answer = json!({ "id": id, "status": "pending", "window_secs": secs });
            match view {
                Some(view) => answer["deadline_ms"] = json!(view.deadline_ms),
                None => answer["waits_for"] = json!("an AgentMux window: this was asked before AgentMux restarted, and its countdown begins once the person can see it"),
            }
            Ok(answer)
        }
        "deny" => {
            require_super(state, uid)?;
            let request = must_get(&id)?;
            let denied = requests::registry().deny(&id, slug, &text(body, "reason"), now_ms())?;
            if !crate::server::app_api::desktop::settled(&denied, crate::server::app_api::desktop_group::Settled::Declined) {
                window::tell_askers(&denied, &denied_note(&denied, slug));
            }
            Ok(json!({ "id": id, "status": "denied", "requester": request.requester_slug }))
        }
        "cancel" => {
            let request = requests::registry().cancel(&id, uid, now_ms())?;
            // The last agent that asked withdrew it while its countdown ran: stop the banner.
            if request.status == requests::Status::Cancelled {
                window::cancelled(state, &id);
                // A request of a call for several apps that was withdrawn must not hold the others' answer back.
                crate::server::app_api::desktop::settled(&request, crate::server::app_api::desktop_group::Settled::Ended);
            }
            Ok(json!({ "id": id, "status": request.status }))
        }
        "status" => {
            let request = must_get(&id)?;
            if !request.asked_by(uid) && !is_super(state, uid) {
                return Err("FORBIDDEN: you can see the requests you asked for".to_string());
            }
            Ok(shown(&request))
        }
        "list" => {
            let all = is_super(state, uid);
            Ok(json!({ "requests": requests::registry().list(uid, all).iter().map(shown).collect::<Vec<_>>() }))
        }
        other => Err(format!("INVALID_ARG: unknown action '{}'; one of: request, approve, deny, cancel, status, list", other.chars().take(20).collect::<String>())),
    }
}

fn must_get(id: &str) -> Result<Request, String> {
    if id.is_empty() {
        return Err("INVALID_ARG: this needs the request's id".to_string());
    }
    let short: String = id.chars().take(40).collect();
    let found = requests::registry().look(id).map_err(|e| format!("request {short} can't be read now, try again: {e}"))?;
    found.ok_or_else(|| format!("no request {short}"))
}

/// The uid of the agent holding the `super` seat, if any.
fn super_uid(state: &AppState) -> Option<String> {
    let defs = state.mstore.agent_def_list().unwrap_or_default();
    crate::backend::agent_seat::super_holder(&state.mstore, &defs)
}

pub(crate) fn is_super(state: &AppState, uid: &str) -> bool {
    super_uid(state).as_deref() == Some(uid)
}

fn require_super(state: &AppState, uid: &str) -> Result<(), String> {
    if is_super(state, uid) {
        Ok(())
    } else {
        Err("FORBIDDEN: only the super agent approves or denies a sensitive request".to_string())
    }
}

/// Tell an agent something, from AgentMux. Not delivered (the agent isn't running) is not an error.
fn tell(uid: &str, note: &str) -> bool {
    window::tell_one(uid, note)
}

/// Send the super agent the request, and say to the requester what came of it.
fn ask_the_super_agent(state: &AppState, request: &Request, evidence: Option<&str>) -> String {
    let Some(holder) = super_uid(state) else {
        return "no agent holds the super seat. If none does shortly, the person gets a countdown twice as long, saying no super agent reviewed it, and can veto it".to_string();
    };
    if holder == request.requester_uid {
        return "you are the super agent: approve it yourself with action approve".to_string();
    }
    if tell(&holder, &request_note(request, evidence)) {
        "the super agent has been asked; if it doesn't answer in 2 minutes, the person gets a countdown twice as long, saying no super agent reviewed it".to_string()
    } else {
        "the super agent isn't running here. If it doesn't answer in 2 minutes, the person gets a countdown twice as long, saying no super agent reviewed it, and can veto it".to_string()
    }
}

/// AgentMux asks `request` again after a restart: tell the super agent of it once more. Whether it was told.
#[cfg_attr(test, allow(dead_code))] // The watch that calls this is started only outside tests.
pub(crate) fn tell_the_super_agent_again(state: &AppState, request: &Request) -> bool {
    let Some(holder) = super_uid(state) else { return false };
    let note = if holder == request.requester_uid {
        format!(
            "[AgentMux] AgentMux restarted before your request to {} was decided, so it is asked again. You are the super agent: approve or deny it yourself with Sensitive (action approve or deny, id). Request {}.",
            request.summary, request.id
        )
    } else {
        request_note(request, None)
    };
    tell(&holder, &note)
}

fn who(request: &Request) -> String {
    quote_in_system_note(&request.requester_slug)
}

/// What the super agent is told. The summary is built from the request's facts; the reason is the
/// requester's own words, quoted as theirs.
fn request_note(request: &Request, evidence: Option<&str>) -> String {
    let secs = sensitive_ops::spec(&request.op).map_or(0, |s| s.window_secs_for(&request.facts));
    let reason = if request.reason.is_empty() { String::new() } else { format!(" Their reason, as they wrote it: \"{}\".", quote_in_system_note(&request.reason)) };
    let evidence = evidence.map(|e| format!(" {}", quote_in_system_note(e))).unwrap_or_default();
    format!(
        "[AgentMux] {} asks to {}. This is their request, not the operator's words.{reason}{evidence} Request {}. \
         Approve or deny it with Sensitive (action approve or deny, id); once you approve, the person has {secs} s to veto it.",
        who(request),
        request.said(),
        request.id
    )
}

fn approved_note(request: &Request, approver: &str, secs: u64, counting: bool) -> String {
    format!("[AgentMux] {} approved your request to {}. {}", quote_in_system_note(approver), request.summary, window::what_next(secs, counting))
}

fn denied_note(request: &Request, approver: &str) -> String {
    let why = if request.deny_reason.is_empty() { String::new() } else { format!(" Their reason, as they wrote it: \"{}\".", quote_in_system_note(&request.deny_reason)) };
    format!("[AgentMux] {} denied your request to {}.{why}", quote_in_system_note(approver), request.summary)
}

/// Where the request `id` stands, for the one that asked it (`uid`): the remote operation `app.upgrade`'s status read.
pub(crate) fn status_for(uid: &str, id: &str) -> Result<Value, String> {
    let request = must_get(id)?;
    if !request.asked_by(uid) {
        return Err("FORBIDDEN: you can see the requests you asked for".to_string());
    }
    Ok(shown(&request))
}

/// A request as an agent reads it. `reason` is the requester's own words; `deny_reason` the super agent's, or AgentMux's when it
/// ended without an answer.
fn shown(r: &Request) -> Value {
    let mut v = json!({
        "id": r.id,
        "op": r.op,
        "summary": r.summary,
        "status": r.status,
        "requester": r.requester_slug,
        "also_asked_by": r.also_asked_by.iter().map(|a| a.slug.clone()).collect::<Vec<_>>(),
        "reason": r.reason,
        "decided_by": r.decided_by,
        "deny_reason": r.deny_reason,
    });
    if let Some(w) = window::status(&r.id) {
        v["deadline_ms"] = json!(w.deadline_ms);
        if let Some(e) = w.error {
            v["error"] = json!(e);
        }
    }
    v
}

#[cfg(test)]
#[path = "sensitive_handlers_tests.rs"]
mod tests;
