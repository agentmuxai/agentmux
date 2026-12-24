// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The forwarding tiers of [`deliver`](super::deliver), for a target this instance does not
//! run: a sidecar on this host, another channel's entry in the shared registry, a LAN
//! peer, then the cloud relay or a hold. Moved out of `deliver` without a change in behaviour.

use super::*;
use crate::backend::message_flow::{MessageFlowOutcome, MessageFlowVia};
use crate::backend::reactive::types::InjectionResponse;

/// What the tiers share while one jekt looks for its target.
pub(super) struct Tiers<'a> {
    state: &'a AppState,
    auth_via: crate::server::ReactiveAuthVia,
    caller_uid: &'a str,
    req: &'a InjectionRequest,
    resp: &'a InjectionResponse,
    forwarded_req: InjectionRequest,
    same_host_req: InjectionRequest,
    same_host_tier: &'a str,
    /// Whether it may be handed to another AgentMux on this computer at all (`as_it_can_be_checked`).
    goes_on_here: bool,
    /// Whether any forwarding tier found the target alive elsewhere. A target that is alive but
    /// refused is not "absent" and is never held here (durable jekt spec §2.1, condition 3); a
    /// same-host entry whose process is dead — every entry after an srv restart, which changes its
    /// port — is not a candidate, so the first message after a restart is held.
    candidate_seen: bool,
    /// A candidate an older build registered can't take files (spec §3.4).
    files_too_old: bool,
    /// A former name's agent, or a display name's, runs as its slug (`former_slug`).
    alias: Option<String>,
    /// The LAN peer was sent the message and gave no answer in time.
    silent_peer: bool,
    /// A LAN peer was sent the message and its answer does not say whether it took it.
    unclear_peer: bool,
    /// The refusal for a sensitive action whose target runs in another AgentMux on this computer: the answer unless a route
    /// that carries the proof takes it.
    action_kept_back: Option<serde_json::Value>,
    /// The message goes to a LAN peer as words, once: never as an envelope that is kept and sent again.
    as_words: bool,
}

impl<'a> Tiers<'a> {
    pub(super) fn new(
        state: &'a AppState,
        auth_via: crate::server::ReactiveAuthVia,
        caller_uid: &'a str,
        req: &'a InjectionRequest,
        resp: &'a InjectionResponse,
    ) -> Self {
        // Every forward below sends this hop-incremented request, not the
        // original `req` — a peer that also fails to find the agent locally
        // and forwards onward needs to see the accumulated hop count too.
        let mut forwarded_req = req.clone();
        forwarded_req.forward_hops = req.forward_hops.saturating_add(1);

        // SPEC_JEKT_CROSS_CHANNEL_TRUST_2026_09_02.md §D4: a same-host hop to a
        // DIFFERENT instance (Tier 2a/2b below) is labelled `channel`, not
        // `host` — `host` is reserved for genuinely same-instance traffic, so
        // the label finally matches the guarantee (the receiving instance holds
        // no HMAC key for a sender it didn't spawn; §2.3 of the spec). The
        // receiver can't tell a forward from a local call by auth alone (the
        // forward authenticates with the receiver's own full `auth_key`), so
        // the forwarding side says so here, and `resolve_delivery_tier` on the
        // far side honours a full-key caller's claim as it always has.
        //
        // An already-`lan`/`wan` hop keeps its label: that's what lets the peer
        // re-derive its own tier-specific verification on the second hop
        // (`resolve_delivery_tier`'s doc comment, reagentx P0 on the LAN signing
        // PR). A `channel` hop forwarded again stays `channel`. Tier 3 (LAN)
        // sends `forwarded_req` untouched — the peer authenticates it via
        // `lan_key` and forces `lan` regardless of the body.
        let same_host_tier = same_host_forward_tier(req.delivery_tier.as_deref());
        let mut same_host_req =
            lan_v2::channel_sign_at_origin(&state.mstore, caller_uid, forwarded_req.clone());
        same_host_req.delivery_tier = Some(same_host_tier.to_string());
        // A LAN message that was opened here goes on as it arrived, for the other AgentMux to check.
        let goes_on_here = super::lan_v2_open::as_it_can_be_checked(&mut same_host_req);
        let alias = former_slug::delivery_alias(state, &req.target_agent);
        Self {
            state,
            auth_via,
            caller_uid,
            req,
            resp,
            forwarded_req,
            same_host_req,
            same_host_tier,
            goes_on_here,
            candidate_seen: false,
            files_too_old: false,
            alias,
            silent_peer: false,
            unclear_peer: false,
            action_kept_back: None,
            as_words: false,
        }
    }

