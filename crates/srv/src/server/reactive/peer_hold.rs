// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A message to an agent of a LAN peer that does not take it is kept on the sender's instance for 24 hours
//! and delivered over the LAN when the peer lists the agent again, as a message to a stopped local agent is.
//! Before this it went to the cloud relay, which drops it after 30 minutes if no install of the account
//! picks it up; a machine that was off for an hour lost it (task #2228).
//!
//! The agent counts as a known peer's when a LAN peer listed it (`backend::lan::seen_agents`, kept
//! across restarts). It is kept whether that peer is down (its last good poll is old, or it gives no
//! response when asked about the agent now) or answers without listing the agent, as a machine that is
//! just back does before its agents have started. A peer that lists the agent, running or stopped, gets
//! the message at once: it can start a stopped one, which a held copy here cannot.
//! A copy also goes to the cloud relay at once, and the one held here stays until the message is known to
//! have arrived or is handed on.
//!
//! The row lives in `db_jekt_held` under the target key `peer:<route name>`, which no agent UID can be,
//! so the replay for local agents never sees it.

use super::*;
use crate::backend::lan::discovery::LanInstance;
use crate::backend::lan::seen_agents::{self, SeenAgent};
use crate::backend::reactive::types::InjectionResponse;
use crate::backend::storage::jekt_held::{HeldJekt, HoldOutcome};
use crate::backend::storage::jekt_peer_ends::PeerEnd;

/// The target key of a message held for a peer's agent.
const PEER_KEY_PREFIX: &str = "peer:";
/// A peer whose last answered poll is older than this is not answering (polls run every 30 s).
const POLL_FRESH_SECS: u64 = 90;
/// Agents one replay pass looks at (their machine may be down, which costs only a cached lookup),
/// agents it sends to, and messages it sends to one.
const LOOKUPS_PER_PASS: usize = 32;
const AGENTS_PER_PASS: usize = 8;
const ROWS_PER_AGENT: usize = 16;
/// Endings read of one sender in one pass: well past what one note names.
const ENDS_PER_SENDER: usize = 1000;
/// Refusals by a peer that has the agent, before a held message is dropped (as for a local agent).
const MAX_REFUSALS: i64 = 20;

fn peer_key(route_name: &str) -> String {
    format!("{PEER_KEY_PREFIX}{route_name}")
}

/// The host that listed the agent, when no live LAN peer of that name answers its poll now.
fn down_host(seen: Option<SeenAgent>, peers: &[LanInstance], now_secs: u64) -> Option<String> {
    let seen = seen?;
    let answering = peers.iter().any(|p| {
        p.hostname.eq_ignore_ascii_case(&seen.hostname) && now_secs.saturating_sub(p.last_polled_ok) <= POLL_FRESH_SECS
    });
    (!answering).then_some(seen.hostname)
}

/// Whether a held message for `name` goes to the relay while no peer lists the agent: another install of
/// the account runs it, or the relay cannot say (an older one). A relay that is not reachable, or a sender
/// not signed in to it, has nothing to offer, so the message waits here.
async fn relay_has_it(state: &AppState, source: Option<&str>, name: &str) -> bool {
    use crate::muxbus::wan_lease;
    if wan_lease::held_elsewhere(name).is_some() {
        return true;
    }
    let Some(source) = source.filter(|s| !s.is_empty()) else {
        return false;
    };
    let Some(credential) = crate::muxbus::relay::relay_token(source, &state.id_store, &state.http_client).await else {
        return false;
    };
    let answer = wan_lease::holder(&crate::muxbus::relay::rest_base_url(), name, source, &credential.token, &state.http_client).await;
    absent_route_for(&answer) == AbsentRoute::Relay
}

/// Whether the hold for a peer that is down is tried at all. Not for a copy that went to a peer which answered its polls but not the
/// message ([`hold_for_silent_peer`] had its turn): a poll that has gone stale since is no proof that nothing reached it, so the down
/// branch must not tell its sender "not sent", or send a second relay copy.
pub(super) fn down_hold_may_follow(candidate_seen: bool, silent_peer: bool) -> bool {
    !candidate_seen && !silent_peer
}

/// Whether the hold for an agent defined here that is not running is tried. Not after a candidate that answered inconclusively, and not
/// for a message that asks for a sensitive action once a LAN peer was sent it without answering: that hold would refuse it ("send it
/// again", the person's words are not kept), though the peer may have taken it. The caller's own answer stands then.
pub(super) fn local_hold_may_follow(candidate_seen: bool, silent_peer: bool, req: &InjectionRequest) -> bool {
    !candidate_seen && !(silent_peer && crate::server::jekt_terms::refuse_hold_of_action(req).is_some())
}

/// Hold `req` for a known peer's agent that no peer took: its machine is down, or answers without listing it.
/// `None` leaves it to the relay and the other holds: the hold does not apply to this sender, the agent is not
/// a known peer's, or it is defined here.
pub(super) async fn hold_for_down_peer(
    state: &AppState,
    auth_via: crate::server::ReactiveAuthVia,
    req: &InjectionRequest,
    resp: &InjectionResponse,
    caller_uid: &str,
) -> Option<serde_json::Value> {
    if !hold_applies(state, auth_via, req, resp) {
        return None;
    }
    let name = crate::backend::reactive::sanitize::route_name(&req.target_agent)?.to_lowercase();
    let seen = seen_agents::lookup(&name)?;
    let listed_on = seen.hostname.clone();
    let (host, peer) = match down_host(Some(seen), &state.lan_discovery.get_instances(), now_unix_secs().max(0) as u64) {
        Some(host) => (host, Peer::Down),
        // A machine counts as answering until its last good poll is old, so one just switched off still does: ask it once more.
        None if state.lan_discovery.host_gives_no_answer(&listed_on, &req.target_agent, &state.local_http_client).await => (listed_on, Peer::Down),
        None => (listed_on, Peer::NotListed),
    };
    hold_for_peer(state, req, resp, &name, host, caller_uid, peer).await
}

