// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Agents ask_pin_change` (`POST /api/v1/agent/pin-ask`): an agent asks the person to move or forget one pin, and the
//! person answers with one click on a card in that agent's own pane (`backend::pin_asks`).
//!
//! An agent that acts on its own can only accept a key the hosting install vouches for (`pins::agent_adopt`); every other
//! change is the person's. This is how the person's decision reaches an agent that was given the work: nothing about the
//! change comes from the agent's words but its reason. srv reads the pin and what was refused for it, builds the card from
//! them, and keeps it. The answer is `pins.ask.answer`, which only the AgentMux window can send; it names the ask by id and
//! carries nothing else, so what changes is what the card showed. srv checks it all again when the person allows: the pin
//! must still be the one that was shown, and the key or install refused for the name the one that was shown. A no, a
//! timeout and a closed window all leave the pin as it is. `forget` without a card stays the window's alone.
//!
//! The pin log (`logs/pin-changes.log`) names the agent that asked and says the person confirmed it; the audit log has the
//! ask under the agent and the answer under the person.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};

use super::folder_overlap_ask::{asker_named, refuse, Asker, Refusal};
use super::pins::{change, confirm_shown, label, Change};
use super::*;
use crate::backend::pin_asks::{asks, Asked, Outcome, PinAsk, OPEN_MS};
use crate::backend::rpc_types::{CommandPinsAskAnswerData, CommandPinsChangeData, PinsAskAnswerResult, PinsAsksResult, COMMAND_PINS_ASKS, COMMAND_PINS_ASK_ANSWER};
use crate::server::caller::Caller;
use crate::server::reactive::lan_continuity::fingerprint;
use crate::server::reactive::lan_refusals;

/// The audit entry's action for an ask, and for the person's two answers.
pub(crate) const AUDIT_ASK: &str = "pins.ask";
const AUDIT_ALLOW: &str = "pins.ask.allow";
const AUDIT_DECLINE: &str = "pins.ask.decline";

/// The longest reason an agent may give, in characters.
const MAX_REASON: usize = 300;

/// What a caller is told when it is not the window.
const ONLY_THE_PERSON_ANSWERS: &str = "only the person answers an agent's ask to change a pin, from the AgentMux window";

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
    /// Why, in the agent's words; the card shows it as the agent's.
    #[serde(default)]
    pub reason: String,
}

/// The pin and what is refused for it, as srv holds them now, in the words of the card.
struct Shown {
    from: String,
    from_install: String,
    to: String,
    to_install: String,
}

fn internal(e: impl std::fmt::Display) -> Refusal {
    refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("pins: {e}"))
}