    /// As if a machine on the network had been sent the message and given no answer.
    #[cfg(test)]
    pub(super) fn after_a_silent_peer(mut self) -> Self {
        self.silent_peer = true;
        self
    }

    /// Tries each tier in turn; `Some` is the answer to send back. `None`: every tier
    /// declined, so the caller returns the local error.
    pub(super) async fn run(
        mut self,
        replay: &mut replay::Reservation,
    ) -> Option<serde_json::Value> {
        // The two tiers that hand it to another AgentMux on this computer.
        if self.goes_on_here {
            if let Some(body) = self.same_host_sidecar().await {
                self.note_flow(MessageFlowVia::Channel, &body, None);
                return Some(body);
            }
            if let Some(body) = self.other_channels().await {
                self.note_flow(MessageFlowVia::Channel, &body, None);
                return Some(body);
            }
        }
        // Boxed: this tier's future is the largest of the tiers, and a test that awaits the whole delivery holds it on its own stack.
        if let Some(body) = Box::pin(self.lan_peer()).await {
            let host = flow_notes::lan_host_of(self.state, &self.req.target_agent);
            self.note_flow(MessageFlowVia::Lan, &body, host.as_deref());
            return Some(body);
        }
        // It runs on this computer and no route could carry the proof: say so, rather than try the relay or keep it. Not when a
        // machine on the network was sent the message and may have it (no answer, or one that does not say): "nothing was sent" is
        // not said then. The tiers below answer; a sensitive action is not held here, though the relay may take a copy.
        if !self.silent_peer && !self.unclear_peer {
            if let Some(refusal) = self.action_kept_back.take() {
                self.note_flow(flow_notes::arrival_via(self.req), &refusal, None);
                return Some(refusal);
            }
        }
        if let Some(answer) = Box::pin(self.only_a_shared_agent_has_it(replay)).await {
            return Some(answer);
        }
        let body = self.relay_or_hold(replay).await?;
        // A queued message was reported where the relay took it; what is left here is held or refused.
        if flow_notes::answer_outcome(&body) != MessageFlowOutcome::Delivered {
            self.note_flow(flow_notes::arrival_via(self.req), &body, None);
        }
        Some(body)
    }

    /// A bare name that only another person's shared agent has is not held for it: unless a machine of mine may have
    /// the name, or the relay says another install of my account does, the answer gives the shared agent's address.
    async fn only_a_shared_agent_has_it(&mut self, replay: &mut replay::Reservation) -> Option<serde_json::Value> {
        let answer = shared_target::only_shared(self.state, self.req)?;
        if self.candidate_seen || self.silent_peer || self.unclear_peer {
            return None;
        }
        if let Some(held) = self.hold_for_peer_cases(replay).await {
            return Some(held);
        }
        if peer_hold::down_hold_may_follow(self.candidate_seen, self.silent_peer) {
            if let Some(held) = peer_hold::hold_for_down_peer(self.state, self.auth_via, self.req, self.resp, self.caller_uid).await {
                return Some(held);
            }
        }
        match cloud_relay_verdict(self.state, self.req, self.caller_uid).await {
            CloudVerdict::Accepted(body) if body["target_in_account"] != false => Some(body),
            _ => Some(answer),
        }
    }

