// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use axum::{
    extract::{Extension, Query, State},
    http::StatusCode,
    response::{IntoResponse, Json, Response},
};
use serde_json::json;

use crate::backend::blockcontroller;
use crate::backend::reactive::{registry as agent_registry, AgentRegistration, InjectionRequest};
use crate::backend::{base, subagent_watcher};

use super::AppState;

/// Max cross-instance forwards one inject may take (Tiers 2a/2b/3 each add one). A real delivery is
/// one hop; the cap only stops two channels that hold stale-but-alive registry entries for the same
/// agent from forwarding it back and forth forever (#2350).
const MAX_FORWARD_HOPS: u8 = 3;

/// How long another machine gets to answer a Jekt v2 message: its order wait, then the usual limit. A message behind a number that
/// never comes (one its sender cancelled) is answered only when that wait ends, and a shorter limit reports it failed just as it
/// is delivered.
const LAN_ENVELOPE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(crate::backend::jekt_v2::DEFAULT_WAIT_SECS as u64 + 10);

pub(super) use super::jekt_echo::{echo_jekt_to_sender, EchoTrust};
use super::jekt_echo::{echo_jekt_to_sender_with_files, echo_trust_from_peer_body};
use super::forward::{ForwardOutcome, ForwardPeer};
use super::lan_retry::{self, Reach};

/// The answer when `forwarded_req` may not be sent to `peer` at all.
async fn refused_before_sending(state: &AppState, req: &InjectionRequest, forwarded_req: &InjectionRequest, peer: &ForwardPeer<'_>) -> Option<serde_json::Value> {
    // The unproven label is server state (`#[serde(skip)]`), so a peer would tier the message from its
    // text. It is never forwarded: the refusal is the answer, not another tier.
    if forwarded_req.unproven {
        return Some(super::jekt_files::refused(req, "an unproven message cannot be forwarded to another AgentMux"));
    }
    if let Some(why) = lan_v2::refused_forward(forwarded_req) {
        return Some(lan_v2::refusal(req, &why));
    }
    // This machine's own records decide whether it may send there at all (section 5.3 of the LAN gate), then a jekt with files carries them, after it (§4).
    super::lan_gate::forward_refusal(state, forwarded_req, peer.kind, peer.url, forwarded_req.files.is_some()).await
}

/// POSTs `forwarded_req` to a peer srv and echoes it to the sender if it lands: the one
/// implementation every forwarding tier shares. As three copies, a tier that forgot the echo or
/// passed `delivery_tier` wrong failed silently and differently from its siblings
/// (`REPORT_NETWORK_ARCHITECTURE_DRYNESS_AND_ROBUST_LAN_2026_09_06` §4).
///
/// Delivered means `success: true` in the body, in every tier. The LAN tier used to accept a body
/// that omitted `success`, which echoed a delivery confirmation for a message that may never have
/// arrived. A real peer always sends it (`InjectionResponse::success` has no
/// `skip_serializing_if`).
pub(super) async fn forward_inject_to_peer(
    state: &AppState,
    req: &InjectionRequest,
    forwarded_req: &InjectionRequest,
    peer: ForwardPeer<'_>,
) -> ForwardOutcome {
    forward_inject_reporting(state, req, forwarded_req, peer, &mut Reach::Known, None).await
}

/// [`forward_inject_to_peer`], also saying in `reach` what the attempt says about the peer (`lan_retry`).
pub(super) async fn forward_inject_reporting(
    state: &AppState,
    req: &InjectionRequest,
    forwarded_req: &InjectionRequest,
    peer: ForwardPeer<'_>,
    reach: &mut Reach,
    theirs: Option<&str>,
) -> ForwardOutcome {
    if let Some(refusal) = refused_before_sending(state, req, forwarded_req, &peer).await {
        return ForwardOutcome::Refused(refusal);
    }
    let route = if forwarded_req.files.is_some() { "inject-files" } else { "inject" };
    let forward_url = format!("{}/agentmux/reactive/{route}", peer.url);
    let channel = peer.channel.unwrap_or("-");
    tracing::debug!(
        target = %req.target_agent,
        url = %forward_url,
        kind = peer.kind,
        channel,
        "inject forward"
    );
    // A peer is another AgentMux on this computer or one on the LAN: reached directly.
    let (mut fwd, files_head) = match super::jekt_files::forward_body(state.local_http_client.post(&forward_url), forwarded_req).await {
        Ok(built) => built,
        Err(e) => return ForwardOutcome::Refused(super::jekt_files::refused(req, e)),
    };
    if !peer.auth_key.is_empty() {
        fwd = fwd.header(AUTH_KEY_HEADER, peer.auth_key);
    }
    // A Jekt v2 message that leaves for a LAN peer: the install it goes to is noted, so only that install's receipt settles it.
    if crate::backend::lan::envelope_send::is_lan_forward_kind(peer.kind) && forwarded_req.message.starts_with(crate::backend::jekt_v2::PREFIX) {
        fwd = fwd.timeout(LAN_ENVELOPE_TIMEOUT);
        if let Some(msg) = forwarded_req.request_id.as_deref() {
            crate::backend::jekt_receipts::note_lan_copy(msg, crate::backend::lan::envelope_send::peer_install_id(peer.url).as_deref());
        }
    }
    fwd = crate::backend::lan::envelope_send::attach_forward(fwd, crate::backend::lan::envelope_send::is_lan_forward_kind(peer.kind), peer.url, files_head.as_deref());

    match fwd.send().await {
        Ok(r) if r.status().is_success() => {
            let Ok(body) = r.json::<serde_json::Value>().await else {
                tracing::warn!(
                    target = %req.target_agent,
                    url = %forward_url,
                    kind = peer.kind,
                    channel,
                    "inject forward: 2xx with an unparseable body — not evicting"
                );
                *reach = Reach::MayHaveIt;
                return ForwardOutcome::Inconclusive;
            };
            let body = person_send::as_read(body, theirs, forwarded_req);
            // A `name@handle` message goes to one computer and no other, so whatever it answers is the sender's answer.
            if super::jekt_hold::peer_refused(&body) || (req.target_agent.contains('@') && body["success"] != true) {
                return ForwardOutcome::Refused(body);
            }
            if body.get("success").and_then(|v| v.as_bool()) != Some(true) {
                tracing::warn!(
                    target = %req.target_agent,
                    url = %forward_url,
                    kind = peer.kind,
                    channel,
                    "inject forward: peer did not deliver — candidate may be stale"
                );
                return ForwardOutcome::Stale;
            }
            if !forwarded_req.resent { echo_jekt_to_sender_with_files(
                state,
                req.source_agent.as_deref(),
                &req.target_agent,
                &req.message,
                body.get("request_id").and_then(|v| v.as_str()).unwrap_or(""),
                body.get("effective_tier").and_then(|v| v.as_str()),
                body.get("requires_stop").and_then(|v| v.as_bool()),
                echo_trust_from_peer_body(&body, peer.trust),
                req.priority.as_deref().unwrap_or("normal"),
                req.files_delivery.as_ref(),
            ); }
            ForwardOutcome::Delivered(body)
        }
        Ok(r) => {
            tracing::warn!(
                target = %req.target_agent,
                status = %r.status(),
                url = %forward_url,
                kind = peer.kind,
                channel,
                "inject forward: non-success HTTP status — not evicting"
            );
            *reach = lan_retry::reach_of_status(r.status());
            ForwardOutcome::Inconclusive
        }
        Err(e) => {
            tracing::warn!(target = %req.target_agent, error = %e, url = %forward_url, kind = peer.kind, channel, timed_out = e.is_timeout(), "inject forward: transport failure, candidate may be stale");
            *reach = lan_retry::reach_of_error(&e);
            if e.is_timeout() { ForwardOutcome::NoAnswer } else { ForwardOutcome::Stale }
        }
    }
}

use agentmux_common::{time::now_secs as now_unix_secs, AUTH_KEY_HEADER};
// The windows a signature's time is checked against (`agentmux_common::jekt_windows`).
use agentmux_common::jekt_windows::{within, CHANNEL_SIG_MAX_AGE_SECS, JEKT_SIG_MAX_AGE_SECS, LAN_SIG_MAX_AGE_SECS, REAGENT_SIG_MAX_AGE_SECS};