/// Hold `req` for an agent of a LAN peer that answers its polls but gave no answer to this message (its
/// inbound check was stuck behind a cloud login refresh that never returned). The replay
/// sends it again; the peer that receives it can still start a stopped agent, which this copy cannot.
pub(super) async fn hold_for_silent_peer(
    state: &AppState,
    auth_via: crate::server::ReactiveAuthVia,
    req: &InjectionRequest,
    resp: &InjectionResponse,
    caller_uid: &str,
) -> Option<serde_json::Value> {
    if !hold_applies(state, auth_via, req, resp) {
        return None;
    }
    let name = crate::backend::reactive::sanitize::route_name(&req.target_agent)?.to_lowercase();
    let host = seen_agents::lookup(&name).map_or_else(|| "its machine".to_string(), |seen| seen.hostname);
    hold_for_peer(state, req, resp, &name, host, caller_uid, Peer::Silent).await
}

/// Why the peer did not take the message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Peer {
    /// Its machine gives no answer: nothing reached it.
    Down,
    /// Its machine answers and does not list the agent: nothing reached it.
    NotListed,
    /// It answers its polls but gave no answer to this message, which it may have taken.
    Silent,
}

/// The answer for a message that went to the relay at once and is also held here: the relay's own answer (queued), and which
/// machine the held copy waits for.
fn with_held_copy(mut queued: serde_json::Value, host: &str) -> serde_json::Value {
    if let Some(obj) = queued.as_object_mut() {
        obj.insert("held_copy_host".into(), host.into());
    }
    queued
}

/// A copy to the cloud relay at once, for a peer that did not take the message while this install is signed in to the relay: the relay
/// does not always know where the agent runs (its lease may be missing though the machine is up on the cloud), and a hold alone left
/// such an agent dark for hours. The first is the relay's answer when it took it; the second, when it would not and says why (a limit,
/// or the message could not be sealed), is that reason for the sender. Neither when it was not tried or gave none.
async fn relay_copy(state: &AppState, req: &InjectionRequest, caller_uid: &str) -> (Option<serde_json::Value>, Option<String>) {
    match super::cloud_relay_verdict(state, req, caller_uid).await {
        super::CloudVerdict::Accepted(body) => (Some(body), None),
        super::CloudVerdict::Limited(plain) | super::CloudVerdict::Refused(plain) => (None, Some(plain)),
        super::CloudVerdict::Skipped | super::CloudVerdict::KeyUsed => (None, None),
    }
}

/// The hold itself, for [`hold_for_down_peer`] and [`hold_for_silent_peer`]. A silent peer may have taken the message, so its sender
/// is not told "not sent".
async fn hold_for_peer(state: &AppState, req: &InjectionRequest, resp: &InjectionResponse, name: &str, host: String, caller_uid: &str, peer: Peer) -> Option<serde_json::Value> {
    let mstore = state.mstore.clone();
    let target = req.target_agent.clone();
    if tokio::task::spawn_blocking(move || defined_here(&mstore, &target)).await.ok()?.is_some() {
        return None;
    }
    // A message in the outbox that is sent again by its schedule (Jekt 2.1, section 4): a second sender for it would deliver it twice.
    if let Some(row) = req.request_id.as_deref().and_then(crate::backend::jekt_outbox::row_of).filter(|row| row.state.max_attempts > 1) {
        return being_sent_again(state, req, resp, &host, row.state.expires).await;
    }
    // A copy goes to the cloud at once, where the agent may be reachable, and one is kept here for the LAN whatever the relay says of
    // it: what the relay took is not known to have arrived (a copy that came by both ways says on the late one it was sent earlier).
    // The relay copy and the held one go under one id, also for a sender that gave none, so the receiver takes them as one message.
    let mut keyed = req.clone();
    if keyed.request_id.as_deref().is_none_or(str::is_empty) {
        keyed.request_id = Some(resp.request_id.clone());
    }
    let (relayed, cloud_note) = relay_copy(state, &keyed, caller_uid).await;
    // The person's words ride only a delivery, not a held row: a sensitive action is never held and sent later as plain words. A copy the
    // relay took is still the answer; with none, a machine that is down is told it was not sent, and the rest is left to the caller's
    // own answer: a silent peer may have taken the message, and one that does not list the agent leaves the relay's own words to say.
    if let Some(refused) = crate::server::jekt_terms::refuse_hold_of_action(req) {
        return relayed.or((peer == Peer::Down).then_some(refused));
    }
    let mut held = crate::server::jekt_hold::held_row(req, resp.request_id.clone(), agentmux_common::time::now_ms());
    held.target_uid = peer_key(name);
    let mstore = state.mstore.clone();
    let Ok(outcome) = tokio::task::spawn_blocking(move || mstore.jekt_held_insert(&held)).await else {
        // The relay copy is already sent: answer with it, not with nothing (a `None` here would send it a second time).
        return relayed;
    };
    let target = &req.target_agent;
    let listed = peer != Peer::NotListed;
    let (trouble, until) = if listed { ("is not answering", "it is seen again") } else { ("does not list it yet", "it does") };
    match outcome {
        Ok(HoldOutcome::Held | HoldOutcome::AlreadyHeld) => {
            crate::muxbus::relay_watch::held_here(&resp.request_id);
            tracing::info!(target = %target, host = %host, relayed = relayed.is_some(), listed, "peer jekt: the agent could not be reached on its machine, holding the message");
            if let Some(queued) = relayed {
                return Some(with_held_copy(queued, &host));
            }
            let not_sent = cloud_note.as_deref().map(|why| format!(". No copy went through the cloud: {why}")).unwrap_or_default();
            Some(serde_json::json!({
                "success": false,
                "held": true,
                "held_reason": HoldReason::PeerOffline.as_str(),
                "retry_when": "peer_online",
                "held_host": host,
                "peer_answers": !listed,
                "cloud_note": cloud_note,
                "request_id": resp.request_id,
                "error": format!(
                    "agent {target} is on {host}, which {trouble} — held on this AgentMux instance for up to 24 h, delivered when {until}{not_sent}"
                ),
            }))
        }
        // Held nowhere, but the relay has it.
        Ok(HoldOutcome::Full) if relayed.is_some() => relayed,
        Ok(HoldOutcome::Full) => Some(serde_json::json!({
            "success": false,
            "request_id": resp.request_id,
            "error": format!("agent {target} is on {host}, which {trouble} (hold full: too many messages already held for {target})"),
        })),
        Err(e) => {
            tracing::warn!(error = %e, target = %target, "peer jekt: hold failed");
            relayed
        }
    }
}