    /// Tells the Atlas map what `body`, the answer of a forwarding tier, made of the message.
    fn note_flow(&self, via: MessageFlowVia, body: &serde_json::Value, to_host: Option<&str>) {
        flow_notes::note(self.state, self.req, via, flow_notes::answer_outcome(body), to_host);
    }

    /// A hop to another AgentMux on this computer carries words only, so a message that asks for a sensitive action is never
    /// sent on it (as none is to a machine that cannot take the envelope). Whether it was kept back from the entry of `pid`; when
    /// that AgentMux is running, the agent is there, and the refusal is kept to answer with.
    fn keeps_back(&mut self, pid: u32) -> bool {
        if crate::backend::jekt_v2::Terms::of(self.req).action.is_none() && !crate::server::jekt_terms::asks_for_action(self.req) {
            return false;
        }
        if agent_registry::pid_alive(pid) {
            self.candidate_seen = true;
            let why = format!("{} runs in another AgentMux on this computer, which would get words only: a message that asks for a `sensitive_action` goes only with its proof; nothing was sent", self.req.target_agent);
            self.action_kept_back.get_or_insert_with(|| refused_answer(self.req, why));
        }
        true
    }

    /// Tier 2a: same host, a different sidecar of this channel (file registry → HTTP loopback).
    async fn same_host_sidecar(&mut self) -> Option<serde_json::Value> {
        let (state, req) = (self.state, self.req);
        let data_dir = base::get_mux_data_dir();
        if let Some((found_as, entry)) =
            former_slug::registry_entry(&data_dir, &req.target_agent, self.alias.as_deref())
        {
            // Guard against self-forwarding loops.
            if entry.local_url != state.local_web_url
                && crate::server::jekt_files::entry_takes(req, &entry, &mut self.files_too_old)
                && !self.keeps_back(entry.pid)
            {
                match forward_inject_to_peer(
                    state,
                    req,
                    &self.same_host_req,
                    ForwardPeer {
                        url: &entry.local_url,
                        auth_key: &entry.auth_key,
                        kind: "cross-instance",
                        channel: None,
                        trust: EchoTrust {
                            delivery_tier: self.same_host_tier,
                            sig_verified: req.sig_verified,
                            reagent_verified: req.reagent_verified,
                            lan_verified: req.lan_verified,
                            channel_verified: req.channel_verified,
                        },
                    },
                )
                .await
                {
                    ForwardOutcome::Delivered(body) | ForwardOutcome::Refused(body) => {
                        return Some(say_quote_left_off(req, body))
                    }
                    // A non-delivery here is ambiguous: this entry may be
                    // stale (agent unregistered without a clean shutdown), OR
                    // the owning process may be alive and simply not have
                    // registered this specific agent yet — e.g. right after
                    // that channel's srv came up. Connection-level failure is
                    // at least as plausible a transient trigger as a parsed
                    // success:false body, which is why both land here.
                    // `should_evict_on_forward_failure` combines PID-liveness
                    // with the entry's age: a dead process always evicts; a
                    // live process only protects a FRESH entry (the actual
                    // startup race), not an old one — an old entry whose
                    // process happens to still be alive for OTHER agents is
                    // presumed to be its own genuinely-dead agent (reagent P1
                    // round 2 on #2640: PID alone over-protects, since it
                    // identifies the whole srv process, not this one agent).
                    // See docs/retro/retro-cross-channel-jekt-eviction-2026-08-17.md.
                    //
                    // Falls through to Tier 2b/3 either way (reagent P1 on
                    // #2350 — this previously returned unconditionally
                    // whenever the body parsed, regardless of success, so a
                    // stale same-channel entry never reached a later tier).
                    ForwardOutcome::Stale | ForwardOutcome::NoAnswer => {
                        if former_slug::may_evict(&found_as, req)
                            && agent_registry::should_evict_on_forward_failure(&entry)
                        {
                            tracing::warn!(
                                target = %req.target_agent,
                                pid = entry.pid,
                                "cross-instance forward: entry presumed dead — evicting and falling through"
                            );
                            agent_registry::remove(&data_dir, &found_as);
                        } else {
                            // Alive but did not take it: the target exists
                            // elsewhere, so it is not held here.
                            self.candidate_seen = true;
                            tracing::warn!(
                                target = %req.target_agent,
                                pid = entry.pid,
                                "cross-instance forward: entry is fresh and owning process is alive — NOT evicting, falling through"
                            );
                        }
                    }
                    // Says nothing about this entry's liveness — leave it be,
                    // and do not treat the target as absent.
                    ForwardOutcome::Inconclusive => self.candidate_seen = true,
                }
            }
        }
        None
    }