/// Host-tier jekt sender verification (SPEC_JEKT_TRUST_LAYER_COMPLETION_2026_08_13.md §2.2): sets
/// `req.sig_verified` by checking `req.jekt_sig` against the claimed `source_agent`'s stored
/// signing key, inside the freshness window.
///
/// **Every entry point that builds a host-tier `InjectionRequest` from client-supplied fields MUST
/// call this before `Handler::inject_message`** (#2565): `messagebus.rs::handle_inject` and
/// `websocket.rs`'s `bus:inject` once skipped it and rendered `TRUST=self-declared` for an
/// impersonated sender.
///
/// **Deliberately not gated on `delivery_tier == "host"`** (#2588). `delivery_tier` is
/// self-declared by any caller holding the full local `auth_key` (see `resolve_delivery_tier`), so
/// gating on it let a request claiming `"lan"` or `"wan"` dodge this check and impersonate a
/// locally known agent. Ungated, it acts only when `agent_jekt_key_load` finds a LOCAL key for the
/// claimed sender: never for a genuine remote LAN/WAN sender, always for an impersonation of an
/// agent this instance knows.
pub(super) fn verify_jekt_signature(state: &AppState, req: &mut InjectionRequest) {
    let Some(claimed) = req.source_agent.clone().filter(|s| !s.is_empty()) else {
        return;
    };
    if super::actor::jekt_sender_by_token(&state.mstore, req, &claimed) {
        req.sig_verified = Some(true); // identity M4d-4
        return;
    }
    if former_slug::refuse_former_sender(state, req) {
        return;
    }
    let Ok(Some(key)) = state.mstore.agent_jekt_key_load(&claimed) else {
        return;
    };
    crate::backend::agent_resolve::record_uid_fallback("m4d.host_hmac_by_name");
    let msgid = req.request_id.clone().unwrap_or_default();
    let ts = req.ts_secs.unwrap_or(0);
    // TRUST-12: A signature made on this computer proves nothing once it is more than 300 seconds old.
    let within_freshness_window = within(ts, now_unix_secs(), JEKT_SIG_MAX_AGE_SECS);
    let verified = within_freshness_window
        && req.jekt_sig.as_deref().map_or(false, |sig| {
            agentmux_common::jekt_sign::verify_jekt(
                &key, &msgid, &claimed, &req.target_agent, ts, &req.message, sig,
            )
        });
    if !verified { tracing::warn!(agent_id = %claimed, fresh = within_freshness_window, "host jekt signature missing or did not verify"); }
    req.sig_verified = Some(verified);
}

/// WAN-tier reagent-signature check for the HTTP `/agentmux/reactive/inject` path, mirroring
/// `cloud_subscriber::sync_agent_reactive` for the WS path. Before it, nothing on this path read
/// `reagent_sig`/`reagent_key_id`, so a signed notification arrived effectively unsigned and never
/// rendered `SIG=verified` (#41).
///
/// Only for `delivery_tier == "wan"`. A partial set of the four fields reads as "not signed"
/// (`reagent_verified` stays `None`), as in `cloud_subscriber.rs`: a legitimate sender sends all
/// four, and a stripped signature looks exactly like an absent one, so it buys an attacker nothing.
///
/// Takes `now` so a test can hold its fixed offline-signed fixture inside the window: the private
/// half of the pinned Ed25519 key isn't in this repo (same as
/// `cloud_subscriber::reagent_sig_is_fresh`).
pub(super) fn verify_reagent_signature(req: &mut InjectionRequest, now: i64) {
    if req.delivery_tier.as_deref() != Some("wan") {
        return;
    }
    let (Some(sig), Some(key_id), Some(msg_id), Some(ts_secs)) =
        (req.reagent_sig.as_deref(), req.reagent_key_id.as_deref(), req.reagent_msg_id.as_deref(), req.reagent_ts_secs)
    else {
        return;
    };
    let within_freshness_window = within(ts_secs, now, REAGENT_SIG_MAX_AGE_SECS);
    let verified = within_freshness_window
        && agentmux_common::jekt_sign::verify_trusted_reagent_jekt(
            key_id,
            msg_id,
            req.source_agent.as_deref().unwrap_or(""),
            &req.target_agent,
            ts_secs,
            &req.message,
            sig,
        );
    req.reagent_verified = Some(verified);
}

/// LAN-tier per-agent Ed25519 signature check (docs/specs/SPEC_JEKT_LAN_TIER_SIGNING_2026_08_15.md
/// §2.4). Async because the claimed sender's public key lives on whichever peer hosts that agent: a
/// LAN round trip (`LanDiscoveryController::find_agent_lan_pubkey`), unlike
/// `verify_jekt_signature`'s local lookup.
///
/// Only for `delivery_tier == "lan"`; `handle_reactive_inject` has already overridden the tier
/// server-side (spec §3), so this never runs off a request that wasn't `lan_key`-authenticated.
///
/// No `lan_sig`, or no peer has the sender's public key: `lan_verified` stays `None` ("nothing to
/// check against", as for `sig_verified`/`reagent_verified`). A `lan_sig` with a key found that
/// doesn't verify: `Some(false)`, which `handler.rs` forces to `TIER=sensitive`, an active attempt
/// to forge an agent's identity.
pub(super) async fn verify_lan_signature(state: &AppState, req: &mut InjectionRequest) {
    if req.delivery_tier.as_deref() != Some("lan") {
        return;
    }
    let Some(sig) = req.lan_sig.as_deref() else {
        return;
    };
    let Some(claimed) = req.source_agent.clone().filter(|s| !s.is_empty()) else {
        return;
    };
    let observed_key = match lan_signer::resolve_for(state, &claimed, &req.lan_origin).await {
        lan_signer::SignerKey::Pinned(key) => key,
        lan_signer::SignerKey::Unknown | lan_signer::SignerKey::Unproven => return,
        lan_signer::SignerKey::Refused => {
            req.lan_verified = Some(false);
            return;
        }
    };

    let msgid = req.request_id.clone().unwrap_or_default();
    let ts = req.ts_secs.unwrap_or(0);
    // TRUST-14: A local network signature proves nothing once it is more than 600 seconds old.
    let within_freshness_window = within(ts, now_unix_secs(), LAN_SIG_MAX_AGE_SECS);
    let verified = within_freshness_window
        && agentmux_common::jekt_sign::verify_lan_jekt(
            &observed_key,
            &msgid,
            &claimed,
            &req.target_agent,
            ts,
            &req.message,
            sig,
        );
    if !verified { tracing::warn!(agent_id = %claimed, fresh = within_freshness_window, "LAN jekt signature did not verify"); }
    req.lan_verified = Some(verified);
    if verified {
        req.lan_signer_key = Some(observed_key.clone()); // the key a Jekt v2 envelope in the message is checked with
    }
    lan_v2::claim_uid(state, req, &claimed, &observed_key).await;
}

mod channel_v2; mod detached;
mod flow_notes;
mod forward_tiers;
pub(super) mod peer_hold;
pub(crate) mod lan_signer;
mod registration_flags;
mod stopped_key;
pub(crate) mod former_slug;
mod lan_v2; pub(super) mod moved_sender; mod person_send;
mod lan_v2_open; mod lan_v2_copy; mod lan_order; pub(crate) mod lan_outbox;
use lan_v2_open::{made_here, open_envelope, take_receipt};
pub(crate) mod lan_continuity; pub(crate) mod lan_handover;
pub(crate) mod lan_refusals;
pub(crate) mod lan_cause;
pub(crate) mod replay;
mod record_watch;
mod register;
pub(super) use register::handle_reactive_register;
#[cfg(test)]
use register::RegisterRequest;

/// Cross-channel (same machine, other AgentMux instance) per-agent Ed25519 signature check
/// (docs/specs/SPEC_JEKT_CROSS_CHANNEL_TRUST_2026_09_02.md §D2, Phase B). Like
/// `verify_lan_signature`, but the sender's public key comes from the host-global shared registry
/// (`AgentEntry::jekt_public_key`, published at registration, §D1): a local file read, so it is
/// synchronous and has no LAN rate-limiter `Skipped` hazard.
///
/// Only for `delivery_tier == "channel"`, the label a same-host forward carries (§D4, set in
/// `handle_reactive_inject`'s Tier 2a/2b); `channel_verified` stays `None` otherwise.
///
/// Ordering (§D2 step 2): a sender this instance holds an HMAC key for is a same-instance agent
/// that `verify_jekt_signature` owns entirely, so this returns without touching `channel_verified`
/// and the two verifiers can never disagree.
///
/// Outcomes:
///
/// - `None`: no shared-registry entry for the sender, or every entry has an empty `jekt_public_key`
///   (written before Phase A: "cannot check", never "failed", §6).
///
/// - `Some(true)`: `channel_sig` is present, fresh and verifies against the published key of ANY of
///   the agent's entries (one name can be live in several channels, §D2 step 5).
///
/// - `Some(false)`: a published key was found but the signature was missing, stale or wrong. The
///   §D3 red flag; not escalated in Phase B (see `InjectionRequest::channel_verified`).
pub(super) fn verify_cross_channel_signature(state: &AppState, req: &mut InjectionRequest) {
    let Some(shared_dir) = crate::registry::resolve_shared_reactive_dir() else {
        return;
    };
    verify_cross_channel_signature_in(state, req, &shared_dir, now_unix_secs());
}

