// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Tier 4 of the jekt route: the cloud relay (`try_cloud_relay`), and what it did with an injection, with the reason for
//! a refusal for a limit kept (`cloud_relay_verdict`).

use super::*;

/// Tier 4. `Some(body)` when the cloud accepted the injection (sender echo emitted); `None` when it
/// doesn't apply or didn't take, leaving the caller to return its original error.
///
/// **Queued is not delivered:** `success: true` means "handed to the relay", the strongest claim
/// any WAN tier makes (and what `DELIVERY=wan` on the echoed marker says). The recipient's srv
/// picks it up on its next sync, or never if that instance is offline.
pub(in crate::server) async fn try_cloud_relay(state: &AppState, req: &InjectionRequest, caller_uid: &str) -> Option<serde_json::Value> {
    match cloud_relay_verdict(state, req, caller_uid).await {
        CloudVerdict::Accepted(body) => Some(body),
        CloudVerdict::Limited(_) | CloudVerdict::Refused(_) | CloudVerdict::KeyUsed | CloudVerdict::Skipped => None,
    }
}

/// The answer when no tier took a message: the local refusal, and after it `note`, what this server can't reach. The refusal keeps
/// its first words, which the callers read ("agent not found").
pub(super) fn declined(mut resp: crate::backend::reactive::types::InjectionResponse, note: Option<&str>) -> serde_json::Value {
    if let (Some(error), Some(note)) = (resp.error.as_mut(), note) {
        error.push_str(". ");
        error.push_str(note);
    }
    serde_json::to_value(&resp).unwrap_or_default()
}

/// What the cloud relay did with an injection (`cloud_relay_verdict`).
pub(in crate::server) enum CloudVerdict {
    /// The relay took it: the answer to give (sender echo emitted).
    Accepted(serde_json::Value),
    /// AgentMux Cloud refused it for a limit (a free allowance spent, free capacity paused, too fast): what to tell the sender, in plain words
    /// (`muxbus::cloud_limits`). Nothing was sent, and it does not help to try again before the time it names.
    Limited(String),
    /// The message could not be put into the form it is relayed in (sealed to its receiving agent): what to tell the sender, in a
    /// sentence. Nothing was sent, and the message is not held.
    Refused(String),
    /// The tier does not apply, or the relay did not take it for another reason.
    Skipped,
    /// The relay already holds a message under this one's id, and it says something else: nothing was stored.
    KeyUsed,
}

/// Who a relayed message is signed as: its caller, and for a receipt this machine made, which is no agent's send and so has no
/// caller, the one agent here known by the name it comes from. Words merely shaped like a receipt are signed as nobody.
fn signing_uid(store: &crate::backend::storage::store::Store, req: &InjectionRequest, caller_uid: &str) -> String {
    if !caller_uid.is_empty() || !crate::backend::jekt_receipts::made_here(&req.message) {
        return caller_uid.to_string();
    }
    let name = req.source_agent.as_deref().unwrap_or_default().trim().to_lowercase();
    match store.agent_ids_for_slug_folded(&name) {
        Ok(ids) if !name.is_empty() && ids.len() == 1 => ids.into_iter().next().unwrap_or_default(),
        _ => String::new(),
    }
}

/// The message a receipt this machine made answers, as the key that message was relayed under (`relay_idempotency_key`).
/// `None` for anything else, and for an id that is no key.
fn receipt_for(message: &str) -> Option<String> {
    if !crate::backend::jekt_receipts::made_here(message) {
        return None;
    }
    let msg = crate::backend::jekt_receipts::msg_of(message)?;
    crate::muxbus::relay::relay_idempotency_key(&msg).map(str::to_string)
}