    async fn other_channels(&mut self) -> Option<serde_json::Value> {
        let (state, req) = (self.state, self.req);
        // Tier 2b: same host, DIFFERENT channel (host-global shared registry).
        // Runs when Tier 2a had no same-channel entry or its forward already
        // failed above — closes the gap issue #1916 tracked (Tier 2 previously
        // only ever reached agents in the caller's own channel). Candidates are
        // tried freshest-first (§4.3 of the cross-channel delivery spec);
        // a failed forward evicts just that channel's entry and falls through
        // to the next candidate, same evict-on-fail shape Tier 3 already uses.
        if let Some(shared_dir) = crate::registry::resolve_shared_reactive_dir() {
            let (found_as, candidates) =
                former_slug::shared_entries(&shared_dir, &req.target_agent, self.alias.as_deref());
            for entry in candidates {
                // Self-forward guard, matching Tier 2a. Also loopback-only
                // (§5 of the spec): a poisoned registry entry can't redirect
                // a forward off-box, since resolve_shared_reactive_dir() is a
                // same-user local file, but defense in depth costs nothing here.
                let is_loopback = entry.local_url.starts_with("http://127.0.0.1")
                    || entry.local_url.starts_with("http://localhost")
                    || entry.local_url.starts_with("http://[::1]");
                if !is_loopback
                    || entry.local_url == state.local_web_url
                    || !crate::server::jekt_files::entry_takes(req, &entry, &mut self.files_too_old)
                {
                    continue;
                }
                if self.keeps_back(entry.pid) {
                    continue;
                }

                match forward_inject_to_peer(
                    state,
                    req,
                    &self.same_host_req,
                    ForwardPeer {
                        url: &entry.local_url,
                        auth_key: &entry.auth_key,
                        kind: "cross-channel",
                        channel: Some(&entry.channel),
                        trust: EchoTrust {
                            delivery_tier: self.same_host_tier,
                            sig_verified: req.sig_verified,
                            reagent_verified: req.reagent_verified,
                            lan_verified: req.lan_verified,
                            channel_verified: req.channel_verified,
                        },
                    },
                )
                .await
                {
                    ForwardOutcome::Delivered(body) | ForwardOutcome::Refused(body) => {
                        return Some(say_quote_left_off(req, body))
                    }
                    // Same ambiguity and same should_evict_on_forward_failure
                    // policy as Tier 2a — PID-liveness alone over-protects an
                    // old, genuinely-dead individual agent whose srv process
                    // another agent keeps alive (reagent P1 round 2 on #2640),
                    // and a connection failure can be the same startup-race
                    // transient (target channel's srv not listening yet). See
                    // docs/retro/retro-cross-channel-jekt-eviction-2026-08-17.md.
                    // Evicting only this channel's entry lets the loop try the
                    // next candidate.
                    ForwardOutcome::Stale | ForwardOutcome::NoAnswer => {
                        if former_slug::may_evict(&found_as, req)
                            && agent_registry::should_evict_on_forward_failure(&entry)
                        {
                            tracing::warn!(
                                target = %req.target_agent,
                                channel = %entry.channel,
                                pid = entry.pid,
                                "cross-channel forward: entry presumed dead — evicting and trying next candidate"
                            );
                            agent_registry::remove_shared(&shared_dir, &found_as, &entry.channel);
                        } else {
                            self.candidate_seen = true;
                            tracing::warn!(
                                target = %req.target_agent,
                                channel = %entry.channel,
                                pid = entry.pid,
                                "cross-channel forward: entry is fresh and owning process is alive — NOT evicting, trying next candidate"
                            );
                        }
                    }
                    ForwardOutcome::Inconclusive => self.candidate_seen = true,
                }
            }
        }
        None
    }