/// [`verify_cross_channel_signature`] with the shared registry dir and clock injected: the testable
/// core, which keeps tests off the process-global `AGENTMUX_SHARED_DIR`.
pub(super) fn verify_cross_channel_signature_in(
    state: &AppState,
    req: &mut InjectionRequest,
    shared_dir: &std::path::Path,
    now_secs: i64,
) {
    if req.delivery_tier.as_deref() != Some("channel") {
        return;
    }
    let Some(claimed) = req.source_agent.clone().filter(|s| !s.is_empty()) else {
        return;
    };
    // Identity M4d-6: a v2 signature proves the sender's UID. When it is the agent this instance
    // knows by the claimed name, the name's checks are settled, even a failed HMAC against a key
    // kept from when that agent ran here; a different agent of the same name is not the name's.
    if channel_v2::settle_by_uid(state, req, &claimed, shared_dir, now_secs) {
        return;
    }
    // §D2 step 2: a same-instance sender is the HMAC path's to judge.
    if matches!(state.mstore.agent_jekt_key_load(&claimed), Ok(Some(_))) {
        return;
    }
    // Only entries that published a key count: an empty one (pre-Phase-A) is "cannot check", and
    // must not turn a missing signature into `Some(false)` on a mixed-version machine (§6).
    let published_keys: Vec<Vec<u8>> = agent_registry::lookup_all_shared(shared_dir, &claimed)
        .into_iter()
        .filter(|e| !e.jekt_public_key.is_empty())
        .filter_map(|e| agentmux_common::jekt_sign::decode_key(&e.jekt_public_key))
        .collect();
    if published_keys.is_empty() {
        return;
    }

    let msgid = req.request_id.clone().unwrap_or_default();
    let ts = req.ts_secs.unwrap_or(0);
    let within_freshness_window = within(ts, now_secs, CHANNEL_SIG_MAX_AGE_SECS);
    let source_channel = req.source_channel.as_deref().unwrap_or("");
    let verified = within_freshness_window
        && req.channel_sig.as_deref().is_some_and(|sig| {
            published_keys.iter().any(|key| {
                agentmux_common::jekt_sign::verify_channel_jekt(
                    key,
                    &msgid,
                    &claimed,
                    source_channel,
                    &req.target_agent,
                    ts,
                    &req.message,
                    sig,
                )
            })
        });
    if !verified {
        tracing::warn!(
            agent_id = %claimed,
            source_channel = %source_channel,
            has_signature = req.channel_sig.is_some(),
            fresh = within_freshness_window,
            "cross-channel jekt: claimed sender has a published key but the signature did not verify"
        );
    }
    req.channel_verified = Some(verified);
}

/// Server-derived `delivery_tier` for the LAN-key case only
/// (docs/specs/SPEC_JEKT_LAN_TIER_SIGNING_2026_08_15.md §3): a `lan_key` caller is forced to
/// `"lan"` whatever the body says, so claiming `"host"` can't dodge LAN scrutiny. Any other
/// caller's claim (host/wan/lan/channel) is kept.
///
/// A full-`auth_key` caller is not downgraded from `"lan"`: a jekt that arrived by `lan_key` and
/// was relayed to a sibling instance on this machine authenticates that second hop with the
/// sibling's full `auth_key` (`lan_key` is peer-to-peer between machines only). Downgrading
/// discarded an already-detected LAN signature failure's forced-sensitive escalation
/// (`lan_verified`/`reagent_verified` are `#[serde(skip_deserializing)]`, so they re-derive on
/// every hop). Honouring the claim costs nothing: the full key already grants full control, and a
/// self-labelled tier only adds verification, never removes it.
///
/// `"channel"` (SPEC_JEKT_CROSS_CHANNEL_TRUST_2026_09_02.md §D4) follows the same rule: the
/// forwarding instance sets it on a same-host Tier 2a/2b hop, and it only adds
/// `verify_cross_channel_signature`.
pub(super) fn resolve_delivery_tier(auth_via: super::ReactiveAuthVia, claimed: Option<&str>) -> String {
    if auth_via == super::ReactiveAuthVia::LanKey {
        "lan".to_string()
    } else {
        claimed.unwrap_or("host").to_string()
    }
}

/// The `delivery_tier` a same-host Tier 2a/2b forward carries
/// (SPEC_JEKT_CROSS_CHANNEL_TRUST_2026_09_02.md §D4): `host` or unlabelled becomes `channel`; a
/// network tier is kept so the peer re-derives that tier's verification.
fn same_host_forward_tier(current: Option<&str>) -> &str {
    match current {
        None | Some("host") => "channel",
        Some(other) => other,
    }
}

/// Server-side resolution of `InjectionRequest::is_transcript_request` /
/// `transcript_request_escalate_forced` (fields documented in `backend/reactive/types.rs`;
/// SPEC_JEKT_TRANSCRIPT_REQUEST_TIER_RULES_2026_08_22.md). Here, not in
/// `Handler::inject_message_inner`, because it needs `Store`, which `Handler` lacks by design.
///
/// Takes `&Arc<Store>` so `muxbus::cloud_subscriber::sync_agent_reactive`, the WAN path that calls
/// `Handler::inject_message` directly, applies the same rules; without it a WAN
/// `transcript_request` would skip both.
///
/// Always recomputes from `req.message`, never from anything the client set on the two fields.
pub(crate) fn resolve_transcript_request_tier_fields(mstore: &std::sync::Arc<crate::backend::storage::store::Store>, req: &mut InjectionRequest) {
    let Some(transcript_req) = crate::backend::reactive::transcript_request::parse_transcript_request(&req.message) else {
        return;
    };
    let _ = transcript_req; // request_id/max_lines belong to the (not-yet-built) auto-responder, not tier resolution.
    req.is_transcript_request = true;

    // The RESPONDING agent's (target_agent's) own definition: by its slug,
    // the stable AGENTMUX_AGENT_ID-derived identifier, else by its display
    // name's route name (a fork targeted as `Loap-3`, #4744). A target naming
    // several agents fails closed, as `ask`.
    let defs = mstore.agent_defs_for_target(&req.target_agent).unwrap_or_default();
    let (slug, visibility) = match defs.as_slice() {
        [def] => (def.slug.clone(), def.conversation_visibility.clone()),
        [] => (req.target_agent.clone(), crate::backend::storage::agents::default_conversation_visibility()),
        _ => (req.target_agent.clone(), "ask".to_string()),
    };

    let tier = req.delivery_tier.as_deref().unwrap_or("host");
    req.transcript_request_escalate_forced = match visibility.as_str() {
        "ask" => true,
        "trusted_peers" => {
            let requester = req.source_agent.as_deref().unwrap_or("");
            let granted = mstore
                .conversation_trust_grant_check(&slug, requester, tier)
                .unwrap_or(false);
            !granted
        }
        // "private" and any unrecognized value fail closed on the ESCALATE-forcing question too: a
        // def from a state older than this feature never opted into relaxation. Rule 1's forced
        // TIER=sensitive still applies; only this extra rule reads "private" as "no need to force
        // more", since a "private" agent auto-denies (once the responder auto-resolve is built) and
        // discloses nothing either way.
        _ => false,
    };
}

#[cfg(test)]
#[path = "tests/reactive/transcript_request_tier_resolution_tests.rs"]
mod transcript_request_tier_resolution_tests;

pub(super) async fn handle_reactive_inject(
    State(state): State<AppState>,
    Extension(auth_via): Extension<super::ReactiveAuthVia>,
    caller: Option<Extension<super::caller::Caller>>,
    origin: Option<Extension<super::lan_gate::layer::OriginExt>>,
    account_key: Option<Extension<super::lan_gate::layer::AccountInstallKey>>,
    Json(mut req): Json<InjectionRequest>,
) -> Json<serde_json::Value> {
    req.lan_origin = origin.map(|Extension(o)| o.0).unwrap_or_default();
    req.lan_account_key = account_key.map(|Extension(k)| Box::new(k.0));
    if let Err(error) = super::lan_watch::acting(req.source_agent.as_deref(), super::actor::require_actor(&state, caller.as_deref(), super::actor::ActorSite::Inject, req.source_agent.as_deref())).await {
        return Json(serde_json::json!({ "success": false, "error": error }));
    }
    tracing::info!(
        target_agent = %req.target_agent,
        source_agent = ?req.source_agent,
        msg_len = req.message.len(),
        "reactive inject request received"
    );
    let caller_uid = super::caller::attributed_uid(caller.as_deref());
    let (target, answers) = (req.target_agent.clone(), req.in_reply_to.is_some());
    let mut answer = detached::deliver_to_completion(&state, auth_via, &caller_uid, req).await;
    super::factory_rules_notes::on_send(&state, &caller_uid, &target, answers, &mut answer);
    Json(answer)
}

