// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Holding a routine message for an agent whose session has gone cold
//! (`SPEC_JEKT_HOLD_FOR_COLD_SESSIONS_2026_10_25.md`). The rules are
//! `backend::cold_hold`; the held row and its replay are the durable-jekt
//! hold (`jekt_hold`, `jekt_held`), with the reason `idle`, `quota`, or `digest`
//! for a status that waits for a warm agent's next turn (`jekt_digest`).

use serde_json::json;

use crate::backend::cold_hold::{self, REASON_IDLE, REASON_QUOTA};
use crate::backend::message_digest::REASON_DIGEST;
use crate::backend::reactive::handler::LookupOutcome;
use crate::backend::reactive::InjectionRequest;
use crate::backend::storage::jekt_held::HoldOutcome;
use crate::backend::storage::store::Store;

use super::jekt_digest;
use super::reactive::{replay, HoldReason};
use super::AppState;

/// What to do with a message for a running agent.
#[derive(Debug)]
pub(super) enum Decision {
    /// Deliver it now.
    Deliver,
    /// Keep it until the session is next active.
    Hold,
}

/// Whether the message hands `target` work, so it must not wait: it names a
/// task (`#N`) that is waiting on the target, or its sender filed the target
/// a task a moment ago.
pub(super) fn hands_over_work(identity: &Store, req: &InjectionRequest, target_uid: &str, target_slug: &str, now_ms: i64) -> bool {
    let named = cold_hold::task_numbers(&req.message);
    if identity.work_numbers_waiting_on(&named, target_uid, target_slug).unwrap_or(false) {
        return true;
    }
    let sender = req.source_agent.as_deref().unwrap_or("");
    identity
        .work_filed_for_since(&req.audit_source_uid, sender, target_uid, target_slug, now_ms - cold_hold::FILED_WINDOW_MS)
        .unwrap_or(false)
}

/// The decision for a routine message to a running agent, and the words for why it was not held.
/// Pure of the controllers: `last_output_ms` is `session_last_output`'s answer.
#[allow(clippy::too_many_arguments)]
pub(super) fn decide(
    mstore: &Store,
    identity: &Store,
    req: &InjectionRequest,
    target_uid: &str,
    target_slug: &str,
    last_output_ms: Option<i64>,
    now_ms: i64,
    after_ms: i64,
) -> Decision {
    decide_why(mstore, identity, req, target_uid, target_slug, last_output_ms, now_ms, after_ms).0
}

/// [`decide`], with the reason: what the log says for a message delivered rather than held.
#[allow(clippy::too_many_arguments)]
pub(super) fn decide_why(
    mstore: &Store,
    identity: &Store,
    req: &InjectionRequest,
    target_uid: &str,
    target_slug: &str,
    last_output_ms: Option<i64>,
    now_ms: i64,
    after_ms: i64,
) -> (Decision, String) {
    decide_why_for(false, mstore, identity, req, target_uid, target_slug, last_output_ms, now_ms, after_ms)
}

/// [`decide_why`], for a message of an outside assistant when `assistant`: such a message never "hands the agent work", whatever
/// its words say (a task number in an assistant's text must not wake a sleeping leader: only a question does, and a question is
/// not held at all).
#[allow(clippy::too_many_arguments)]
fn decide_why_for(
    assistant: bool,
    mstore: &Store,
    identity: &Store,
    req: &InjectionRequest,
    target_uid: &str,
    target_slug: &str,
    last_output_ms: Option<i64>,
    now_ms: i64,
    after_ms: i64,
) -> (Decision, String) {
    if cold_hold::asks_to_wake(req.priority.as_deref()) {
        // A sender who was told "held" and sent it again to wake the agent:
        // the held copy would arrive a second time behind it.
        let source = req.source_agent.clone().unwrap_or_default();
        let message = crate::backend::reactive::sanitize::sanitize_message(&req.message);
        // The held copy's words go in this message, which may yet be refused: the copy is set aside, and it is dropped, and its
        // sender told `delivered`, once this one has landed.
        let resend = req.request_id.as_deref().unwrap_or("");
        if let Ok((_, owed)) = mstore.jekt_held_set_aside_idle_copies(target_uid, &source, &message, resend, now_ms) {
            crate::backend::jekt_receipts::tell_when_resent(resend, owed);
        }
        return (Decision::Deliver, "the sender asked for it to be delivered now (urgent)".to_string());
    }
    let Some(last) = last_output_ms else {
        return (Decision::Deliver, "the session has written no output, is not a Claude session, or has a turn in flight".to_string());
    };
    use crate::backend::agent_availability::{verdict, Availability};
    let quiet_ms = now_ms.saturating_sub(last);
    let idle = Availability::Idle { quiet_for_ms: Some(u64::try_from(quiet_ms).unwrap_or(0)) };
    let rule = verdict(&idle, false, true, u64::try_from(after_ms).ok(), || !assistant && hands_over_work(identity, req, target_uid, target_slug, now_ms));
    if rule.waits() {
        (Decision::Hold, "idle".to_string())
    } else if after_ms == i64::MAX {
        // The cold hold is off and only quota mode is on: there is no minutes limit to compare with.
        (Decision::Deliver, format!("the cold hold is off and quota mode did not hold it; quiet for {} min", quiet_ms / 60_000))
    } else if quiet_ms > after_ms {
        (Decision::Deliver, format!("it hands the agent work (a task it names or one its sender just filed); quiet for {} min", quiet_ms / 60_000))
    } else {
        (Decision::Deliver, format!("the session is warm: quiet for {} min of {}", quiet_ms / 60_000, after_ms / 60_000))
    }
}