/// The tier 4 attempt, with the reason for a refusal for a limit kept (`try_cloud_relay` drops it).
pub(in crate::server) async fn cloud_relay_verdict(state: &AppState, req: &InjectionRequest, caller_uid: &str) -> CloudVerdict {
    // Never re-relay what ARRIVED over the cloud: an agent unknown everywhere would bounce between
    // the relay and every subscriber forever. `forward_hops` can't catch it (the cloud resets the
    // count), so this tier needs its own guard.
    if req.delivery_tier.as_deref() == Some("wan") {
        return CloudVerdict::Skipped;
    }
    // Another person's message is never relayed on: the relay's copy would carry no `PERSON` and no cap on its tier.
    if req.person_other() {
        return CloudVerdict::Skipped;
    }

    // The cloud route derives the sender from `X-Agent-ID` and 400s without it,
    // so a caller with no source agent (cron, external bridge) has no tier 4.
    let Some(source) = req.source_agent.as_deref().filter(|s| !s.is_empty()) else {
        return CloudVerdict::Skipped;
    };

    let credential = crate::muxbus::relay::relay_token(source, &state.id_store, &state.http_client).await;
    let Some(credential) = credential else {
        tracing::debug!(
            target = %req.target_agent,
            "cloud relay skipped: not logged in to muxbus"
        );
        return CloudVerdict::Skipped;
    };

    let priority = req.priority.as_deref().unwrap_or("normal");
    let caller_uid = &signing_uid(&state.mstore, req, caller_uid);
    // The message id the WAN signature and a Jekt v2 envelope both name: the caller's, else one made here.
    // Only the id is kept across the awaits below: a copy of the whole request there would make this future, and the stack
    // of everything that awaits it, larger.
    let msg_id = req.request_id.clone().filter(|id| !id.is_empty()).unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    // SPEC_WAN_JEKT_SIGNED_BY_SRV_2026_10_14.md: srv signs at the origin for the agent the
    // request's token names (`wan_signer`). Any unmet condition relays unsigned; the reason rides
    // on the "queued" log line so the receiver can tell it from a sender that never signed.
    // `directory` is this relay plus the credential's account.
    let directory = Some(credential.account_sub.as_str())
        .filter(|sub| !sub.is_empty())
        .map(|sub| crate::muxbus::wan_publish::directory_id(&crate::muxbus::relay::rest_base_url(), sub));
    let now = agentmux_common::time::now_secs();
    let signer = crate::muxbus::relay::wan_envelope_signer(
        req,
        crate::server::actor::wan_signer(&state.mstore, caller_uid, req),
        state.mstore.wan_identity().as_deref(),
        directory.as_deref(),
    );
    // The message as it goes to the relay: a signed Jekt v2 envelope when the receiving install opens one, sealed to the
    // receiving agent when its lease offers a key (`jekt_body`).
    let base = crate::muxbus::relay::rest_base_url();
    let wire = match crate::server::jekt_body::for_relay(state, &base, &credential.token, source, req, signer.as_ref().map(|s| (s, now, msg_id.as_str()))).await {
        Ok(wire) => wire,
        Err(why) => {
            tracing::warn!(target = %req.target_agent, why, "cloud relay: the message could not be sealed; not sent");
            return CloudVerdict::Refused(why);
        }
    };
    let (carried, unsigned_reason) = match sign_for_relay(state, caller_uid, req, &msg_id, &wire, directory.as_deref(), now) {
        Ok(carried) => (Some(carried), ""),
        Err(reason) => (None, reason),
    };
    wire.note_leaving(&msg_id);
    // The origin message id rides as the idempotency key: a submit retried after an ambiguous
    // outcome (or the same message sent again) is answered with the row this submit stored,
    // instead of a second copy — and the key is what joins the two ids afterwards.
    let outcome = crate::muxbus::relay::relay_inject_keyed(
        &crate::muxbus::relay::rest_base_url(),
        &state.http_client,
        &credential.token,
        source,
        &req.target_agent,
        &wire.message,
        priority,
        carried.as_ref(), req.cloud_files.as_deref(), req.jekt_tier.as_ref(), req.expires_at_ms,
        crate::muxbus::relay::relay_idempotency_key(&msg_id),
        receipt_for(&req.message).as_deref(),
    )
    .await;

    match outcome {
        crate::muxbus::relay::RelayOutcome::Queued { injection_id, target_in_account, delivery_ttl_seconds } => {
            // A receipt is not an agent's send, and the cloud charges nothing for it.
            if receipt_for(&req.message).is_none() {
                super::cloud_month::relayed(source);
            }
            let signing = (carried.is_some(), unsigned_reason);
            CloudVerdict::Accepted(accepted(state, req, source, priority, injection_id, target_in_account, signing, &msg_id, delivery_ttl_seconds).await)
        }
        other => {
            if let crate::muxbus::relay::RelayOutcome::MessagesSpent { spent, .. } = &other {
                super::cloud_month::tell_person(state, spent);
            }
            not_queued(other, &req.target_agent, carried.is_some(), unsigned_reason)
        }
    }
}