    async fn lan_peer(&mut self) -> Option<serde_json::Value> {
        let candidates = self.state.lan_discovery.find_agent_all(&self.req.target_agent, &self.state.local_http_client).await;
        self.try_peers(candidates).await
    }

    async fn try_peers(&mut self, candidates: Vec<(String, String)>) -> Option<serde_json::Value> {
        let (state, req, caller_uid) = (self.state, self.req, self.caller_uid);
        // Tier 3: LAN peer (mDNS lookup → HTTP). Runs when tier 2 had no registry
        // entry or its forward failed. Queries each discovered LAN peer for the
        // agent; result is cached for 60s to avoid per-inject mDNS fan-out.
        //
        // Every peer that has the agent is tried in turn: one machine can run two copies of
        // AgentMux that both know it, and the first to answer may be the one that refuses this
        // sender (it has not paired with it) while the other takes the message.
        // This machine's own refusal to send to a copy it is not paired with: the answer if no other copy takes the message.
        let mut unpaired = None;
        // The answer if no copy takes a message that asks for a sensitive action as an envelope: it is never sent to one as words.
        let mut action_refused = None;
        for (peer_url, peer_auth_key) in candidates {
            match crate::server::jekt_files::lan_peer_takes(
                &state.local_http_client,
                req,
                &peer_url,
                &peer_auth_key,
                &mut self.files_too_old,
                &mut self.candidate_seen,
            )
            .await
            {
                Ok(true) => {}
                Ok(false) => continue,
                Err(refusal) => return Some(refusal),
            }
            let enveloped = if self.as_words {
                self.forwarded_req.clone()
            } else {
                Box::pin(lan_v2::wrap_for_peer(state, caller_uid, self.forwarded_req.clone(), &peer_url, &peer_auth_key)).await
            };
            let quote_left_off = crate::backend::jekt_v2::Terms::of(req).quote_of.is_some() && !enveloped.message.starts_with(crate::backend::jekt_v2::PREFIX);
            if crate::backend::jekt_v2::Terms::of(req).action.is_some() && !enveloped.message.starts_with(crate::backend::jekt_v2::PREFIX) {
                // This candidate could not take the envelope: this machine's own reason when it refused to make it (a copy
                // without the chain feature, say), else that copy only takes words. Either way it is this candidate's refusal,
                // not the loop's answer: the next copy is tried, and the stored answer is told only at the end, through the
                // silent-peer filter, so a copy that may already have the message is never contradicted by it.
                note_action_refusal(&mut action_refused, req, lan_v2::refused_forward(&enveloped));
                continue;
            }
            let lan_forwarded = lan_v2::sign_and_log(&state.mstore, caller_uid, enveloped, &peer_url);
            let outcome = forward_inject_to_peer(
                state,
                req,
                &lan_forwarded,
                ForwardPeer {
                    url: &peer_url,
                    auth_key: &peer_auth_key,
                    kind: "lan-peer",
                    channel: None,
                    trust: EchoTrust {
                        delivery_tier: "lan",
                        sig_verified: None,
                        // reagent signing is WAN-only; it never applies on the
                        // LAN forward path.
                        reagent_verified: None,
                        lan_verified: req.lan_verified,
                        channel_verified: req.channel_verified,
                    },
                },
            )
            .await;
            // Sticky: a peer that polls fine but did not answer this message is held for, even when another copy of AgentMux on
            // the same machine said no.
            self.lan_answered(&lan_forwarded, &outcome);
            match outcome {
                ForwardOutcome::Refused(body) if body.get("refused_reason").and_then(|v| v.as_str()) == Some("not_paired") => {
                    unpaired.get_or_insert(body);
                }
                ForwardOutcome::Delivered(mut body) | ForwardOutcome::Refused(mut body) => {
                    if quote_left_off {
                        body["quote_left_off"] = serde_json::Value::Bool(true); // the sender's answer says so (`send_message_outcome`)
                    }
                    return Some(body);
                }
                // The peer answered "not mine" (agent migrated away since we
                // cached it) or was unreachable — either way the discovery
                // cache entry is wrong. Unlike the registry tiers there is no
                // freshness/PID guard to weigh: the cache is cheap to refill
                // from mDNS, so evicting on any non-delivery is the right
                // trade rather than an oversight. The next peer that has the
                // agent (a second copy on the same machine) is still tried.
                // A stale route is evicted as wrong, so it is not a live
                // candidate (Codex P1 on #3632): the message may still be
                // held. Only an inconclusive answer leaves the target
                // possibly alive there.
                ForwardOutcome::Stale | ForwardOutcome::NoAnswer => {
                    if req.route_install.is_none() { state.lan_discovery.evict_agent(&req.target_agent); } // a receipt for an install says nothing of where the sender's name is
                }
                ForwardOutcome::Inconclusive => self.candidate_seen = true,
            }
        }
        // A copy that may have taken the message (it was sent there and did not answer) is not told "nothing was sent": the hold and
        // the resend that follow keep it as the envelope it was.
        unpaired.or(action_refused.filter(|_| !self.silent_peer && !self.candidate_seen))
    }

