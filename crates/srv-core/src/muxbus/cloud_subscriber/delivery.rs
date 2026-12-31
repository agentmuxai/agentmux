// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Claim → verify → deliver for one agent's pulled injections: the half of a
//! pull that comes after the relay answered, shared by the single pull
//! (`sync_agent_reactive`) and the batch pull (`sync_agents_batched`).

use super::*;
use crate::backend::message_flow::{self, MessageFlowOutcome, MessageFlowVia, Seen};
use crate::backend::reactive::InjectionRequest;

#[path = "delivery_steps.rs"]
pub mod steps;

#[path = "reagent_age.rs"]
pub mod reagent_age;

#[path = "delivery_release.rs"]
mod releases;
use releases::release;

/// An agent whose part of a batched pull brought nothing: the releases kept for it are sent again, with its own credential
/// when it has one, and the pull is noted as a single one is.
pub(super) async fn nothing_in_batch(
    base: &str,
    agent_id: &str,
    shared: &str,
    http: &reqwest::Client,
    shared_store: &Arc<Store>,
    handler: &'static crate::backend::reactive::handler::ReactiveHandler,
    body: &PendingResp,
) -> AgentSyncOutcome {
    if shared_store.relay_releases_for(agent_id).is_ok_and(|kept| !kept.is_empty()) {
        let own = crate::muxbus::agent_credentials::ensure_agent_credential(agent_id, shared_store, http).await;
        releases::send_kept(base, http, own.as_deref().unwrap_or(shared), agent_id, shared_store).await;
    }
    nothing_pulled(agent_id, body, handler).await
}

#[path = "delivery_waiting.rs"]
mod waiting;

#[path = "delivery_undecided.rs"]
mod undecided;

/// One agent's answer to a pending pull, single or batched.
#[derive(Deserialize)]
pub(super) struct PendingResp {
    pub(super) injections: Vec<PendingInj>,
    // What the relay dropped undelivered since the last pull. Absent
    // from an older relay: nothing to report.
    #[serde(default)]
    pub(super) expired: Vec<delivery_status::notes::ExpiredItem>,
}
#[derive(Deserialize)]
pub(super) struct PendingInj {
    id: String,
    source_agent: Option<String>,
    message: String,
    priority: Option<String>,
    // When the relay received it (RFC 3339), for marking a late delivery.
    #[serde(default)]
    created_at: Option<String>,
    // The sender's delivery deadline (RFC 3339), when one is carried
    // (issue #3894): a short-lived notice is dropped, not delivered stale,
    // if srv only gets to it after this. Optional: a sender that doesn't set
    // it, or an older peer that doesn't send it, behaves exactly as before.
    #[serde(default)]
    expires_at: Option<String>,
    // Present only for messages signed by an AgentMux-operated WAN
    // sender (currently just the GitHub review-notification consumer,
    // "reagent") — see agentmux_common::jekt_sign::verify_reagent_jekt.
    // All four travel together; verification is attempted only when
    // every one of them deserializes present (see below).
    #[serde(default)]
    reagent_sig: Option<String>,
    #[serde(default)]
    reagent_key_id: Option<String>,
    #[serde(default)]
    reagent_msg_id: Option<String>,
    #[serde(default)]
    reagent_ts_secs: Option<i64>,
    // W3-S carried tuple + the cloud's same-account answer
    // (SPEC_WAN_JEKT_VERIFICATION_2026_09_24.md §2.1). Absent from an
    // older cloud and on unsigned rows; verified by `wan_verify` below.
    #[serde(default)]
    wan_sig: Option<String>,
    #[serde(default)]
    wan_msg_id: Option<String>,
    #[serde(default)]
    wan_ts_secs: Option<i64>,
    #[serde(default)]
    wan_source_agent: Option<String>,
    #[serde(default)]
    wan_target_agent: Option<String>,
    #[serde(default)]
    wan_source_host: Option<String>,
    #[serde(default)]
    wan_source_channel: Option<String>,
    #[serde(default)]
    wan_key_fp: Option<String>,
    #[serde(default)]
    sender_same_account: Option<bool>,
    // Files sent with it, on the relay (server::jekt_cloud): the manifest as
    // the sender signed it. Absent on a text jekt and from an older relay.
    #[serde(default)]
    files: Option<Vec<agentmux_common::jekt_files::CloudFile>>,
    // The tier the sender declared (info|coord|sensitive), as the relay
    // passed it on. Absent when none was declared and from an older relay.
    #[serde(default)]
    jekt_tier: Option<String>,
    // What a review, CI or merge notice is, as the relay sends it beside the text (spec
    // SPEC_REVIEW_AND_CHECKS_FLOW_EVENTS_2026_11_14.md). Not signed: kept as it came so a shape this build does
    // not know cannot fail the pull, and read by `backend::pr_flow` (one object, or a short list), which applies it only
    // with a verified notice.
    #[serde(default)]
    flow: Option<serde_json::Value>,
}