/// The verdict for a relay answer that queued nothing, logged.
fn not_queued(outcome: crate::muxbus::relay::RelayOutcome, target: &str, signed: bool, unsigned_reason: &str) -> CloudVerdict {
    match outcome {
        crate::muxbus::relay::RelayOutcome::Limited(plain) | crate::muxbus::relay::RelayOutcome::MessagesSpent { plain, .. } => {
            tracing::warn!(target = %target, "cloud relay refused for a limit");
            CloudVerdict::Limited(plain)
        }
        crate::muxbus::relay::RelayOutcome::KeyUsed => {
            tracing::info!(target = %target, "cloud relay: it already holds a message under this id");
            CloudVerdict::KeyUsed
        }
        crate::muxbus::relay::RelayOutcome::Failed(e) => {
            tracing::warn!(target = %target, error = %e, signed, unsigned_reason, "cloud relay failed");
            CloudVerdict::Skipped
        }
        // Its caller takes this one itself.
        crate::muxbus::relay::RelayOutcome::Queued { .. } => CloudVerdict::Skipped,
    }
}

/// The WAN signature for a message about to be relayed: over the Jekt v2 envelope when `wire` carries one (what the receiver
/// checks it against), else over the message as written. `Err` names the first condition that failed.
fn sign_for_relay(
    state: &AppState,
    caller_uid: &str,
    req: &InjectionRequest,
    msg_id: &str,
    wire: &crate::server::jekt_body::Outgoing<'_>,
    directory: Option<&str>,
    now: i64,
) -> Result<crate::muxbus::relay::WanCarried, &'static str> {
    // The request as signed: with the message id the envelope names, and the envelope's text when there is one.
    let signed = InjectionRequest {
        request_id: Some(msg_id.to_string()),
        message: wire.signed_text.clone().unwrap_or_else(|| req.message.clone()),
        ..req.clone()
    };
    crate::muxbus::relay::wan_sign_at_origin(
        &signed,
        crate::server::actor::wan_signer(&state.mstore, caller_uid, &signed),
        state.mstore.wan_identity().as_deref(),
        directory,
        &crate::backend::reactive::registry::local_channel_id(),
        now,
        wire.priority_signed,
    )
}

