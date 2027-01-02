// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Holding a jekt this instance can't deliver now: its agent is defined here
//! but not running (`SPEC_DURABLE_JEKT_DELIVERY_2026_09_24.md`), not signed in,
//! or out of quota (`SPEC_UNRESPONSIVE_AGENTS_2026_10_23.md` §5). The replay is
//! `jekt_held`. Moved out of `reactive.rs`, whose `deliver` calls these.

use serde_json::json;

use crate::backend::reactive::InjectionRequest;

use super::reactive::{defined_here, echo_local_delivery, replay, HoldReason};
use super::AppState;

/// Hold a jekt no tier could take, when every condition of
/// `SPEC_DURABLE_JEKT_DELIVERY_2026_09_24.md` §2.1 holds: a full-key,
/// host-tier request (a LAN caller never fills the hold); not a periodic
/// `cron` fire; and a target that is a known agent of this channel —
/// resolved to its row's UID, so a typo or a name registered later by
/// another block never receives the backlog. `None` keeps today's error.
///
/// The same rules hold a jekt the target's spawn gate refused
/// ([`HoldReason::NeedsLogin`]); the replay then waits for sign-in
/// (`jekt_held::still_needs_login`). Delivered by UID or held, a message
/// keeps its one-delivery `replay` reservation.
pub(in crate::server) async fn hold_for_absent_target(
    state: &AppState,
    auth_via: super::ReactiveAuthVia,
    req: &InjectionRequest,
    resp: &crate::backend::reactive::types::InjectionResponse,
    reason: HoldReason,
    replay: &mut replay::Reservation,
) -> Option<serde_json::Value> {
    if reason == HoldReason::NotRunning {
        if let Some(refused) = refuse_if_cannot_run(state, req, resp).await {
            return Some(refused);
        }
    }
    hold_with_reason(state, auth_via, req, resp, reason, None, replay).await
}

/// The answer to a message for a stopped agent that can never run as it is set up (`agent_lifecycle::cannot_run`): it is
/// not started and the message is not kept for 24 h, so the sender is told now, as a message to it while it runs is.
async fn refuse_if_cannot_run(state: &AppState, req: &InjectionRequest, resp: &crate::backend::reactive::types::InjectionResponse) -> Option<serde_json::Value> {
    let (mstore, target) = (state.mstore.clone(), req.target_agent.clone());
    let (uid, _) = tokio::task::spawn_blocking(move || defined_here(&mstore, &target)).await.ok().flatten()?;
    let why = super::agent_lifecycle::cannot_run(state, &uid)?;
    Some(cannot_run_answer(&resp.request_id, &req.target_agent, why))
}

/// The answer to a message for the agent `target` that can't run as it is set up, for `why`. Named so a peer that forwarded
/// the message returns it as it is (`peer_refused`), not as a stale route.
fn cannot_run_answer(request_id: &str, target: &str, why: &str) -> serde_json::Value {
    json!({
        "success": false,
        "request_id": request_id,
        "error": format!("agent {target} can't take this message: {why}"),
        "refused_reason": CANNOT_RUN,
        "retry_when": "never",
    })
}

/// `refused_reason` of an answer to a message for an agent that can never run as it is set up.
const CANNOT_RUN: &str = "cannot_run";

/// Whether a verified message from another machine waits for an agent that can't work, as a local one does, and for one defined
/// here that is not running (this machine answered the sender's lookup for it, so it keeps the message; a peer starts it only
/// when AgentMux stopped it by itself, `jekt_start::may_start_sleeping`). An agent defined nowhere here is left to the routing tiers (`route_for_absent`).
fn peer_waits(reason: HoldReason, req: &InjectionRequest, resp: &crate::backend::reactive::types::InjectionResponse) -> bool {
    let waits = matches!(reason, HoldReason::NeedsLogin | HoldReason::Limited | HoldReason::Starting)
        || (reason == HoldReason::NotRunning && req.delivery_tier.as_deref() == Some("lan"));
    waits && hold_applies_to_peer(req, resp)
}

/// A message an agent of this instance could not take for a reason that passes on its own: its spawn
/// gate refused (not signed in: recoverable, so it is held for sign-in instead of failed,
/// SPEC_JEKT_DELIVERY_STATES_AND_MAILBOX_2026_10_01.md Phase 0 item 4), or its pane is open and its
/// controller is not there yet (AgentMux is starting: held until the controller registers). No other
/// tier can run it either: the agent lives on this instance. `None` for any other error, and for a
/// starting agent's message the hold doesn't apply to, which keeps its error.
pub(in crate::server) async fn hold_for_refusal_here(
    state: &AppState,
    auth_via: super::ReactiveAuthVia,
    req: &InjectionRequest,
    resp: &crate::backend::reactive::types::InjectionResponse,
    replay: &mut replay::Reservation,
) -> Option<serde_json::Value> {
    let error = resp.error.as_deref().unwrap_or_default();
    let reason = wait_for_refusal(error)?;
    if reason == HoldReason::NeedsLogin {
        let held = hold_for_absent_target(state, auth_via, req, resp, reason, replay).await;
        // A route's refusal that can't be held is told as it is: no sign-in would clear it.
        if !super::jekt_held::is_spawn_gate_refusal(error) {
            return held;
        }
        return Some(held.unwrap_or_else(|| needs_login_refusal(serde_json::to_value(resp).unwrap_or_default())));
    }
    hold_for_absent_target(state, auth_via, req, resp, reason, replay).await
}

/// Why a message whose delivery failed with `error` waits instead of being answered with it: the spawn gate refused it,
/// or its agent is starting (the pane's controller is not there yet, or another start is renewing its sign-in). `None`
/// for any other error.
fn wait_for_refusal(error: &str) -> Option<HoldReason> {
    if super::jekt_held::waits_for_the_gate(error) {
        return Some(HoldReason::NeedsLogin);
    }
    let starting = crate::backend::reactive::controller_wait::is_no_controller(error) || crate::backend::reactive::is_sign_in_renewing(error);
    starting.then_some(HoldReason::Starting)
}

/// What the sender of a message held for the spawn gate is told.
fn held_for_the_gate_text(target: &str, refusal: &str) -> String {
    if refusal.contains(crate::identity::resolver::MODEL_ROUTE_UNUSABLE_MARK) {
        return format!("agent {target}'s model route can't be used — held for delivery on this AgentMux instance for up to 24 h, delivered once a usable model is picked for it");
    }
    format!("agent {target} is not signed in — held for delivery on this AgentMux instance for up to 24 h, delivered when it signs in")
}

/// A message from a machine on the LAN that proved who it is, for an agent defined here that is not running: kept here, as for
/// a local sender, instead of being routed on to the relay as if the agent were nowhere. The sender chose this machine because it
/// answered its lookup for the agent (`handle_reactive_agent`). Called once the same-machine and LAN tiers found no live copy.
/// `None` for any other message, for a name defined nowhere here, and for an agent whose relay lease another install holds.
pub(super) async fn hold_for_stopped_here(
    state: &AppState,
    auth_via: super::ReactiveAuthVia,
    req: &InjectionRequest,
    resp: &crate::backend::reactive::types::InjectionResponse,
    replay: &mut replay::Reservation,
) -> Option<serde_json::Value> {
    if !lan_peer_asks_for_missing(req, resp) {
        return None;
    }
    let (mstore, target) = (state.mstore.clone(), req.target_agent.clone());
    let (_, slug) = tokio::task::spawn_blocking(move || defined_here(&mstore, &target)).await.ok().flatten()?;
    if crate::muxbus::wan_lease::held_elsewhere(&slug).is_some() {
        return None;
    }
    hold_for_absent_target(state, auth_via, req, resp, HoldReason::NotRunning, replay).await
}

/// A scheduled prompt ([`is_one_step_message`]) for an agent defined here that no tier of this computer or the LAN took. It
/// stays off the relay, where a copy can come back beside the run's own or be dropped: it is kept and starts its agent
/// ([`holds_here`]), or answers "agent not found". With `unclear`, another AgentMux may have taken it, and the answer says so.
/// `None` for any other message, a name defined nowhere here, and an agent another computer runs (the relay takes that one).
pub(super) async fn scheduled_for_absent(
    state: &AppState,
    auth_via: super::ReactiveAuthVia,
    req: &InjectionRequest,
    resp: &crate::backend::reactive::types::InjectionResponse,
    unclear: bool,
    replay: &mut replay::Reservation,
) -> Option<serde_json::Value> {
    if !is_one_step_message(state, req) {
        return None;
    }
    let (_, slug) = meant_here(&state.mstore, pane_uid(state, &req.target_agent).as_deref(), &req.target_agent)?;
    if unclear {
        let why = format!("another AgentMux was sent the message for {} and gave no clear answer; it may have it, so it is not sent again", req.target_agent);
        return Some(json!({ "success": false, "request_id": resp.request_id, "error": why }));
    }
    let away = crate::muxbus::wan_lease::held_elsewhere(&slug).is_some_and(|by| !crate::muxbus::wan_lease::holder_on_this_computer(&by));
    if away {
        return None;
    }
    let held = hold_for_absent_target(state, auth_via, req, resp, HoldReason::NotRunning, replay).await;
    Some(held.unwrap_or_else(|| serde_json::to_value(resp).unwrap_or_default()))
}