/// The sender's declared tier as the relay carries it. The tier is not part
/// of the signed material, so only `sensitive` is taken: a carried tier can
/// mark a message sensitive, never lower it below the default `coord`. A tier
/// this build does not know (a newer AgentMux's) is read as sensitive, the
/// most careful. The handler's trust rules apply on top as for any jekt.
fn declared_tier(raw: Option<&str>) -> Option<crate::backend::reactive::types::JektTier> {
    use crate::backend::reactive::types::JektTier;
    raw.and_then(JektTier::from_wire).filter(|t| *t == JektTier::Sensitive)
}

/// What is noted when a relay message arrives: it is remembered (a bare "got it" back is refused), and,
/// as it shows the sender is reachable, a message queued to it is no longer watched for a reply.
fn note_arrival(hooks: &dyn crate::muxbus::server_hooks::ServerHooks, req: &InjectionRequest) {
    hooks.remember_arrival(req);
    crate::muxbus::relay_watch::heard_from(req.source_agent.as_deref(), &req.target_agent);
}

/// The request a pulled injection is delivered as, before the signature
/// checks below add their verdicts.
fn wan_request(inj: &PendingInj, target: &str) -> InjectionRequest {
    InjectionRequest {
        target_agent: target.to_string(),
        message: inj.message.clone(),
        source_agent: inj.source_agent.clone(),
        request_id: Some(inj.id.clone()),
        priority: inj.priority.clone(),
        // Keyword scanning in the handler still applies on top.
        jekt_tier: declared_tier(inj.jekt_tier.as_deref()),
        // The sender's deadline, when the relay passed it on: what the hold
        // and the deferred queue then respect (issue #3894).
        expires_at_ms: steps::passed_on_deadline(inj),
        delivery_tier: Some("wan".to_string()),
        forward_hops: 0,
        reagent_key_id: inj.reagent_key_id.clone(),
        ..Default::default()
    }
}
#[derive(Deserialize)]
pub(super) struct AckResp {
    acknowledged: Vec<String>,
    delivered_at: String,
}

