// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Agents ask_pin_change` (`POST /api/v1/agent/pin-ask`): an agent asks to move or forget one pin, and nobody has to click
//! (`SPEC_UNVOUCHED_PIN_CHANGES_REVIEWED_BY_THE_SUPER_AGENT`, section 4).
//!
//! An agent that acts on its own can only accept a key the hosting install vouches for (`pins::agent_adopt`); every other change
//! goes through here. srv reads the pin and what was refused for it, builds the request from its own record (the agent's words are
//! only its reason), runs the refusal checks (`pin_checks`), and files it as a sensitive request: the super agent reviews it with the
//! evidence, the person sees a banner with a countdown and a Veto button, and when the countdown ends unvetoed the change is made
//! (`pin_review`). The same call again answers where the request stands. The person's own pins screen (`pins.forget`,
//! `pins.adopt`, window only) stays the way to change a pin at once.

use std::collections::BTreeMap;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};

use super::folder_overlap_ask::{asker_named, refuse, Asker, Refusal};
use super::pin_review::{self, Held, Key};
use super::pins::{confirm_shown, label, Change};
use super::*;
use crate::server::caller::Caller;
use crate::server::reactive::lan_continuity::fingerprint;
use crate::server::reactive::lan_refusals;

/// The longest reason an agent may give, in characters.
const MAX_REASON: usize = 300;

#[derive(Debug, Deserialize)]
pub(crate) struct AskRequest {
    /// `move` (accept the key or install refused for the name) or `forget`.
    pub change: String,
    /// `lan` or `wan`.
    pub kind: String,
    /// The name the pin is for.
    pub agent_id: String,
    /// The channel of a `wan` pin.
    #[serde(default)]
    pub channel: Option<String>,
    /// What the agent saw: for `move` the refused key (its fingerprint) or install (its label), for `forget` the pinned one. The
    /// ask is refused if it is no longer that.
    #[serde(default)]
    pub expect: Option<String>,
    /// Why, in the agent's words; shown as the agent's.
    #[serde(default)]
    pub reason: String,
}

/// The pin and what is refused for it, as srv holds them now.
pub(crate) struct Shown {
    pub from: String,
    pub from_install: String,
    pub to: String,
    pub to_install: String,
}

fn internal(e: impl std::fmt::Display) -> Refusal {
    refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("pins: {e}"))
}

/// A reason on one line, with no control characters; refused when empty or long.
fn clean_reason(reason: &str) -> Result<String, Refusal> {
    let one_line = reason.split_whitespace().collect::<Vec<_>>().join(" ");
    let one_line: String = one_line.chars().filter(|c| !c.is_control()).collect();
    if one_line.is_empty() {
        return Err(refuse(StatusCode::BAD_REQUEST, "Agents ask_pin_change needs a reason: say in a sentence why the pin should change; the super agent and the person read it"));
    }
    if one_line.chars().count() > MAX_REASON {
        return Err(refuse(StatusCode::BAD_REQUEST, format!("Agents ask_pin_change: the reason is at most {MAX_REASON} characters")));
    }
    Ok(one_line)
}

fn stale(what: String) -> Refusal {
    refuse(StatusCode::CONFLICT, what)
}

/// The pin now (a key's fingerprint, or an install's label), and the install it is bound to.
pub(crate) fn pin_now(state: &AppState, kind: &str, agent: &str, channel: &str) -> Result<Option<(String, String)>, Refusal> {
    match kind {
        "lan" => {
            let Some((key, _since)) = state.mstore.lan_peer_pubkey_pin_since(agent).map_err(internal)? else { return Ok(None) };
            let bound = state.mstore.lan_pin_installed(agent).ok().flatten().map(|i| label(&i.host_hint, &i.instance_id)).unwrap_or_default();
            Ok(Some((fingerprint(&key), bound)))
        }
        _ => {
            let Some(wan) = crate::backend::storage::wan_identity::global() else { return Ok(None) };
            let pin = wan.agent_instance_pin_get(agent, channel).map_err(internal)?;
            Ok(pin.map(|p| (label(&p.host_hint, &p.instance_id), String::new())))
        }
    }
}

/// What the request would show, from srv's own record; refused when the pin or the refused key is not what the agent saw.
pub(super) fn describe(state: &AppState, kind: &str, expect: Option<&str>, how: Change, agent: &str, channel: &str) -> Result<Shown, Refusal> {
    let (from, from_install) =
        pin_now(state, kind, agent, channel)?.ok_or_else(|| stale(format!("no {kind} pin for {agent}: there is nothing to move or forget (a name with no pin takes its first key with pins adopt)")))?;
    if how == Change::Forget {
        if expect != Some(from.as_str()) {
            return Err(stale(format!("the pin for {agent} is not the one named: expect the fingerprint or install now pinned, {from}")));
        }
        return Ok(Shown { from, from_install, to: String::new(), to_install: String::new() });
    }
    let (to, to_install) = if kind == "lan" {
        let refused = lan_refusals::get(agent).filter(|r| fingerprint(&r.key_b64) != from).ok_or_else(|| stale(format!("no other key has been shown for {agent} since AgentMux started")))?;
        let install = refused.cert.as_ref().map(|c| label(&c.host_hint, &c.instance_id)).unwrap_or_default();
        (fingerprint(&refused.key_b64), install)
    } else {
        let wan = crate::backend::storage::wan_identity::global().ok_or_else(|| stale("this install has no WAN identity".to_string()))?;
        let pin = wan.agent_instance_pin_get(agent, channel).map_err(internal)?.ok_or_else(|| stale(format!("no WAN pin for {agent} on {channel}")))?;
        let conflict = pin.conflict.ok_or_else(|| stale(format!("no other install has spoken for {agent} on {channel}")))?;
        (label(&conflict.host_hint, &conflict.instance_id), String::new())
    };
    confirm_shown(expect, &to, agent).map_err(stale)?;
    Ok(Shown { from, from_install, to, to_install })
}

