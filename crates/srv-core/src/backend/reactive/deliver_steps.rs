// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The steps of [`Handler::deliver_audited`], one function each, in the order they ran: tidy the
//! request, resolve its target, confirm the recipient's identity, decide the jekt tier, then
//! deliver through the controller's structured channel or as keystrokes. Moved out of
//! `deliver_audited` without a change in behaviour.

use super::*;

/// What the tier rules decided for one message.
pub struct TierDecision {
    pub effective_tier: &'static str,
    pub requires_stop: bool,
}

/// Why a message is refused before its target is looked up: too many at once, or a contact request, which is for the person
/// and never for an agent, however it was carried (`backend::contact_requests`).
pub(super) fn refused_outright(limiter: &mut crate::backend::reactive::rate_limiter::RateLimiter, message: &str) -> Option<String> {
    if !limiter.check() {
        return Some("rate limit exceeded".to_string());
    }
    crate::backend::contact_requests::is_contact_request(message).then(|| jekt_core::Refusal::UnknownRecipient.code().to_string())
}

/// A refusal made before the tier is known: no tier fields on the response.
pub(super) fn early_refusal(request_id: String, block_id: Option<String>, error: String, now: u64) -> InjectionResponse {
    InjectionResponse {
        deferred: None,
        success: false,
        request_id,
        block_id,
        error: Some(error),
        timestamp: now,
        effective_tier: None,
        requires_stop: None,
        channel_verified: None,
    }
}

/// The facts of one delivery once its target and tier are settled.
pub(super) struct Delivery<'a> {
    pub req: &'a InjectionRequest,
    pub sanitized: &'a str,
    pub request_id: String,
    pub now: u64,
    pub block_id: String,
    pub effective_tier: &'static str,
    pub requires_stop: bool,
    pub delivery_tier: &'a str,
    pub outcome_on_success: Option<&'a str>,
    pub outcome_on_failure: Option<&'a str>,
}

impl Delivery<'_> {
    /// The response for this delivery: a success when `error` is `None`.
    fn response(&self, error: Option<String>, deferred: Option<bool>) -> InjectionResponse {
        InjectionResponse {
            deferred,
            success: error.is_none(),
            request_id: self.request_id.clone(),
            block_id: Some(self.block_id.clone()),
            error,
            timestamp: self.now,
            effective_tier: Some(self.effective_tier.to_string()),
            requires_stop: Some(self.requires_stop),
            channel_verified: self.req.channel_verified,
        }
    }
}

/// Only the trusted production key makes a verified reagent sender.
/// The verifiers already apply this; enforce it here too for any
/// caller that sets `reagent_verified` directly.
fn downgrade_untrusted_reagent(req: &mut InjectionRequest) {
    if req.reagent_verified == Some(true)
        && !req
            .reagent_key_id
            .as_deref()
            .is_some_and(agentmux_common::jekt_sign::is_reagent_trusted_signing_key)
    {
        req.reagent_verified = Some(false);
    }
}

/// The tier of a service this machine's registry admitted (Jekt v2 part 4, section 4): `coord` by default, `info` when its entry
/// says so, and `sensitive` only when the envelope declared it, never from a keyword in its words. Not asked when a check of the
/// sender failed (`decide_tier`). A service is no proven agent, so a sensitive one stops the receiving agent like any sender no one has proven.
fn service_tier(req: &InjectionRequest) -> Option<TierDecision> {
    use jekt_core::envelope::Tier;
    let admitted = req.v2.as_ref()?.service.as_deref()?;
    let effective_tier = match admitted.tier {
        Tier::Info => "info",
        Tier::Coord => "coord",
        Tier::Sensitive => "sensitive",
    };
    Some(TierDecision { effective_tier, requires_stop: effective_tier == "sensitive" })
}