/// Deliver an inject — verify, try this instance, then forward
/// cross-instance, cross-channel, LAN and cloud relay — exactly as
/// `POST /agentmux/reactive/inject` does. Shared with the cron scheduler's
/// in-process fire (identity M4c-3, spec §6.5.9), which passes its tier
/// explicitly (`auth_via`) in place of the route's `ReactiveAuthVia`
/// extension. `caller_uid` is the sender's attributed UID, audited on this
/// instance only (`InjectionRequest::audit_source_uid` never rides a hop);
/// `""` when Unattributed.
pub(crate) async fn deliver(
    state: &AppState,
    auth_via: super::ReactiveAuthVia,
    caller_uid: &str,
    mut req: InjectionRequest,
) -> serde_json::Value {
    // A connected assistant is not an agent here: its leader's answer goes to its inbox, nowhere else (assistant/mail.rs).
    if crate::backend::reactive::sanitize::is_assistant_address(&req.target_agent) {
        return super::assistant::reply_to_assistant(state, caller_uid, req).await;
    }
    let began_ms = agentmux_common::time::now_ms();
    let mut answer = deliver_settled(state, auth_via, caller_uid, &mut req).await;
    // Read after `settle_terms`: only a deadline it applied is one a held copy keeps.
    super::jekt_terms::say_deadline(&mut answer, super::jekt_terms::own_deadline_s(&req, began_ms));
    super::lan_gate::jekt::for_another_person(&req, &mut answer);
    answer
}

/// [`deliver`] for a message to an agent: settles `req`'s terms as it goes.
async fn deliver_settled(
    state: &AppState,
    auth_via: super::ReactiveAuthVia,
    caller_uid: &str,
    req: &mut InjectionRequest,
) -> serde_json::Value {
    let mut replay = match admit(state, auth_via, caller_uid, req).await {
        Ok(replay) => replay,
        Err(answer) => return flow_notes::noted(state, req, answer),
    };
    if req.route_install.is_some() { return forward_tiers::to_install(state, auth_via, caller_uid, &req).await; } // a receipt srv made goes to the install it is for, never to an agent here of the sender's name

    // 1. Try local ReactiveHandler first (fast path — same instance).
    let resp = super::lan_watch::during("local delivery", super::cron::inject_here_following_runs(state, &req)).await;
    if resp.success {
        replay.delivered();
        flow_notes::note_delivered(state, &req);
        echo_local_delivery(state, &req, &resp);
        // A queued message's receipt goes when it is written (`jekt_queued`).
        if !super::jekt_queued::is_waiting(&state.mstore, &resp.request_id) { super::jekt_receipt_out::delivered(state, &req); }
        return super::jekt_files::with_count(serde_json::to_value(&resp).unwrap_or_default(), &req);
    }

    // The target is here but not signed in, or its pane has no controller yet: held, not failed.
    if let Some(answer) = super::jekt_hold::hold_for_refusal_here(state, auth_via, &req, &resp, &mut replay).await {
        return flow_notes::noted(state, &req, answer);
    }

    // 2. On "agent not found", check cross-instance file registry and forward.
    let is_not_found = resp
        .error
        .as_deref()
        .map(|e| e.starts_with("agent not found"))
        .unwrap_or(false);

    if is_not_found && req.forward_hops >= MAX_FORWARD_HOPS {
        tracing::warn!(
            target = %req.target_agent,
            hops = req.forward_hops,
            "reactive inject: forward-hop limit reached, not forwarding further"
        );
        return serde_json::to_value(&resp).unwrap_or_default();
    }

    // A message from another person's computer is answered here, never passed on: a forwarded copy would arrive without the fact of
    // whose it is (`PERSON`, the cap on its tier), and weaker for it.
    if is_not_found && req.person_other() {
        return not_running_here(&resp.request_id, req.target_for_sender());
    }

    if let Some(answer) = Box::pin(person_send::route(state, auth_via, caller_uid, req, &resp)).await { return answer; }
    if is_not_found && req.chat.is_some() {
        // A Chat message stays on this computer (a forwarded copy would be unproven): an agent defined here gets it when it runs.
        if let Some(held) = hold_for_absent_target(state, auth_via, &req, &resp, HoldReason::NotRunning, &mut replay).await {
            return flow_notes::noted(state, &req, held);
        }
    } else if is_not_found {
        replay.passed_on();
        if let Some(body) = super::lan_watch::during("forwarding", forward_tiers::Tiers::new(state, auth_via, caller_uid, &req, &resp).run(&mut replay)).await {
            return body;
        }
    }

    // 6. Every tier declined — return the original local error.
    cloud_tier::declined(resp, crate::muxbus::unreachable_note().filter(|_| is_not_found))
}

/// The answer to a message from another person's computer for an agent that is not running here: it is not passed on to another
/// channel or machine, so the sender is told where it stands.
fn not_running_here(request_id: &str, target: &str) -> serde_json::Value {
    serde_json::json!({
        "success": false,
        "request_id": request_id,
        "error": format!("agent {target} is not running here: a message from another person's computer is not passed on to another instance or machine"),
        "refused_reason": "not_running_here",
    })
}

/// The answer to a copy of a message this machine delivered (or holds) already, which has no signature that holds: delivered is
/// what the sender is told, because it was, and a sender told that stops sending it.
pub(super) fn already_delivered(req: &InjectionRequest) -> serde_json::Value {
    serde_json::json!({
        "success": true,
        "duplicate": true,
        "request_id": req.request_id.clone().unwrap_or_default(),
        "timestamp": now_unix_secs(),
    })
}

/// What a jekt must pass before any delivery is tried: its signatures, the checks on its
/// files and its text, and the holds for an agent that cannot take it now. `Err` is the
/// answer to send back; `Ok` is the claim on its request id, released when `deliver` ends.
async fn admit(
    state: &AppState,
    auth_via: super::ReactiveAuthVia,
    caller_uid: &str,
    req: &mut InjectionRequest,
) -> Result<replay::Reservation, serde_json::Value> {
    req.delivery_tier = Some(resolve_delivery_tier(auth_via, req.delivery_tier.as_deref()));
    // Identity M4c-2d: the sender's UID, for the audit only (`#[serde(skip)]`).
    req.audit_source_uid = caller_uid.to_string();
    super::actor::source_from_token(&state.mstore, caller_uid, req);
    super::lan_gate::jekt::early(state, auth_via, req).await?; // an unpaired install is refused before anything is looked up
    // Identity M4d-6: count a signed source_uid other than the token's UID.
    if !caller_uid.is_empty() && req.source_uid.as_deref().is_some_and(|s| s != caller_uid) {
        crate::backend::agent_resolve::record_uid_fallback("m4.source_uid_mismatch");
    }

    verify_jekt_signature(state, req);
    verify_reagent_signature(req, now_unix_secs());
    super::lan_watch::during("sender signature check", verify_lan_signature(state, req)).await;
    super::lan_gate::jekt::late(state, auth_via, req).await?; // which install it came from, and whether this machine takes this of it
    moved_sender::settle(state, auth_via, req);
    verify_cross_channel_signature(state, req);
    lan_v2::log_receipt(req);
    take_receipt(req, made_here(auth_via, caller_uid, req) && (req.route_install.is_some() || defined_here(&state.mstore, &req.target_agent).is_none()))?; // a Jekt v2 receipt is taken and never delivered; one this machine made, for a sender on a peer, goes on to it
    open_envelope(req)?; // a Jekt v2 envelope in the text is checked and unwrapped before anything else reads the text
    // Both boxed, as the delivery future must not grow. A copy of a message already taken is answered, not delivered again; one whose
    // first copy is still on its way waits for how that ends.
    Box::pin(lan_v2_copy::answer_copy(req)).await?;
    super::lan_gate::jekt::address_shared(state, req); // another person's message goes to the agent its share covers
    let mut replay = super::lan_watch::during("the claim on the message", Box::pin(replay::reserve_in_turn(req))).await?;
    if replay.is_redelivery() { return Err(already_delivered(req)); } // a sender's own hold or outbox sent it again: answered as delivered, so it stops
    if let Some(answer) = super::quiet_remote::intercept(state, req, &mut replay).await { return Err(answer); } // a quiet note is answered, never delivered
    req.route_unsigned_target();
    resolve_transcript_request_tier_fields(&state.mstore, req);

    // Files (SPEC_JEKT_FILE_TRANSFER_2026_10_05.md §3.3, §6): refused unless the
    // msgid binds them, then prepared here, since the handler does no I/O.
    if let Err(error) = super::jekt_files::check(req) {
        return Err(super::jekt_files::refused(req, error));
    }
    // What the sending agent asked of the message (kind, reply, times) is settled, and refused when the Jekt v2 draft does not allow it.
    if let Some(refused) = super::jekt_terms::settle_terms(auth_via, req) { return Err(refused); }
    // Who sent it is noted for its delivery, and a message is not acted on when its sender has been shut out since.
    if let Some(refused) = Box::pin(super::jekt_standing::gate(state, auth_via, req)).await { return Err(refused); }
    // The person's words it quotes and the chain it acts on reach a receiver on this machine, as they reach one on another.
    // Both sign the receiver's name: an agent here is named by its id first.
    super::jekt_terms::address_by_id(&state.mstore, &state.reactive_handler, auth_via, req);
    if let Some(refused) = super::jekt_terms::attach_attested(&state.mstore, caller_uid, auth_via, req) { return Err(refused); }
    // An agent that needs the person (`turn_gate`) may reach its lead, the front door and whoever messaged it; the rest waits for the person.
    if let Some(held) = super::turn_gate_layer::hold_send(state, caller_uid, req) { return Err(held); }
    // A reply that says nothing starts a turn for nothing (SPEC_CHEAPER_FLEET_MESSAGING_2026_10_30.md §6).
    if let Some(refused) = super::jekt_ack::refuse_empty_reply(state, auth_via, req) {
        return Err(refused);
    }
    // Two agents messaging each other without end (`backend::exchange_limit`): the message past the limit is refused.
    if let Some(refused) = super::jekt_exchange::refuse_runaway_exchange(state, auth_via, req) {
        return Err(refused);
    }
    crate::backend::reactive::sent_audit::record(req);
    // An agent here out of quota or signed out would lose it in a failed turn, and a Claude
    // session gone cold should not be woken by a routine one: hold it, or refuse it where it
    // can't be held (SPEC_UNRESPONSIVE_AGENTS_2026_10_23.md §5, SPEC_JEKT_HOLD_FOR_COLD_SESSIONS_
    // 2026_10_25.md). Before `prepare`, which charges inline attachments to the session.
    if let Some(held) = super::lan_watch::during("hold check", hold_before_delivery(state, auth_via, req, &mut replay)).await {
        return Err(held);
    }

    if let Some(expired) = Box::pin(lan_order::take_turn(req, &mut replay)).await { return Err(*expired); } super::jekt_files::prepare(req).await;
    // Another person's message may have waited since the gate passed it.
    if let Err(refused) = super::lan_gate::jekt::still_stands(state, req) { super::jekt_files::settle(req, false); return Err(refused); }
    Ok(replay)
}