/// The time a message has left until `expires`, rounded up.
fn time_left(expires: i64, now: i64) -> String {
    let left = expires.saturating_sub(now).max(0) as u64;
    if left >= 2 * 3600 {
        format!("{} h", left.div_ceil(3600))
    } else {
        format!("{} min", left.div_ceil(60).max(1))
    }
}

/// The answer for a message the outbox is still sending, when no relay can take it: it is on its way, so "agent not found" would
/// have its sender send the same work again. `None` when the sender is signed in to the relay, which is tried next.
async fn being_sent_again(state: &AppState, req: &InjectionRequest, resp: &InjectionResponse, host: &str, expires: i64) -> Option<serde_json::Value> {
    let source = req.source_agent.as_deref().filter(|s| !s.is_empty());
    if let Some(source) = source {
        if crate::muxbus::relay::relay_token(source, &state.id_store, &state.http_client).await.is_some() {
            return None;
        }
    }
    await_arrival(state, req, resp).await;
    Some(sent_again_answer(req, resp, host, expires))
}

/// The sender of `req` is being told that the outbox is still sending it: it is told when it arrives ([`note_arrivals`]).
async fn await_arrival(state: &AppState, req: &InjectionRequest, resp: &InjectionResponse) {
    let Some(from) = req.source_agent.clone().filter(|s| !s.is_empty()) else { return };
    let (mstore, to) = (state.mstore.clone(), req.target_agent.clone());
    let id = req.request_id.clone().unwrap_or_else(|| resp.request_id.clone());
    let kept = tokio::task::spawn_blocking(move || mstore.jekt_peer_end_awaited(&id, &from, &to, agentmux_common::time::now_ms())).await;
    if !matches!(kept, Ok(Ok(()))) {
        tracing::warn!("peer jekt: a message being sent again was not noted, so its arrival is not told");
    }
}

/// What the outbox has settled of the messages whose arrival is awaited. One that arrived gets its sender's pane copy here,
/// whether a resend's answer or a receipt said so: nothing was written when it was first sent, and a resend writes none.
async fn note_arrivals(state: &AppState) {
    use crate::backend::jekt_receipts::{state_of, State};
    let mstore = state.mstore.clone();
    let landed = tokio::task::spawn_blocking(move || {
        let mut landed = Vec::new();
        for id in mstore.jekt_peer_ends_awaited().unwrap_or_default() {
            let arrived = match state_of(&id).map(|kept| kept.state) {
                Some(State::Delivered) => true,
                Some(state) if state.is_terminal() => false,
                _ => continue,
            };
            match mstore.jekt_peer_end_awaited_over(&id, arrived, agentmux_common::time::now_ms()) {
                Ok(()) if arrived => landed.push(id),
                Ok(()) => {}
                Err(e) => tracing::warn!(error = %e, "peer jekt: how a message being sent again ended was not kept"),
            }
        }
        landed
    })
    .await
    .unwrap_or_default();
    for id in landed {
        copy_to_sender(state, &id);
    }
}

/// The sender's pane copy of the message `id`, from the words its outbox row keeps.
fn copy_to_sender(state: &AppState, id: &str) {
    let row = state.mstore.jekt_outbox_get(id).ok().flatten().and_then(|json| serde_json::from_str::<crate::backend::jekt_outbox::Row>(&json).ok());
    let Some(req) = row.and_then(|row| serde_json::from_str::<InjectionRequest>(&row.request).ok()) else { return };
    let trust = EchoTrust { delivery_tier: "lan", sig_verified: None, reagent_verified: None, lan_verified: req.lan_verified, channel_verified: req.channel_verified, person: None };
    // As for a relay copy: what the receiver made of it is not known here.
    let priority = req.priority.as_deref().unwrap_or("normal");
    echo_jekt_to_sender_with_files(state, req.source_agent.as_deref(), &req.target_agent, &req.message, id, None, None, trust, priority, req.files_delivery.as_ref());
}

/// [`still_being_sent`], for a sender that is about to be told so: it is then told when the message arrives.
pub(super) async fn told_still_being_sent(state: &AppState, row: Option<crate::backend::jekt_outbox::Row>, req: &InjectionRequest, resp: &InjectionResponse) -> Option<serde_json::Value> {
    let answer = still_being_sent(row, req, resp)?;
    await_arrival(state, req, resp).await;
    Some(answer)
}

/// The answer for a message nothing took when the relay was asked (`row` is its outbox row): while the outbox is still sending it,
/// it is on its way, not "agent not found". `None` for a message the outbox is not sending.
fn still_being_sent(row: Option<crate::backend::jekt_outbox::Row>, req: &InjectionRequest, resp: &InjectionResponse) -> Option<serde_json::Value> {
    let row = row.filter(|row| row.state.max_attempts > 1)?;
    let name = crate::backend::reactive::sanitize::route_name(&req.target_agent)?.to_lowercase();
    let host = seen_agents::lookup(&name).map_or_else(|| "its machine".to_string(), |seen| seen.hostname);
    Some(sent_again_answer(req, resp, &host, row.state.expires))
}