/// A reason on one line, with no control characters; refused when empty or long.
fn clean_reason(reason: &str) -> Result<String, Refusal> {
    let one_line = reason.split_whitespace().collect::<Vec<_>>().join(" ");
    let one_line: String = one_line.chars().filter(|c| !c.is_control()).collect();
    if one_line.is_empty() {
        return Err(refuse(StatusCode::BAD_REQUEST, "Agents ask_pin_change needs a reason: say in a sentence why the pin should change; the person reads it"));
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
fn pin_now(state: &AppState, kind: &str, agent: &str, channel: &str) -> Result<Option<(String, String)>, Refusal> {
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

/// What the person would be shown for this request, from srv's own record; refused when the pin or the refused key is not what the
/// agent saw.
fn describe(state: &AppState, req: &AskRequest, how: Change, agent: &str, channel: &str) -> Result<Shown, Refusal> {
    let (from, from_install) = pin_now(state, &req.kind, agent, channel)?.ok_or_else(|| {
        stale(format!("no {} pin for {agent}: there is nothing to move or forget (a name with no pin takes its first key with pins adopt)", req.kind))
    })?;
    let expect = req.expect.as_deref();
    if how == Change::Forget {
        if expect != Some(from.as_str()) {
            return Err(stale(format!("the pin for {agent} is not the one named: expect the fingerprint or install now pinned, {from}")));
        }
        return Ok(Shown { from, from_install, to: String::new(), to_install: String::new() });
    }
    let (to, to_install) = if req.kind == "lan" {
        let refused = lan_refusals::get(agent)
            .filter(|r| fingerprint(&r.key_b64) != from)
            .ok_or_else(|| stale(format!("no other key has been shown for {agent} since AgentMux started")))?;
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

fn how_of(change: &str) -> Option<Change> {
    match change {
        "move" => Some(Change::Adopt),
        "forget" => Some(Change::Forget),
        _ => None,
    }
}

/// Where an ask for the change stands, asking the person when they have not been asked.
pub(crate) fn ask(state: &AppState, asker: &Asker, req: &AskRequest, now_ms: u64) -> Result<Value, Refusal> {
    let change = req.change.trim();
    let how = how_of(change).ok_or_else(|| refuse(StatusCode::BAD_REQUEST, "Agents ask_pin_change: change is move or forget"))?;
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
    let shown = match describe(state, req, how, &agent, channel) {
        Ok(shown) => shown,
        // This agent's own ask for exactly this was allowed a moment ago: the pin has moved, so there is nothing left to describe.
        Err(why) => {
            return match asks().allowed_ago_ms(change, &req.kind, &agent, channel, &asker.slug, req.expect.as_deref().unwrap_or_default(), now_ms) {
                Some(ago) => Ok(json!({ "status": "allowed", "seconds_ago": ago / 1000, "note": "the person allowed this change; it is done" })),
                None => Err(why),
            }
        }
    };
    if asker.block_id.is_empty() {
        return Err(refuse(StatusCode::CONFLICT, "Agents ask_pin_change shows its card in the asking agent's pane, and this agent has no open pane to show it in"));
    }
    let card = PinAsk {
        id: uuid::Uuid::new_v4().to_string(),
        change: change.to_string(),
        kind: req.kind.clone(),
        agent_id: agent.clone(),
        channel: channel.to_string(),
        from: shown.from,
        from_install: shown.from_install,
        to: shown.to,
        to_install: shown.to_install,
        reason,
        agent: asker.name.clone(),
        asker_id: asker.slug.clone(),
        block_id: asker.block_id.clone(),
        requested_ms: now_ms,
    };
    match asks().ask(card, now_ms) {
        Asked::Waiting { ask: kept, new } => {
            publish_asks(state);
            if new {
                audit(state, Some(&asker.slug), AUDIT_ASK, &kept);
            }
            Ok(json!({
                "status": "asked",
                "expires_in_seconds": (OPEN_MS.saturating_sub(now_ms.saturating_sub(kept.requested_ms))).div_ceil(1000),
                "note": "the person is asked in your pane; ask_pin_change again with the same arguments for their answer. No answer in time counts as a no",
            }))
        }
        Asked::Settled { outcome: Outcome::Allowed, .. } => Ok(json!({ "status": "allowed", "note": "the person allowed this change; it is done" })),
        Asked::Settled { outcome: Outcome::Declined, retry_after_ms } => Ok(json!({
            "status": "declined",
            "retry_after_seconds": retry_after_ms.div_ceil(1000),
            "note": "the person said no to this change; it is not asked again for a while",
        })),
        Asked::Settled { outcome: Outcome::Expired, .. } => Ok(json!({
            "status": "expired",
            "note": "nobody answered in time, which is a no; ask again if the change is still needed",
        })),
    }
}

/// Tells every window the asks now waiting.
pub(crate) fn publish_asks(state: &AppState) {
    let event = crate::backend::mps_events::PinAsksEvent { asks: asks().list(agentmux_common::time::now_ms_u64()) };
    state.broker.publish_event::<crate::backend::mps_events::PinAsks>(&event, vec![], 0);
}

/// Ends the asks for a pin that just changed, whichever way it did.
pub(crate) fn pin_changed(state: &AppState, kind: &str, agent: &str, channel: &str) {
    asks().forget_pin(kind, agent, channel, agentmux_common::time::now_ms_u64());
    publish_asks(state);
}

/// Records an ask under the agent that made it, or an answer under the person (`by` is `None`).
fn audit(state: &AppState, by: Option<&str>, action: &str, ask: &PinAsk) {
    let note = match ask.change.as_str() {
        "forget" => format!("{} asked to forget the {} pin for {} ({}): {}", ask.agent, ask.kind, ask.agent_id, ask.from, ask.reason),
        _ => format!("{} asked to move the {} pin for {} from {} to {}: {}", ask.agent, ask.kind, ask.agent_id, ask.from, ask.to, ask.reason),
    };
    tracing::info!(action, "{note}");
    let request_id = uuid::Uuid::new_v4().to_string();
    state.reactive_handler.log_fleet_action_audit(by, &ask.agent_id, &ask.block_id, action, true, None, &request_id, Some(&note));
}

/// What the person allowed, applied as srv holds the pin now: refused if it is not what the card showed.
fn apply(state: &AppState, ask: &PinAsk) -> Result<(), String> {
    let how = how_of(&ask.change).ok_or_else(|| "pins: unknown change".to_string())?;
    let now = pin_now(state, &ask.kind, &ask.agent_id, &ask.channel).map_err(|r| r.message)?;
    if now.map(|(from, _)| from).as_deref() != Some(ask.from.as_str()) {
        return Err(format!("pins: the pin for {} is not the one the card showed, so nothing was changed; ask again", ask.agent_id));
    }
    let req = CommandPinsChangeData {
        kind: ask.kind.clone(),
        agent_id: ask.agent_id.clone(),
        channel: (!ask.channel.is_empty()).then(|| ask.channel.clone()),
        // The key or install the card showed: the change is refused if what was refused for the name is another.
        expect: (how == Change::Adopt).then(|| ask.to.clone()),
    };
    change(state, &req, how, Some(&ask.asker_id))
}

/// The person's answer to one ask: taken once, by its id, and applied exactly as the card showed it.
fn answer(state: &AppState, cmd: CommandPinsAskAnswerData) -> Result<PinsAskAnswerResult, String> {
    let now = agentmux_common::time::now_ms_u64();
    let Some(ask) = asks().take(&cmd.id, now) else {
        publish_asks(state);
        return Ok(PinsAskAnswerResult { outcome: "gone".to_string() });
    };
    if !cmd.allow {
        asks().settle(&ask, Outcome::Declined, now);
        publish_asks(state);
        audit(state, None, AUDIT_DECLINE, &ask);
        return Ok(PinsAskAnswerResult { outcome: "declined".to_string() });
    }
    // The ask is gone either way; a change that no longer fits is not remembered as a no, so the agent can ask again.
    let applied = apply(state, &ask);
    if applied.is_ok() {
        asks().settle(&ask, Outcome::Allowed, now);
        audit(state, None, AUDIT_ALLOW, &ask);
    }
    publish_asks(state);
    applied.map(|()| PinsAskAnswerResult { outcome: "changed".to_string() })
}

pub(crate) async fn handle_pin_ask(State(state): State<AppState>, caller: Option<Extension<Caller>>, Json(req): Json<AskRequest>) -> Response {
    let caller = caller.map(|Extension(c)| c);
    let run = || -> Result<Value, Refusal> {
        let asker = asker_named(&state, caller.as_ref(), "no agent token: Agents ask_pin_change is an agent's ask; the person changes a pin from the AgentMux window")?;
        ask(&state, &asker, &req, agentmux_common::time::now_ms_u64())
    };
    match run() {
        Ok(body) => Json(body).into_response(),
        Err(r) => (r.status, Json(json!({ "error": r.message }))).into_response(),
    }
}

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let st = state.clone();
    engine.register_typed(COMMAND_PINS_ASK_ANSWER, move |cmd: CommandPinsAskAnswerData, ctx| {
        let state = st.clone();
        async move {
            ctx.operator_only(ONLY_THE_PERSON_ANSWERS)?;
            answer(&state, cmd)
        }
    });
    engine.register_typed(COMMAND_PINS_ASKS, |_req: Value, ctx| async move {
        ctx.operator_only(ONLY_THE_PERSON_ANSWERS)?;
        Ok(PinsAsksResult { asks: asks().list(agentmux_common::time::now_ms_u64()) })
    });
}

#[cfg(test)]
#[path = "pin_ask_tests.rs"]
mod tests;