/// Decides the tier a message gets and whether it stops the receiver: TRUST-20 to TRUST-31 in docs/rules/message-trust.md. A
/// declared `sensitive` and a keyword match make it sensitive too, also from a proven sender, except where the tier is capped (a
/// Chat message, TRUST-27 to TRUST-29); a service's words are scanned only when a check failed. `Message inbox` asks this function
/// for a held message (`reactive::held_request::held_marker`), so its `ESCALATE=` can't differ from a delivery's.
pub fn decide_tier(req: &InjectionRequest, sanitized: &str) -> TierDecision {
    // Checked first, so no keyword, transcript request or declared tier can raise it.
    if req.unproven {
        // TRUST-27: A message sent with `agentmux jekt` and no token is always `info`.
        return TierDecision { effective_tier: "info", requires_stop: false };
    }
    // A message from a Chat conversation (spec 4.3): never above `info` and never `ESCALATE`, whatever its words or its
    // declared tier say. A message in Chat is not an approval of anything, so it can't ask for one either.
    if req.chat.is_some() {
        return TierDecision { effective_tier: "info", requires_stop: false };
    }
    // A message of a drone's run in this AgentMux (proven by `prove_drone`): never above `coord` and never `ESCALATE`, whatever its
    // words say. The drone's graph is the person's own, so its words are not a stranger's; the tier cap keeps a quoted value in it
    // from raising the message.
    if req.drone_run.is_some() {
        // TRUST-28: A message from a drone's own run is never above `coord`, whatever its words say.
        return TierDecision { effective_tier: if matches!(req.jekt_tier, Some(crate::backend::reactive::types::JektTier::Info)) { "info" } else { "coord" }, requires_stop: false };
    }
    let declared_tier = req.jekt_tier.as_ref();
    let delivery_tier = req.delivery_tier.as_deref().unwrap_or("host");
    let is_network_tier = delivery_tier == "wan" || delivery_tier == "lan";
    // `Some(false)`: a signature was there and failed, or held only under a key other than the production one
    // (`deliver_audited`). With no signature it is `None`, which forces nothing. Only the WAN tier checks it.
    let is_network_tier_sig_invalid = is_network_tier && req.reagent_verified == Some(false);
    // A lan_sig that was PRESENT, whose claimed sender's public key WAS
    // found, but didn't cryptographically verify — a specific agent's
    // identity was actively forged, not merely unproven. Scoped to LAN
    // only, same reasoning as reagent's WAN scoping above — see
    // docs/specs/SPEC_JEKT_LAN_TIER_SIGNING_2026_08_15.md §2.4/§2.5.
    let is_lan_sig_invalid = delivery_tier == "lan" && req.lan_verified == Some(false);
    let is_unverified_sender = req.sig_verified == Some(false);
    // W3-S (SPEC_WAN_JEKT_VERIFICATION_2026_09_24.md §2.6): a same-account
    // agent's WAN signature that actively failed (envelope, certificate
    // chain, record match, signature or replay), or one from an instance
    // its owner has revoked — the key is known to be out of its owner's
    // control — is forced sensitive, like `SIG=invalid`.
    let is_wan_sig_invalid = delivery_tier == "wan" && req.wan_check().forces_sensitive();
    let check_failed = is_network_tier_sig_invalid || is_lan_sig_invalid || is_wan_sig_invalid || is_unverified_sender;
    // A service's own tier never stands over a failed check (TRUST-20 to TRUST-24).
    if let Some(decision) = service_tier(req).filter(|_| !check_failed) {
        return decision;
    }
    // A transcript request is sensitive also from a proven sender: the keyword scan can't see a request for content. srv reads
    // `is_transcript_request` from `message` itself, so a sender can't deny it
    // (SPEC_JEKT_TRANSCRIPT_REQUEST_TIER_RULES_2026_08_22.md rule 1).
    let is_sensitive = is_network_tier_sig_invalid // TRUST-24: A review notice whose signature is wrong or too old is sensitive.
        // TRUST-21: A message whose local network check failed is sensitive.
        || is_lan_sig_invalid
        || is_wan_sig_invalid
        // TRUST-20: A message whose host check failed is sensitive.
        || is_unverified_sender
        || matches!(declared_tier, Some(crate::backend::reactive::types::JektTier::Sensitive))
        || is_sensitive_message(sanitized)
        // A file's name is scanned like its message (file transfer spec §6.4).
        || req.files.iter().flatten().any(|f| is_sensitive_message(&f.name))
        || req.is_transcript_request;
    // TRUST-26: Lack of proof alone does not make a message sensitive.
    let effective_tier = if is_sensitive { "sensitive" } else {
        declared_tier.map_or("coord", |t| match t {
            crate::backend::reactive::types::JektTier::Info => "info",
            crate::backend::reactive::types::JektTier::Coord => "coord",
            crate::backend::reactive::types::JektTier::Sensitive => "sensitive",
        })
    };
    let is_cryptographically_verified = is_cryptographically_verified(req, delivery_tier);
    // Proof says who asks, not whether to disclose: a transcript request stops also for a proven sender when the receiving
    // agent's own `conversation_visibility` wants that (`resolve_transcript_request_tier_fields`; same spec, rule 2).
    let requires_stop = is_sensitive
        // TRUST-31: A sensitive message from a sender nothing has proven stops the receiving agent.
        && (!is_cryptographically_verified || req.transcript_request_escalate_forced);
    // Another person's agent never raises more than a coordination message (SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE section 7):
    // a request for the sensitive tier, a keyword or a transcript request arrives as `coord`, and never stops the agent.
    if req.person_other() {
        // TRUST-29: A message from an agent of a person you paired with is never above `coord`.
        return TierDecision { effective_tier: if effective_tier == "info" { "info" } else { "coord" }, requires_stop: false };
    }
    TierDecision { effective_tier, requires_stop }
}