/// Claim `body`'s injections for `agent_id` and deliver the ones this call
/// won: the second half of [`sync_agent_reactive`], shared with
/// [`sync_agents_batched`]. `agent_token` is the credential the pull used
/// (`using_per_agent` when it is the agent's own), retried with the shared
/// token on a rejection exactly as the pull is.
#[allow(clippy::too_many_arguments)]
pub(super) async fn claim_and_deliver(
    base: &str,
    agent_id: &str,
    token: &str,
    http: &reqwest::Client,
    shared_store: &Arc<Store>,
    handler: &'static crate::backend::reactive::handler::ReactiveHandler,
    mut body: PendingResp,
    agent_token: String,
    using_per_agent: bool,
) -> AgentSyncOutcome {
    releases::send_kept(base, http, &agent_token, agent_id, shared_store).await;
    if body.injections.is_empty() {
        return nothing_pulled(agent_id, &body, handler).await;
    }
    if open_or_leave(agent_id, &mut body) { return AgentSyncOutcome::Ok; }
    let Some(hooks) = crate::muxbus::server_hooks::installed() else { return AgentSyncOutcome::Ok }; // see `installed`

    // A name the subscription holds through the pane's agent is delivered to the pane.
    let target = super::live_names::delivery_target(handler, agent_id).await;
    let limited = hooks.agent_unavailable(handler, &target);
    // Not claimed: what can't be held while the agent can't work, and what was given back to wait for a start and still waits.
    if (limited && leave_unsigned_at_relay(agent_id, &mut body)) || waiting::leave_waiting(hooks, handler, agent_id, &mut body) {
        delivery_status::fetched(agent_id, 0, &body.expired);
        return AgentSyncOutcome::Ok;
    }
    // Claim BEFORE delivering, not after: this is what prevents
    // double-delivery when the same agent_id is concurrently registered by
    // another AgentMux channel on this host (an intentionally-supported
    // "two seats" workflow — see
    // docs/specs/SPEC_MUXBUS_CROSS_CHANNEL_DUPLICATE_DELIVERY_2026_07_04.md).
    // /reactive/ack now performs an atomic pending->delivered transition
    // server-side; only injection ids that come back in `acknowledged` were
    // actually won by this call and get delivered locally below. A
    // previous version of this code delivered first and only acked
    // successes afterward, which let two concurrent pollers both deliver
    // the same injection.
    let all_ids: Vec<String> = body.injections.iter().map(|inj| inj.id.clone()).collect();
    let (claimed, agent_token) = match steps::claim(base, agent_id, token, http, shared_store, &all_ids, agent_token, using_per_agent).await {
        Ok(claimed) => claimed,
        Err(outcome) => return outcome,
    };

    let delivered_at = claimed.delivered_at;
    let claimed_here = std::time::Instant::now();
    let claimed_ids: std::collections::HashSet<String> = claimed.acknowledged.into_iter().collect();
    let mut delivered_count = 0usize;
    let mut set_aside = Vec::new();
    steps::observe_pulled(&body.injections, &claimed_ids, agent_id, &target);
    for inj in &body.injections {
        if !claimed_ids.contains(&inj.id) {
            // Another concurrent poller (this account's other channel/seat)
            // already won this claim — expected under the "two seats"
            // workflow, not an error.
            continue;
        }

        let Some((checked, req)) = prepare(base, token, http, shared_store, &agent_token, agent_id, &target, &delivered_at, inj, &mut set_aside).await
        else {
            continue;
        };
        if ended_past_deadline(hooks, base, http, &agent_token, agent_id, inj, (delivered_at.as_str(), claimed_here), &req, shared_store).await { continue; }
        // Remembered, so a bare "got it" back to this sender is refused (`backend::ack_policy`); the relay
        // doesn't carry `reply` yet, so a WAN message never arrives marked `REPLY=none`.
        note_arrival(hooks, &req);
        let pr_flow = steps::pr_flow(inj, &checked, &req);
        // Verified, and its agent can't work now: kept here until it can. Injected now it would be lost in
        // a failed turn, or given back to the relay to come again. Or a routine message to a session gone
        // cold, which waits for its next activity as a local or LAN one does (#2263).
        if hooks.hold_wan_for_unavailable(handler, &req) || hooks.hold_relayed(&req).await {
            kept_here(inj, agent_id, &delivered_at, &checked, &req, &pr_flow);
            delivered_count += 1;
            continue;
        }
        // Not held, and its agent can't work now (injected it would start a turn that ends in an error, HTTP 429) or only
        // waits to be started.
        // The claim goes back to the relay, which offers the message again on a later pull; nothing is kept here.
        let woken = hooks.wake_for_relayed(&req);
        if woken || hooks.give_back_for_unavailable(handler, &req) {
            let waits = !woken && !limited && hooks.waits_for_a_start(handler, &req);
            give_back(hooks, handler, base, http, &agent_token, agent_id, inj, &delivered_at, &req, woken, waits, shared_store).await;
            continue;
        }
        // W3-S §2.5: only after it landed is this signature "seen" (a release and redeliver is not a replay).
        let owed = steps::owed_receipt(&req);
        let resent = req.request_id.clone();
        if inject_or_release(base, http, &agent_token, agent_id, inj, &delivered_at, handler, req, shared_store).await {
            delivered_count += 1;
            steps::record_delivered(&checked, &pr_flow);
            steps::landed(hooks, owed, resent.as_deref());
        }
    }

    delivery_status::fetched(agent_id, delivered_count, &body.expired);
    delivery_status::overtaken(agent_id, &set_aside);
    if !limited {
        delivery_status::can_work_again(agent_id);
    }
    AgentSyncOutcome::Ok
}