/// Whether `req` is a message from a LAN peer that proved who it is, to a target this instance has no running agent for.
fn lan_peer_asks_for_missing(req: &InjectionRequest, resp: &crate::backend::reactive::types::InjectionResponse) -> bool {
    resp.error.as_deref().is_some_and(|e| e.starts_with("agent not found")) && req.delivery_tier.as_deref() == Some("lan") && verified_peer(req)
}

/// Why messages to the agent on `block_id` wait now: it is signed out, or
/// out of quota until a known reset. A confirmed sign-in clears auth failures.
/// Limits without a reset still allow turns to discover recovery. While a probe turn
/// runs (`limit_probe`) the pane counts as working, but its limit still holds
/// until that turn clears it. BLOCKING.
pub(in crate::server) fn holding_unavailable(
    mstore: &crate::backend::storage::store::Store,
    block_id: &str,
) -> Option<crate::backend::agent_state::Unavailable> {
    let now_ms = agentmux_common::time::now_ms_u64();
    crate::backend::agent_state::unavailable_of_block(mstore, None, block_id, now_ms)
        .filter(holds_messages)
        .or_else(|| super::limit_probe::unavailable_while_probing(mstore, block_id, now_ms))
}

/// Whether messages to an agent that is `unavailable` wait for it.
fn holds_messages(unavailable: &crate::backend::agent_state::Unavailable) -> bool {
    use crate::backend::agent_availability::{of_unavailable, verdict, Verdict, WaitReason};
    let rule = verdict(&of_unavailable(unavailable), false, true, None, || false);
    matches!(rule, Verdict::Wait { reason: WaitReason::UsageLimit | WaitReason::NeedsLogin, .. })
}

/// The limit messages to the agent on `block_id` would wait for if it were started now. [`holding_unavailable`] asks its controller,
/// and an agent nothing has started since AgentMux did has none; what its last turn failed on is still stored. Only a failure with a
/// known end counts, by the same rules: a refused sign-in or account can have been put right since without the stored failure being
/// cleared, and the start is what finds that out. `None` for one that has a controller. BLOCKING.
pub(super) fn limit_if_started(mstore: &crate::backend::storage::store::Store, block_id: &str) -> Option<crate::backend::agent_state::Unavailable> {
    use crate::backend::agent_state::{decide, failure_of_block, StateInputs, Unavailable};
    use crate::backend::blockcontroller::{get_controller, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING};
    if get_controller(block_id).is_some() {
        return None;
    }
    let now_ms = agentmux_common::time::now_ms_u64();
    let failure = failure_of_block(&mstore.get::<crate::backend::obj::Block>(block_id).ok()??).filter(|f| f.resets_at_ms.is_some())?;
    let state = decide(&StateInputs {
        controller_type: BLOCK_CONTROLLER_PERSISTENT,
        process_status: STATUS_RUNNING,
        failure: Some((failure.code, failure.resets_at_ms)),
        now_ms,
        ..Default::default()
    })?;
    let since_ms = failure.at_ms.unwrap_or(now_ms).min(now_ms);
    Some(Unavailable { state, code: failure.code, title: failure.title, resets_at_ms: failure.resets_at_ms, since_ms, account_id: None }).filter(holds_messages)
}

/// Whether a peer's answer to a forwarded jekt is a refusal by an instance
/// that has the agent (its files refused, the agent out of quota, or the message held), to be
/// returned as is: not a stale route to evict and route around.
pub(super) fn peer_refused(body: &serde_json::Value) -> bool {
    body.get("files_refused").and_then(|v| v.as_bool()) == Some(true)
        // Kept by the instance that has the agent: not a stale route, and not to be sent again by another.
        || body.get("held").and_then(|v| v.as_bool()) == Some(true)
        || body.get("refused_reason").and_then(|v| v.as_str()).is_some()
        || body.get("error").and_then(|v| v.as_str()).is_some_and(crate::backend::reactive::is_unavailable_refusal)
}

/// [`holding_unavailable`] for the agent of this instance that `target`
/// names. `None` for an agent that can work, and for a target that isn't
/// registered here (an absent or remote one: the tiers below decide, and the
/// receiving instance checks again).
pub(super) async fn local_target_unavailable(state: &AppState, target: &str) -> Option<crate::backend::agent_state::Unavailable> {
    use crate::backend::reactive::handler::LookupOutcome;
    let target = crate::backend::reactive::sanitize::route_name(target)?;
    let LookupOutcome::One(reg) = state.reactive_handler.lookup_delivery_target(&target) else {
        return None;
    };
    let mstore = state.mstore.clone();
    tokio::task::spawn_blocking(move || holding_unavailable(&mstore, &reg.block_id)).await.ok().flatten()
}

/// What delivery checks before a message reaches a running agent: unavailable (held, or
/// refused where it can't be held), or a session gone cold (`jekt_cold`). `None` delivers.
pub(super) async fn hold_before_delivery(
    state: &AppState,
    auth_via: super::ReactiveAuthVia,
    req: &InjectionRequest,
    replay: &mut replay::Reservation,
) -> Option<serde_json::Value> {
    if super::jekt_start::misses_a_stopped_agent(state, req) {
        // Worded as for an agent that is not there, which the job records as `target_stopped`.
        let why = format!("agent not found: {} is stopped on purpose, and a job's run does not start it", req.target_agent);
        return Some(serde_json::json!({ "success": false, "request_id": req.request_id.clone().unwrap_or_default(), "error": why }));
    }
    if let Some(unavailable) = local_target_unavailable(state, &req.target_agent).await {
        return Some(hold_for_unavailable(state, auth_via, req, &unavailable, replay).await);
    }
    if let Some(held) = hold_if_api_offline(state, auth_via, req, replay).await {
        return Some(held);
    }
    if let Some(held) = hold_if_waiting_for_a_start(state, auth_via, req, replay).await {
        return Some(held);
    }
    super::jekt_cold::hold_if_cold(state, auth_via, req, replay).await
}

/// What the files route (`jekt_files::receive`) does before a byte of a file is read, for an agent that can't work now
/// (signed out, or out of quota until a known reset: SPEC_UNRESPONSIVE_AGENTS_2026_10_23.md §5) or that `req` is no reason
/// to start. A verified peer's message waits for it, files and all: `Ok`, with why it can't work when it can't, and
/// [`hold_received_files`] holds it once the files are in the store. Any other is answered now, as `reactive::deliver`
/// answers one: `Err`.
pub(super) async fn before_files_are_read(
    state: &AppState,
    auth_via: super::ReactiveAuthVia,
    req: &InjectionRequest,
    files_withheld: bool,
    replay: &mut replay::Reservation,
) -> Result<Option<crate::backend::agent_state::Unavailable>, serde_json::Value> {
    let unavailable = local_target_unavailable(state, &req.target_agent).await;
    if peer_files_wait(req, files_withheld) {
        return Ok(unavailable);
    }
    let answer = match unavailable {
        Some(unavailable) => Some(hold_for_unavailable(state, auth_via, req, &unavailable, replay).await),
        None => hold_if_waiting_for_a_start(state, auth_via, req, replay).await,
    };
    answer.map_or(Ok(None), Err)
}

/// The files that arrived whole are in the store, which keeps them for a hold; the replay builds what the agent is given
/// for them, and says so for any that didn't arrive. `Some` is the answer to a message that is not delivered now. Whether
/// it waits for a start is asked here again: the agent may have stopped while the files arrived.
pub(super) async fn hold_received_files(
    state: &AppState,
    auth_via: super::ReactiveAuthVia,
    req: &InjectionRequest,
    unavailable: Option<&crate::backend::agent_state::Unavailable>,
    replay: &mut replay::Reservation,
) -> Option<serde_json::Value> {
    match unavailable {
        Some(unavailable) => Some(hold_for_unavailable(state, auth_via, req, unavailable, replay).await),
        None => hold_if_waiting_for_a_start(state, auth_via, req, replay).await,
    }
}