/// Whether this message's sender is verified on some tier, with no failed verdict anywhere. The one reading of it: the stop rule
/// (`decide_tier`) and the files rule (`srv` `jekt_files::sender_verified`) both ask this.
pub fn is_cryptographically_verified(req: &InjectionRequest, delivery_tier: &str) -> bool {
    // The stop guards against a forged sender, so a proven one lifts it, whatever made the message sensitive
    // (SPEC_JEKT_SENSITIVE_TIER_VERIFIED_SENDER_NO_STOP_2026_08_17.md), except for a transcript request that the receiving
    // agent's own setting keeps for the person. A failed cross-channel check doesn't make a message sensitive, but it blocks
    // this. A WAN check that names no instance lifts nothing.
    let any_failed = req.failed_checks().any();
    // TRUST-33: A sensitive message that does not stop has a proven label or a verified review signature.
    // A host-tier signature proves the sender only where `jekt_trust` reads it: on the host and channel tiers. On a LAN or WAN
    // delivery the label ignores it (`network-claimed`), so the stop rule must too, or the marker says nothing was checked
    // while `ESCALATE=none` says the sender is proven.
    let host_signature_counts = matches!(delivery_tier, "host" | "channel");
    // TRUST-32: A failed check keeps a sensitive message stopped even when another check held.
    !any_failed
        && ((host_signature_counts && req.sig_verified == Some(true))
        || req.reagent_verified == Some(true)
        || req.lan_verified == Some(true)
        || req.channel_verified == Some(true)
        || (delivery_tier == "wan" && req.wan_check().proves_sender()))
}

impl Handler {
    /// See `display_identity_confirmer`'s field doc comment.
    pub fn set_display_identity_confirmer(&mut self, confirmer: AgentIdentityConfirmer) {
        self.display_identity_confirmer = Some(confirmer);
    }

    /// Tidy the request before anything reads it, and return its request ID (made here if the
    /// caller gave none).
    pub(super) fn prepare_request(&mut self, req: &mut InjectionRequest) -> String {
        downgrade_untrusted_reagent(req);
        req.prove_scheduler_fire(); // the scheduler's own in-process fire: proven (`types.rs`)
        req.prove_chat(); // the chat bridge's own in-process delivery: proven (`types.rs`)
        req.prove_drone(); // a drone run's own in-process message: proven, at most coord (`types.rs`)

        self.refuse_former_slug_sender(req); // never speaks, on any path (`former_slug.rs`)
        // Generate request ID if missing
        if req.request_id.is_none() || req.request_id.as_deref() == Some("") {
            req.request_id = Some(uuid::Uuid::new_v4().to_string());
        }
        req.request_id.clone().unwrap_or_default()
    }