fn sent_again_answer(req: &InjectionRequest, resp: &InjectionResponse, host: &str, expires: i64) -> serde_json::Value {
    let target = &req.target_agent;
    let left = time_left(expires, agentmux_common::time::now_secs());
    serde_json::json!({
        "success": false,
        "held": true,
        "held_reason": HoldReason::PeerOffline.as_str(),
        "retry_when": "peer_online",
        "held_host": host,
        "request_id": resp.request_id,
        "error": format!("agent {target} is on {host}, which did not answer — it is being sent again for up to {left}, so don't send it again"),
    })
}

/// What one held message came to on a replay pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sent {
    /// Handed on (the peer keeps it, or the receiver has the relay copy): the row goes.
    Gone,
    /// The agent's computer, or the relay for it, says it arrived: the row goes.
    Delivered,
    /// Its time ran out before it could be sent: the row goes.
    Expired,
    /// Not now: the row stays for the next pass, and so does what is behind it.
    Later,
    /// The relay or the receiver has a copy and nothing says the agent does: the row stays and is asked about on the next pass, and
    /// the ones behind it go on.
    Kept,
    /// The peer has the agent and refused it: counted, and dropped after [`MAX_REFUSALS`].
    Refused,
}

/// The request a held row is sent as: addressed by the name the sender used, late messages marked.
fn request_for(row: &HeldJekt) -> InjectionRequest {
    let mut req = crate::server::jekt_held::request_from_held(row);
    req.target_agent = row.target_agent.clone();
    req.marker_target = None;
    req
}

/// `message` with the note that it was sent earlier, when it has waited long enough to need one.
fn late_message(row: &HeldJekt, now_ms: i64) -> String {
    let late = crate::muxbus::delivery_status::notes::delayed_prefix(Some(row.sent_at_ms), now_ms);
    format!("{late}{}", row.message)
}

/// The id the LAN copy goes under: that of the second relay copy while it may still be picked up, so the receiver takes the two as one.
fn lan_id(row: &HeldJekt) -> String {
    let second = second_id(row);
    match crate::muxbus::relay_watch::receipt_of(&row.source_agent, &second) {
        Some(copy) if copy.state == "sent" && !copy.picked_up => second,
        _ => row.request_id.clone(),
    }
}

async fn send_over_lan(state: &AppState, row: &HeldJekt, url: &str, auth_key: &str) -> Sent {
    let mut req = request_for(row);
    req.request_id = Some(lan_id(row));
    req.forward_hops = 1;
    let mut on_the_wire = req.clone();
    on_the_wire.message = late_message(row, agentmux_common::time::now_ms());
    let signed = lan_v2::sign_and_log(&state.mstore, &row.audit_source_uid, on_the_wire, url);
    let peer = ForwardPeer {
        url,
        auth_key,
        kind: "lan-peer-held",
        channel: None,
        trust: EchoTrust { delivery_tier: "lan", sig_verified: None, reagent_verified: None, lan_verified: None, channel_verified: None, person: None },
    };
    match forward_inject_to_peer(state, &req, &signed, peer).await {
        ForwardOutcome::Delivered(body) => after_taking(&body),
        ForwardOutcome::Refused(body) => after_refusal(&body),
        ForwardOutcome::Stale | ForwardOutcome::NoAnswer => {
            state.lan_discovery.evict_agent(&row.target_agent);
            Sent::Later
        }
        ForwardOutcome::Inconclusive => Sent::Later,
    }
}

/// What a held message comes to when a peer took it and answered `body`: delivered only when that says so. A peer that sent it on to
/// the cloud relay has it, no more.
fn after_taking(body: &serde_json::Value) -> Sent {
    if super::lan_outbox::answered_as_delivered(body) { Sent::Delivered } else { Sent::Gone }
}

/// What a held message comes to when the peer that has its agent answered `body`, a refusal.
fn after_refusal(body: &serde_json::Value) -> Sent {
    if body.get("held").and_then(|v| v.as_bool()) == Some(true) {
        return Sent::Gone; // it kept the message itself (it holds for an agent that cannot work): ours is a second copy
    }
    // `busy` says nothing about the message: not one of the refusals that end the hold.
    let busy = body.get("refused_reason").and_then(|v| v.as_str()) == Some("busy");
    if busy { Sent::Later } else { Sent::Refused }
}

/// Whether a row's 24 h hold, or the sender's own deadline, has run out: it is dropped, not sent.
fn spent(row: &HeldJekt, now_ms: i64) -> bool {
    row.expires_at_ms <= now_ms || row.sender_expires_at_ms.is_some_and(|deadline| deadline <= now_ms)
}

/// One held message, sent over the LAN (`lan`) or the relay, unless it ran out while the pass was
/// asking where its agent is or sending the ones before it. The peer that receives it cannot tell.
async fn send_row(state: &AppState, row: &HeldJekt, lan: &Option<(String, String)>) -> Sent {
    if spent(row, agentmux_common::time::now_ms()) {
        return at_the_end(relay_copies(row).await).unwrap_or(Sent::Expired);
    }
    match lan {
        // A copy may have gone to the relay when this one was held: sending this one after that one arrived gives it twice.
        Some((url, auth_key)) => match by_relay_copy(relay_copies(row).await, true) {
            Some(sent) => sent,
            None => send_over_lan(state, row, url, auth_key).await,
        },
        None => send_over_relay(state, row).await,
    }
}

/// What a held message comes to by its relay copy alone, on a pass that can reach its agent's computer over the LAN (`lan`) or only
/// the relay; `None` when it is to be sent now.
fn by_relay_copy(used: UsedKey, lan: bool) -> Option<Sent> {
    match used {
        UsedKey::Gone => Some(Sent::Delivered),
        UsedKey::PickedUp => Some(Sent::Gone),
        UsedKey::Claimed => Some(Sent::Kept),
        // The receiver has it and may still refuse it or let it expire.
        UsedKey::Taken => Some(if lan { Sent::Kept } else { Sent::Gone }),
        UsedKey::Later => (!lan).then_some(Sent::Later),
        UsedKey::SendAnew => None,
    }
}