/// A claimed message whose sender's deadline has passed is not delivered. Its sender is told ([`steps::tell_late`]); with nothing to
/// send, the claim goes back, and the relay ends the message. The pair is the relay's time of the claim, and when it was answered
/// here. Whether `req` was one.
#[allow(clippy::too_many_arguments)]
async fn ended_past_deadline(
    hooks: &dyn crate::muxbus::server_hooks::ServerHooks,
    base: &str,
    http: &reqwest::Client,
    agent_token: &str,
    agent_id: &str,
    inj: &PendingInj,
    (delivered_at, answered): (&str, std::time::Instant),
    req: &InjectionRequest,
    shared_store: &Store,
) -> bool {
    if !steps::past_deadline(req.expires_at_ms, delivered_at, answered.elapsed()) {
        return false;
    }
    tracing::info!(injection_id = %inj.id, agent_id = %agent_id, "cloud_subscriber: the sender's deadline has passed; not delivered");
    note_flow(req, MessageFlowOutcome::Refused);
    hooks.settle_files(req, false);
    if !steps::tell_late(steps::owed_receipt(req)) {
        release(base, http, agent_token, agent_id, &inj.id, delivered_at, shared_store).await;
    }
    true
}

/// A claimed message that is not to be injected now goes back to the relay. One that only `waits` for its agent to be
/// started is remembered so. For any other, the agent is pulled for again once it is up: one that is only being started
/// (`woken`) is told nothing, one that could not work is told once when it can.
#[allow(clippy::too_many_arguments)]
async fn give_back(
    hooks: &dyn crate::muxbus::server_hooks::ServerHooks,
    handler: &crate::backend::reactive::handler::ReactiveHandler,
    base: &str,
    http: &reqwest::Client,
    agent_token: &str,
    agent_id: &str,
    inj: &PendingInj,
    delivered_at: &str,
    req: &InjectionRequest,
    woken: bool,
    waits: bool,
    shared_store: &Store,
) {
    if waits {
        waiting::remember(agent_id, &inj.id, req);
    } else {
        super::live_names::await_start_unless_up(handler, agent_id, woken).await;
        if !woken {
            delivery_status::left_at_relay(agent_id);
        }
    }
    steps::log_claim(inj, agent_id, delivered_at, steps::ClaimStep::GivenBack);
    note_flow(req, MessageFlowOutcome::Queued);
    hooks.settle_files(req, false);
    release(base, http, agent_token, agent_id, &inj.id, delivered_at, shared_store).await;
}

/// A claimed message was kept here for its agent to receive later: logged, noted, and counted as taken. Its sender hears `accepted`
/// (not `delivered`), and the held row keeps what is owed for how it ends.
fn kept_here(inj: &PendingInj, agent_id: &str, delivered_at: &str, checked: &steps::Checked, req: &InjectionRequest, pr_flow: &[crate::backend::pr_flow::Accepted]) {
    note_taken(inj, req);
    steps::log_claim(inj, agent_id, delivered_at, steps::ClaimStep::HeldHere);
    note_flow(req, MessageFlowOutcome::Held);
    steps::record_delivered(checked, pr_flow);
    steps::send_accepted(steps::owed_receipt(req));
}

/// Opens the sealed bodies of a pull first, so the checks and the delivery after it read the text as it was sent (a body
/// that does not open stays at the relay: see [`steps::open_bodies`]). Whether nothing is left to claim.
fn open_or_leave(agent_id: &str, body: &mut PendingResp) -> bool {
    let left = steps::open_bodies(agent_id, &mut body.injections, steps::wan_keys);
    if left > 0 && body.injections.is_empty() {
        delivery_status::fetched(agent_id, 0, &body.expired);
    }
    left > 0 && body.injections.is_empty()
}

/// Whether an envelope refusal can clear by a later pull, so its claim goes back to pending:
/// the receiver's dedup store was full (`busy` — a state of the receiver, not a verdict on the
/// message), or the sender's key is not certified here yet (`not_certified` — the key directory
/// may publish it in between). Every other refusal is a property of the message itself.
fn transient_refusal(code: &str) -> bool {
    matches!(code, "busy" | "not_certified")
}