/// Echo a locally delivered jekt into the sender's own pane, as every
/// successful delivery path does.
pub(super) fn echo_local_delivery(
    state: &AppState,
    req: &InjectionRequest,
    resp: &crate::backend::reactive::types::InjectionResponse,
) {
    echo_jekt_to_sender_with_files(
        state,
        req.source_agent.as_deref(),
        &req.target_agent,
        &req.message,
        &resp.request_id,
        resp.effective_tier.as_deref(),
        resp.requires_stop,
        // Same `req` the `effective_tier`/`requires_stop` came from, so the marker's TRUST/SIG
        // matches its ESCALATE=.
        EchoTrust::of(req),
        req.priority.as_deref().unwrap_or("normal"),
        req.files_delivery.as_ref(),
    );
}

/// The UID and slug of the agent defined in this channel that `target`
/// names, as the hold resolves it (`hold_for_absent_target`). The slug is
/// the agent's `AGENTMUX_AGENT_ID`, which its relay lease is keyed by.
pub(super) fn defined_here(mstore: &crate::backend::storage::store::Store, target: &str) -> Option<(String, String)> {
    let target = target.trim();
    let uid = match mstore.instance_get(target) {
        Ok(Some(row)) => row.id,
        _ => agent_named(mstore, target)?,
    };
    let slug = match mstore.agent_def_get(&uid) {
        Ok(Some(def)) if !def.slug.is_empty() => def.slug,
        _ => target.to_string(),
    };
    Some((uid, slug))
}

/// The one agent `target` names: by id, display or instance name, else as delivery reads a name nothing is registered
/// under: its route form as an id, whatever its case ("Noa-2" for noa-2), else as the route form of a current display
/// name ("Tavi-2" for "Tavi #2"). `None` when no agent answers, or two do.
fn agent_named(mstore: &crate::backend::storage::store::Store, target: &str) -> Option<String> {
    let mut rows = mstore.agents_matching_name(target).ok()?;
    if rows.is_empty() {
        let route = crate::backend::reactive::sanitize::route_name(target)?.to_lowercase();
        rows = mstore.agents_matching_name(&route).ok()?;
        if rows.is_empty() {
            return mstore.display_route_owner(&route).ok().flatten().map(|owner| owner.uid);
        }
    }
    (rows.len() == 1).then(|| rows.remove(0).id)
}

/// Where a jekt goes when no tier found its target live
/// (`PLAN_JEKT_LOCAL_FIRST_ROUTING_2026_10_02` §5-§6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AbsentRoute {
    /// Hold it on this instance (24 h) and deliver when the agent opens here.
    HoldHere,
    /// Leave it to the cloud relay, then the hold as a fallback (the order
    /// before this plan).
    Relay,
}

/// Decide [`AbsentRoute`] for a target no tier found live. Holding here is
/// the default for an agent defined in this channel, so messaging works
/// without the relay; the relay overrides it only when it says another
/// install of the account holds the agent's lease. Anything the relay
/// cannot answer plainly keeps the old order (relay first), so an older
/// relay changes nothing.
pub(crate) async fn route_for_absent(
    state: &AppState,
    auth_via: super::ReactiveAuthVia,
    req: &InjectionRequest,
    resp: &crate::backend::reactive::types::InjectionResponse,
) -> AbsentRoute {
    use crate::muxbus::wan_lease;
    if !hold_applies(state, auth_via, req, resp) {
        return AbsentRoute::Relay;
    }
    let mstore = state.mstore.clone();
    let target = req.target_agent.clone();
    let Some((_uid, slug)) = tokio::task::spawn_blocking(move || defined_here(&mstore, &target)).await.ok().flatten() else {
        // Not an agent of this channel: it can only be on another install.
        return AbsentRoute::Relay;
    };
    // This instance itself recently heard the lease is held elsewhere.
    if wan_lease::held_elsewhere(&slug).is_some() {
        return AbsentRoute::Relay;
    }
    // No relay for this sender (no source agent, not signed in): hold.
    let Some(source) = req.source_agent.as_deref().filter(|s| !s.is_empty()) else {
        return AbsentRoute::HoldHere;
    };
    let Some(credential) = crate::muxbus::relay::relay_token(source, &state.id_store, &state.http_client).await else {
        return AbsentRoute::HoldHere;
    };
    let answer = wan_lease::holder(
        &crate::muxbus::relay::rest_base_url(),
        &slug,
        source,
        &credential.token,
        &state.http_client,
    )
    .await;
    let route = absent_route_for(&answer);
    tracing::debug!(target = %req.target_agent, lease = ?answer, ?route, "jekt: routing an absent local agent");
    route
}

/// The relay's lease answer as a route: hold here unless it says another
/// install runs the agent or cannot say; an unreachable relay holds here
/// (there is no relay to send through anyway).
pub(super) fn absent_route_for(answer: &crate::muxbus::wan_lease::Holder) -> AbsentRoute {
    use crate::muxbus::wan_lease::Holder;
    match answer {
        Holder::Free | Holder::Yours | Holder::Unreachable => AbsentRoute::HoldHere,
        Holder::Other(..) | Holder::Unknown | Holder::Unsupported => AbsentRoute::Relay,
    }
}

/// Why a jekt is held (`server::hold_reason`).
pub(crate) use super::hold_reason::HoldReason;
pub(in crate::server) use super::jekt_hold::hold_for_absent_target;
use super::jekt_hold::{hold_applies, hold_before_delivery};

mod cloud_month;
mod cloud_tier;
pub(in crate::server) use cloud_tier::{cloud_relay_verdict, CloudVerdict};
#[cfg(test)]
pub(in crate::server) use cloud_tier::OFFERED;

pub(super) async fn handle_reactive_agents(
    State(state): State<AppState>,
) -> Json<serde_json::Value> {
    let agents = state.reactive_handler.list_agents();
    Json(serde_json::to_value(&agents).unwrap_or(json!([])))
}

/// Agent NAMES only, for LAN peers: not [`handle_reactive_agents`], whose
/// full `AgentRegistration` records (`block_id`, `tab_id`, `registration_nonce`,
/// ...) are routing details that stay behind full auth.
///
/// Reachable with the broadcast `lan_key` (`lan_or_full_auth_middleware`), so
/// its output is public to anyone on the local network. **Do not extend it**
/// without the owner's decision. `instance_id` and `hostname` are allowed: discovery already publishes them.
///
/// Built by [`crate::backend::lan::discovery::agent_names_body`], which lists
/// the fields and the decision behind each.
pub(super) async fn handle_reactive_agent_names(
    State(state): State<AppState>,
) -> Json<serde_json::Value> {
    let settings = state.config_watcher.get_full_config();
    let agents = state.reactive_handler.list_agents();
    let account_of_block = crate::identity::stable_account::stable_id_of_block(&state.mstore, &state.id_store, &state.identity_store);
    Json(state.lan_discovery.agent_names_body(&state.mstore, &settings.settings, &agents, account_of_block))
}

#[derive(serde::Deserialize)]
pub(super) struct AgentQuery {
    id: Option<String>,
}