    /// Notes what the answer of a LAN peer that was sent `sent` leaves open.
    pub(super) fn lan_answered(&mut self, sent: &InjectionRequest, outcome: &ForwardOutcome) {
        self.silent_peer |= lan_outbox::first_attempt_ended_or_silent(sent, outcome);
        self.unclear_peer |= matches!(outcome, ForwardOutcome::Inconclusive);
    }

    /// The holds for a message to another machine's agent, before the relay and the hold for an absent local agent: a peer that
    /// answers its polls but not this message is kept for and sent again by the replay (`peer_hold`, task #2512); and a verified
    /// LAN peer's message for an agent defined here that is not running is kept here, once the same-machine and LAN tiers found
    /// no live copy of it (`hold_for_stopped_here`).
    async fn hold_for_peer_cases(&mut self, replay: &mut replay::Reservation) -> Option<serde_json::Value> {
        let (state, req, auth_via, caller_uid, resp) = (self.state, self.req, self.auth_via, self.caller_uid, self.resp);
        // A copy the message was kept back from was not sent it, so it does not stand in the way of holding for the silent one.
        if self.silent_peer && (!self.candidate_seen || self.action_kept_back.is_some()) {
            if let Some(held) = peer_hold::hold_for_silent_peer(state, auth_via, req, resp, caller_uid).await {
                return Some(held);
            }
        }
        if self.candidate_seen {
            return None;
        }
        crate::server::jekt_hold::hold_for_stopped_here(state, auth_via, req, resp, &mut *replay).await
    }