/// A claimed message checked and made into the request it is delivered as. `None` when it is not delivered: a second
/// copy of a signed notice, a review or CI notice already overtaken (added to `set_aside`), a Jekt v2 envelope that
/// failed a check, one that can't be checked now, or files that could not be fetched (the claim of these two is given back).
#[allow(clippy::too_many_arguments)]
async fn prepare(
    base: &str,
    token: &str,
    http: &reqwest::Client,
    shared_store: &Arc<Store>,
    agent_token: &str,
    agent_id: &str,
    target: &str,
    delivered_at: &str,
    inj: &PendingInj,
    set_aside: &mut Vec<delivery_status::notes::ExpiredItem>,
) -> Option<(steps::Checked, InjectionRequest)> {
    steps::log_claim(inj, agent_id, delivered_at, steps::ClaimStep::Claimed);
    let mut checked = steps::verify(inj, agent_id, token, http, shared_store).await;
    if given_back_undecided(base, http, agent_token, agent_id, inj, delivered_at, &mut checked, shared_store).await {
        return None;
    }
    if steps::is_repeat(inj, agent_id, &checked) || steps::set_aside_if_overtaken(inj, &checked, target, set_aside) {
        return None;
    }
    if steps::take_receipt(inj, &checked) {
        return None;
    }
    let mut req = match steps::opened_request(inj, agent_id, target, &checked) {
        Ok(req) => req,
        Err(why) => {
            let code = why.code();
            tracing::warn!(injection_id = %inj.id, source = ?inj.source_agent, code, "cloud_subscriber: a Jekt v2 envelope did not check out; not delivered");
            // The claim already told the relay "delivered". A refusal that can clear by a later
            // pull (`transient_refusal`) gives the claim back to pending; a permanent one — a bad
            // signature, the wrong recipient, a replay, a body this install cannot open — stays
            // claimed and undelivered: releasing it would re-offer it on every pull until its
            // window ends, to the same refusal. No refusal receipt can be made for it here: the
            // envelope never opened, so there is no opened `due` (msg, hash, digest) to sign over.
            // One that only came too late is genuine: its sender is told so, or the relay ends it.
            let expired = why == jekt_core::Refusal::Expired;
            let told = expired && steps::tell_late(steps::owed_when_expired(inj, agent_id, &checked));
            if !told && (expired || transient_refusal(code)) {
                release(base, http, agent_token, agent_id, &inj.id, delivered_at, shared_store).await;
            }
            return None;
        }
    };
    steps::attach_files(base, http, agent_token, agent_id, inj, &mut req, delivered_at, shared_store).await.ok()?;
    Some((checked, req))
}

/// A claimed message of which nothing can be said now (a record it is checked against can't be read) goes back to the relay, which
/// offers it again on a later pull, until it has waited as long as it may (`undecided`). Whether it was one.
#[allow(clippy::too_many_arguments)]
async fn given_back_undecided(base: &str, http: &reqwest::Client, agent_token: &str, agent_id: &str, inj: &PendingInj, delivered_at: &str, checked: &mut steps::Checked, shared_store: &Store) -> bool {
    if !checked.waits(inj, delivered_at) {
        return false;
    }
    steps::log_claim(inj, agent_id, delivered_at, steps::ClaimStep::GivenBack);
    release(base, http, agent_token, agent_id, &inj.id, delivered_at, shared_store).await;
    true
}

/// A pull that brought nothing: noted as fetched with nothing, and the agent told once if it can work again.
async fn nothing_pulled(
    agent_id: &str,
    body: &PendingResp,
    handler: &'static crate::backend::reactive::handler::ReactiveHandler,
) -> AgentSyncOutcome {
    delivery_status::fetched(agent_id, 0, &body.expired);
    tell_once_it_can_work(agent_id, handler).await;
    AgentSyncOutcome::Ok
}

/// An agent that can't work now (out of quota, signed out) is not given a relay notice: it would start a turn
/// that ends in an error. A message with no signature of an install of this account can't be held for it (no
/// proof of its sender, so a replay would raise its tier), and is not even claimed: it is taken out of `body`,
/// stays at the relay, which offers it again on a later pull, and the agent is told once when it can work. A
/// signed one stays in `body`, to be claimed and held as before. `true` when nothing is left to claim.
fn leave_unsigned_at_relay(agent_id: &str, body: &mut PendingResp) -> bool {
    let pulled = body.injections.len();
    body.injections.retain(|inj| inj.wan_sig.is_some());
    if body.injections.len() < pulled {
        delivery_status::left_at_relay(agent_id);
    }
    body.injections.is_empty()
}