pub(super) async fn handle_reactive_agent(
    State(state): State<AppState>,
    Query(params): Query<AgentQuery>,
) -> Response {
    let id = match &params.id {
        Some(id) if !id.is_empty() => id.as_str(),
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "missing id param"})),
            )
                .into_response()
        }
    };
    if let Some(sender) = crate::backend::lan::swarm_broadcast::sender_lookup(&state.mstore, &state.hostname, id) { return Json(lan_continuity::with_sender_cert(&state, sender)).into_response(); }
    match state.reactive_handler.get_delivery_target(id) {
        Some(agent) => {
            // Merged in, not part of AgentRegistration's serialization: the LAN pubkey-lookup half
            // of docs/specs/SPEC_JEKT_LAN_TIER_SIGNING_2026_08_15.md §2.2. A public key isn't
            // secret, and this route is already gated by lan_or_full_auth_middleware. Omitted
            // entirely (not `null`) when no LAN key is minted yet, so existing callers see no
            // change in shape.
            let mut value = serde_json::to_value(&agent).unwrap_or_default();
            if let Some(obj) = value.as_object_mut() {
                obj.insert("jekt_features".into(), json!(crate::backend::jekt_v2::features()));
                obj.insert("jekt_versions".into(), json!(crate::backend::jekt_v2::VERSIONS));
            }
            if let Ok(Some(pubkey)) = state.mstore.agent_lan_public_key_load(id) {
                if let Some(obj) = value.as_object_mut() {
                    obj.insert("lan_public_key".to_string(), json!(pubkey));
                    lan_continuity::add_cert(&state, id, &pubkey, obj); // so a peer pinned to an older key can move its pin
                }
            }
            // Identity M4d-5: the registration's UID key, separately; the
            // name-keyed key above stays the query id's (spec §6.5.10).
            if let Some(Ok(Some(pubkey))) = agent.uid.as_deref().map(|uid| state.mstore.agent_uid_lan_public_key_load(uid)) {
                if let Some(obj) = value.as_object_mut() {
                    obj.insert("uid_public_key".to_string(), json!(pubkey));
                }
            }
            // A former slug: its agent's current name and key (`former_slug`).
            former_slug::renamed_lookup(&state, id, &mut value);
            Json(value).into_response()
        }
        None => {
            // An agent defined here that is not running: this instance holds its messages, so a sender on another
            // machine is told it is here (and the message is kept for it) rather than that it is nowhere.
            // It is also asked for its key (a stopped sender's copies are still resent and must verify): see `stopped_key`.
            let st = state.clone();
            let name = id.to_string();
            let stopped = tokio::task::spawn_blocking(move || defined_here(&st.mstore, &name).map(|(uid, slug)| stopped_key::answer(&st, &name, &uid, &slug))).await.ok().flatten();
            if let Some(value) = stopped {
                return Json(value).into_response();
            }
            (StatusCode::NOT_FOUND, Json(json!({"error": "agent not found"}))).into_response()
        }
    }
}

#[derive(serde::Deserialize)]
pub(super) struct AuditQuery {
    #[serde(default = "default_audit_limit")]
    limit: usize,
}
fn default_audit_limit() -> usize {
    100
}

pub(super) async fn handle_reactive_audit(
    State(state): State<AppState>,
    Query(params): Query<AuditQuery>,
) -> Json<serde_json::Value> {
    let log = state.reactive_handler.get_audit_log(params.limit);
    Json(serde_json::to_value(&log).unwrap_or(json!([])))
}

#[derive(serde::Deserialize)]
pub(super) struct EnsureSigningKeyRequest {
    agent_id: String,
}