    /// Resolve the target to its block, and the UID it resolved by, if any. A refusal is audited
    /// and returned as the response.
    pub(super) fn resolve_delivery_target(
        &mut self,
        req: &InjectionRequest,
        sanitized: &str,
        request_id: &str,
        now: u64,
        outcome_on_failure: Option<&str>,
    ) -> Result<(String, Option<String>), InjectionResponse> {
        // A UID first, then a name that one block has, or one live block of several. The error for a name held by several must
        // not begin with "agent not found": `handle_reactive_inject` forwards on that prefix, and a local collision must not be
        // forwarded. The UID is the target's own, or that of the agent whose former slug it is; `None` for a name.
        Ok(match self.resolve_target(&req.target_agent) {
            TargetResolution::Uid(b) => (b, Some(req.target_agent.clone())),
            TargetResolution::FormerSlug { block, uid } => (block, Some(uid)),
            TargetResolution::Name(b) => (b, None),
            TargetResolution::Ambiguous(candidates) => {
                let err = format!(
                    "ambiguous agent name: '{}' is held by {} live agents — address one by uid: {}",
                    req.target_agent,
                    candidates.len(),
                    describe_candidates(&candidates)
                );
                self.log_audit(
                    req.source_agent.as_deref(),
                    &req.target_agent,
                    "",
                    sanitized,
                    false,
                    Some(&err),
                    request_id,
                    outcome_on_failure,
                    None,
                );
                return Err(early_refusal(request_id.to_string(), None, err, now));
            }
            TargetResolution::NotFound => {
                let err = format!("agent not found: {}", req.target_agent);
                self.log_audit(
                    req.source_agent.as_deref(),
                    &req.target_agent,
                    "",
                    sanitized,
                    false,
                    Some(&err),
                    request_id,
                    outcome_on_failure,
                    None,
                );
                return Err(early_refusal(request_id.to_string(), None, err, now));
            }
        })
    }

    /// Identity M2: a target that resolved by UID is confirmed by UID only.
    pub(super) fn confirm_uid_identity(
        &mut self,
        req: &InjectionRequest,
        sanitized: &str,
        request_id: &str,
        now: u64,
        block_id: &str,
        resolved_uid: Option<&str>,
    ) -> Result<(), InjectionResponse> {
        // Identity M2: a target that resolved by UID is confirmed by UID
        // only (`uid_identity_confirmer`); `None` is unverifiable and
        // delivery proceeds — see that field's doc comment for the
        // registered-but-unspawned case this protects. The name checks
        // below apply only to targets that resolved by name.
        if let Some(expected_uid) = resolved_uid {
            let own_uid = self
                .uid_identity_confirmer
                .as_ref()
                .and_then(|c| c(block_id));
            if let Some(own_uid) = own_uid {
                if !own_uid.eq_ignore_ascii_case(expected_uid) {
                    let err = format!(
                        "identity mismatch: block {} resolved for uid '{}' but its own uid is '{}'",
                        block_id, expected_uid, own_uid
                    );
                    tracing::error!(
                        target = %req.target_agent,
                        block_id = %block_id,
                        own_uid = %own_uid,
                        "reactive inject: recipient uid mismatch — rejecting delivery"
                    );
                    return Err(self.refuse_identity_mismatch(req, sanitized, request_id, now, block_id, err));
                }
            }
        }
        Ok(())
    }