/// How a held message whose time ran out ended, by its relay copy; `None` when no computer has one. Whoever has it may still deliver
/// it: "expired" would have its sender send it again.
fn at_the_end(used: UsedKey) -> Option<Sent> {
    match used {
        UsedKey::Gone => Some(Sent::Delivered),
        UsedKey::Taken | UsedKey::Claimed | UsedKey::PickedUp => Some(Sent::Gone),
        UsedKey::Later | UsedKey::SendAnew => None,
    }
}

/// Longest the sweep waits for the relay to say what arrived: delivery of held messages to local agents waits behind it.
const SPENT_CHECK_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// A held message of a peer's agent whose time ran out, and whose relay copy arrived or is with a computer, ends `delivered` or
/// `passed on`: run before the sweep, which would tell its sender `expired`.
pub(crate) async fn settle_spent_that_arrived(state: &AppState, now_ms: i64) {
    settle_spent_asking(state, now_ms, SPENT_CHECK_LIMIT, |row| async move { relay_copies(&row).await }).await
}

/// [`settle_spent_that_arrived`] with the question put by `ask`. All are asked at once, so one with no answer holds back
/// none of the others; what has no answer within `limit` is left to the sweep.
async fn settle_spent_asking<F>(state: &AppState, now_ms: i64, limit: std::time::Duration, ask: impl Fn(HeldJekt) -> F)
where
    F: std::future::Future<Output = UsedKey> + Send + 'static,
{
    let mstore = state.mstore.clone();
    let rows = tokio::task::spawn_blocking(move || {
        mstore
            .jekt_held_targets()
            .unwrap_or_default()
            .into_iter()
            .filter(|key| key.starts_with(PEER_KEY_PREFIX) && !key.starts_with(person_send::KEY_PREFIX))
            .flat_map(|key| mstore.jekt_held_for_target(&key, 1000).unwrap_or_default())
            .filter(|row| spent(row, now_ms))
            .collect::<Vec<HeldJekt>>()
    })
    .await
    .unwrap_or_default();
    let mut asked = tokio::task::JoinSet::new();
    for row in rows {
        let answer = ask(row.clone());
        asked.spawn(async move { (row, answer.await) });
    }
    let until = tokio::time::Instant::now() + limit;
    loop {
        match tokio::time::timeout_at(until, asked.join_next()).await {
            Ok(Some(Ok((row, used)))) => {
                if let Some(end) = at_the_end(used) {
                    settle(state, &row, end).await;
                }
            }
            Ok(Some(Err(_))) => {}
            Ok(None) => return,
            Err(_) => return tracing::warn!("peer jekt: no answer in time on whether messages whose hold ran out had arrived"),
        }
    }
}

/// The id the second relay copy of a held message goes under, once the window of the first ran out.
fn second_id(row: &HeldJekt) -> String {
    format!("{}-again", row.request_id)
}

/// What became of the relay copies of `row`: of the one under its own id, else of the second.
async fn relay_copies(row: &HeldJekt) -> UsedKey {
    let second = second_id(row);
    let first_receipt = crate::backend::jekt_receipts::state_of(&row.request_id).map(|kept| kept.state);
    if !only_the_second_counts(first_receipt, crate::muxbus::relay_watch::receipt_of(&row.source_agent, &second).is_some()) {
        match first_copy(row, &row.request_id).await {
            UsedKey::SendAnew => {}
            used => return used,
        }
    }
    first_copy(row, &second).await
}

/// Whether the second relay copy alone says what became of the message. It is sent only when no computer has the first or can still
/// take it, so from then on only a late receipt counts for the first: a relay that can't be asked about it must not hide the second.
fn only_the_second_counts(first_receipt: Option<crate::backend::jekt_receipts::State>, second_sent: bool) -> bool {
    second_sent && first_receipt.is_none()
}

async fn send_over_relay(state: &AppState, row: &HeldJekt) -> Sent {
    if let Some(sent) = by_relay_copy(relay_copies(row).await, false) {
        return sent;
    }
    // Two relay copies are the most one message gets: after the second it waits for the LAN.
    if crate::muxbus::relay_watch::receipt_of(&row.source_agent, &second_id(row)).is_some() {
        return Sent::Kept;
    }
    let sent = over_relay(row, move |req| async move { super::cloud_relay_verdict(state, &req, &row.audit_source_uid).await }).await;
    // The copy just posted is watched too, and this row still answers for it.
    crate::muxbus::relay_watch::held_here(&row.request_id);
    sent
}

/// `row` put on the relay by `post`. A copy the relay takes says nothing of the agent, so the row is never dropped for it.
async fn over_relay<F>(row: &HeldJekt, post: impl Fn(InjectionRequest) -> F) -> Sent
where
    F: std::future::Future<Output = super::CloudVerdict>,
{
    let mut req = request_for(row);
    req.message = late_message(row, agentmux_common::time::now_ms());
    match post(req.clone()).await {
        super::CloudVerdict::Accepted(_) => Sent::Kept,
        // The relay holds the copy sent at once under this message's id: what became of that one decides.
        super::CloudVerdict::KeyUsed => match by_relay_copy(first_copy(row, &row.request_id).await, false) {
            Some(sent) => sent,
            None => {
                req.request_id = Some(second_id(row));
                match post(req).await {
                    super::CloudVerdict::Accepted(_) | super::CloudVerdict::KeyUsed => Sent::Kept,
                    _ => Sent::Later,
                }
            }
        },
        _ => Sent::Later,
    }
}