/// A message for a registered agent with no process that is no reason to start one (`jekt_start::waits_for_a_start`):
/// held as for an agent that is not running, or refused where nothing can keep it. `None` delivers.
pub(super) async fn hold_if_waiting_for_a_start(
    state: &AppState,
    auth_via: super::ReactiveAuthVia,
    req: &InjectionRequest,
    replay: &mut replay::Reservation,
) -> Option<serde_json::Value> {
    use crate::backend::reactive::handler::LookupOutcome;
    use crate::backend::reactive::sanitize::route_name;
    let route = route_name(&req.target_agent)?;
    if req.source_agent.as_deref().and_then(route_name).as_deref() == Some(route.as_str()) {
        return None;
    }
    let LookupOutcome::One(reg) = state.reactive_handler.lookup_delivery_target(&route) else {
        return None;
    };
    let (mstore, asked) = (state.mstore.clone(), req.clone());
    let uid = reg.uid.unwrap_or_default();
    let waits = tokio::task::spawn_blocking(move || super::jekt_start::waits_for_a_start(&mstore, &asked, &reg.block_id, &uid)).await;
    if !waits.unwrap_or(false) {
        return None;
    }
    let target = &req.target_agent;
    let resp = crate::backend::reactive::types::InjectionResponse {
        deferred: None,
        success: false,
        request_id: req.request_id.clone().filter(|id| !id.is_empty()).unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
        block_id: None,
        error: Some(format!("agent {target} is not running")),
        timestamp: agentmux_common::time::now_ms_u64(),
        effective_tier: None,
        requires_stop: None,
        channel_verified: None,
    };
    if let Some(held) = hold_with_reason(state, auth_via, req, &resp, HoldReason::NotRunning, None, replay).await {
        return Some(held);
    }
    let reason = crate::backend::agent_availability::WaitReason::NotRunning;
    Some(with_refusal(serde_json::to_value(&resp).unwrap_or_default(), reason, None))
}

/// Whether a message to the agent on `block_id` would start a turn its offline model API fails
/// (`agent_status::decide`, spec D2 of `SPEC_AGENT_AVAILABILITY_EVERY_PATH_ONE_DECISION_2026_10_31.md`).
/// BLOCKING.
pub(super) fn api_is_offline_for(mstore: &crate::backend::storage::store::Store, block_id: &str, net: &crate::connectivity::ConnectivityStatus, now_ms: u64) -> bool {
    use crate::backend::agent_status::{decide, Decision, Intent};
    let block = mstore.get::<crate::backend::obj::Block>(block_id).ok().flatten();
    let status = super::availability_view::status_of(mstore, Some(block_id), block.as_ref(), net, now_ms);
    let message = Intent::Message { urgent: false, routine: true, cold_after_ms: None };
    matches!(decide(&status, message, || false), Decision::Wait { reason: crate::backend::agent_availability::WaitReason::ApiOffline, .. })
}

/// Hold a message to a running agent that is between turns while its model API is offline, until the
/// API answers. It is not injected into a turn that would fail, and it is held under the rules of any
/// hold (a host-tier, full-key sender; never a cron fire or the agent's own message): a message the hold
/// does not apply to is delivered as before. `None` delivers.
async fn hold_if_api_offline(
    state: &AppState,
    auth_via: super::ReactiveAuthVia,
    req: &InjectionRequest,
    replay: &mut replay::Reservation,
) -> Option<serde_json::Value> {
    use crate::backend::reactive::handler::LookupOutcome;
    use crate::backend::reactive::sanitize::route_name;
    let route = route_name(&req.target_agent)?;
    if req.source_agent.as_deref().and_then(route_name).as_deref() == Some(route.as_str()) {
        return None;
    }
    let LookupOutcome::One(reg) = state.reactive_handler.lookup_delivery_target(&route) else {
        return None;
    };
    let mstore = state.mstore.clone();
    let offline = tokio::task::spawn_blocking(move || {
        api_is_offline_for(&mstore, &reg.block_id, &crate::connectivity::status(), agentmux_common::time::now_ms_u64())
    })
    .await
    .unwrap_or(false);
    if !offline {
        return None;
    }
    let target = &req.target_agent;
    let resp = crate::backend::reactive::types::InjectionResponse {
        deferred: None,
        success: false,
        request_id: req.request_id.clone().filter(|id| !id.is_empty()).unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
        block_id: None,
        error: Some(format!("agent {target}'s model API is offline")),
        timestamp: agentmux_common::time::now_ms_u64(),
        effective_tier: None,
        requires_stop: None,
        channel_verified: None,
    };
    tracing::info!(target = %target, "reactive inject: the target's model API is offline, holding the message");
    hold_with_reason(state, auth_via, req, &resp, HoldReason::ApiOffline, None, replay).await
}

/// Hold a message for an agent that can't work now (`unavailable`), or,
/// where the hold doesn't apply (a LAN or cross-channel hop, a cron fire),
/// refuse it with the reason: either way it is not injected into a turn
/// that would fail and lose it. The refusal begins with
/// [`crate::backend::reactive::UNAVAILABLE_PREFIX`].
pub(super) async fn hold_for_unavailable(
    state: &AppState,
    auth_via: super::ReactiveAuthVia,
    req: &InjectionRequest,
    unavailable: &crate::backend::agent_state::Unavailable,
    replay: &mut replay::Reservation,
) -> serde_json::Value {
    use crate::backend::agent_state::AgentState;
    let reason = HoldReason::for_state(unavailable.state).unwrap_or(HoldReason::Limited);
    let target = &req.target_agent;
    let busy = unavailable.title == crate::agents::failure::PROVIDER_BUSY_TITLE;
    let why = match (unavailable.state, unavailable.resets_at_ms.and_then(local_time_label)) {
        (AgentState::SignedOut, _) => format!("{target} needs to sign in again"),
        (_, Some(until)) if busy => format!("{target}'s provider is busy until {until}"),
        (_, None) if busy => format!("{target}'s provider is busy"),
        (_, Some(until)) => format!("{target}'s account is out of quota until {until}"),
        (_, None) => format!("{target}'s account is out of quota"),
    };
    let resp = crate::backend::reactive::types::InjectionResponse {
        deferred: None,
        success: false,
        request_id: req.request_id.clone().filter(|id| !id.is_empty()).unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
        block_id: None,
        error: Some(format!("{}{why}", crate::backend::reactive::UNAVAILABLE_PREFIX)),
        timestamp: agentmux_common::time::now_ms_u64(),
        effective_tier: None,
        requires_stop: None,
        channel_verified: None,
    };
    tracing::info!(target = %target, state = ?unavailable.state, "reactive inject: target can't work now, holding or refusing");
    if let Some(held) = hold_with_reason(state, auth_via, req, &resp, reason, unavailable.resets_at_ms, replay).await {
        if held.get("held").and_then(|h| h.as_bool()) == Some(true) {
            super::limit_probe::maybe_probe(state, req, unavailable).await;
        }
        return held;
    }
    with_refusal(serde_json::to_value(&resp).unwrap_or_default(), reason.wait_reason(), unavailable.resets_at_ms)
}

/// `body`, the answer to a message refused (not kept) because the agent can't take it now, with
/// the reason as data: `refused_reason` (the `held_reason` strings), `retry_when` and, when
/// known, `until_ms`. A sender reads these instead of the wording of `error`.
pub(super) fn with_refusal(
    mut body: serde_json::Value,
    reason: crate::backend::agent_availability::WaitReason,
    until_ms: Option<u64>,
) -> serde_json::Value {
    body["refused_reason"] = json!(reason.as_str());
    body["retry_when"] = json!(reason.retry_when());
    if let Some(until) = until_ms {
        body["until_ms"] = json!(until);
    }
    body
}

/// [`with_refusal`] for a spawn gate that refused: the agent is not signed in.
pub(super) fn needs_login_refusal(body: serde_json::Value) -> serde_json::Value {
    with_refusal(body, crate::backend::agent_availability::WaitReason::NeedsLogin, None)
}

/// "Sun 7:00 PM": a reset time in the person's zone, as the Kanban and
/// Swarm show it (`agent_state::Unavailable::reason`).
pub(super) fn local_time_label(ms: u64) -> Option<String> {
    crate::backend::person_zone::format(i64::try_from(ms).ok()?, "%a %-I:%M %p")
}

/// The held message is kept: its replay pass is done, the sender is told it was accepted, and the hold is counted.
fn accept_held(replay: &mut replay::Reservation, req: &InjectionRequest, kept_held: bool) {
    replay.delivered();
    tell_sender_accepted(req, kept_held);
    crate::backend::agent_resolve::record_uid_fallback("jekt.held");
}