/// When relay messages were left at the relay for `agent_id` and it can work now: its one note about them.
async fn tell_once_it_can_work(
    agent_id: &str,
    handler: &'static crate::backend::reactive::handler::ReactiveHandler,
) {
    if !delivery_status::has_left_at_relay(agent_id) {
        return;
    }
    let Some(hooks) = crate::muxbus::server_hooks::installed() else { return };
    let target = super::live_names::delivery_target(handler, agent_id).await;
    if !hooks.agent_unavailable(handler, &target) {
        delivery_status::can_work_again(agent_id);
    }
}

/// Inject the request locally, settle its files, and tell the Atlas map. A delivery that failed (e.g. the agent
/// is not ready) is released back to pending so it is retried, instead of silently dropped now that claiming
/// already marked it "delivered". Whether it landed.
#[allow(clippy::too_many_arguments)]
async fn inject_or_release(
    base: &str,
    http: &reqwest::Client,
    agent_token: &str,
    agent_id: &str,
    inj: &PendingInj,
    delivered_at: &str,
    handler: &'static crate::backend::reactive::handler::ReactiveHandler,
    req: InjectionRequest,
    shared_store: &Store,
) -> bool {
    let charged = req.files_delivery.is_some().then(|| req.clone());
    let flow_req = (req.source_agent.clone(), req.target_agent.clone(), req.request_id.clone());
    let origin = (req.source_agent.clone(), req.target_agent.clone(), origin_msg_id(inj, &req));
    let delivery = handler.inject_message(req);
    note_flow_of(&flow_req, if delivery.success { MessageFlowOutcome::Delivered } else { MessageFlowOutcome::Refused });
    if let Some(charged) = &charged {
        crate::muxbus::server_hooks::hooks().settle_files(charged, delivery.success);
    }
    tracing::debug!(
        injection_id = %inj.id,
        agent_id = %agent_id,
        success = delivery.success,
        "cloud_subscriber: delivered injection"
    );
    if !delivery.success {
        release(base, http, agent_token, agent_id, &inj.id, delivered_at, shared_store).await;
    } else {
        remember_taken(&origin);
    }
    delivery.success
}

/// The id the sender gave the message, which every copy of it carries: the one its WAN signature names, else the one its Jekt v2
/// envelope names. Not `req.request_id`: that is the relay's own id for this delivery, and a copy over the LAN carries the sender's.
fn origin_msg_id(inj: &PendingInj, req: &InjectionRequest) -> Option<String> {
    inj.wan_msg_id
        .clone()
        .filter(|id| !id.is_empty())
        .or_else(|| steps::owed_receipt(req).map(|owed| owed.msg))
        .filter(|id| !id.is_empty())
}

/// A message the relay brought was delivered here or kept here for its agent: remembered under the id its copies carry, so a copy
/// over the network is not delivered again (`reactive::replay`). With no such id nothing is remembered.
fn note_taken(inj: &PendingInj, req: &InjectionRequest) {
    remember_taken(&(req.source_agent.clone(), req.target_agent.clone(), origin_msg_id(inj, req)));
}

fn remember_taken(ids: &(Option<String>, String, Option<String>)) {
    if let Some((from, to, msg_id)) = taken_ids(ids) {
        crate::muxbus::server_hooks::hooks().taken_from_relay(from, to, msg_id);
    }
}

/// What the hook is given: the sender, the receiver and the message id, when there is a sender and an id.
fn taken_ids((from, to, msg_id): &(Option<String>, String, Option<String>)) -> Option<(&str, &str, &str)> {
    Some((from.as_deref()?, to.as_str(), msg_id.as_deref()?))
}

/// Tells the Atlas map a message that came through the cloud relay was handled here (`backend::message_flow`).
fn note_flow(req: &InjectionRequest, outcome: MessageFlowOutcome) {
    note_flow_of(&(req.source_agent.clone(), req.target_agent.clone(), req.request_id.clone()), outcome);
}

/// [`note_flow`] for a request already handed on: its sender, its receiver and its id.
fn note_flow_of((from, to, msg_id): &(Option<String>, String, Option<String>), outcome: MessageFlowOutcome) {
    let (Some(from), Some(msg_id)) = (from, msg_id) else { return };
    let here = crate::backend::reactive::registry::local_host_label();
    message_flow::note(&Seen { msg_id, from, from_host: None, to, to_host: Some(&here), via: MessageFlowVia::Wan, outcome });
}

#[cfg(test)]
#[path = "delivery_tests.rs"]
mod tests;