    /// The recipient-identity check for a target that resolved by name.
    pub(super) fn confirm_name_identity(
        &mut self,
        req: &InjectionRequest,
        sanitized: &str,
        request_id: &str,
        now: u64,
        block_id: &str,
        resolved_by_uid: bool,
    ) -> Result<(), InjectionResponse> {
        // The registry can be stale after a respawn or a resync, so the block's own identity is asked of its controller, a second
        // source (#2695). Only a mismatch refuses; no answer is not one. The stable id counts as well as the live name: a target
        // found through the alias registry is the stable id, and would always fail after a rename.
        if !resolved_by_uid
            && (self.agent_identity_confirmer.is_some()
                || self.stable_agent_identity_confirmer.is_some())
        {
            let live_agent_id = self
                .agent_identity_confirmer
                .as_ref()
                .and_then(|c| c(block_id));
            let stable_agent_id = self
                .stable_agent_identity_confirmer
                .as_ref()
                .and_then(|c| c(block_id));
            // The display name the pane's own agent record has now (by the UID the pane carries): a renamed
            // agent whose pane respawned and has had no turn since still answers its old slug above, and
            // refusing a message to its current name would keep it from ever running the turn that refreshes it.
            let display_agent_id = self.display_identity_confirmer.as_ref().and_then(|c| c(block_id));
            // Both `None` is "unverifiable" (see above) — only proceed to
            // the check below if at least one source reported an identity.
            if live_agent_id.is_some() || stable_agent_id.is_some() || display_agent_id.is_some() {
                let target_lower = req.target_agent.to_lowercase();
                let matches = |id: &Option<String>| {
                    id.as_deref().is_some_and(|id| id.to_lowercase() == target_lower)
                };
                if !matches(&live_agent_id) && !matches(&stable_agent_id) && !matches(&display_agent_id) {
                    let err = format!(
                        "identity mismatch: block {} resolved for target '{}' but its own identity is '{}'",
                        block_id,
                        req.target_agent,
                        live_agent_id
                            .as_deref()
                            .or(stable_agent_id.as_deref())
                            .unwrap_or("<unknown>")
                    );
                    tracing::error!(
                        target = %req.target_agent,
                        block_id = %block_id,
                        live_agent_id = ?live_agent_id,
                        stable_agent_id = ?stable_agent_id,
                        "reactive inject: recipient identity mismatch — rejecting delivery"
                    );
                    return Err(self.refuse_identity_mismatch(req, sanitized, request_id, now, block_id, err));
                }
            }
        }
        Ok(())
    }

    /// Controller-aware delivery. `Some(response)` ends the delivery; `None` falls through to
    /// keystroke injection.
    pub(super) fn deliver_structured(&mut self, d: &Delivery<'_>, final_msg: &str) -> Option<InjectionResponse> {
        // Controller-aware delivery (SPEC_AGENT_CONTROL_PROTOCOL §6 / Phase 3).
        // Persistent (stream-json) and ACP agents have no PTY — their inbox is a
        // structured channel (live stdin NDJSON / `session/prompt`). Delivering there
        // also lands the message mid-turn (steering) instead of waiting for idle.
        // PTY-based shell/term agents report back so we fall through to keystrokes.
        if let Some(ref deliver) = self.message_sender {
            let joins_turn = crate::backend::reactive::turn_audit::turn_in_flight(&d.block_id);
            let (copy, ticket) = crate::backend::reactive::queued_copy::QueuedCopy::new();
            let mut origin = crate::backend::reactive::sanitize::jekt_origin(d.req, d.effective_tier, d.delivery_tier, &d.request_id, d.now as i64);
            let from_here = d.req.source_agent.as_deref() == Some(crate::backend::reactive::types::DRONE_SENDER) && !matches!(d.delivery_tier, "lan" | "wan");
            if let Some(run) = d.req.drone_run.as_ref().filter(|run| from_here && !run.job_run_id.is_empty()) {
                copy.set_job_run(&run.job_run_id);
            }
            origin.copy = copy;
            match deliver(&d.block_id, final_msg, d.req.files_delivery.as_ref().map_or(&[][..], |f| &f.inline), &origin, d.req.expires_at_ms) {
                Ok(outcome @ (SenderDelivery::Delivered | SenderDelivery::Deferred)) => {
                    let deferred = outcome == SenderDelivery::Deferred;
                    if ticket.is_queued() {
                        if let (Some(keep), Some(uid)) = (&self.copy_keeper, self.block_to_uid.get(&d.block_id)) {
                            keep(d.req, &d.request_id, uid, ticket);
                        }
                    }
                    self.delivery_turn = Some(if joins_turn && !deferred { "joined" } else { "started" });
                    tracing::info!(
                        target_agent = %d.req.target_agent,
                        block_id = %d.block_id,
                        deferred,
                        "inject: structured delivery to non-PTY controller"
                    );
                    self.audit_delivery(d, None);
                    return Some(d.response(None, Some(deferred)));
                }
                Ok(SenderDelivery::Pty) => {
                    // PTY-based controller — fall through to keystroke injection.
                }
                Err(e) => {
                    // Structured controller but delivery failed (e.g. persistent
                    // process not running). Do NOT fall back to PTY keystrokes — the
                    // persistent controller rejects raw input. Surface the error.
                    tracing::warn!(
                        target_agent = %d.req.target_agent,
                        block_id = %d.block_id,
                        error = %e,
                        "inject: structured delivery failed"
                    );
                    self.audit_delivery(d, Some(&e));
                    return Some(d.response(Some(e), None));
                }
            }
        }
        None
    }

