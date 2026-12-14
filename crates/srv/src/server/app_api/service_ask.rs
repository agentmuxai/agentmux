// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Agents ask_service` (`POST /api/v1/agent/service-ask`): an agent proposes a service for this install's Jekt registry
//! (`backend::jekt_services`), and the person answers with one click on a card in that agent's own pane (`backend::service_asks`).
//!
//! The registry decides which senders are marked `TRUST=service-verified`, so adding to it is the person's. Nothing about the
//! service comes from the agent's words but its reason: the name, key, kinds, tier and recipients are checked here and kept as
//! the card shows them. The answer is `services.ask.answer`, which only the AgentMux window can send; it names the proposal by id
//! and carries nothing else. When the person allows, srv adds the entry, naming the agent that proposed it, and signs the file;
//! a no, a timeout and a closed window leave the registry as it is.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};

use super::folder_overlap_ask::{asker_named, refuse, Asker, Refusal};
use super::*;
use crate::backend::rpc_types::{CommandServicesAskAnswerData, ServicesAskAnswerResult, ServicesAsksResult, COMMAND_SERVICES_ASKS, COMMAND_SERVICES_ASK_ANSWER};
use crate::backend::jekt_services::Registry;
use crate::backend::service_asks::{asks, Asked, Outcome, ServiceAsk, OPEN_MS};
use crate::server::caller::Caller;

/// The audit entry's action for a proposal, and for the person's two answers.
pub(crate) const AUDIT_ASK: &str = "services.ask";
const AUDIT_ALLOW: &str = "services.ask.allow";
const AUDIT_DECLINE: &str = "services.ask.decline";

/// The longest reason an agent may give, in characters, and the most recipients a proposal may name.
const MAX_REASON: usize = 300;
const MAX_TO: usize = 16;

/// The kinds a service may be given: notices about the world, never work or a question for the agent.
const KINDS: [&str; 3] = ["info", "status", "result"];

/// What a caller is told when it is not the window.
const ONLY_THE_PERSON_ANSWERS: &str = "only the person answers an agent's proposal to add a service, from the AgentMux window";

#[derive(Debug, Deserialize)]
pub(crate) struct AskRequest {
    /// The service name: 1 to 64 characters of `a-z 0-9 . _ -`.
    pub name: String,
    /// The service's public key, unpadded base64url.
    pub key: String,
    /// The kinds it may send: `info`, `status` or `result`.
    pub kinds: Vec<String>,
    /// `info` or `coord`: the tier its notices get unless one declares itself sensitive.
    pub max_tier: String,
    /// The agents it may send to: agent ids, or `*` for any.
    pub to: Vec<String>,
    /// Why, in the agent's words; the card shows it as the agent's.
    #[serde(default)]
    pub reason: String,
}

fn bad(what: impl Into<String>) -> Refusal {
    refuse(StatusCode::BAD_REQUEST, format!("Agents ask_service: {}", what.into()))
}

/// A reason on one line, with no control characters; refused when empty or long.
fn clean_reason(reason: &str) -> Result<String, Refusal> {
    let one_line: String = reason.split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(|c| !c.is_control()).collect();
    if one_line.is_empty() {
        return Err(bad("needs a reason: say in a sentence what the service is and why it should be trusted; the person reads it"));
    }
    if one_line.chars().count() > MAX_REASON {
        return Err(bad(format!("the reason is at most {MAX_REASON} characters")));
    }
    Ok(one_line)
}

/// The proposal as the card will show it, with every part checked.
fn checked(req: &AskRequest, asker: &Asker, now_ms: u64) -> Result<ServiceAsk, Refusal> {
    let name = req.name.trim().to_string();
    if !crate::backend::jekt_services::valid_name(&name) {
        return Err(bad("name is 1 to 64 characters of a-z, 0-9, dot, underscore and dash"));
    }
    let (key, key_id) = crate::backend::jekt_services::key_parts(req.key.trim()).ok_or_else(|| bad("key is a valid 32-byte public key, unpadded base64url"))?;
    let mut kinds: Vec<String> = req.kinds.iter().map(|k| k.trim().to_lowercase()).collect();
    kinds.sort();
    kinds.dedup();
    if kinds.is_empty() || kinds.iter().any(|k| !KINDS.contains(&k.as_str())) {
        return Err(bad("kinds is one or more of info, status, result"));
    }
    let max_tier = req.max_tier.trim().to_lowercase();
    if max_tier != "info" && max_tier != "coord" {
        return Err(bad("max_tier is info or coord"));
    }
    let mut to: Vec<String> = req.to.iter().map(|t| t.trim().to_lowercase()).collect();
    to.sort();
    to.dedup();
    if to.is_empty() || to.len() > MAX_TO || to.iter().any(|t| t != "*" && !crate::backend::reactive::sanitize::validate_agent_id(t)) {
        return Err(bad(format!("to is one to {MAX_TO} agent ids, or *")));
    }
    if asker.block_id.is_empty() {
        return Err(refuse(StatusCode::CONFLICT, "Agents ask_service shows its card in the asking agent's pane, and this agent has no open pane to show it in"));
    }
    Ok(ServiceAsk {
        id: uuid::Uuid::new_v4().to_string(),
        key_id,
        key,
        name,
        kinds,
        max_tier,
        to,
        reason: clean_reason(&req.reason)?,
        agent: asker.name.clone(),
        asker_id: asker.slug.clone(),
        block_id: asker.block_id.clone(),
        requested_ms: now_ms,
    })
}