/// `req` given by UID to its agent, registered here under another of its names. `Err` is the answer to the sender: it
/// was delivered, or the agent refused it. `Ok` is why it is held after all, with what the delivery said.
fn deliver_by_uid(state: &AppState, req: &InjectionRequest, uid: &str, replay: &mut replay::Reservation) -> Result<(HoldReason, String), serde_json::Value> {
    let resp = state.reactive_handler.inject_message(req.addressed_by_uid(uid));
    if resp.success {
        replay.delivered();
        // As addressed, so the sender's echo names whom it wrote to.
        echo_local_delivery(state, req, &resp);
    }
    let why = resp.error.as_deref().and_then(|error| {
        // It unregistered between the check and the delivery.
        if error.starts_with("agent not found") { Some(HoldReason::NotRunning) } else { wait_for_refusal(error) }
    });
    match why {
        Some(why) => Ok((why, resp.error.unwrap_or_default())),
        None => Err(serde_json::to_value(&resp).unwrap_or_default()),
    }
}

/// The UID of the agent whose pane a delivery to `target` reaches, when one answers here.
pub(super) fn pane_uid(state: &AppState, target: &str) -> Option<String> {
    use crate::backend::reactive::handler::LookupOutcome;
    let route = crate::backend::reactive::sanitize::route_name(target)?;
    match state.reactive_handler.lookup_delivery_target(&route) {
        LookupOutcome::One(reg) => reg.uid,
        _ => None,
    }
}

/// The UID and slug of the agent a message to `target` is for: the one whose pane a delivery would reach (`pane_uid`),
/// else the one defined here that the name means. The two can differ: "Noa-2" reaches the pane of the agent now named
/// "Noa 2", while one renamed from it still has the id `noa-2`. So whatever holds, starts or refuses by a name asks this,
/// where a pane may answer to it. BLOCKING.
pub(super) fn meant_here(mstore: &crate::backend::storage::store::Store, pane_uid: Option<&str>, target: &str) -> Option<(String, String)> {
    pane_uid.and_then(|uid| defined_here(mstore, uid)).or_else(|| defined_here(mstore, target))
}

/// [`hold_for_absent_target`], with the reset time of a usage limit for the
/// answer (`held_until_ms`).
async fn hold_with_reason(
    state: &AppState,
    auth_via: super::ReactiveAuthVia,
    req: &InjectionRequest,
    resp: &crate::backend::reactive::types::InjectionResponse,
    reason: HoldReason,
    until_ms: Option<u64>,
    replay: &mut replay::Reservation,
) -> Option<serde_json::Value> {
    use crate::backend::storage::jekt_held::HoldOutcome;
    if !holds_here(state, auth_via, req, resp, reason) && !peer_waits(reason, req, resp) {
        return None;
    }
    let mut held = held_row(req, resp.request_id.clone(), agentmux_common::time::now_ms());
    let mstore = state.mstore.clone();
    let pane = pane_uid(state, &req.target_agent);
    let outcome = tokio::task::spawn_blocking(move || {
        held.target_uid = meant_here(&mstore, pane.as_deref(), &held.target_agent)?.0;
        Some(held)
    })
    .await
    .ok()
    .flatten()?;
    // Registered under another of its names (the handler binds only the
    // display and stable ones): it is running, so deliver by UID now rather
    // than tell the sender it is not. Not for a spawn-gate refusal: that
    // target is registered, and a retry now would only be refused again.
    let mut reason = reason;
    // What the last delivery tried said: the caller's, or the one by UID.
    let mut refusal = resp.error.clone().unwrap_or_default();
    if reason == HoldReason::NotRunning && state.reactive_handler.has_uid_registration(&outcome.target_uid) && !super::jekt_start::registered_agent_waits(state, req, &outcome.target_uid) {
        match deliver_by_uid(state, req, &outcome.target_uid, replay) {
            Ok((why, said)) => (reason, refusal) = (why, said),
            Err(answer) => return Some(answer),
        }
    }
    if let Some(refused) = super::jekt_terms::refuse_hold_of_action(req) { return Some(refused); }
    let target_uid = outcome.target_uid.clone();
    let mstore = state.mstore.clone();
    // A one-message job's run is known by its message's id, and the job keeps one copy of its own.
    let own_copy = is_one_step_message(state, req);
    let (outcome, duplicate_of) = tokio::task::spawn_blocking(move || keep_once(&mstore, reason, &outcome, own_copy)).await.ok()?;
    let target = &req.target_agent;
    match outcome {
        Ok(kept @ (HoldOutcome::Held | HoldOutcome::AlreadyHeld)) => {
            accept_held(replay, req, kept == HoldOutcome::Held);
            let start = match reason { HoldReason::NotRunning => super::jekt_start::start_for_held(state, req, &target_uid), HoldReason::Starting => super::jekt_start::HeldStart::Starting, _ => super::jekt_start::HeldStart::No };
            let error = match reason {
                HoldReason::NotRunning | HoldReason::Starting => start.not_running_text(target),
                HoldReason::NeedsLogin => {
                    if super::jekt_held::waits_for_the_gate(&refusal) {
                        super::jekt_held::mark_needs_login(&target_uid);
                    }
                    held_for_the_gate_text(target, &refusal)
                }
                HoldReason::Limited => format!(
                    "agent {target}'s account is out of quota — held for delivery on this AgentMux instance for up to 24 h, delivered when it can work again (an account move or the reset)"
                ),
                HoldReason::ApiOffline => format!("agent {target}'s model API is offline — held for up to 24 h, delivered when it answers again"),
                HoldReason::Idle | HoldReason::Quota | HoldReason::PeerOffline => format!("agent {target}'s session is idle — held until it is next active"), // `jekt_cold` and `reactive::peer_hold` have their own answers; never through here
            };
            let mut answer = json!({
                "success": false,
                "held": true,
                "held_reason": reason.as_str(),
                "retry_when": reason.wait_reason().retry_when(),
                "request_id": resp.request_id,
                "error": error,
            });
            start.annotate(&mut answer);
            note_duplicate(&mut answer, target, duplicate_of);
            if let Some(until) = until_ms.filter(|_| reason == HoldReason::Limited) {
                answer["held_until_ms"] = json!(until);
                if let Some(label) = local_time_label(until) {
                    answer["held_until"] = json!(label);
                }
            }
            Some(answer)
        }
        Ok(HoldOutcome::Full) => Some(json!({
            "success": false,
            "request_id": resp.request_id,
            "error": format!("{refusal} (hold full: too many messages already held for {target})"),
        })),
        Err(e) => {
            tracing::warn!(error = %e, target = %target, "durable jekt: hold failed");
            None
        }
    }
}

/// A LAN message was held for its agent: its sender is told `accepted`, so it stops sending the message again, and how it ends is told by the hold.
/// Only a message that was kept (`kept`) is accepted: the first of two with the same words stands in the other's place.
pub(super) fn tell_sender_accepted(req: &InjectionRequest, kept: bool) {
    let owed = crate::backend::jekt_receipts::Owed::of(req).filter(|_| kept && req.delivery_tier.as_deref() == Some("lan"));
    if let Some(owed) = owed {
        owed.send(crate::backend::jekt_receipts::State::Accepted);
    }
}

/// The copy a resend was not held beside: its request id, and the seconds its own sender's deadline leaves it when that
/// ends before its hold does.
type Standing = (String, Option<u64>);

/// Hold `row`, unless the same words from the same sender are already waiting for a stopped agent: a resend of a
/// message the sender had no good answer to. It is not held beside the first (both would be delivered, and the work
/// done twice); the first one stands, and comes back.
fn keep_once(
    mstore: &crate::backend::storage::store::Store,
    reason: HoldReason,
    row: &crate::backend::storage::jekt_held::HeldJekt,
    own_copy: bool,
) -> (Result<crate::backend::storage::jekt_held::HoldOutcome, crate::backend::storage::StoreError>, Option<Standing>) {
    if !own_copy && matches!(reason, HoldReason::NotRunning | HoldReason::Starting) {
        let now = agentmux_common::time::now_ms();
        return match mstore.jekt_held_insert_once(row, now) {
            Ok((outcome, first)) => (Ok(outcome), first.map(|id| standing(mstore, &row.target_uid, id, now))),
            Err(e) => (Err(e), None),
        };
    }
    (mstore.jekt_held_insert(row), None)
}

/// The held copy `id` of `target_uid`, with what its sender's deadline leaves it at `now_ms`.
fn standing(mstore: &crate::backend::storage::store::Store, target_uid: &str, id: String, now_ms: i64) -> Standing {
    let held = mstore.jekt_held_unread_get(target_uid, &id).ok().flatten();
    let own_at = held.and_then(|h| h.sender_expires_at_ms.filter(|at| *at < h.expires_at_ms));
    (id, own_at.map(|at| u64::try_from((at - now_ms) / 1000).unwrap_or(0)))
}