/// Why the cold hold does not look at this message at all, or `None` when it may apply: the hold
/// takes a message with an id, from a named sender that is not cron, that came from a full-key
/// host-tier caller or a peer on another machine that proved who it is (`verified_peer`).
fn outside_the_hold(auth_via: super::ReactiveAuthVia, req: &InjectionRequest) -> Option<String> {
    if req.request_id.as_deref().is_none_or(str::is_empty) {
        return Some("it has no request id".to_string());
    }
    if super::jekt_hold::carries_service(req) {
        return Some("it carries a service, whose name a held copy would lose".to_string());
    }
    match req.source_agent.as_deref() {
        None | Some("") => return Some("it has no named sender".to_string()),
        Some("cron") => return Some("it is a cron fire".to_string()),
        _ => {}
    }
    let host = auth_via == super::ReactiveAuthVia::FullAuthKey && req.delivery_tier.as_deref() == Some("host");
    if host || super::jekt_hold::verified_peer(req) {
        return None;
    }
    let tier = req.delivery_tier.as_deref().unwrap_or("none");
    Some(match tier {
        "lan" | "wan" => format!("it came over the {tier} and its sender is not proven"),
        _ => format!("it is not from a full-key host-tier caller (tier {tier})"),
    })
}

/// One line in the log for a message the cold hold let through, with the reason.
fn delivered_because(req: &InjectionRequest, why: &str) {
    tracing::info!(
        target = %req.target_agent,
        source = req.source_agent.as_deref().unwrap_or(""),
        tier = req.delivery_tier.as_deref().unwrap_or(""),
        why,
        "reactive inject: the cold hold did not hold this message"
    );
}

/// Whether quota mode holds a routine message to a running agent: no turn in flight (a message that
/// joins a turn costs no new context read), and it does not hand the target work. `activity` is
/// `cold_hold::session_activity`'s answer, `None` with nothing running. An urgent message is never held.
pub(super) fn quota_holds(identity: &Store, req: &InjectionRequest, target_uid: &str, target_slug: &str, activity: Option<(bool, Option<i64>)>, now_ms: i64) -> bool {
    quota_holds_for(false, identity, req, target_uid, target_slug, activity, now_ms)
}

/// [`quota_holds`], for an outside assistant's message when `assistant` (it never hands the agent work).
fn quota_holds_for(assistant: bool, identity: &Store, req: &InjectionRequest, target_uid: &str, target_slug: &str, activity: Option<(bool, Option<i64>)>, now_ms: i64) -> bool {
    !cold_hold::asks_to_wake(req.priority.as_deref())
        && matches!(activity, Some((false, _)))
        && (assistant || !hands_over_work(identity, req, target_uid, target_slug, now_ms))
}

/// Hold `req` when its target is a running Claude session gone cold, or quota mode is tight and the
/// target has no turn in flight, or it goes in the target's digest, and the message may wait. `None`
/// delivers it as usual, which every doubt does, after what was held for the agent and may go now, and after anything its
/// sender has waiting in a digest.
pub(super) async fn hold_if_cold(
    state: &AppState,
    auth_via: super::ReactiveAuthVia,
    req: &InjectionRequest,
    replay: &mut replay::Reservation,
) -> Option<serde_json::Value> {
    let Some(held) = hold_decision(state, auth_via, req).await else {
        Box::pin(super::jekt_held::older_go_first(state, req)).await;
        jekt_digest::send_ahead(state, req).await;
        return None;
    };
    replay.delivered();
    // This hold can outlast the time its sender goes on sending: without `accepted`, a late copy's answer reads there as a delivery.
    super::jekt_hold::tell_sender_accepted(req, held.kept);
    if let Some(by) = held.digest_by_ms {
        return Some(jekt_digest::answer(&req.target_agent, &held.row.request_id, by));
    }
    let reason = match held.row.hold_reason.as_str() {
        REASON_QUOTA => HoldReason::Quota,
        "" => HoldReason::NotRunning,
        _ => HoldReason::Idle,
    };
    Some(held_answer(&req.target_agent, &held.row.request_id, reason))
}

/// A message kept: its row, whether this call kept it (not an earlier one), and for a digest when it goes at the latest.
struct Held {
    row: crate::backend::storage::jekt_held::HeldJekt,
    kept: bool,
    digest_by_ms: Option<i64>,
}

/// The `AppState` the relay subscriber's cold hold reads, set once it exists ([`install`]).
static RELAY_STATE: std::sync::OnceLock<AppState> = std::sync::OnceLock::new();

/// Give the relay subscriber, which has no `AppState` of its own, the cold hold ([`hold_relayed`]).
pub(crate) fn install(state: &AppState) {
    let _ = RELAY_STATE.set(state.clone());
}