/// The relay took the injection: the sender's echo, the watch on it, and the answer (`queued`). `signing`: whether it travels
/// signed, and the reason when it does not. **Queued is not delivered** (see `try_cloud_relay`).
async fn accepted(
    state: &AppState,
    req: &InjectionRequest,
    source: &str,
    priority: &str,
    injection_id: Option<String>,
    target_in_account: Option<bool>,
    signing: (bool, &str),
    msg_id: &str,
    delivery_ttl_seconds: Option<i64>,
) -> serde_json::Value {
    let request_id = injection_id.unwrap_or_default();
    tracing::info!(
        target = %req.target_agent,
        injection_id = %request_id,
        signed = signing.0,
        unsigned_reason = signing.1,
        // The relay answers with an `inj-w-` id when it kept a valid
        // carried tuple; any other id means the message travels
        // unsigned, including when it dropped a tuple as invalid.
        cloud_kept_signature = request_id.starts_with("inj-w-"),
        "cloud relay: queued for WAN delivery"
    );
    echo_jekt_to_sender_with_files(
        state,
        Some(source),
        &req.target_agent,
        &req.message,
        &request_id,
        None, // no receiver-side escalation to mirror: nobody has
        None, // seen the message yet, so neither field is known
        EchoTrust {
            delivery_tier: "wan",
            // Signing here is #2586's unbuilt WAN half: an outbound relay carries no proof
            // of sender identity, and claiming one would put a TRUST value on the marker
            // the receiver won't agree with.
            sig_verified: None,
            reagent_verified: None,
            lan_verified: None,
            channel_verified: None,
            person: None,
        },
        priority, req.files_delivery.as_ref(),
    );
    // Watched for the sender's sake: a message nobody picks up is reported, not forgotten
    // (muxbus::relay_watch), for the window the relay declared in its answer. The LAN peers go
    // in the answer: the target is on none of them.
    let ttl_ms = delivery_ttl_seconds.filter(|s| *s > 0).map(|s| (s as u64).saturating_mul(1000)).unwrap_or(0);
    // A receipt is not watched: it is taken without a word back, so its sender would be told to send again what it never wrote.
    if !req.message.starts_with(crate::backend::jekt_receipts::PREFIX) {
        crate::muxbus::relay_watch::watch(state.reactive_handler, source, &req.target_agent, &request_id, Some(msg_id), ttl_ms);
    }
    let peers = state.lan_discovery.get_instances().iter().map(crate::backend::lan::peer_words::describe_peer).collect();
    let body = crate::server::name_resolution::with_did_you_mean(state, &req.target_agent, crate::muxbus::relay_watch::queued_answer(request_id.clone(), target_in_account, peers, delivery_ttl_seconds, now_unix_secs().max(0) as u64)).await;
    flow_notes::queued(state, req, &request_id, body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::reactive::types::InjectionResponse;

    fn sent(message: &str, source: &str) -> InjectionRequest {
        InjectionRequest { target_agent: "parlo".into(), source_agent: Some(source.into()), message: message.into(), ..Default::default() }
    }

    /// A receipt made here for `msg`. Its envelope hash has to be 32 bytes in base64url, or none is made.
    fn receipt_line(msg: &str) -> String {
        crate::backend::jekt_receipts::make(&[7u8; 32], msg, &"A".repeat(43), crate::backend::jekt_receipts::State::Delivered, None, 1).unwrap()
    }

    #[tokio::test]
    async fn a_receipt_is_not_watched() {
        let state = crate::server::tests::test_state();
        let line = format!("{}x", crate::backend::jekt_receipts::PREFIX);
        let req = sent(&line, "receipt-watch-sender");
        accepted(&state, &req, "receipt-watch-sender", "normal", Some("inj-receipt-watch".into()), None, (false, ""), "msg-receipt-watch", None).await;
        assert!(crate::muxbus::relay_watch::receipt_of("receipt-watch-sender", "inj-receipt-watch").is_none());
        let req = sent("hello", "receipt-watch-sender");
        accepted(&state, &req, "receipt-watch-sender", "normal", Some("inj-word-watch".into()), None, (false, ""), "msg-word-watch", None).await;
        assert!(crate::muxbus::relay_watch::receipt_of("receipt-watch-sender", "inj-word-watch").is_some());
    }

    #[test]
    fn a_receipt_made_here_names_the_message_it_answers() {
        assert_eq!(receipt_for(&receipt_line("msg-answered-1")).as_deref(), Some("msg-answered-1"));
        // An id the relay takes as no key was never submitted under one.
        assert_eq!(receipt_for(&receipt_line("has space")), None);
        // Nor anything that is not a receipt of this machine's own.
        let shaped = format!("{}{{\"receipt\":{{\"msg\":\"msg-answered-1\"}},\"sig\":{{}}}}", crate::backend::jekt_receipts::PREFIX);
        assert_eq!(receipt_for(&shaped), None);
        assert_eq!(receipt_for("hello"), None);
    }

    #[test]
    fn a_receipt_made_here_is_signed_as_the_agent_it_comes_from() {
        let store = crate::backend::storage::store::Store::open_in_memory().unwrap();
        store
            .conn()
            .lock()
            .unwrap()
            .execute_batch("INSERT INTO db_agents (id, name, slug, provider, created_at) VALUES ('uid-camper', 'camper', 'camper', 'claude', 0);")
            .unwrap();
        let line = receipt_line("msg-signed-1");
        let receipt = sent(&line, "Camper");
        let uid = signing_uid(&store, &receipt, "");
        assert_eq!(uid, "uid-camper");
        assert_eq!(crate::server::actor::wan_signer(&store, &uid, &receipt), Some("Camper"));
        // Words shaped like a receipt, and any other message with no caller, are signed as nobody.
        let shaped = format!("{}made up", crate::backend::jekt_receipts::PREFIX);
        assert_eq!(signing_uid(&store, &sent(&shaped, "camper"), ""), "");
        assert_eq!(signing_uid(&store, &sent("hello", "camper"), ""), "");
        assert_eq!(signing_uid(&store, &receipt, "uid-other"), "uid-other", "a caller of its own is kept");
    }

    fn refused(error: Option<&str>) -> InjectionResponse {
        serde_json::from_value(serde_json::json!({ "success": false, "request_id": "r1", "error": error, "timestamp": 1 })).unwrap()
    }

    #[test]
    fn the_answer_says_what_cannot_be_reached_after_the_refusal_and_only_there() {
        let answer = declined(refused(Some("agent not found: camper")), Some("This is a cloud workspace."));
        assert_eq!(answer["error"], "agent not found: camper. This is a cloud workspace.");
        assert_eq!((answer["success"].as_bool(), answer["request_id"].as_str()), (Some(false), Some("r1")));
        assert_eq!(declined(refused(Some("agent not found: camper")), None)["error"], "agent not found: camper");
        assert!(declined(refused(None), Some("This is a cloud workspace."))["error"].is_null(), "nothing was refused");
    }
}