/// What a held message does when the relay already holds a copy of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UsedKey {
    /// The copy reached its target, by a receipt: the held row goes.
    Gone,
    /// The receiver has the copy and has not said it gave it to its agent: the held row goes, as passed on.
    Taken,
    /// A computer claimed the copy and may still give it back to the relay: the row stays, and is asked about again.
    Claimed,
    /// A computer claimed the copy and its window is over, with no receipt of how it ended: the held row goes, as passed on.
    PickedUp,
    /// The copy may still be picked up: the row stays.
    Later,
    /// The copy will not be: the row goes out as a message of its own.
    SendAnew,
}

/// `receipt`: the state a receipt gave the copy. `watched`: the relay watch's word on the copy (`sent` while its window runs,
/// `gave up` after, `picked up` once there was word of it), when it still watches it. `delivered`: whether the relay says it was
/// picked up, `None` when it can't be asked. It says so from the claim on, whatever the computer then does with it: only a receipt
/// says that the agent has the message.
fn after_used_key(receipt: Option<crate::backend::jekt_receipts::State>, watched: Option<&str>, delivered: Option<bool>) -> UsedKey {
    use crate::backend::jekt_receipts::State;
    match receipt {
        Some(State::Delivered) => return UsedKey::Gone,
        Some(State::Accepted) => return UsedKey::Taken,
        // The receiver would not have that copy, or let it expire: that it was picked up is no delivery, and the held one goes anew.
        Some(State::Refused | State::Expired) => return UsedKey::SendAnew,
        None => {}
    }
    if delivered == Some(true) {
        return if watched == Some("sent") { UsedKey::Claimed } else { UsedKey::PickedUp };
    }
    match watched {
        Some("sent") => UsedKey::Later,
        Some(_) if delivered.is_none() => UsedKey::Later,
        _ => UsedKey::SendAnew,
    }
}

/// [`after_used_key`] with what this machine knows of the copy of `msg` that row's sender put on the relay.
async fn first_copy(row: &HeldJekt, msg: &str) -> UsedKey {
    let receipt = crate::backend::jekt_receipts::state_of(msg).map(|kept| kept.state);
    let watched = crate::muxbus::relay_watch::receipt_of(&row.source_agent, msg);
    let delivered = match &watched {
        // A receipt says more than the relay can, and is not to wait for its answer.
        _ if receipt.is_some() => None,
        Some(copy) if copy.picked_up => Some(true),
        Some(copy) => crate::server::jekt_receipt_out::delivered_at_relay(row.source_agent.clone(), copy.injection_id.clone()).await,
        None => None,
    };
    after_used_key(receipt, watched.as_ref().map(|copy| if copy.picked_up { "picked up" } else { copy.state }), delivered)
}

async fn settle(state: &AppState, row: &HeldJekt, sent: Sent) {
    let mstore = state.mstore.clone();
    let id = row.request_id.clone();
    let _ = tokio::task::spawn_blocking(move || {
        // The ending is noted before the row goes: its sender is owed it (`tell_ends`), and `Message` `receipt` answers from it.
        let end = |state: &str| {
            if let Err(e) = mstore.jekt_peer_end_record(&id, state, agentmux_common::time::now_ms()) {
                tracing::warn!(error = %e, "peer jekt: how a held message ended was not kept");
            }
            let _ = mstore.jekt_held_delete(&id);
        };
        match sent {
            Sent::Gone => end("passed on"),
            Sent::Delivered => end("delivered"),
            Sent::Expired => end("expired"),
            Sent::Refused => {
                if mstore.jekt_held_record_failure(&id, "refused by the peer").unwrap_or(0) >= MAX_REFUSALS {
                    end("refused");
                }
            }
            Sent::Later | Sent::Kept => {}
        }
    })
    .await;
}

/// The key of a sender's one note about its held messages, and how many it names.
const ENDS_KEY: &str = "jekt-held";
const ENDS_NAMED: usize = 20;

fn end_line(end: &PeerEnd) -> String {
    let what = match end.state.as_str() {
        "delivered" => "was delivered",
        "expired" => "expired before it could be delivered",
        "refused" => "was refused by its computer each time, and is dropped",
        _ => "was handed on, and is no longer held here",
    };
    format!("{} to {} {what}", end.request_id, end.to)
}

/// The one note about a sender's ended messages. `more` wait for a note after this one.
fn ends_note(named: &[PeerEnd], more: usize) -> String {
    let lines = named.iter().map(end_line).collect::<Vec<_>>().join("; ");
    let rest = if more > 0 { format!("; and {more} more, named in a later note") } else { String::new() };
    format!(
        "{} Messages of yours held for an agent on another computer have ended: {lines}{rest}. `Message` with action `receipt` and an id shows where one stands.",
        crate::muxbus::delivery_status::notes::NOTE_MARKER
    )
}

/// Tell each sender how its held messages ended, on its next turn, in one note: a pane keeps only a few, and drops the
/// oldest without a word. An ending counts as told only when the note that names it has gone to the sender; until then
/// each pass holds the note again if it was lost. One that is not running now is told at a later pass.
async fn tell_ends(state: &AppState) {
    let mstore = state.mstore.clone();
    let ends = tokio::task::spawn_blocking(move || mstore.jekt_peer_ends_untold(ENDS_PER_SENDER)).await.ok().and_then(Result::ok).unwrap_or_default();
    let mut by_sender: std::collections::BTreeMap<String, Vec<PeerEnd>> = Default::default();
    for end in ends {
        by_sender.entry(end.from.clone()).or_default().push(end);
    }
    let handler = crate::backend::reactive::get_global_handler();
    for (sender, mut ends) in by_sender {
        let more = ends.len().saturating_sub(ENDS_NAMED);
        ends.truncate(ENDS_NAMED);
        let note = ends_note(&ends, more);
        let mstore = state.mstore.clone();
        let _ = handler.hold_system_note_until_sent(&sender, ENDS_KEY, &note, move || {
            for end in ends {
                let _ = mstore.jekt_peer_end_told(&end.request_id, &end.state);
            }
        });
    }
}