    async fn relay_or_hold(
        &mut self,
        replay: &mut replay::Reservation,
    ) -> Option<serde_json::Value> {
        let (state, req, auth_via, caller_uid, resp) = (
            self.state,
            self.req,
            self.auth_via,
            self.caller_uid,
            self.resp,
        );
        // Tier 4: cloud relay (muxbus store-and-forward). Runs when no local,
        // same-host or LAN tier could place the message.
        //
        // This tier used to be a comment here delegating to a "muxbus-client"
        // that the callers agents actually use are not — the MCP `Message`
        // tool's send action POSTs to this very endpoint and bails on `success != true`, so
        // the chain silently stopped at three while that tool's description
        // promised "local → LAN → cloud". Owning it here means every caller
        // inherits it. See `crate::muxbus::relay` and
        // REPORT_NETWORK_ARCHITECTURE_DRYNESS_AND_ROBUST_LAN_2026_09_06.md §5.
        //
        // Except for an agent defined here that no tier found live: that one
        // is held here unless the relay says another install of the account
        // runs it (PLAN_JEKT_LOCAL_FIRST_ROUTING_2026_10_02.md §5). Before
        // this, the relay came first for it too, so a same-computer agent got
        // the relay's 30 min expiry instead of the 24 h hold, and only a
        // sender NOT signed in to the cloud ever reached the hold.
        if req.files.is_some() {
            return Some(
                crate::server::jekt_files::no_route(
                    state,
                    auth_via,
                    caller_uid,
                    req,
                    resp,
                    self.candidate_seen,
                    self.files_too_old,
                    &mut *replay,
                )
                .await,
            );
        }
        if let Some(held) = self.hold_for_peer_cases(&mut *replay).await {
            return Some(held);
        }
        if peer_hold::local_hold_may_follow(self.candidate_seen, self.silent_peer, req)
            && route_for_absent(state, auth_via, req, resp).await == AbsentRoute::HoldHere
        {
            if let Some(held) = hold_for_absent_target(
                state,
                auth_via,
                req,
                resp,
                HoldReason::NotRunning,
                &mut *replay,
            )
            .await
            {
                return Some(held);
            }
        }
        // An agent of a LAN peer that is down: kept here for 24 h, not left to the relay's 30 minutes
        // (`peer_hold`).
        if peer_hold::down_hold_may_follow(self.candidate_seen, self.silent_peer) {
            if let Some(held) = peer_hold::hold_for_down_peer(state, auth_via, req, resp, caller_uid).await {
                return Some(held);
            }
        }
        // A refusal for a limit (a free allowance spent, free capacity paused) is kept to tell the sender, if nothing
        // below holds the message: it says what ran out and when it returns, not that the agent was not found.
        let mut limited = None;
        match cloud_relay_verdict(state, req, caller_uid).await {
            CloudVerdict::Accepted(body) => return Some(body),
            CloudVerdict::Limited(plain) => limited = Some(plain),
            CloudVerdict::Refused(plain) => return Some(refused_answer(req, plain)),
            CloudVerdict::Skipped | CloudVerdict::KeyUsed => {}
        }
        // 5. No tier knew the target: hold it for the agent's return, when
        //    the durable jekt conditions hold.
        if peer_hold::local_hold_may_follow(self.candidate_seen, self.silent_peer, req) {
            if let Some(held) = hold_for_absent_target(
                state,
                auth_via,
                req,
                resp,
                HoldReason::NotRunning,
                &mut *replay,
            )
            .await
            {
                return Some(held);
            }
        }
        limited.map(|plain| refused_answer(req, plain))
    }
}

/// A receipt srv made for a message that came over the LAN from `req.route_install`: sent to that install and nowhere else. Never to
/// an agent here, another channel's entry, the relay or a hold, whatever the sender is called: a name that is the sender's name here is
/// not the sender. It is best-effort: when the install is not announced now, the answer says so and nothing is kept.
pub(super) async fn to_install(state: &AppState, auth_via: crate::server::ReactiveAuthVia, caller_uid: &str, req: &InjectionRequest) -> serde_json::Value {
    let install = req.route_install.as_deref().unwrap_or_default();
    let candidates: Vec<(String, String)> = state.lan_discovery.peers_of_install(install);
    let none_here = InjectionResponse { success: false, request_id: req.request_id.clone().unwrap_or_default(), block_id: None, error: Some(format!("agent not found: {}", req.target_agent)), timestamp: agentmux_common::time::now_ms_u64(), effective_tier: None, requires_stop: None, channel_verified: None, deferred: None };
    let mut tiers = Tiers::new(state, auth_via, caller_uid, req, &none_here);
    let sent = Box::pin(tiers.try_peers(candidates)).await;
    sent.unwrap_or_else(|| serde_json::json!({ "success": false, "error": "the install this receipt is for is not on the LAN now", "request_id": req.request_id.clone().unwrap_or_default() }))
}