/// Say in the answer that the message was not held again, which one stands, and how long that one is kept.
fn note_duplicate(answer: &mut serde_json::Value, target: &str, first: Option<Standing>) {
    let Some((first, own_left_s)) = first else { return };
    if let Some(secs) = own_left_s {
        answer["held_for_s"] = json!(secs);
    }
    let error = answer["error"].as_str().unwrap_or_default().to_string();
    // The id to follow is the held one: the resend was never stored.
    answer["request_id"] = json!(first);
    answer["duplicate_of"] = json!(first);
    answer["error"] = json!(format!("the same message to {target} is already held ({first}) and is not held twice; {error}"));
}

/// The row to keep for `req`: what the recipient would be given, with the
/// verdicts it was accepted with. `target_uid` is filled in by the caller.
pub(super) fn held_row(req: &InjectionRequest, request_id: String, now: i64) -> crate::backend::storage::jekt_held::HeldJekt {
    use crate::backend::storage::jekt_held::HeldJekt;
    use agentmux_common::jekt_windows::HELD_TTL_MS;
    HeldJekt {
        request_id,
        target_uid: String::new(),
        target_agent: req.target_agent.clone(),
        source_agent: req.source_agent.clone().unwrap_or_default(),
        audit_source_uid: req.audit_source_uid.clone(),
        // What the recipient would receive — sanitized and truncated to the
        // delivery limit — never the unbounded body (Codex P2 on #3632).
        message: crate::backend::reactive::sanitize::sanitize_message(&req.message),
        priority: req.priority.clone().unwrap_or_default(),
        jekt_tier: req
            .jekt_tier
            .as_ref()
            .and_then(|t| serde_json::to_value(t).ok())
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default(),
        delivery_tier: if verified_peer(req) { req.delivery_tier.clone().unwrap_or_default() } else { "host".to_string() },
        // What a Chat message was proven by is not kept: it replays as an ordinary jekt that only names its sender.
        sig_verified: if req.chat.is_some() || req.source_agent.as_deref() == Some(crate::backend::reactive::CHAT_SENDER) { None } else { req.sig_verified },
        reagent_verified: req.reagent_verified,
        lan_verified: req.lan_verified,
        channel_verified: req.channel_verified,
        is_transcript_request: req.is_transcript_request,
        transcript_request_escalate_forced: req.transcript_request_escalate_forced,
        read_at_ms: 0,
        claimed_at_ms: 0,
        claimed_by: String::new(),
        // Kept so the replay labels a no-token send exactly as it was accepted (§7.2).
        unproven: req.unproven,
        files_json: req
            .files
            .as_ref()
            .and_then(|f| serde_json::to_string(f).ok())
            .unwrap_or_default(),
        sent_at_ms: now,
        expires_at_ms: now + HELD_TTL_MS,
        // The sender's own deadline rides the row (issue #3894): the replay
        // drops it instead of delivering it stale once it has passed, and the
        // expiry sweep drops it whatever the hold reason. None keeps today's
        // 24 h behaviour exactly.
        sender_expires_at_ms: req.expires_at_ms,
        attempts: 0,
        last_error: String::new(),
        hold_reason: String::new(),
        wan_json: noting_proof(noting_no_reply(wan_json_of(req), req), req),
    }
}

/// `wan_json` with who the sender was proven to be (`jekt_sender`), which the replay gives the message back.
fn noting_proof(wan_json: String, req: &InjectionRequest) -> String {
    let Some(proof) = req.sender_proof.as_deref() else { return wan_json };
    let mut kept = serde_json::from_str(&wan_json).ok().filter(serde_json::Value::is_object).unwrap_or_else(|| json!({}));
    kept["proof"] = json!(proof);
    kept.to_string()
}

/// `wan_json` with the fact that no reply was wanted, so the replay asks the same of the message at any age, after a
/// restart too (the row has no `reply` column).
fn noting_no_reply(wan_json: String, req: &InjectionRequest) -> String {
    if req.reply.as_deref() != Some("none") {
        return wan_json;
    }
    let mut kept = serde_json::from_str(&wan_json).ok().filter(serde_json::Value::is_object).unwrap_or_else(|| json!({}));
    kept["no_reply"] = json!(true);
    kept.to_string()
}

/// The row for an outside assistant's message to its leader: [`held_row`], and the service name and kind the message was
/// delivered under, in `wan_json`, so the replay (`request_from_held`) gives it the same service marker (`TRUST=service-verified`,
/// `SERVICE=`, tier `info`). Called only by the assistant hold: no request from outside reaches it, and a row of any other
/// kind is never given these.
pub(super) fn held_assistant_row(req: &InjectionRequest, request_id: String, now: i64) -> crate::backend::storage::jekt_held::HeldJekt {
    let mut row = held_row(req, request_id, now);
    if let Some(delivery) = req.v2.as_ref() {
        if let Some(admitted) = delivery.service.as_deref() {
            row.wan_json = json!({ "assistant": { "service": admitted.name, "kind": delivery.kind } }).to_string();
        }
    }
    row
}

/// What a held message from another machine keeps beside it, as JSON ('' for any other): the WAN verdict of an approved install, and the
/// receipt its sender is owed.
fn wan_json_of(req: &InjectionRequest) -> String {
    if let Some(kept) = proven_drone_json(req) {
        return kept;
    }
    if !verified_peer(req) {
        return String::new();
    }
    // What is owed the sender (a receipt it asked for) rides the row, so how the message ends is still told.
    if req.delivery_tier.as_deref() == Some("lan") {
        return crate::backend::jekt_receipts::Owed::of(req).map(|owed| json!({ "owed": owed }).to_string()).unwrap_or_default();
    }
    serde_json::to_string(&json!({ "verified": true, "instance": req.wan_instance, "owed": crate::backend::jekt_receipts::Owed::of(req) })).unwrap_or_default()
}

/// The drone run a message of this AgentMux's own drone executor was proven to come from, as the row keeps it: what
/// `prove_drone` would count as proven now (a drone id, the sender `drone`, the host tier, no failed check), so the replay gives the message
/// the same job and coord cap. The hold runs before the handler proves it, so the same check is made here on a copy. `None` for any
/// other message: the row then keeps no drone fact.
fn proven_drone_json(req: &InjectionRequest) -> Option<String> {
    req.drone_run.as_ref()?;
    let mut copy = req.clone();
    copy.prove_drone();
    let run = copy.drone_run?;
    Some(json!({ "drone": { "drone_id": run.drone_id, "run_id": run.run_id, "job_run_id": run.job_run_id, "owner": run.owner, "editor": run.editor } }).to_string())
}

/// A message from another machine that proved who sent it (the cross-machine operations spec, §4.5):
/// a LAN message whose signature checked out, or a WAN one from an approved install of this
/// account. The LAN key alone proves nothing, and a `new` install is not enough.
pub(super) fn verified_peer(req: &InjectionRequest) -> bool {
    match req.delivery_tier.as_deref() {
        // Another person's message is never held: the person it came from is not stored with the hold.
        Some("lan") => req.lan_verified == Some(true) && req.lan_person.is_none(),
        Some("wan") => req.wan_check().approved(),
        _ => false,
    }
}

/// The conditions under which this instance may hold a jekt at all (durable
/// jekt spec §2.1): a full-key, host-tier request; not a periodic `cron` fire;
/// and an id to key the row by. A LAN or WAN caller fills the hold only for an agent
/// that can't work, and only with proof of its sender (`hold_applies_to_peer`).
pub(super) fn hold_applies(
    state: &AppState,
    auth_via: super::ReactiveAuthVia,
    req: &InjectionRequest,
    resp: &crate::backend::reactive::types::InjectionResponse,
) -> bool {
    may_hold(auth_via, req, resp) && !is_one_step_message(state, req)
}

/// [`hold_applies`], whatever kind of job sent it.
fn may_hold(auth_via: super::ReactiveAuthVia, req: &InjectionRequest, resp: &crate::backend::reactive::types::InjectionResponse) -> bool {
    auth_via == super::ReactiveAuthVia::FullAuthKey
        && !carries_service(req)
        && req.delivery_tier.as_deref() == Some("host")
        && req.source_agent.as_deref() != Some("cron")
        && !resp.request_id.is_empty()
}

/// Whether `req` carries a service's delivery (`TRUST=service-verified`, `SERVICE=`). A held row keeps neither the service nor its tier, so a
/// replay would show such a message as `self-declared`, `coord`: the generic hold does not keep one. The one hold that keeps a service is an
/// outside assistant's message to its leader (`held_assistant_row`), built by the assistant gate and judged apart from this check.
pub(super) fn carries_service(req: &InjectionRequest) -> bool {
    req.v2.as_ref().is_some_and(|d| d.service.is_some())
}