/// The server's state as the relay's delivery path holds it, once [`install`] has run.
pub(crate) fn relay_state() -> Option<&'static AppState> {
    RELAY_STATE.get()
}

/// A message that came by the cloud relay, to an agent here: kept, as a local or LAN one is, when it
/// is routine, its sender is a proven install of this account and its session has gone cold
/// (#2263). `true` when it is kept, so the caller does not inject it. Nothing is held before
/// [`install`] has run.
pub(crate) async fn hold_relayed(req: &InjectionRequest) -> bool {
    match RELAY_STATE.get() {
        Some(state) => {
            let held = hold_decision(state, super::ReactiveAuthVia::LanKey, req).await.is_some();
            if !held {
                Box::pin(super::jekt_held::older_go_first(state, req)).await;
                jekt_digest::send_ahead(state, req).await;
            }
            held
        }
        None => false,
    }
}

/// The cold hold's decision for `req`: the row it was kept as, or `None` to deliver it, with the
/// reason logged either way.
async fn hold_decision(
    state: &AppState,
    auth_via: super::ReactiveAuthVia,
    req: &InjectionRequest,
) -> Option<Held> {
    if let Some(held) = behind_a_failed_try(state, auth_via, req).await {
        return Some(held);
    }
    hold_decision_for(state, auth_via, req, false).await
}

/// `req` kept behind what already waits for its agent after a failed try (`reactive::start_wait`), so it neither passes
/// them nor starts the agent for itself; it may have the row tried once. Its row has no reason of its own: it is ready
/// when those ahead of it are. `None` judges it as usual.
async fn behind_a_failed_try(state: &AppState, auth_via: super::ReactiveAuthVia, req: &InjectionRequest) -> Option<Held> {
    let route = crate::backend::reactive::sanitize::route_name(&req.target_agent)?;
    let LookupOutcome::One(reg) = state.reactive_handler.lookup_delivery_target(&route) else { return None };
    let uid = reg.uid?;
    let own = req.source_agent.as_deref().and_then(crate::backend::reactive::sanitize::route_name).as_deref() == Some(route.as_str());
    if own || !crate::backend::reactive::start_wait::holds_back(&uid, &reg.block_id) || delivered_without_the_hold(auth_via, req, false) {
        return None;
    }
    let request_id = req.request_id.clone().filter(|id| !id.is_empty())?;
    let waiting = super::jekt_held::waits_after_a_failed_try(state, &uid);
    let (mstore, request, agent) = (state.mstore.clone(), req.clone(), uid.clone());
    let held = tokio::task::spawn_blocking(move || {
        // While the wait lasts, all that is held stays ahead; after it, what failed a try does, until one gets through.
        let ahead = mstore.jekt_held_for_target(&agent, crate::backend::storage::jekt_held::HELD_PER_TARGET as usize).ok()?;
        if ahead.is_empty() || !(waiting || ahead.iter().any(|row| row.attempts > 0)) {
            return None;
        }
        // An urgent resend takes the place of the held copy of its words, as in `decide_why_for`. Only once `ahead` is read: a
        // copy that was all that waited still keeps the resend waiting. A copy under this same id is the row itself.
        if cold_hold::asks_to_wake(request.priority.as_deref()) && !ahead.iter().any(|row| row.request_id == request_id) {
            let source = request.source_agent.clone().unwrap_or_default();
            let message = crate::backend::reactive::sanitize::sanitize_message(&request.message);
            if let Ok((_, owed)) = mstore.jekt_held_set_aside_idle_copies(&agent, &source, &message, &request_id, agentmux_common::time::now_ms()) {
                crate::backend::jekt_receipts::tell_when_resent(&request_id, owed);
            }
        }
        let mut row = super::jekt_hold::held_row(&request, request_id, agentmux_common::time::now_ms());
        row.target_uid = agent;
        row.hold_reason = String::new();
        match mstore.jekt_held_insert(&row) {
            Ok(outcome @ (HoldOutcome::Held | HoldOutcome::AlreadyHeld)) => Some(Held { row, kept: outcome == HoldOutcome::Held, digest_by_ms: None }),
            _ => None,
        }
    })
    .await
    .ok()
    .flatten()?;
    if held.kept {
        crate::backend::reactive::start_wait::let_a_send_try(&uid);
    }
    Some(held)
}

/// Whether `req` is an outside assistant's message to its leader that may wait: built by this install's own assistant gate (a
/// service delivery from the address `assistant:<connection>`), of kind `info`, `status` or `result`. A question is never held:
/// it is the one thing that wakes a sleeping leader.
fn waits_as_assistant_message(req: &InjectionRequest) -> Result<(), String> {
    if req.request_id.as_deref().is_none_or(str::is_empty) {
        return Err("it has no request id".to_string());
    }
    let from_assistant = req.source_agent.as_deref().is_some_and(|s| s.starts_with(crate::backend::reactive::sanitize::ASSISTANT_ADDRESS_PREFIX));
    let Some(delivery) = req.v2.as_ref().filter(|d| from_assistant && d.service.is_some()) else {
        return Err("it is not a message of an outside assistant".to_string());
    };
    if !delivery.service.as_deref().is_some_and(|s| s.name.starts_with("assistant-")) {
        return Err("its service is not an outside assistant's".to_string());
    }
    match delivery.kind {
        "info" | "status" | "result" => Ok(()),
        _ => Err("a question from an outside assistant wakes its leader".to_string()),
    }
}