/// `req`, sent to `candidates` (one paired person's computer) under `agent`, the name that computer knows: signed again for
/// that name, and sent as words, once. It is never kept to be sent again, which would look the name up among my own
/// machines.
pub(super) async fn to_shared(state: &AppState, auth_via: crate::server::ReactiveAuthVia, caller_uid: &str, req: &InjectionRequest, agent: &str, candidates: Vec<(String, String)>) -> Option<serde_json::Value> {
    let none_here = InjectionResponse { success: false, request_id: req.request_id.clone().unwrap_or_default(), block_id: None, error: Some(format!("agent not found: {}", req.target_agent)), timestamp: agentmux_common::time::now_ms_u64(), effective_tier: None, requires_stop: None, channel_verified: None, deferred: None };
    let mut tiers = Tiers::new(state, auth_via, caller_uid, req, &none_here);
    let out = &mut tiers.forwarded_req;
    out.target_agent = agent.to_string();
    (out.lan_sig, out.lan_sig_v2, out.source_uid) = (None, None, None);
    (out.jekt_sig, out.channel_sig, out.channel_sig_v2) = (None, None, None);
    tiers.as_words = true;
    Box::pin(tiers.try_peers(candidates)).await
}

/// The answer to a send that was refused, with the reason for the sender in plain words.
fn refused_answer(req: &InjectionRequest, plain: String) -> serde_json::Value {
    serde_json::json!({ "success": false, "refused": true, "request_id": req.request_id, "error": plain })
}

/// Say on the answer that a quote did not travel: a hop to another AgentMux on this computer takes words only.
fn say_quote_left_off(req: &InjectionRequest, mut body: serde_json::Value) -> serde_json::Value {
    if crate::backend::jekt_v2::Terms::of(req).quote_of.is_some() {
        body["quote_left_off"] = serde_json::Value::Bool(true);
    }
    body
}

/// Note a candidate that could not take a sensitive-action message as a signed envelope: the first such refusal is the answer
/// kept for the end of the loop (told only if no copy may already have the message), and later candidates are still tried.
fn note_action_refusal(slot: &mut Option<serde_json::Value>, req: &InjectionRequest, why: Option<(&str, String)>) {
    if slot.is_none() {
        *slot = Some(match why {
            Some(why) => lan_v2::refusal(req, &why),
            None => refused_answer(req, "that machine takes messages only as version 1 words, and a message that asks for a `sensitive_action` goes only as a signed Jekt v2 envelope; nothing was sent".to_string()),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req() -> InjectionRequest {
        InjectionRequest { request_id: Some("msg-action-1".to_string()), ..Default::default() }
    }

    #[test]
    fn a_candidate_chain_refusal_is_noted_once_and_the_next_candidate_is_still_tried() {
        let req = req();
        let mut slot: Option<serde_json::Value> = None;
        // First copy: speaks v2 without the chain feature, so making the envelope was refused (not_sent).
        note_action_refusal(&mut slot, &req, Some(("not_sent", "that machine does not check a signed chain".to_string())));
        let first = slot.clone().unwrap();
        assert_eq!((first["refused_reason"].as_str(), first["request_id"].as_str(), first["success"].as_bool()), (Some("not_sent"), Some("msg-action-1"), Some(false)));
        // A later copy that only takes words is noted the same way; the first candidate's answer stands.
        note_action_refusal(&mut slot, &req, None);
        assert_eq!(slot, Some(first), "the first candidate's refusal stands, and the loop went on");
    }

    #[test]
    fn a_words_only_candidate_notes_the_words_answer() {
        let req = req();
        let mut slot = None;
        note_action_refusal(&mut slot, &req, None);
        let body = slot.unwrap();
        assert_eq!((body["success"].as_bool(), body["error"].as_str().unwrap().contains("version 1 words")), (Some(false), true));
    }
}