/// Mints or reuses `agent_id`'s host-tier jekt signing key and returns it base64-encoded: the value
/// `agent_config::inject_jekt_signing_keys_into_mcp_json` writes into a real agent's `.mcp.json` at
/// spawn, exposed here so tests and external harnesses can exercise host-tier signing without
/// `agent.open`'s WebSocket path, which also spawns a live provider session.
///
/// **Disabled unless `AGENTMUX_ENABLE_TEST_ENDPOINTS=1` was set in the srv process's own
/// environment at start** (#2635). `X-AuthKey` is not enough: it is injected into every spawned
/// agent's env (`agent_handlers/input.rs`), so any agent holds it, and returning another agent's
/// raw key would be exfiltration enabling impersonation, breaking the invariant
/// `agent_jekt_keys.rs` documents (a key goes only to its own agent, by its identity token) and
/// `TRUST=host-verified`. Nothing in the request can prove the caller IS `agent_id` (that is the
/// problem host-tier signing solves, so leaning on it is circular); the env flag is set by whoever
/// launches the instance, which a running agent's tool calls can't do. Off by default, on only for
/// an isolated test instance of synthetic agents.
pub(super) async fn handle_reactive_ensure_signing_key(
    State(state): State<AppState>,
    Json(req): Json<EnsureSigningKeyRequest>,
) -> Response {
    if std::env::var("AGENTMUX_ENABLE_TEST_ENDPOINTS").as_deref() != Ok("1") {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "not found"})),
        )
            .into_response();
    }
    match state.mstore.agent_jekt_key_ensure(&req.agent_id) {
        Ok(key) => {
            use base64::Engine as _;
            let key_b64 = base64::engine::general_purpose::STANDARD.encode(&key);
            Json(json!({ "agent_id": req.agent_id, "jekt_key_b64": key_b64 })).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}

#[derive(serde::Deserialize)]
pub(super) struct UnregisterRequest {
    pub(super) agent_id: String,
    /// Identity M2 (spec §4.4.4 Q7): optional, but both frontend callers
    /// send it. With it, teardown is by block. Without it, a name held by
    /// several live blocks is refused with HTTP 409 and the candidates —
    /// never a `success: true` that tore down nothing (§10 constraint 3).
    #[serde(default)]
    pub(super) block_id: String,
    /// A person asked for this (the Swarm's "stop receiving"). Without it a parked block whose agent was not
    /// stopped keeps its registration: its pane closed because the agent was detached, not because it ended.
    #[serde(default)]
    pub(super) explicit: bool,
}

/// Tear down a pane's registration. Reached only from the window's own socket (`agent.pane.unregister`)
/// and, for an agent's own pane, from `pane_binding::handle_unregister`.
pub(super) async fn unregister_pane(state: &AppState, req: UnregisterRequest) -> Response {
    use crate::backend::reactive::handler::UnregisterOutcome;

    // An agent's pane view asks for this as it unmounts, though the agent may stay and must stay reachable (and hold its
    // name against an older pane of the same agent): detached, or its pane closed. The × unmounts the view before
    // `close_pane` parks the block, so a block the close will keep counts too.
    if !req.explicit && super::app_api::agent_block::stays_without_its_view(state, req.block_id.trim()) {
        tracing::info!(block_id = %req.block_id.trim(), agent_id = %req.agent_id, "reactive: unregister ignored: the agent stays without this view and is not stopped");
        return Json(json!({"success": true})).into_response();
    }

    let (block_id, names): (Option<String>, Vec<String>) = if !req.block_id.trim().is_empty() {
        let names = state.reactive_handler.unregister_block(req.block_id.trim());
        (Some(req.block_id.trim().to_string()), names)
    } else {
        match state.reactive_handler.unregister_agent(&req.agent_id) {
            UnregisterOutcome::Removed { block_id, names } => (Some(block_id), names),
            UnregisterOutcome::NotFound => (None, Vec::new()),
            UnregisterOutcome::Ambiguous(candidates) => {
                let candidates: Vec<serde_json::Value> = candidates
                    .iter()
                    .map(
                        |c| json!({ "uid": c.uid, "block_id": c.block_id, "agent_id": c.agent_id }),
                    )
                    .collect();
                return (
                    StatusCode::CONFLICT,
                    Json(json!({
                        "success": false,
                        "error": format!(
                            "ambiguous agent name: '{}' is held by {} live agents; pass block_id",
                            req.agent_id,
                            candidates.len()
                        ),
                        "candidates": candidates,
                    })),
                )
                    .into_response();
            }
        }
    };

    // Name-keyed side state is torn down for EVERY name the block held (display and stable). The
    // caller's name is used only when no block was found at all (the pre-M2 behaviour for an
    // unknown name): a torn-down block's own bindings are authoritative, since the caller's name
    // may be a stale display value another live block now holds, and removing that block's file
    // entry and cloud subscription would knock it off cross-instance routing.
    let mut all_names = names.clone();
    if block_id.is_none() {
        all_names.push(req.agent_id.clone());
    }
    let data_dir = base::get_mux_data_dir();
    for name in &all_names {
        // Also remove from cross-instance file registry.
        agent_registry::remove(&data_dir, name);
        // And from the host-global shared registry (Tier 2b).
        agent_registry::remove_shared_from_env(name);
        // Drop the subagent filesystem watcher (handle, channel, task): the symmetric teardown for
        // `watch_agent()` in the register handler. `block_id` lets a watcher shared with another
        // still-open block survive this one's teardown.
        state.subagent_watcher.unwatch_agent(name, block_id.as_deref());
        // Notify cloud subscriber so it stops subscribing for this agent
        if let Some(sub) = crate::muxbus::cloud_subscriber::get_global_subscriber() {
            sub.remove_agent(name);
        }
    }

    // Symmetric refresh: tell the Swarm view this pane is gone.
    if let Some(bid) = block_id {
        state.broker.publish_event::<crate::backend::mps_events::AgentReactiveUnregistered>(&crate::backend::mps_events::BlockRefEvent { block_id: bid.to_string() }, vec![format!("block:{}", bid)], 0);
    }

    Json(json!({"success": true})).into_response()
}

pub(super) async fn handle_reactive_poller_stats(
    State(state): State<AppState>,
) -> Json<serde_json::Value> {
    let stats = state.poller.stats();
    Json(serde_json::to_value(&stats).unwrap_or(json!({})))
}

#[derive(serde::Deserialize)]
pub(super) struct PollerConfigRequest {
    url: Option<String>,
    token: Option<String>,
}

pub(super) async fn handle_reactive_poller_config(
    State(state): State<AppState>,
    Json(req): Json<PollerConfigRequest>,
) -> Json<serde_json::Value> {
    state.poller.reconfigure(req.url, req.token);
    Json(json!({"success": true}))
}

pub(super) async fn handle_reactive_poller_status(
    State(state): State<AppState>,
) -> Json<serde_json::Value> {
    let status = state.poller.status();
    Json(serde_json::to_value(&status).unwrap_or(json!({})))
}

/// Server-side ceiling on `max_lines`, so a transcript pull can't read a huge session file
/// unbounded. This route is a "recent tail" primitive, not a full-history export.
const TRANSCRIPT_MAX_LINES_CAP: usize = 500;

#[derive(serde::Deserialize)]
pub(super) struct TranscriptQuery {
    agent: String,
    #[serde(default = "default_transcript_max_lines")]
    max_lines: usize,
    /// Set ONLY by [`handle_reactive_transcript_cross_channel`] on its single forwarded request,
    /// capping cross-channel resolution at one hop. Without it a stale-but-PID-alive
    /// shared-registry entry (pointing back at this instance, or at a second whose entry points
    /// back here) would forward forever, the failure `handle_reactive_inject`'s `MAX_FORWARD_HOPS`
    /// prevents for jekts (#2715). A bool is enough, unlike inject's counter: the owning instance
    /// found via `lookup_all_shared` has the agent on its own host tier, never a further hop, so
    /// "already forwarded once" and "hop limit reached" are the same condition.
    #[serde(default)]
    forwarded: bool,
}
fn default_transcript_max_lines() -> usize {
    100
}

/// `GET /agentmux/reactive/transcript?agent=<name>&max_lines=<n>`: the tail of a registered agent's
/// session output (the `Agents` tool's `transcript` action). A pull primitive; nothing is pushed.
///
/// As of SPEC_MUXSPECT_CROSS_TIER_CONVERSATION_VISIBILITY_2026_08_21.md Phase A, a miss on this
/// instance's host-tier registry falls back to the host-global cross-channel registry and forwards
/// a single-hop GET to the owning channel's instance, with the same auth (`entry.auth_key` as
/// `X-AuthKey`) and loopback-only pattern as `handle_reactive_inject`'s Tier 2b. The response's
/// `"tier"` says which tier answered.
pub(super) async fn handle_reactive_transcript(
    State(state): State<AppState>,
    Query(params): Query<TranscriptQuery>,
) -> Response {
    if params.agent.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "missing agent param"})),
        )
            .into_response();
    }

    let reg = match state.reactive_handler.lookup_delivery_target(&params.agent) {
        crate::backend::reactive::handler::LookupOutcome::One(reg) => reg,
        // Identity M2 (spec §4.4.3): a name several live blocks hold is a purely LOCAL collision:
        // refuse it with the candidates, never fall through to cross-channel forwarding as if it
        // were unknown.
        crate::backend::reactive::handler::LookupOutcome::Ambiguous(candidates) => {
            let candidates: Vec<serde_json::Value> = candidates
                .iter()
                .map(|c| json!({ "uid": c.uid, "block_id": c.block_id, "agent_id": c.agent_id }))
                .collect();
            return (
                StatusCode::CONFLICT,
                Json(json!({
                    "error": format!(
                        "ambiguous agent name: '{}' is held by {} live agents; address one by uid",
                        params.agent,
                        candidates.len()
                    ),
                    "candidates": candidates,
                })),
            )
                .into_response();
        }
        crate::backend::reactive::handler::LookupOutcome::NotFound => {
            if params.forwarded {
                // Already one hop in (see `TranscriptQuery::forwarded`): the owning instance's
                // host-tier lookup missed too, so the agent isn't registered anywhere reachable.
                // 404, no second forward.
                return (
                    StatusCode::NOT_FOUND,
                    Json(json!({"error": "agent not found"})),
                )
                    .into_response();
            }
            return handle_reactive_transcript_cross_channel(&state, &params).await;
        }
    };
    let block_id = reg.block_id.clone();

    // A bounded tail, off the async workers (transcript_tail.rs): the file can be hundreds of MB.
    let requested = params.max_lines.min(TRANSCRIPT_MAX_LINES_CAP).max(1);
    let (mstore, filestore, bid) = (state.mstore.clone(), state.filestore.clone(), block_id.clone());
    let read = tokio::task::spawn_blocking(move || super::transcript_tail::tail_lines_for_readers(&mstore, &filestore, &bid, requested)).await;
    let (lines, truncated) = match read {
        Ok(Ok(t)) => (t.lines, t.truncated),
        Ok(Err(e)) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": format!("read_session_output: {e}")}))).into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": format!("transcript read: {e}")}))).into_response(),
    };

    let turn_active = crate::backend::blockcontroller::get_block_controller_status(&block_id)
        .map(|s| s.turn_active)
        .unwrap_or(false);

    Json(json!({
        "agent": reg.agent_id,
        "block_id": block_id,
        "tier": "host",
        "turn_active": turn_active,
        "lines": lines,
        "truncated": truncated,
    }))
    .into_response()
}

/// Fallback for [`handle_reactive_transcript`] when the agent isn't in this instance's host-tier
/// registry: looks in the host-global cross-channel registry and, on a hit, forwards to the owning
/// channel's instance. A miss on every channel of this host 404s as the host-only lookup always
/// did; it does not reach LAN or WAN (Phase A scope).
async fn handle_reactive_transcript_cross_channel(
    state: &AppState,
    params: &TranscriptQuery,
) -> Response {
    let known = crate::backend::agent_resolve::resolve_agent_id(&state.mstore, &params.agent).is_ok();
    let not_found = || {
        (StatusCode::NOT_FOUND, Json(json!({ "error": former_slug::transcript_not_found_error(known, &params.agent) }))).into_response()
    };

    let Some(shared_dir) = crate::registry::resolve_shared_reactive_dir() else {
        return not_found();
    };
    // Skip any entry pointing back at THIS instance before picking one: a stale-but-PID-alive
    // self-registration (the registration race or incomplete cleanup, #2715) would forward the
    // request to ourselves and re-enter this function, including when it is merely the FRESHEST of
    // several candidates (the same defence as `handle_reactive_inject`'s Tier 2b).
    // `TranscriptQuery::forwarded` still caps it at one hop in a multi-instance cycle this filter
    // can't catch (A's entry points to B, B's back to A).
    // A former slug's agent is registered, and asked for, under its current one.
    let alias = former_slug::owner(state, &params.agent).map(|o| o.slug);
    let (agent, entries) = former_slug::shared_entries(&shared_dir, &params.agent, alias.as_deref());
    let Some(entry) = entries.into_iter().find(|e| !is_self_registration(&e.local_url, &state.local_web_url)) else {
        return not_found();
    };

    let query: Vec<(&str, String)> = vec![
        ("agent", agent),
        ("max_lines", params.max_lines.to_string()),
        ("forwarded", "true".to_string()),
    ];
    let resp = state
        .local_http_client
        .get(format!("{}/agentmux/reactive/transcript", entry.local_url))
        .header(AUTH_KEY_HEADER, &entry.auth_key)
        .query(&query)
        .send()
        .await;

    let Ok(resp) = resp else {
        return not_found();
    };
    if !resp.status().is_success() {
        return not_found();
    }
    let Ok(mut body) = resp.json::<serde_json::Value>().await else {
        return not_found();
    };
    if let Some(obj) = body.as_object_mut() {
        obj.insert("tier".to_string(), json!("cross-channel"));
        obj.insert("channel".to_string(), json!(entry.channel));
    }
    Json(body).into_response()
}

#[cfg(test)]
#[path = "tests/reactive/transcript_cross_channel_tests.rs"]
mod transcript_cross_channel_tests;

// ---- WS RPC: reactive.registrations (issue #2696, Stash UI indicator) ----