/// Keep an outside assistant's `info`, `status` or `result` message to its leader until the leader is next active, when the leader's
/// session has gone cold (or quota mode is tight and it has no turn in flight), as a routine message from an agent waits. The
/// message is built by the assistant gate of this install, which is why it is judged here and not as a request from outside:
/// it carries no signature and needs none (it is a service delivery, never an agent's), and the held row keeps what makes it
/// one (the service name and kind), so it is delivered later with the marker it would have had now. `None` delivers it as usual.
pub(crate) async fn hold_assistant_message(state: &AppState, req: &InjectionRequest) -> Option<crate::backend::storage::jekt_held::HeldJekt> {
    if let Err(why) = waits_as_assistant_message(req) {
        delivered_because(req, &why);
        return None;
    }
    hold_decision_for(state, super::ReactiveAuthVia::FullAuthKey, req, true).await.map(|held| held.row)
}

/// Whether the cold hold lets `req` through without judging it, saying why in the log: a message it does not take (`outside_the_hold`),
/// or a sensitive action, which is not a routine message: the person's words ride only its delivery and are not kept with a held one.
fn delivered_without_the_hold(auth_via: super::ReactiveAuthVia, req: &InjectionRequest, assistant: bool) -> bool {
    if !assistant {
        if let Some(why) = outside_the_hold(auth_via, req) {
            delivered_because(req, &why);
            return true;
        }
    }
    if super::jekt_terms::refuse_hold_of_action(req).is_some() {
        delivered_because(req, "it asks for a sensitive action, which goes now with the person's words and is not kept for later");
        return true;
    }
    false
}

/// [`hold_decision`]; `assistant` for a message of an outside assistant that [`waits_as_assistant_message`] has taken.
async fn hold_decision_for(
    state: &AppState,
    auth_via: super::ReactiveAuthVia,
    req: &InjectionRequest,
    assistant: bool,
) -> Option<Held> {
    // The messages the hold takes (`outside_the_hold`): a full-key host-tier caller, or a peer on
    // another machine that proved who it is, with an id and a named sender that is not cron. Not a
    // message an agent sends itself (its own loops and reminders). Every other one is let through
    // with its reason in the log, since a hold that does not say why it let a message by cannot be
    // checked (#2257). An outside assistant's message is judged by `waits_as_assistant_message` instead.
    if delivered_without_the_hold(auth_via, req, assistant) {
        return None;
    }
    let request_id = req.request_id.clone().filter(|id| !id.is_empty())?;
    let Some(route) = crate::backend::reactive::sanitize::route_name(&req.target_agent) else {
        delivered_because(req, "its target is not an agent name");
        return None;
    };
    if req.source_agent.as_deref().map(crate::backend::reactive::sanitize::route_name).flatten().as_deref() == Some(route.as_str()) {
        delivered_because(req, "the agent sent it to itself");
        return None;
    }
    let extra = state.config_watcher.get_full_config().settings.extra.clone();
    let quota_tight = crate::backend::quota_mode::is_tight(&extra);
    // The cold hold turned off leaves quota mode and the digest alone: no session is ever quiet for i64::MAX.
    let cold_after_ms = cold_hold::cold_after_ms(&extra);
    let after_ms = cold_after_ms.unwrap_or(i64::MAX);
    let LookupOutcome::One(reg) = state.reactive_handler.lookup_delivery_target(&route) else {
        delivered_because(req, "its target is not exactly one running agent here");
        return None;
    };
    let Some(target_uid) = reg.uid.clone() else {
        delivered_because(req, "its target agent has no uid");
        return None;
    };
    let (mstore, identity, request) = (state.mstore.clone(), state.work_store.clone(), req.clone());
    let now = agentmux_common::time::now_ms();
    let proven_peer = super::jekt_hold::verified_peer(req);
    let sender_marked = state.reactive_handler.block_for_uid(&req.audit_source_uid).is_some_and(|b| crate::backend::turn_gate::mark_of(&b).is_some());
    let held = tokio::task::spawn_blocking(move || {
        // Urgent or not routine: the sender's own words decide, so a message
        // that is not routine skips even the wake-up bookkeeping.
        // An outside assistant's message is routine by what it is (info, status or result from this install's own gate),
        // which `waits_as_assistant_message` has already checked: no signature is asked of it.
        if !assistant {
            if let Some(why) = cold_hold::why_not_routine(&request, proven_peer) {
                if !cold_hold::asks_to_wake(request.priority.as_deref()) {
                    return Err(format!("it is not a routine message: {why}"));
                }
            }
        }
        let last_output = cold_hold::session_last_output(&mstore, &reg.block_id);
        let (decision, why) = decide_why_for(assistant, &mstore, &identity, &request, &target_uid, &reg.agent_id, last_output, now, after_ms);
        let activity = cold_hold::session_activity(&reg.block_id);
        let reason = match decision {
            Decision::Hold => REASON_IDLE,
            Decision::Deliver if quota_tight && quota_holds_for(assistant, &identity, &request, &target_uid, &reg.agent_id, activity, now) => REASON_QUOTA,
            Decision::Deliver => {
                let to = jekt_digest::Receiver { uid: &target_uid, slug: &reg.agent_id, activity, joins: jekt_digest::joins_running_turns(&reg.block_id), running: jekt_digest::has_a_process(&reg.block_id), cold_after_ms };
                if assistant || jekt_digest::why_not(&mstore, &identity, &request, &to, proven_peer, sender_marked, now).is_some() {
                    return Err(why);
                }
                REASON_DIGEST
            }
        };
        let mut row = if assistant { super::jekt_hold::held_assistant_row(&request, request_id, now) } else { super::jekt_hold::held_row(&request, request_id, now) };
        row.target_uid = target_uid;
        row.hold_reason = reason.to_string();
        if reason == REASON_DIGEST {
            row = jekt_digest::keep_for_digest(row, &request, now);
        }
        match mstore.jekt_held_insert(&row) {
            Ok(outcome @ (HoldOutcome::Held | HoldOutcome::AlreadyHeld)) => {
                let digest_by_ms = (reason == REASON_DIGEST).then(|| jekt_digest::stored(&mstore, &row.target_uid, now));
                Ok(Held { row, kept: outcome == HoldOutcome::Held, digest_by_ms })
            }
            // Full, or a store fault: deliver it rather than lose or refuse it.
            Ok(HoldOutcome::Full) | Err(_) => Err("the held-message store is full or failed, so it is delivered rather than lost".to_string()),
        }
    })
    .await;
    let held = match held {
        Ok(Ok(held)) => held,
        Ok(Err(why)) => {
            delivered_because(req, &why);
            return None;
        }
        Err(_) => return None,
    };
    crate::backend::agent_resolve::record_uid_fallback("jekt.held");
    tracing::info!(
        target = %req.target_agent,
        tier = req.delivery_tier.as_deref().unwrap_or(""),
        reason = held.row.hold_reason.as_str(),
        "reactive inject: holding a routine message until the agent is next active"
    );
    Some(held)
}