/// A verified WAN message to an agent here that can't work: kept for 24 h, as a local one is, and
/// delivered when it can (the cross-machine operations spec, §4.5). `true` when it is kept, so the
/// caller neither injects it into a turn that would fail nor hands it back to the relay. Its files are
/// already in the attachment store (fetched before this), and the row keeps their list: the replay
/// builds what the agent is given for them, as a delivery now would. Files that were dropped, with a
/// note saying why, are left to the old path: the row has nowhere to keep that note.
pub(crate) fn hold_wan_for_unavailable(
    mstore: &crate::backend::storage::store::Store,
    handler: &crate::backend::reactive::handler::ReactiveHandler,
    req: &InjectionRequest,
) -> bool {
    use crate::backend::reactive::handler::LookupOutcome;
    use crate::backend::storage::jekt_held::HoldOutcome;
    let Some(id) = req.request_id.as_deref().filter(|id| !id.is_empty()) else {
        return false;
    };
    if req.delivery_tier.as_deref() != Some("wan")
        || !verified_peer(req)
        || carries_service(req)
        || req.source_agent.as_deref() == Some("cron")
        || (req.files.is_none() && req.files_delivery.is_some())
        // The person's words ride only a delivery, so a request for a sensitive action is not kept: it goes back to the relay.
        || super::jekt_terms::refuse_hold_of_action(req).is_some()
    {
        return false;
    }
    let Some(target) = crate::backend::reactive::sanitize::route_name(&req.target_agent) else {
        return false;
    };
    let LookupOutcome::One(reg) = handler.lookup_delivery_target(&target) else {
        return false;
    };
    let uid = reg.uid.as_deref().unwrap_or_default();
    if holding_unavailable(mstore, &reg.block_id).is_none() && !super::jekt_start::waits_for_a_start(mstore, req, &reg.block_id, uid) {
        return false;
    }
    let Some((uid, _slug)) = meant_here(mstore, reg.uid.as_deref(), &req.target_agent) else {
        return false;
    };
    let mut held = held_row(req, id.to_string(), agentmux_common::time::now_ms());
    held.target_uid = uid;
    let kept = matches!(mstore.jekt_held_insert(&held), Ok(HoldOutcome::Held | HoldOutcome::AlreadyHeld));
    if kept {
        // Not delivered: the inline budget `prepare` charged for this attempt goes back. The replay prepares its own.
        super::jekt_files::settle(req, false);
    }
    kept
}

/// A relayed message not held, to an agent here that can't work now (out of quota, signed out): injected, it starts a turn
/// that ends in an error, so `true` has the caller give it back to the relay. Store nothing: replaying a held copy would
/// raise the tier of a message with no proof of its sender. A periodic `cron` fire is left to the old path.
pub(crate) fn give_back_for_unavailable(
    mstore: &crate::backend::storage::store::Store,
    handler: &crate::backend::reactive::handler::ReactiveHandler,
    req: &InjectionRequest,
) -> bool {
    req.source_agent.as_deref() != Some("cron") && (agent_unavailable(mstore, handler, &req.target_agent) || waits_here(mstore, handler, req))
}

/// Whether the agent here that `req` is for is registered with no process, and `req` is no reason to start it.
pub(super) fn waits_here(
    mstore: &crate::backend::storage::store::Store,
    handler: &crate::backend::reactive::handler::ReactiveHandler,
    req: &InjectionRequest,
) -> bool {
    use crate::backend::reactive::handler::LookupOutcome;
    let Some(target) = crate::backend::reactive::sanitize::route_name(&req.target_agent) else {
        return false;
    };
    let LookupOutcome::One(reg) = handler.lookup_delivery_target(&target) else {
        return false;
    };
    super::jekt_start::waits_for_a_start(mstore, req, &reg.block_id, reg.uid.as_deref().unwrap_or_default())
}

/// Whether the agent here that `target` names can't work now (out of quota, or signed out). `false` for a
/// name no agent here answers to.
pub(crate) fn agent_unavailable(
    mstore: &crate::backend::storage::store::Store,
    handler: &crate::backend::reactive::handler::ReactiveHandler,
    target: &str,
) -> bool {
    use crate::backend::reactive::handler::LookupOutcome;
    let Some(target) = crate::backend::reactive::sanitize::route_name(target) else {
        return false;
    };
    let LookupOutcome::One(reg) = handler.lookup_delivery_target(&target) else {
        return false;
    };
    holding_unavailable(mstore, &reg.block_id).is_some()
}

/// [`hold_applies`] for a message this instance keeps for its own agent, for `reason`. A scheduled prompt is kept too
/// when its agent can't take it now (starting, signed out, out of quota, its API offline), and when AgentMux stopped its
/// agent by itself, which it then starts (`jekt_start::schedule_starts`): its job keeps one copy at most. One for any other
/// agent that is not running is still a missed run.
fn holds_here(
    state: &AppState,
    auth_via: super::ReactiveAuthVia,
    req: &InjectionRequest,
    resp: &crate::backend::reactive::types::InjectionResponse,
    reason: HoldReason,
) -> bool {
    may_hold(auth_via, req, resp) && (reason != HoldReason::NotRunning || !is_one_step_message(state, req) || super::jekt_start::schedule_starts(state, req))
}

/// Whether `req` is a one-step Message job's prompt: like the old cron message action, it is not held for a target that
/// is not running, which answers "agent not found" (a missed fire) instead of keeping a copy per schedule slot, unless
/// AgentMux stopped that target by itself ([`holds_here`]), and it is never held for another computer. A one-step Message
/// drone a person or agent fired (no job run) holds as any message.
pub(super) fn is_one_step_message(state: &AppState, req: &InjectionRequest) -> bool {
    req.source_agent.as_deref() == Some("drone")
        && req.drone_run.as_ref().is_some_and(|run| {
            !run.job_run_id.is_empty()
                && crate::server::drone_handlers::one_step_kind_of(state, &run.drone_id).as_deref() == Some("message")
        })
}

/// [`hold_applies`] for a verified message from another machine ([`verified_peer`]): the same
/// exclusions (a cron fire, no id to key the row by), without the full-key, host-tier condition. A
/// message with files is held with them: the files route reads them into the attachment store first
/// ([`peer_files_wait`]), so the replay finds them.
fn hold_applies_to_peer(
    req: &InjectionRequest,
    resp: &crate::backend::reactive::types::InjectionResponse,
) -> bool {
    verified_peer(req) && !carries_service(req) && req.source_agent.as_deref() != Some("cron") && !resp.request_id.is_empty()
}