/// Where a proposal stands, asking the person when they have not been asked.
pub(crate) fn ask(state: &AppState, asker: &Asker, req: &AskRequest, now_ms: u64) -> Result<Value, Refusal> {
    ask_with(state, asker, req, now_ms, &|name| crate::backend::jekt_services::FileRegistry.entry(name).is_some())
}

/// How long until a proposal asked at `requested_ms` has ended, at `now_ms`: when the windows are told it is gone.
fn until_deadline(requested_ms: u64, now_ms: u64) -> std::time::Duration {
    std::time::Duration::from_millis(OPEN_MS.saturating_sub(now_ms.saturating_sub(requested_ms)).saturating_add(1000))
}

/// [`ask`], with the way a name is found already in the registry.
fn ask_with(state: &AppState, asker: &Asker, req: &AskRequest, now_ms: u64, registered: &dyn Fn(&str) -> bool) -> Result<Value, Refusal> {
    let card = checked(req, asker, now_ms)?;
    // A name already in the registry is refused, unless it is this very proposal the person allowed: that agent is asking for the answer.
    if registered(&card.name) && !asks().was_allowed(&card, now_ms) {
        return Err(refuse(StatusCode::CONFLICT, format!("{} is already in the registry: changing a service's keys is the person's, in the registry itself", card.name)));
    }
    match asks().ask(card, now_ms) {
        Asked::Waiting { ask: kept, new } => {
            publish_asks(state);
            if new {
                audit(state, Some(&asker.slug), AUDIT_ASK, &kept);
                publish_at_deadline(state, kept.requested_ms, now_ms);
            }
            Ok(json!({
                "status": "asked",
                "expires_in_seconds": (OPEN_MS.saturating_sub(now_ms.saturating_sub(kept.requested_ms))).div_ceil(1000),
                "note": "the person is asked in your pane; ask_service again with the same arguments for their answer. No answer in time counts as a no",
            }))
        }
        Asked::Settled { outcome: Outcome::Allowed, .. } => Ok(json!({ "status": "allowed", "note": "the person allowed it; the service is in the registry" })),
        Asked::Settled { outcome: Outcome::Declined, retry_after_ms } => Ok(json!({
            "status": "declined",
            "retry_after_seconds": retry_after_ms.div_ceil(1000),
            "note": "the person said no to this service; it is not asked again for a while",
        })),
        Asked::Settled { outcome: Outcome::Expired, .. } => Ok(json!({
            "status": "expired",
            "note": "nobody answered in time, which is a no; ask again if the service is still needed",
        })),
    }
}

/// Tells every window the proposals waiting once the one asked at `requested_ms` has ended, so its card goes without anything else
/// happening: the windows read the list once and then only hear of changes.
fn publish_at_deadline(state: &AppState, requested_ms: u64, now_ms: u64) {
    if tokio::runtime::Handle::try_current().is_err() {
        return;
    }
    let (state, wait) = (state.clone(), until_deadline(requested_ms, now_ms));
    tokio::spawn(async move {
        tokio::time::sleep(wait).await;
        publish_asks(&state);
    });
}

/// Tells every window the proposals now waiting.
pub(crate) fn publish_asks(state: &AppState) {
    let event = crate::backend::mps_events::ServiceAsksEvent { asks: asks().list(agentmux_common::time::now_ms_u64()) };
    state.broker.publish_event::<crate::backend::mps_events::ServiceAsks>(&event, vec![], 0);
}