/// The facts a request carries: only what AgentMux recorded.
fn facts_of(agent: &str, kind: &str, channel: &str, how: Change, shown: &Shown) -> BTreeMap<String, String> {
    let mut facts = BTreeMap::from([
        ("agent".to_string(), agent.to_string()),
        ("pin".to_string(), pin_review::pin_label(kind, channel)),
        ("from".to_string(), shown.from.clone()),
    ]);
    if how == Change::Adopt {
        facts.insert("to".to_string(), shown.to.clone());
    }
    facts
}

/// Where a request for the change stands, filing it for review when the agent has none.
pub(crate) async fn ask(state: &AppState, asker: &Asker, req: &AskRequest, now_ms: i64) -> Result<Value, Refusal> {
    let change = req.change.trim();
    let how = match change {
        "move" => Change::Adopt,
        "forget" => Change::Forget,
        _ => return Err(refuse(StatusCode::BAD_REQUEST, "Agents ask_pin_change: change is move or forget")),
    };
    let agent = req.agent_id.trim().to_lowercase();
    if agent.is_empty() {
        return Err(refuse(StatusCode::BAD_REQUEST, "Agents ask_pin_change: no agent named"));
    }
    let channel = req.channel.as_deref().map(str::trim).unwrap_or_default();
    match (req.kind.as_str(), channel.is_empty()) {
        ("lan", true) | ("wan", false) => {}
        ("lan", false) => return Err(refuse(StatusCode::BAD_REQUEST, "Agents ask_pin_change: a LAN pin has no channel")),
        ("wan", true) => return Err(refuse(StatusCode::BAD_REQUEST, "Agents ask_pin_change: a WAN pin needs its channel")),
        (other, _) => return Err(refuse(StatusCode::BAD_REQUEST, format!("Agents ask_pin_change: unknown kind {other:?} (lan or wan)"))),
    }
    let reason = clean_reason(&req.reason)?;
    let key = Key { change: change.to_string(), kind: req.kind.clone(), agent: agent.clone(), channel: channel.to_string(), asker: asker.slug.clone(), expect: req.expect.clone().unwrap_or_default() };
    // The same call again asks where the request stands: answered before the pin is read, which the change itself may have moved.
    if let Some(answer) = pin_review::status(&key, now_ms) {
        return Ok(answer);
    }
    let shown = describe(state, &req.kind, req.expect.as_deref(), how, &agent, channel)?;
    let now_secs = now_ms / 1000;
    let refused = super::pin_checks::refuse_retired(state, &req.kind, &agent, how).or_else(|| super::pin_checks::refuse_reason(&req.kind, &agent, channel, how, now_secs));
    if let Some(why) = refused {
        return Ok(json!({ "status": "refused", "reason": why }));
    }
    if !pin_review::has_room() {
        return Err(refuse(StatusCode::TOO_MANY_REQUESTS, "Agents ask_pin_change: too many pin changes are waiting for review; try again shortly"));
    }
    let facts = facts_of(&agent, &req.kind, channel, how, &shown);
    let evidence = super::pin_checks::evidence(&req.kind, &agent, channel, how, &shown, now_secs);
    let filed = crate::server::sensitive_handlers::file_request_with(state, &asker.uid, &asker.slug, pin_review::op_for(change), &facts, &reason, Some(&evidence)).await.map_err(|e| refuse(StatusCode::CONFLICT, e))?;
    let id = filed["id"].as_str().unwrap_or_default().to_string();
    pin_review::remember(&id, key.clone(), Held { change: change.to_string(), kind: req.kind.clone(), agent_id: agent, channel: channel.to_string(), from: shown.from, to: shown.to, asker_slug: asker.slug.clone() });
    let mut answer = pin_review::status(&key, now_ms).unwrap_or_else(|| json!({ "status": "in_review", "request_id": id }));
    answer["review"] = filed["review"].clone();
    Ok(answer)
}

pub(crate) async fn handle_pin_ask(State(state): State<AppState>, caller: Option<Extension<Caller>>, Json(req): Json<AskRequest>) -> Response {
    let caller = caller.map(|Extension(c)| c);
    let run = async {
        let asker = asker_named(&state, caller.as_ref(), "no agent token: Agents ask_pin_change is an agent's ask; the person changes a pin from the AgentMux window")?;
        ask(&state, &asker, &req, agentmux_common::time::now_ms()).await
    };
    match run.await {
        Ok(body) => Json(body).into_response(),
        Err(r) => (r.status, Json(json!({ "error": r.message }))).into_response(),
    }
}

#[cfg(test)]
#[path = "pin_ask_tests.rs"]
mod tests;