    /// Deliver as keystrokes through the input sender, then audit the outcome.
    pub(super) fn deliver_to_pty(&mut self, d: &Delivery<'_>, final_msg: &str) -> InjectionResponse {
        // Send message via input sender
        let sender = match &self.input_sender {
            Some(s) => s.clone(),
            None => {
                let err = "input sender not configured".to_string();
                self.audit_delivery(d, Some(&err));
                return d.response(Some(err), None);
            }
        };

        // Jekt inject sequence (see docs/specs/jekt-inject-timing.md):
        // 1. \r to clear any partial input on the line
        // 2. message\r as single payload (proven to display text — v0.31.122/125)
        // 3. Three delayed \r at 200ms intervals as separate PTY writes to submit
        let _ = sender(&d.block_id, b"\r");
        let payload = format!("{}\r", final_msg);
        tracing::info!(
            target_agent = %d.req.target_agent,
            block_id = %d.block_id,
            msg_len = payload.len(),
            "inject: sending payload to PTY"
        );
        if let Err(e) = sender(&d.block_id, payload.as_bytes()) {
            tracing::error!(
                target_agent = %d.req.target_agent,
                block_id = %d.block_id,
                error = %e,
                "inject: sender failed"
            );
            self.audit_delivery(d, Some(&e));
            return d.response(Some(e), None);
        }

        // Spawn 3 delayed \r sends as separate PTY events to ensure submission.
        let sender_enter = sender.clone();
        let block_id_enter = d.block_id.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            let _ = sender_enter(&block_id_enter, b"\r");
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            let _ = sender_enter(&block_id_enter, b"\r");
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            let _ = sender_enter(&block_id_enter, b"\r");
        });

        // Success
        self.audit_delivery(d, None);
        d.response(None, None)
    }

    /// Audit and answer a recipient-identity mismatch.
    fn refuse_identity_mismatch(
        &mut self,
        req: &InjectionRequest,
        sanitized: &str,
        request_id: &str,
        now: u64,
        block_id: &str,
        err: String,
    ) -> InjectionResponse {
        self.log_audit(
            req.source_agent.as_deref(),
            &req.target_agent,
            block_id,
            sanitized,
            false,
            Some(&err),
            request_id,
            Some("identity-mismatch"),
            None,
        );
        early_refusal(request_id.to_string(), Some(block_id.to_string()), err, now)
    }

    /// Write the audit entry for a delivery that reached its target.
    fn audit_delivery(&mut self, d: &Delivery<'_>, error: Option<&str>) {
        let (success, outcome) = if error.is_none() { (true, d.outcome_on_success) } else { (false, d.outcome_on_failure) };
        self.log_audit(
            d.req.source_agent.as_deref(),
            &d.req.target_agent,
            &d.block_id,
            d.sanitized,
            success,
            error,
            &d.request_id,
            outcome,
            None,
        );
    }
}

impl ReactiveHandler {
    /// See the inner [`Handler::set_display_identity_confirmer`].
    pub fn set_display_identity_confirmer(&self, confirmer: AgentIdentityConfirmer) {
        self.inner.lock().set_display_identity_confirmer(confirmer);
    }
}