/// Records a proposal under the agent that made it, or an answer under the person (`by` is `None`).
fn audit(state: &AppState, by: Option<&str>, action: &str, ask: &ServiceAsk) {
    let note = format!("{} proposed the service {} ({}; {}; to {}): {}", ask.agent, ask.name, ask.kinds.join(","), ask.max_tier, ask.to.join(","), ask.reason);
    tracing::info!(action, "{note}");
    let request_id = uuid::Uuid::new_v4().to_string();
    state.reactive_handler.log_fleet_action_audit(by, &ask.asker_id, &ask.block_id, action, true, None, &request_id, Some(&note));
}

/// What the person allowed, as the card showed it: added to the registry with the agent that proposed it, signed by this install.
fn apply(ask: &ServiceAsk) -> Result<(), String> {
    let root = crate::srv_info::agentmux_root().ok_or_else(|| "services: this install has no root to keep the registry in".to_string())?;
    let seed = crate::backend::jekt_services::install_seed().ok_or_else(|| "services: this install has no key to sign the registry with".to_string())?;
    apply_in(&root, &seed, ask)
}

/// [`apply`] into the registry of `root`, signed with `seed`.
fn apply_in(root: &std::path::Path, seed: &[u8], ask: &ServiceAsk) -> Result<(), String> {
    let entry = json!({
        "name": ask.name,
        "keys": [ask.key],
        "kinds": ask.kinds,
        "max_tier": ask.max_tier,
        "to": ask.to,
        "proposed_by": ask.asker_id,
        "accepted_ms": agentmux_common::time::now_ms_u64(),
    });
    crate::backend::jekt_services::add_accepted(root, seed, entry).map_err(|e| format!("services: {e}"))
}

/// The person's answer to one proposal: taken once, by its id, and added exactly as the card showed it.
fn answer(state: &AppState, cmd: CommandServicesAskAnswerData) -> Result<ServicesAskAnswerResult, String> {
    answer_with(state, cmd, &apply)
}

/// [`answer`] with the way an allowed proposal is added.
fn answer_with(state: &AppState, cmd: CommandServicesAskAnswerData, add: &dyn Fn(&ServiceAsk) -> Result<(), String>) -> Result<ServicesAskAnswerResult, String> {
    let now = agentmux_common::time::now_ms_u64();
    let found = if cmd.allow { asks().find(&cmd.id, now) } else { asks().take(&cmd.id, now) };
    let Some(ask) = found else {
        publish_asks(state);
        return Ok(ServicesAskAnswerResult { outcome: "gone".to_string() });
    };
    if !cmd.allow {
        asks().settle(&ask, Outcome::Declined, now);
        publish_asks(state);
        audit(state, None, AUDIT_DECLINE, &ask);
        return Ok(ServicesAskAnswerResult { outcome: "declined".to_string() });
    }
    // An Allow that cannot be written leaves the proposal waiting: its card stays and shows why, and it is not remembered as a no.
    // The proposal leaves the list only once the service is in the registry.
    add(&ask)?;
    asks().take(&cmd.id, now);
    asks().settle(&ask, Outcome::Allowed, now);
    audit(state, None, AUDIT_ALLOW, &ask);
    publish_asks(state);
    Ok(ServicesAskAnswerResult { outcome: "added".to_string() })
}

pub(crate) async fn handle_service_ask(State(state): State<AppState>, caller: Option<Extension<Caller>>, Json(req): Json<AskRequest>) -> Response {
    let caller = caller.map(|Extension(c)| c);
    let run = || -> Result<Value, Refusal> {
        let asker = asker_named(&state, caller.as_ref(), "no agent token: Agents ask_service is an agent's proposal; the person edits the registry from the AgentMux window")?;
        ask(&state, &asker, &req, agentmux_common::time::now_ms_u64())
    };
    match run() {
        Ok(body) => Json(body).into_response(),
        Err(r) => (r.status, Json(json!({ "error": r.message }))).into_response(),
    }
}

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let st = state.clone();
    engine.register_typed(COMMAND_SERVICES_ASK_ANSWER, move |cmd: CommandServicesAskAnswerData, ctx| {
        let state = st.clone();
        async move {
            ctx.operator_only(ONLY_THE_PERSON_ANSWERS)?;
            answer(&state, cmd)
        }
    });
    engine.register_typed(COMMAND_SERVICES_ASKS, |_req: Value, ctx| async move {
        ctx.operator_only(ONLY_THE_PERSON_ANSWERS)?;
        Ok(ServicesAsksResult { asks: asks().list(agentmux_common::time::now_ms_u64()) })
    });
}

#[cfg(test)]
#[path = "service_ask_tests.rs"]
mod tests;