/// Whether a host-global shared-registry entry is THIS instance's own registration. Every agent
/// writes itself into that registry, so a "registered elsewhere" listing must exclude its own entry
/// or it fires on every healthy agent (#2698). Same comparison as Tier 2a/2b forwarding.
pub(super) fn is_self_registration(entry_local_url: &str, this_instances_local_url: &str) -> bool {
    entry_local_url == this_instances_local_url
}

/// One cross-instance/channel entry from the host-global shared registry
/// (`backend::reactive::registry::AgentEntry`), narrowed to what the frontend needs for a
/// "registered elsewhere too" badge: `local_url`/`auth_key` are internal forwarding plumbing and
/// stay out.
#[derive(serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub(super) struct RemoteRegistrationEntry {
    channel: String,
    // u32 is < 2^53 so ts-rs maps it to `number` already; only 64-bit
    // integers become `bigint`. See updated_at below.
    pid: u32,
    #[ts(type = "number")]
    updated_at: u64,
}

/// The most recent `identity-mismatch` audit entry for this agent_id, if any (#2695's
/// `Handler::inject_message_inner` check), narrowed to what the Stash badge needs.
#[derive(serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub(super) struct MismatchAuditSummary {
    #[ts(type = "number")]
    timestamp: u64,
    block_id: String,
    error_message: Option<String>,
}

#[derive(serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub(super) struct ReactiveRegistrationsResult {
    /// This instance's own registration for the agent, if any: the same data as
    /// `GET /agentmux/reactive/agent`, reused so the frontend makes one call instead of two.
    local: Option<AgentRegistration>,
    /// Every OTHER instance/channel on this host claiming this agent_id, freshest first. A
    /// non-empty list is the risk signal the Stash badge surfaces (#2694's root cause was two
    /// panes racing to hold one agent_id).
    remote: Vec<RemoteRegistrationEntry>,
    recent_mismatch: Option<MismatchAuditSummary>,
}

#[derive(serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub(super) struct ReactiveRegistrationsParams {
    pub agent_id: String,
}

/// Registers `reactive.registrations`, called by the Stash "Registration" tab
/// (`frontend/app/store/rpc-api/reactive.ts`) to answer "is this agent's jekt identity healthy
/// right now": where it's registered locally, whether any OTHER instance/channel on this host
/// also claims the same agent_id (the collision #2694 fixed one cause of), and whether a recent
/// delivery hit the #2695 identity-mismatch guard.
pub fn register_reactive_ws_handlers(engine: &std::sync::Arc<crate::backend::rpc::engine::WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    // Typed registration (SPEC_RPC_BINDINGS_CODEGEN_2026_09_07.md §3.1): the params/result
    // structs derive `ts_rs::TS`, so the frontend consumes generated bindings, not
    // hand-written interfaces.
    registration_flags::register(engine, state.clone());
    engine.register_typed(
        "reactive.registrations",
        move |params: ReactiveRegistrationsParams, _ctx| {
            let state = state.clone();
            async move {

                let local = state.reactive_handler.get_agent(&params.agent_id);

                let (remote, recent_mismatch) = registration_flags::problems_of(&state, &local, &params.agent_id);
                let result = ReactiveRegistrationsResult {
                    local,
                    remote,
                    recent_mismatch,
                };
                Ok(result)
            }
        },
    );
}

/// `verify_jekt_signature` unit tests (SPEC_JEKT_TRUST_LAYER_COMPLETION_2026_08_13.md §2.2,
/// #2565). They test the extracted function directly, not the full `handle_inject` / websocket
/// handlers: `server::tests::test_state()`'s `reactive_handler` is a global singleton shared by
/// every test in the binary (`backend_reactive::get_global_handler()`), so exercising it end to
/// end risks cross-test interference on shared agent registrations. `verify_jekt_signature`
/// touches only `state.mstore` (key lookup), so it is safe in isolation, and it is the logic
/// that was fixed; the two call sites (messagebus.rs, websocket.rs) are a one-line "call this
/// before inject_message" wiring.
#[cfg(test)]
#[path = "tests/reactive/verify_jekt_signature_tests.rs"]
mod verify_jekt_signature_tests;

/// `verify_reagent_signature` unit tests (#41): `InjectionRequest` declared `reagent_sig` /
/// `reagent_key_id` as deserializable fields, but nothing on the HTTP
/// `/agentmux/reactive/inject` path verified them, so a reagent-signed notification delivered
/// through `@agentmuxai/muxbus-client`'s `pollAndDeliverInjections` arrived unsigned in effect.
#[cfg(test)]
#[path = "tests/reactive/verify_reagent_signature_tests.rs"]
mod verify_reagent_signature_tests;

#[cfg(test)]
#[path = "tests/reactive/verify_lan_signature_tests.rs"]
mod verify_lan_signature_tests;

#[cfg(test)]
#[path = "tests/reactive/registration_flags_tests.rs"]
mod registration_flags_tests;

#[cfg(test)]
#[path = "tests/reactive/register_tests.rs"]
mod register_tests;

/// SPEC_JEKT_CROSS_CHANNEL_TRUST_2026_09_02.md §9, the unit half of the test plan (items 1–8
/// and the D5 replay cases 9–10, driven through the verifier). Entries are written straight to
/// a temp shared-registry dir with an explicit public key, bypassing the process-global pubkey
/// resolver (a `OnceLock` owned by another test), so each test is hermetic and
/// order-independent.
#[cfg(test)]
#[path = "tests/reactive/verify_cross_channel_signature_tests.rs"]
mod verify_cross_channel_signature_tests;

#[cfg(test)]
#[path = "tests/reactive/resolve_delivery_tier_tests.rs"]
mod resolve_delivery_tier_tests;

#[cfg(test)]
#[path = "tests/reactive/is_self_registration_tests.rs"]
mod is_self_registration_tests;

/// `forward_inject_to_peer` unit tests. They exercise the real HTTP path against a throwaway
/// loopback peer, not a mocked client, because the behaviour under test is the response
/// classification: which peer answers count as delivery, which as evidence the candidate is
/// stale, and which must never evict.
///
/// `source_agent` is `None` throughout so `echo_jekt_to_sender` returns at its first guard,
/// keeping these tests off the global singleton `reactive_handler` (see the
/// `verify_jekt_signature_tests` module comment).
#[cfg(test)]
#[path = "tests/reactive/forward_inject_tests.rs"]
mod forward_inject_tests;

/// The calls to a machine on the LAN, with a proxy on the shared client.
#[cfg(test)]
#[path = "tests/reactive/lan_direct_tests.rs"]
mod lan_direct_tests;

/// A send just after the other computer's AgentMux restarted.
#[cfg(test)]
#[path = "tests/reactive/lan_retry_tests.rs"]
mod lan_retry_tests;

/// `deliver`'s forwarding tiers, end to end, against stub peers.
#[cfg(test)]
#[path = "tests/reactive/deliver_tiers_tests.rs"]
mod deliver_tiers_tests;

/// Two copies of one message at the same time, and a first copy that fails.
#[cfg(test)]
#[path = "tests/reactive/one_delivery_tests.rs"]
mod one_delivery_tests;

/// PLAN_JEKT_LOCAL_FIRST_ROUTING_2026_10_02 §5-§6: the relay's lease
/// answer as a route. Holding here is the default; only "another install
/// runs it" or an answer the relay cannot give plainly sends it to the relay.
#[cfg(test)]
#[path = "tests/reactive/absent_route_tests.rs"]
mod absent_route_tests;

/// Tier-4 (cloud relay) gating tests: the decisions `cloud_relay_verdict` makes before it would
/// touch the network, the guards that keep it from firing when it must not. The wire contract
/// (headers, body shape, status handling) is tested against a stub relay in
/// `crate::muxbus::relay`'s own tests. A `test_state()` has no muxbus credential, so any path
/// that reaches token resolution is skipped and no request is made; the tests assert that
/// rather than mock the relay, because the point is which guard stopped it, and each test
/// isolates one.
#[cfg(test)]
#[path = "tests/reactive/cloud_relay_gate_tests.rs"]
mod cloud_relay_gate_tests;

/// Request-shape guard for `reactive.registrations` (typed-registration migration).
/// `register_typed` deserializes the payload BEFORE the handler runs, so the Req type must
/// accept exactly what the frontend stub sends. On `bookmarks.list` a unit Req compiled and
/// then rejected the stub's `{}` at runtime, because serde accepts `()` only from `null`
/// (#3293). Neither `tsc` nor `check-rpc-bindings.sh` catches that class (they verify
/// generated-type drift, not runtime payload shape), so every migrated command gets a test fed
/// the real payload.
#[cfg(test)]
#[path = "tests/reactive/reactive_registrations_req_tests.rs"]
mod reactive_registrations_req_tests;

/// An unproven message carries a server-side label that does not survive a hop, so it is never forwarded.
#[cfg(test)]
#[path = "tests/reactive/forward_unproven_tests.rs"]
mod forward_unproven_tests;