/// `keys` starting at the `by`-th, so each pass looks first at a different agent.
fn rotated(mut keys: Vec<String>, by: usize) -> Vec<String> {
    if !keys.is_empty() {
        let n = keys.len();
        keys.rotate_left(by % n);
    }
    keys
}

/// One pass over the messages held for peers' agents: each agent now on the LAN gets its messages,
/// oldest first; one the relay has (another install runs it) goes there. Run beside the replay for
/// local agents, whose pass also drops what expired.
pub(crate) async fn replay_pass(state: &AppState) {
    // Told first: sending can use up the whole time a pass is given.
    note_arrivals(state).await;
    tell_ends(state).await;
    send_held(state).await;
}

/// The sending half of [`replay_pass`].
async fn send_held(state: &AppState) {
    let mstore = state.mstore.clone();
    let keys: Vec<String> = tokio::task::spawn_blocking(move || mstore.jekt_held_targets().unwrap_or_default())
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|t| t.starts_with(PEER_KEY_PREFIX))
        .collect();
    // The list is oldest message first, so the agents of a machine that stays down would hold the front
    // of it for good: start at a different one each pass, and count against the cap only an agent that
    // can be sent to (the lookups of the rest are cached).
    static ROTATION: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let keys = rotated(keys, ROTATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let mut sent_to = 0;
    for key in keys.into_iter().take(LOOKUPS_PER_PASS) {
        if sent_to >= AGENTS_PER_PASS {
            break;
        }
        let mstore = state.mstore.clone();
        let rows_key = key.clone();
        // For another person's agent all are read, so that rows only waiting to tell their sender hide none behind them.
        let limit = if key.starts_with(person_send::KEY_PREFIX) { 1000 } else { ROWS_PER_AGENT };
        let rows = tokio::task::spawn_blocking(move || mstore.jekt_held_for_target(&rows_key, limit))
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        let Some(first) = rows.first() else { continue };
        if key.starts_with(person_send::KEY_PREFIX) {
            replay_person(state, &key, &rows).await;
            continue;
        }
        let name = key.trim_start_matches(PEER_KEY_PREFIX);
        // Asked for as the sender wrote it, as the live path does.
        let lan = state.lan_discovery.find_agent(&first.target_agent, &state.local_http_client).await;
        if lan.is_none() && !relay_has_it(state, Some(&first.source_agent), name).await {
            continue;
        }
        sent_to += 1;
        for row in &rows {
            // Its files may still be only in an older version's store: it waits, and so does what is behind it.
            if !row.files_json.is_empty() && crate::backend::old_versions_service::attachments_pending() {
                break;
            }
            let sent = send_row(state, row, &lan).await;
            settle(state, row, sent).await;
            if sent == Sent::Later {
                break;
            }
        }
    }
}

/// The messages held for one agent of another person (`person_send`). What allowed each is checked again now: one that
/// may no longer go is given up, its sender is told why, and nothing of it is sent. A held message ends delivered,
/// refused for good, or out of time, and is never removed undelivered without a word to its sender.
async fn replay_person(state: &AppState, key: &str, rows: &[HeldJekt]) {
    let Some((person_id, agent)) = key.strip_prefix(person_send::KEY_PREFIX).and_then(|rest| rest.rsplit_once('|')) else { return };
    // The senders to be told come first: a notice does not wait behind a message that waits.
    let now_ms = agentmux_common::time::now_ms();
    let ended = |row: &HeldJekt| row.last_error.starts_with(TO_TELL) || spent(row, now_ms);
    for row in rows.iter().filter(|row| ended(row)) {
        end_held(state, row, now_ms).await;
    }
    let mut sent = 0;
    for row in rows.iter().filter(|row| !ended(row)) {
        let now_ms = agentmux_common::time::now_ms();
        if spent(row, now_ms) {
            end_held(state, row, now_ms).await;
            continue;
        }
        let pairing = match person_send::standing(state, person_id, agent, &row.audit_source_uid, &row.source_agent) {
            // It stays for a pass that can read what allowed it.
            None => break,
            Some(Ok(pairing)) => pairing,
            Some(Err(why)) => {
                give_up(state, row, &why).await;
                continue;
            }
        };
        if sent == ROWS_PER_AGENT {
            break;
        }
        let Some(entry) = person_send::entry_to_send(state, &pairing.install_id) else { break };
        sent += 1;
        let mut req = request_for(row);
        req.forward_hops = 1;
        let mut out = req.clone();
        out.target_agent = agent.to_string();
        out.message = late_message(row, now_ms);
        let computer = format!("{}'s computer", person_send::one_safe_line(&pairing.person_name));
        let (outcome, reach) = person_send::to_entry(state, &row.audit_source_uid, &req, &out, &entry, "lan-peer-held", Some(&computer)).await;
        match outcome {
            ForwardOutcome::Delivered(body) => settle(state, row, after_taking(&body)).await,
            ForwardOutcome::Refused(body) if body.get("held").and_then(|v| v.as_bool()) == Some(true) => settle(state, row, Sent::Gone).await,
            ForwardOutcome::Refused(body) if is_final(&body) => give_up(state, row, their_words(&body)).await,
            // Their computer can't take it now: it waits out its time, and what was said is kept for the end of it.
            ForwardOutcome::Refused(body) => {
                note_try(state, row, false, Some(their_words(&body))).await;
                break;
            }
            ForwardOutcome::Stale | ForwardOutcome::NoAnswer | ForwardOutcome::Inconclusive => {
                if reach == Reach::MayHaveIt {
                    note_try(state, row, true, None).await;
                }
                break;
            }
        }
    }
}