/// Whether a message with files from another machine, to an agent here that can't work, waits for it
/// (`jekt_files::receive`): the files are read within the tier's limits and kept in the attachment
/// store, and the message is held with them. Not when the files are withheld (the sender's signature
/// failed), the sender did not prove itself, it is a cron fire, or there is no id to key the row by: those
/// are refused before a byte is read, as they always were.
pub(super) fn peer_files_wait(req: &InjectionRequest, files_withheld: bool) -> bool {
    !files_withheld
        && verified_peer(req)
        && req.source_agent.as_deref() != Some("cron")
        && req.request_id.as_deref().is_some_and(|id| !id.is_empty())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_cant_run_answer_is_a_refusal_a_forwarding_peer_returns_as_it_is() {
        let answer = cannot_run_answer("req-1", "Codey", crate::backend::model_gateway::launch::CODEX_CONTAINER_ROUTE);
        assert!(peer_refused(&answer), "{answer}");
        assert_eq!((answer["success"].as_bool(), answer["refused_reason"].as_str(), answer["retry_when"].as_str()), (Some(false), Some("cannot_run"), Some("never")));
        assert!(answer["error"].as_str().unwrap().contains("can't use a model route yet"));
    }

    use super::*;
    use crate::backend::agent_availability::WaitReason;
    use crate::backend::reactive::types::{WanInstanceInfo, WanInstanceStatus};

    fn peer(tier: &str) -> InjectionRequest {
        InjectionRequest { delivery_tier: Some(tier.into()), source_agent: Some("a".into()), ..Default::default() }
    }
    fn wan(status: WanInstanceStatus) -> InjectionRequest {
        InjectionRequest {
            wan_verified: Some(true),
            wan_instance: Some(WanInstanceInfo { id: "I1".into(), label: "host~I1".into(), status }),
            ..peer("wan")
        }
    }

    #[test]
    fn only_a_message_that_proved_its_sender_is_a_verified_peer() {
        assert!(verified_peer(&InjectionRequest { lan_verified: Some(true), ..peer("lan") }));
        assert!(!verified_peer(&peer("lan")), "the LAN key alone proves nothing");
        assert!(!verified_peer(&InjectionRequest { lan_verified: Some(false), ..peer("lan") }));
        assert!(verified_peer(&wan(WanInstanceStatus::Approved)));
        assert!(!verified_peer(&wan(WanInstanceStatus::New)), "a new install is not approved");
        assert!(!verified_peer(&wan(WanInstanceStatus::Revoked)));
        assert!(!verified_peer(&InjectionRequest { wan_verified: Some(true), ..peer("wan") }), "no instance, no proof");
        assert!(!verified_peer(&InjectionRequest { lan_verified: Some(true), ..peer("host") }));
    }

    fn answer(error: &str, request_id: &str) -> crate::backend::reactive::types::InjectionResponse {
        crate::backend::reactive::types::InjectionResponse {
            deferred: None,
            success: false,
            request_id: request_id.into(),
            block_id: None,
            error: Some(error.into()),
            timestamp: 0,
            effective_tier: None,
            requires_stop: None,
            channel_verified: None,
        }
    }

    #[test]
    fn a_verified_lan_peers_message_for_a_missing_agent_is_a_candidate_for_the_stopped_hold_and_nothing_else_is() {
        let missing = answer("agent not found: vmer", "r1");
        let lan = InjectionRequest { lan_verified: Some(true), ..peer("lan") };
        assert!(lan_peer_asks_for_missing(&lan, &missing));
        assert!(!lan_peer_asks_for_missing(&peer("lan"), &missing), "the LAN key alone proves nothing");
        assert!(!lan_peer_asks_for_missing(&wan(WanInstanceStatus::Approved), &missing), "a WAN message has its own route");
        assert!(!lan_peer_asks_for_missing(&InjectionRequest { lan_verified: Some(true), ..peer("host") }, &missing));
        assert!(!lan_peer_asks_for_missing(&lan, &answer("pane has no controller", "r1")));
        // The peer waits for a stopped agent as it does for one that is signed out or out of quota (`hold_applies_to_peer`).
        assert!(hold_applies_to_peer(&lan, &missing));
        // A stopped agent is waited for over the LAN only; a WAN message to one has its own route.
        assert!(peer_waits(HoldReason::NotRunning, &lan, &missing));
        assert!(!peer_waits(HoldReason::NotRunning, &wan(WanInstanceStatus::Approved), &missing));
        assert!(peer_waits(HoldReason::Limited, &wan(WanInstanceStatus::Approved), &missing));
    }

    #[test]
    fn a_held_lan_message_keeps_the_receipt_it_owes() {
        use crate::backend::jekt_v2::{Delivery, Due};
        let due = Due { msg: "msg-held-lan-1".into(), env: "hash".into(), digest: "digest".into(), to: "quill".into() };
        let v2 = Delivery { chain: None, kind: "work", reply: "optional", priority: "normal", expires: None, due: Some(Box::new(due)), quote: None, order: None, service: None };
        let lan = InjectionRequest { target_agent: "quill".into(), lan_verified: Some(true), v2: Some(v2), ..peer("lan") };
        let row = held_row(&lan, "r-lan".into(), 1);
        assert_eq!(row.owed().map(|o| o.msg).as_deref(), Some("msg-held-lan-1"), "how it ends is told too");
        assert_eq!(super::super::jekt_held::request_from_held(&row).wan_verified, None, "and it is no WAN verdict");
        assert_eq!(held_row(&InjectionRequest { lan_verified: None, ..lan.clone() }, "r-unproven".into(), 1).owed(), None, "an unproven sender is sent nothing");
    }

    #[test]
    fn a_held_relay_message_keeps_the_receipt_it_owes_and_one_that_asked_for_none_keeps_nothing() {
        use crate::backend::jekt_v2::{Delivery, Due};
        let v2 = |asked: bool| Delivery {
            chain: None,
            kind: "work",
            reply: "optional",
            priority: "normal",
            expires: None,
            due: asked.then(|| Box::new(Due { msg: "msg-held-owed-1".into(), env: "hash".into(), digest: "digest".into(), to: "lazo".into() })),
            quote: None,
            order: None, service: None,
        };
        let asked = InjectionRequest { target_agent: "lazo".into(), v2: Some(v2(true)), ..wan(WanInstanceStatus::Approved) };
        let row = held_row(&asked, "r-owed".into(), 1);
        let owed = row.owed().expect("the row carries it");
        assert_eq!((owed.msg.as_str(), owed.from.as_str(), owed.to.as_str()), ("msg-held-owed-1", "lazo", "a"));
        // The replay still restores the verdict beside it.
        assert_eq!(super::super::jekt_held::request_from_held(&row).wan_verified, Some(true));
        let not_asked = InjectionRequest { v2: Some(v2(false)), ..asked.clone() };
        assert_eq!(held_row(&not_asked, "r-none".into(), 1).owed(), None);
        assert_eq!(held_row(&wan(WanInstanceStatus::Approved), "r-v1".into(), 1).owed(), None, "a version 1 message");
    }

    #[test]
    fn a_held_peer_message_keeps_its_tier_and_proof_and_replays_as_it_arrived() {
        let lan = InjectionRequest { lan_verified: Some(true), ..peer("lan") };
        let row = held_row(&lan, "r1".into(), 1);
        assert_eq!(row.delivery_tier, "lan");
        let back = super::super::jekt_held::request_from_held(&row);
        assert_eq!((back.delivery_tier.as_deref(), back.lan_verified), (Some("lan"), Some(true)));

        let row = held_row(&wan(WanInstanceStatus::Approved), "r2".into(), 1);
        assert_eq!(row.delivery_tier, "wan");
        let back = super::super::jekt_held::request_from_held(&row);
        assert_eq!(back.delivery_tier.as_deref(), Some("wan"));
        assert_eq!(back.wan_verified, Some(true));
        assert_eq!(back.wan_instance.map(|i| i.status), Some(WanInstanceStatus::Approved));
    }

    #[test]
    fn a_held_drone_run_message_keeps_its_proof_and_only_a_proven_one_does() {
        use crate::backend::reactive::types::{DroneRun, DRONE_SENDER};
        let run = || Some(Box::new(DroneRun { drone_id: "d-1".into(), run_id: "r-1".into(), ..Default::default() }));
        let drone = InjectionRequest { target_agent: "lazo".into(), source_agent: Some(DRONE_SENDER.into()), message: "report".into(), drone_run: run(), delivery_tier: Some("host".into()), ..Default::default() };
        let row = held_row(&drone, "r-drone".into(), 1);
        let mut back = super::super::jekt_held::request_from_held(&row);
        assert_eq!(back.drone_run.as_deref().map(|r| (r.drone_id.as_str(), r.run_id.as_str())), Some(("d-1", "r-1")), "kept in the row, restored on replay");
        back.prove_drone();
        assert_eq!(back.sig_verified, Some(true), "the replay is proven as the delivery would have been");
        // Not kept: a sender that only names itself, a peer's message, a failed check, an empty drone id.
        let named = InjectionRequest { source_agent: Some("klon".into()), ..drone.clone() };
        assert!(super::super::jekt_held::request_from_held(&held_row(&named, "r-n".into(), 1)).drone_run.is_none());
        let failed = InjectionRequest { sig_verified: Some(false), ..drone.clone() };
        assert!(super::super::jekt_held::request_from_held(&held_row(&failed, "r-f".into(), 1)).drone_run.is_none());
        let empty = InjectionRequest { drone_run: Some(Box::new(DroneRun::default())), ..drone.clone() };
        assert!(super::super::jekt_held::request_from_held(&held_row(&empty, "r-e".into(), 1)).drone_run.is_none());
        let lan = InjectionRequest { lan_verified: Some(true), delivery_tier: Some("lan".into()), ..drone.clone() };
        assert!(super::super::jekt_held::request_from_held(&held_row(&lan, "r-l".into(), 1)).drone_run.is_none(), "not on the host tier");
        // A row of another sender, or of another tier, never gets it back whatever its text says.
        let mut forged = row.clone();
        forged.source_agent = "klon".into();
        assert!(super::super::jekt_held::request_from_held(&forged).drone_run.is_none());
        forged.source_agent = DRONE_SENDER.into();
        forged.delivery_tier = "lan".into();
        assert!(super::super::jekt_held::request_from_held(&forged).drone_run.is_none());
        // An ordinary held message has none.
        assert!(super::super::jekt_held::request_from_held(&held_row(&peer("lan"), "r-o".into(), 1)).drone_run.is_none());
    }

    #[test]
    fn an_unproven_or_host_message_is_held_and_replayed_as_host_never_raised_to_more() {
        let row = held_row(&peer("lan"), "r3".into(), 1);
        assert_eq!(row.delivery_tier, "host", "stored as before; a peer without proof is not held at all");
        let mut stored = row.clone();
        stored.delivery_tier = "lan".into();
        stored.lan_verified = None;
        let back = super::super::jekt_held::request_from_held(&stored);
        assert_eq!((back.delivery_tier.as_deref(), back.lan_verified), (Some("lan"), None));
        stored.delivery_tier = "channel".into();
        assert_eq!(super::super::jekt_held::request_from_held(&stored).delivery_tier.as_deref(), Some("host"));
        stored.delivery_tier = "wan".into();
        stored.wan_json = "not json".into();
        let back = super::super::jekt_held::request_from_held(&stored);
        assert_eq!((back.delivery_tier.as_deref(), back.wan_verified), (Some("wan"), None));
    }

    #[test]
    fn a_verified_peer_waits_for_an_agent_that_cannot_work_but_not_for_a_cron_fire() {
        let resp = crate::backend::reactive::types::InjectionResponse {
            deferred: None,
            success: false,
            request_id: "id".into(),
            block_id: None,
            error: None,
            timestamp: 0,
            effective_tier: None,
            requires_stop: None,
            channel_verified: None,
        };
        let lan = InjectionRequest { lan_verified: Some(true), ..peer("lan") };
        assert!(hold_applies_to_peer(&lan, &resp));
        assert!(!hold_applies_to_peer(&InjectionRequest { source_agent: Some("cron".into()), ..lan.clone() }, &resp));
        assert!(!hold_applies_to_peer(&peer("lan"), &resp));
        let with_files = InjectionRequest { files: Some(vec![agentmux_common::jekt_files::JektFile { sha256: "0".repeat(64), name: "a.txt".into(), size: 1 }]), ..lan.clone() };
        assert!(hold_applies_to_peer(&with_files, &resp), "its files are kept in the store first, so it is held with them");
        let no_id = crate::backend::reactive::types::InjectionResponse { request_id: String::new(), ..resp };
        assert!(!hold_applies_to_peer(&lan, &no_id));
    }

    /// A held row keeps neither a service's name nor its tier, so a replay would show the message as `self-declared`, `coord`: a request that
    /// carries a service is not kept by the generic hold. The one hold that keeps a service (`held_assistant_row`, an outside assistant's message to its
    /// leader, built by the assistant gate) is built apart from this check and still keeps it.
    #[tokio::test]
    async fn a_request_that_carries_a_service_is_not_held_by_the_generic_hold_and_the_assistants_own_row_still_keeps_it() {
        let state = crate::server::tests::test_state();
        let resp = answer("agent not found: lazo", "id-svc");
        let plain = InjectionRequest { target_agent: "lazo".into(), source_agent: Some("a".into()), delivery_tier: Some("host".into()), request_id: Some("id-svc".into()), ..Default::default() };
        assert!(hold_applies(&state, crate::server::ReactiveAuthVia::FullAuthKey, &plain, &resp), "control: an ordinary request is held");
        let service = InjectionRequest { v2: crate::backend::jekt_v2::outside_assistant_delivery("assistant-x", "info", false), ..plain.clone() };
        assert!(carries_service(&service) && !carries_service(&plain));
        assert!(!hold_applies(&state, crate::server::ReactiveAuthVia::FullAuthKey, &service, &resp), "a service's message is not kept without its name");
        let lan = InjectionRequest { lan_verified: Some(true), ..peer("lan") };
        let lan_service = InjectionRequest { v2: service.v2.clone(), ..lan.clone() };
        assert!(hold_applies_to_peer(&lan, &resp) && !hold_applies_to_peer(&lan_service, &resp));
        let row = held_assistant_row(&service, "r-assistant".into(), 1);
        assert!(row.wan_json.contains("assistant-x"), "the assistant's own hold keeps what makes it one: {}", row.wan_json);
    }

    #[tokio::test]
    async fn only_a_job_started_one_step_message_drone_skips_the_hold() {
        use crate::backend::storage::drone_store::DroneStore;
        use crate::drone::types::{DroneDefinition, DroneGraph, FlowNode};
        let mut state = crate::server::tests::test_state();
        let node = |id: &str, data: serde_json::Value| FlowNode { id: id.into(), position: Default::default(), data, node_type: None };
        let drone = DroneDefinition {
            id: "prompt".into(),
            name: "prompt".into(),
            graph: DroneGraph {
                nodes: vec![
                    node("act", json!({ "kind": "message", "to": "agenty", "body": "hi" })),
                    node("out", json!({ "kind": "response", "template": "" })),
                ],
                edges: vec![],
            },
            ..Default::default()
        };
        state.id_store.drone_upsert(&drone).unwrap();
        let req = |job_run_id: &str| InjectionRequest {
            source_agent: Some("drone".into()),
            drone_run: Some(Box::new(crate::backend::reactive::types::DroneRun {
                drone_id: "prompt".into(),
                run_id: "dr-1".into(),
                job_run_id: job_run_id.into(),
                ..Default::default()
            })),
            ..Default::default()
        };
        assert!(is_one_step_message(&state, &req("job-run-1")), "a scheduled prompt job's run is its own kind");
        assert!(!is_one_step_message(&state, &req("")), "a person or agent firing the same drone still holds");
    }

    #[test]
    fn a_refusal_carries_its_reason_and_what_ends_the_wait_as_data() {
        let body = with_refusal(json!({"success": false, "error": "agent unavailable: X needs to sign in again"}), WaitReason::NeedsLogin, None);
        assert_eq!((body["refused_reason"].as_str(), body["retry_when"].as_str()), (Some("needs_login"), Some("sign_in")));
        assert!(body.get("until_ms").is_none());
        let limited = with_refusal(json!({"success": false}), WaitReason::UsageLimit, Some(42));
        assert_eq!((limited["refused_reason"].as_str(), limited["retry_when"].as_str(), limited["until_ms"].as_u64()), (Some("usage_limit"), Some("reset_or_account_move"), Some(42)));
    }

    #[test]
    fn a_peer_refusal_is_known_by_its_reason_or_by_the_old_wording() {
        assert!(peer_refused(&json!({"refused_reason": "usage_limit", "error": "anything"})));
        assert!(peer_refused(&json!({"error": "agent unavailable: X's account is out of quota"})));
        assert!(peer_refused(&json!({"files_refused": true})));
        assert!(peer_refused(&json!({"success": false, "held": true, "held_reason": "usage_limit"})), "held there is final");
        assert!(!peer_refused(&json!({"error": "agent not found: X"})));
    }

    /// Spec D2: a message to an agent between turns waits while its model API is offline, and goes
    /// when the API answers, when a turn is in flight, or when srv does not track the API.
    #[test]
    fn a_message_to_an_agent_between_turns_waits_for_its_offline_model_api() {
        use crate::backend::agent_state::test_support::register_stub;
        use crate::backend::blockcontroller::{delete_controller, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING};
        use crate::connectivity::{ConnectivityStatus, Reachability, ServiceStatus};

        let store = crate::backend::storage::store::Store::open_in_memory().unwrap();
        let mut block = crate::backend::obj::Block::default();
        block.oid = uuid::Uuid::new_v4().to_string();
        block.meta.insert("agentProvider".into(), json!("claude"));
        store.insert(&mut block).unwrap();
        let service = crate::connectivity::model_api_of("claude").map(|api| crate::connectivity::service_for(api, None).id()).unwrap();
        let net = |state| ConnectivityStatus {
            revision: 1,
            services: vec![ServiceStatus { service: service.clone(), label: "API".into(), state, since_ms: 1, last_error: None }],
        };
        let now = 1_000_000;

        register_stub(&block.oid, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, false);
        assert!(api_is_offline_for(&store, &block.oid, &net(Reachability::Offline), now), "between turns, API offline");
        assert!(!api_is_offline_for(&store, &block.oid, &net(Reachability::Online), now));
        assert!(!api_is_offline_for(&store, &block.oid, &net(Reachability::Unknown), now), "not checked yet holds no message");
        assert!(!api_is_offline_for(&store, &block.oid, &ConnectivityStatus { revision: 1, services: vec![] }, now), "an API srv does not track");
        delete_controller(&block.oid);

        register_stub(&block.oid, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, true);
        assert!(!api_is_offline_for(&store, &block.oid, &net(Reachability::Offline), now), "it joins the turn in flight");
        delete_controller(&block.oid);
    }
}

#[cfg(test)]
#[path = "jekt_hold_files_tests.rs"]
mod files_tests;
#[cfg(test)]
#[path = "jekt_hold_proof_tests.rs"]
mod proof_tests;