/// The answer to a routine message held because the target's session is cold (`Idle`), or because
/// quota mode is tight and the target has no turn in flight (`Quota`).
fn held_answer(target: &str, request_id: &str, reason: HoldReason) -> serde_json::Value {
    let error = match reason {
        HoldReason::NotRunning => format!(
            "agent {target} could not start its last turn — held behind what already waits for it (for up to 24 h), \
             and delivered when it can run"
        ),
        HoldReason::Quota => format!(
            "quota mode is tight — held until agent {target} is next active or the mode is off (for up to 24 h). \
             To deliver it now, send it again with urgent: true"
        ),
        _ => format!(
            "agent {target}'s session has been idle — held until it is next active (for up to 24 h). \
             To wake it now, send it again with urgent: true"
        ),
    };
    json!({
        "success": false,
        "held": true,
        "held_reason": reason.as_str(),
        "retry_when": reason.wait_reason().retry_when(),
        "request_id": request_id,
        "error": error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::storage::work_queue::WorkItem;

    const AFTER: i64 = 55 * 60_000;
    const NOW: i64 = 100_000_000;
    const COLD: Option<i64> = Some(NOW - AFTER - 1);
    const WARM: Option<i64> = Some(NOW - 60_000);

    fn req(message: &str) -> InjectionRequest {
        InjectionRequest {
            target_agent: "loap".into(),
            message: message.into(),
            source_agent: Some("agentx".into()),
            audit_source_uid: "uid-x".into(),
            sig_verified: Some(true),
            ..Default::default()
        }
    }

    /// The channel store and an identity store (which holds the task queue); the
    /// directory must outlive the test.
    fn stores() -> (Store, Store, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let identity = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
        (Store::open_in_memory().unwrap(), identity, dir)
    }

    fn task(id: &str, filer_uid: &str, target_uid: &str, created_at: i64) -> WorkItem {
        WorkItem {
            id: id.into(),
            title: format!("task {id}"),
            payload: "do it".into(),
            kind: String::new(),
            target_agent: "loap".into(),
            target_group: String::new(),
            priority: 0,
            state: String::new(),
            claimed_by: String::new(),
            target_agent_uid: target_uid.into(),
            claimed_by_uid: String::new(),
            claim_expires: None,
            attempts: 0,
            max_attempts: 3,
            created_by: "agentx".into(),
            created_by_uid: filer_uid.into(),
            created_at,
            updated_at: created_at,
            not_before: None,
            result: String::new(),
        }
    }

    fn decision(m: &Store, i: &Store, r: &InjectionRequest, last: Option<i64>) -> &'static str {
        match decide(m, i, r, "uid-l", "loap", last, NOW, AFTER) {
            Decision::Deliver => "deliver",
            Decision::Hold => "hold",
        }
    }

    #[test]
    fn a_routine_message_to_a_cold_session_is_held_and_to_a_warm_one_is_not() {
        let (m, i, _d) = stores();
        assert_eq!(decision(&m, &i, &req("thanks, noted"), COLD), "hold");
        assert_eq!(decision(&m, &i, &req("thanks, noted"), WARM), "deliver");
        assert_eq!(decision(&m, &i, &req("thanks, noted"), None), "deliver", "no output yet: nothing to lose");
    }

    fn assistant_req(kind: &'static str, message: &str) -> InjectionRequest {
        InjectionRequest {
            target_agent: "loap".into(),
            message: message.into(),
            source_agent: Some("assistant:conn_Ab12".into()),
            delivery_tier: Some("wan".into()),
            request_id: Some("rid-1".into()),
            v2: crate::backend::jekt_v2::outside_assistant_delivery("assistant-claude-ab12", kind, kind == "question"),
            ..Default::default()
        }
    }

    #[test]
    fn an_outside_assistants_info_status_and_result_wait_for_a_cold_leader_and_only_a_question_wakes_it() {
        for kind in ["info", "status", "result"] {
            assert!(waits_as_assistant_message(&assistant_req(kind, "done")).is_ok(), "{kind}");
        }
        assert!(waits_as_assistant_message(&assistant_req("question", "which one?")).is_err(), "a question is delivered at once");
        // Only the install's own assistant message: not a plain agent message, one from another address, or one with no id.
        assert!(waits_as_assistant_message(&req("hello")).is_err());
        let mut other = assistant_req("info", "x");
        other.source_agent = Some("agentx".into());
        assert!(waits_as_assistant_message(&other).is_err(), "a service delivery from a name that is not an assistant's address");
        let mut no_service = assistant_req("info", "x");
        no_service.v2 = None;
        assert!(waits_as_assistant_message(&no_service).is_err());
        let mut registry = assistant_req("info", "x");
        registry.v2 = crate::backend::jekt_v2::outside_assistant_delivery("github-reviews", "info", false);
        assert!(waits_as_assistant_message(&registry).is_err(), "a service name that is not an assistant's");
        let mut no_id = assistant_req("info", "x");
        no_id.request_id = None;
        assert!(waits_as_assistant_message(&no_id).is_err());
    }

    #[test]
    fn a_task_number_in_an_outside_assistants_words_does_not_wake_a_cold_leader() {
        let (m, i, _d) = stores();
        i.work_queue_enqueue(&task("t1", "uid-z", "uid-l", 1)).unwrap();
        let num = i.work_card_create("t1", &Default::default(), 1).unwrap();
        let ask = assistant_req("info", &format!("#{num} is done"));
        // The same words from an agent hand it work and wake it; from an assistant they are only words.
        let hold = |assistant: bool, r: &InjectionRequest| match decide_why_for(assistant, &m, &i, r, "uid-l", "loap", COLD, NOW, AFTER).0 {
            Decision::Hold => "hold",
            Decision::Deliver => "deliver",
        };
        assert_eq!(hold(false, &ask), "deliver");
        assert_eq!(hold(true, &ask), "hold");
        assert_eq!(hold(true, &assistant_req("info", "all fine")), "hold");
        assert_eq!(match decide_why_for(true, &m, &i, &assistant_req("info", "all fine"), "uid-l", "loap", WARM, NOW, AFTER).0 { Decision::Hold => "hold", Decision::Deliver => "deliver" }, "deliver", "a warm leader is not held");
        assert!(quota_holds_for(true, &i, &ask, "uid-l", "loap", Some((false, None)), NOW), "quota mode holds it too");
        assert!(!quota_holds_for(false, &i, &ask, "uid-l", "loap", Some((false, None)), NOW), "and wakes it when an agent said it");
    }

    #[test]
    fn an_urgent_resend_keeps_the_held_copy_until_it_has_landed() {
        use crate::backend::storage::jekt_held::CLAIM_TTL_MS;
        let (m, i, _d) = stores();
        let mut row = super::super::jekt_hold::held_row(&req("deploy is done"), "r1".into(), NOW - 1000);
        row.target_uid = "uid-l".into();
        row.source_agent = "agentx".into();
        row.hold_reason = REASON_IDLE.into();
        m.jekt_held_insert(&row).unwrap();

        let mut again = req("deploy is done");
        again.priority = Some("urgent".into());
        again.request_id = Some("resend-kept".into());
        assert_eq!(decision(&m, &i, &again, COLD), "deliver");
        // Delivery can still refuse it (a rate limit): the words are still kept, and are not replayed beside it meanwhile.
        assert!(m.jekt_held_unread_get("uid-l", "r1").unwrap().is_some(), "not dropped before the resend has landed");
        assert!(m.jekt_held_ready("uid-l", 10, true, NOW).unwrap().is_empty());
        // A resend that never landed: the copy goes after all.
        assert_eq!(m.jekt_held_ready("uid-l", 10, true, NOW + CLAIM_TTL_MS + 1).unwrap().len(), 1);
        crate::backend::jekt_receipts::resend_landed(&m, Some("resend-kept"));
        assert!(m.jekt_held_unread_get("uid-l", "r1").unwrap().is_none(), "landed: the copy is gone");
    }

    #[test]
    fn urgent_wakes_a_cold_session_and_drops_the_copy_it_replaces() {
        let (m, i, _d) = stores();
        let first = req("deploy is done");
        let mut row = super::super::jekt_hold::held_row(&first, "r1".into(), NOW - 1000);
        row.target_uid = "uid-l".into();
        row.source_agent = "agentx".into();
        row.hold_reason = REASON_IDLE.into();
        assert_eq!(m.jekt_held_insert(&row).unwrap(), HoldOutcome::Held);

        // Another sender's identical words are kept.
        let mut other = row.clone();
        other.request_id = "r2".into();
        other.source_agent = "agenty".into();
        m.jekt_held_insert(&other).unwrap();

        let mut again = req("deploy is done");
        again.priority = Some("urgent".into());
        again.request_id = Some("resend-drops".into());
        assert_eq!(decision(&m, &i, &again, COLD), "deliver");
        crate::backend::jekt_receipts::resend_landed(&m, Some("resend-drops"));
        assert!(m.jekt_held_unread_get("uid-l", "r1").unwrap().is_none());
        let left = m.jekt_held_for_target("uid-l", 10).unwrap();
        assert_eq!(left.len(), 1, "{left:?}");
        assert_eq!(left[0].source_agent, "agenty");
    }

    #[test]
    fn an_urgent_resend_tells_the_replaced_copies_senders_only_when_it_has_landed() {
        use crate::backend::jekt_receipts::{take_waiting, Owed};
        let (m, i, _d) = stores();
        let owed = Owed { msg: "m-first".into(), env: "hash".into(), from: "loap".into(), to: "agentx".into(), ..Default::default() };
        let mut row = super::super::jekt_hold::held_row(&req("deploy is done"), "r1".into(), NOW - 1000);
        row.target_uid = "uid-l".into();
        row.source_agent = "agentx".into();
        row.hold_reason = REASON_IDLE.into();
        row.wan_json = serde_json::json!({ "owed": owed }).to_string();
        m.jekt_held_insert(&row).unwrap();

        let mut again = req("deploy is done");
        again.priority = Some("urgent".into());
        again.request_id = Some("resend-1".into());
        assert_eq!(decision(&m, &i, &again, COLD), "deliver");
        assert!(m.jekt_held_for_target("uid-l", 10).unwrap().is_empty(), "the copy is set aside");
        assert_eq!(take_waiting("another-resend"), vec![], "waiting on this resend only");
        assert_eq!(take_waiting("resend-1"), vec![owed], "owed, and not yet told: it is told when the resend lands");
        assert_eq!(take_waiting("resend-1"), vec![], "once");
    }

    #[test]
    fn naming_a_task_waiting_on_the_target_is_work_and_wakes_it() {
        let (m, i, _d) = stores();
        i.work_queue_enqueue(&task("t1", "uid-z", "uid-l", 1)).unwrap();
        let num = i.work_card_create("t1", &Default::default(), 1).unwrap();
        assert_eq!(decision(&m, &i, &req(&format!("#{num} is yours")), COLD), "deliver");
        assert_eq!(decision(&m, &i, &req("#9999 is yours"), COLD), "hold", "no such task");
        // A task for someone else is not work for this agent.
        i.work_queue_enqueue(&task("t2", "uid-z", "uid-o", 1)).unwrap();
        let other = i.work_card_create("t2", &Default::default(), 1).unwrap();
        assert_eq!(decision(&m, &i, &req(&format!("#{other} is yours")), COLD), "hold");
    }

    #[test]
    fn a_task_the_sender_just_filed_for_the_target_makes_the_next_message_urgent() {
        let (m, i, _d) = stores();
        i.work_queue_enqueue(&task("t1", "uid-x", "uid-l", NOW - 5 * 60_000)).unwrap();
        i.work_card_create("t1", &Default::default(), 1).unwrap();
        assert_eq!(decision(&m, &i, &req("take a look when you can"), COLD), "deliver");
        // Filed an hour ago, or by someone else: no longer a nudge.
        let (m2, i2, _d2) = stores();
        i2.work_queue_enqueue(&task("t1", "uid-x", "uid-l", NOW - 60 * 60_000)).unwrap();
        i2.work_card_create("t1", &Default::default(), 1).unwrap();
        assert_eq!(decision(&m2, &i2, &req("take a look when you can"), COLD), "hold");
        let (m3, i3, _d3) = stores();
        i3.work_queue_enqueue(&task("t1", "uid-z", "uid-l", NOW - 5 * 60_000)).unwrap();
        i3.work_card_create("t1", &Default::default(), 1).unwrap();
        assert_eq!(decision(&m3, &i3, &req("take a look when you can"), COLD), "hold");
    }

    fn with_id(mut r: InjectionRequest, tier: &str) -> InjectionRequest {
        r.request_id = Some("r1".into());
        r.delivery_tier = Some(tier.into());
        r
    }

    #[test]
    fn a_verified_peer_on_the_lan_is_inside_the_hold_and_an_unproven_one_says_why_not() {
        let host = super::super::ReactiveAuthVia::FullAuthKey;
        assert_eq!(outside_the_hold(host, &with_id(req("hi"), "host")), None);
        let mut lan = with_id(req("hi"), "lan");
        lan.sig_verified = None;
        let why = outside_the_hold(super::super::ReactiveAuthVia::FullAuthKey, &lan).unwrap();
        assert!(why.contains("lan") && why.contains("not proven"), "{why}");
        lan.lan_verified = Some(true);
        assert_eq!(outside_the_hold(host, &lan), None, "a LAN message whose signature checked out may wait like a local one");
    }

    #[test]
    fn a_message_outside_the_hold_names_the_reason() {
        let host = super::super::ReactiveAuthVia::FullAuthKey;
        let mut no_id = req("hi");
        no_id.delivery_tier = Some("host".into());
        assert!(outside_the_hold(host, &no_id).unwrap().contains("no request id"));
        let mut cron = with_id(req("hi"), "host");
        cron.source_agent = Some("cron".into());
        assert!(outside_the_hold(host, &cron).unwrap().contains("cron"));
        let mut nobody = with_id(req("hi"), "host");
        nobody.source_agent = None;
        assert!(outside_the_hold(host, &nobody).unwrap().contains("no named sender"));
        assert!(outside_the_hold(host, &with_id(req("hi"), "cross-channel")).unwrap().contains("cross-channel"));
        let mut service = with_id(req("hi"), "host");
        service.v2 = crate::backend::jekt_v2::outside_assistant_delivery("assistant-x", "info", false);
        assert!(outside_the_hold(host, &service).unwrap().contains("service"), "a held copy would lose the service's name");
    }

    #[test]
    fn a_delivered_message_says_why_it_was_not_held() {
        let (m, i, _d) = stores();
        let why = |r: &InjectionRequest, last| decide_why(&m, &i, r, "uid-l", "loap", last, NOW, AFTER).1;
        assert!(why(&req("thanks"), WARM).contains("warm"));
        assert!(why(&req("thanks"), None).contains("no output"));
        let off = decide_why(&m, &i, &req("thanks"), "uid-l", "loap", COLD, NOW, i64::MAX).1;
        assert!(off.contains("cold hold is off") && !off.contains("warm"), "{off}");
        let mut urgent = req("thanks");
        urgent.priority = Some("urgent".into());
        assert!(why(&urgent, COLD).contains("urgent"));
        i.work_queue_enqueue(&task("t1", "uid-x", "uid-l", NOW - 5 * 60_000)).unwrap();
        i.work_card_create("t1", &Default::default(), 1).unwrap();
        assert!(why(&req("take a look"), COLD).contains("hands the agent work"));
        let (m2, i2, _d2) = stores();
        assert_eq!(decide_why(&m2, &i2, &req("thanks"), "uid-l", "loap", COLD, NOW, AFTER).1, "idle");
    }

    #[test]
    fn the_idle_held_answer_says_when_to_retry() {
        let a = held_answer("loap", "req-1", HoldReason::Idle);
        assert_eq!(a["held_reason"], "idle");
        assert_eq!(a["retry_when"], "session_active");
        assert_eq!(a["request_id"], "req-1");
    }

    #[test]
    fn the_quota_held_answer_names_the_mode_and_says_when_to_retry() {
        let a = held_answer("loap", "req-2", HoldReason::Quota);
        assert_eq!(a["held_reason"], "quota");
        assert_eq!(a["retry_when"], "mode_off_or_session_active");
        assert!(a["error"].as_str().unwrap().contains("urgent: true"), "{a}");
    }

    /// No turn in flight, last wrote a minute ago.
    const IDLE_NOW: Option<(bool, Option<i64>)> = Some((false, WARM));

    #[test]
    fn quota_mode_holds_a_routine_message_only_to_an_agent_with_no_turn_in_flight() {
        let (_m, i, _d) = stores();
        let holds = |r: &InjectionRequest, activity| quota_holds(&i, r, "uid-l", "loap", activity, NOW);
        assert!(holds(&req("thanks, noted"), IDLE_NOW));
        assert!(holds(&req("thanks, noted"), Some((false, None))), "no output yet is still no turn");
        assert!(!holds(&req("thanks, noted"), Some((true, WARM))), "a turn in flight: the message joins it");
        assert!(!holds(&req("thanks, noted"), None), "nothing running: not this rule's to hold");
    }

    #[test]
    fn quota_mode_never_holds_an_urgent_message_or_one_that_hands_over_work() {
        let (_m, i, _d) = stores();
        let mut urgent = req("thanks, noted");
        urgent.priority = Some("urgent".into());
        assert!(!quota_holds(&i, &urgent, "uid-l", "loap", IDLE_NOW, NOW));
        let mut high = req("thanks, noted");
        high.priority = Some("high".into());
        assert!(!quota_holds(&i, &high, "uid-l", "loap", IDLE_NOW, NOW));

        i.work_queue_enqueue(&task("t1", "uid-z", "uid-l", 1)).unwrap();
        let num = i.work_card_create("t1", &Default::default(), 1).unwrap();
        assert!(!quota_holds(&i, &req(&format!("#{num} is yours")), "uid-l", "loap", IDLE_NOW, NOW), "naming its task is work");
        assert!(quota_holds(&i, &req("#9999 is yours"), "uid-l", "loap", IDLE_NOW, NOW), "no such task");
    }

    #[test]
    fn a_block_with_no_claude_session_is_never_cold() {
        let m = Store::open_in_memory().unwrap();
        assert_eq!(cold_hold::session_last_output(&m, "no-such-block"), None);
        assert_eq!(cold_hold::session_activity("no-such-block"), None, "nothing running: the quota hold leaves it alone");
    }
}