/// Ends the messages for other people's agents whose time ran out. Run before the sweep that drops expired rows, which
/// would tell their senders nothing.
pub(crate) async fn drop_spent_for_people(state: &AppState, now_ms: i64) {
    let mstore = state.mstore.clone();
    let rows = tokio::task::spawn_blocking(move || {
        mstore
            .jekt_held_targets()
            .unwrap_or_default()
            .into_iter()
            .filter(|key| key.starts_with(person_send::KEY_PREFIX))
            .flat_map(|key| mstore.jekt_held_for_target(&key, 1000).unwrap_or_default())
            .filter(|row| spent(row, now_ms))
            .collect::<Vec<HeldJekt>>()
    })
    .await
    .unwrap_or_default();
    for row in &rows {
        end_held(state, row, now_ms).await;
    }
}

/// What a row that is only waiting to tell its sender starts its last error with; the note follows.
const TO_TELL: &str = "to tell|";

/// Whether their computer's refusal is one no later try changes: not paired or not shared, or an agent that can never run.
fn is_final(body: &serde_json::Value) -> bool {
    body["reason"] == "not_paired" || body["refused_reason"] == "not_paired" || body["retry_when"] == "never"
}

fn their_words(body: &serde_json::Value) -> &str {
    body["error"].as_str().unwrap_or("their computer refused it")
}

/// What the words that last answered a try stand behind, so that no words are read as one of a row's two states.
const ANSWERED: &str = "answered|";

/// The words that last answered a try of a held row, none as an empty string.
fn words_of(last_error: &str) -> &str {
    let rest = last_error.strip_prefix(person_send::MAY_HAVE_ARRIVED).unwrap_or(last_error);
    rest.strip_prefix(ANSWERED).unwrap_or("")
}

/// What a held row remembers of its tries: the last words that answered one, and whether any may have reached them.
fn remembered(before: &str, may_have: bool, said: Option<&str>) -> String {
    let head = if may_have || before.starts_with(person_send::MAY_HAVE_ARRIVED) { person_send::MAY_HAVE_ARRIVED } else { "" };
    match said.unwrap_or_else(|| words_of(before)) {
        "" => head.to_string(),
        words => format!("{head}{ANSWERED}{words}"),
    }
}

async fn note_try(state: &AppState, row: &HeldJekt, may_have: bool, said: Option<&str>) {
    let (mstore, id) = (state.mstore.clone(), row.request_id.clone());
    let note = remembered(&row.last_error, may_have, said);
    let _ = tokio::task::spawn_blocking(move || mstore.jekt_held_note_error(&id, &note)).await;
}

/// What the sender of a held message that is given up for `why` is told.
fn last_word(row: &HeldJekt, why: &str) -> String {
    let fate = if row.last_error.starts_with(person_send::MAY_HAVE_ARRIVED) {
        "may have arrived, as an earlier try got no answer; it is not sent again"
    } else {
        "was not sent"
    };
    // `why` can hold a person's or an agent's name as another computer gave it.
    let said = format!("Your message to {} (id {}) {fate}: {why}.", row.target_agent, row.request_id);
    format!("[AgentMux] {}", person_send::one_safe_line(&said))
}

/// Why a held message's time ran out, with what last answered a try of it.
fn why_it_ran_out(row: &HeldJekt, now_ms: i64) -> String {
    let time = if row.sender_expires_at_ms.is_some_and(|deadline| deadline <= now_ms) { "the deadline you gave it passed" } else { "24 hours passed" };
    let said = words_of(&row.last_error);
    if said.is_empty() {
        format!("{time} and their computer did not take it")
    } else {
        format!("{time}; the last answer was: {said}")
    }
}

/// The end of a held message whose time is up, or that was given up before its sender could be told.
async fn end_held(state: &AppState, row: &HeldJekt, now_ms: i64) {
    let (note, last) = match row.last_error.strip_prefix(TO_TELL) {
        Some(note) => (note.to_string(), spent(row, now_ms)),
        None => (last_word(row, &why_it_ran_out(row, now_ms)), false),
    };
    tell_and_remove(state, row, &note, last).await;
}

async fn give_up(state: &AppState, row: &HeldJekt, why: &str) {
    tell_and_remove(state, row, &last_word(row, why), false).await;
}

/// The notices handed to a sender's process that it has not taken yet (it is starting, or it takes one message at a time
/// and is in a turn). The process holds them in memory, so this is memory too: after a restart such a notice is sent again.
fn handed_over() -> std::sync::MutexGuard<'static, std::collections::HashSet<String>> {
    static HANDED: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> = std::sync::LazyLock::new(Default::default);
    HANDED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Tells the sender `note` and then removes the row. Until the sender has been told the row stays, for one day, and is not
/// sent; `last` says that day is over.
async fn tell_and_remove(state: &AppState, row: &HeldJekt, note: &str, last: bool) {
    // Claimed before it is told, so that two passes do not both tell it.
    let mine = handed_over().insert(row.request_id.clone());
    if mine {
        match state.reactive_handler.tell_system_note(&row.source_agent, note) {
            Ok(true) => return settle(state, row, Sent::Gone).await,
            Ok(false) => {}
            Err(_) => {
                handed_over().remove(&row.request_id);
            }
        }
    }
    if last {
        tracing::info!(agent = %row.source_agent, "a held message to another person was dropped, and its sender is not known to have been told");
        return settle(state, row, Sent::Gone).await;
    }
    // Kept once, for a day: a row already waiting for its sender is not pushed on again.
    if !row.last_error.starts_with(TO_TELL) {
        let (mstore, id) = (state.mstore.clone(), row.request_id.clone());
        let until = agentmux_common::time::now_ms() + agentmux_common::jekt_windows::HELD_TTL_MS;
        let kept = format!("{TO_TELL}{note}");
        let _ = tokio::task::spawn_blocking(move || mstore.jekt_held_keep_to_tell(&id, until, &kept)).await;
    }
}

#[cfg(test)]
mod copies_tests;
#[cfg(test)]
mod tests;
