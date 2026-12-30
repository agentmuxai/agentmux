// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The steps of `claim_and_deliver`: the claim, what is checked about each claimed message
//! (signatures), the request it is delivered as, and its files.

use super::*;
use crate::backend::message_origin::OriginSig;

/// What was checked about one claimed message: kept for the delivery and for noting it delivered.
pub(super) struct Checked {
    reagent_verified: Option<bool>,
    /// The signature is genuine and failed only the age rules: the marker says `SIG=expired`.
    reagent_expired: bool,
    /// (signed message id, agent, delivery id) of a reagent-signed message that verified: recorded once it is delivered.
    reagent_delivery: Option<(String, String, String)>,
    /// The delivery a verified signed message already went to this agent as, when this is a second copy of it.
    repeat_of: Option<String>,
    wan_row: crate::muxbus::wan_verify::CarriedRow,
    wan_store: Option<Arc<crate::backend::storage::wan_identity::WanIdentityStore>>,
    wan_verdict: crate::muxbus::wan_verify::WanVerdict,
    /// It is delivered although a record it is checked against can't be read: whether it came before is not known.
    may_be_a_copy: bool,
}

/// The files could not be fetched and the claim was given back to the relay.
pub(super) struct GivenBack;

/// A relay message that waited longer than this (seconds) before this host claimed it is logged as a warning.
pub(super) const SLOW_CLAIM_SECS: i64 = 120;

/// What is done with a claimed message that is not delivered at once (see [`log_claim`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum ClaimStep {
    /// Claimed from the relay; delivery follows.
    Claimed,
    /// Kept on this host until its agent can work.
    HeldHere,
    /// The claim went back to the relay.
    GivenBack,
}

impl Checked {
    /// Whether `inj`, claimed at `claimed_at`, goes back to the relay because a record it is checked against can't be read. One that has
    /// waited as long as it may is marked as a possible second copy instead (`undecided`). A receipt always goes back: nobody reads one,
    /// and one that is not proven counts for nothing.
    pub(super) fn waits(&mut self, inj: &PendingInj, claimed_at: &str) -> bool {
        let decided = undecided::decide(inj, claimed_at, &self.wan_verdict);
        let unchecked = decided == undecided::Decided::Unchecked;
        let receipt = inj.message.starts_with(crate::backend::jekt_receipts::PREFIX);
        self.may_be_a_copy = unchecked && !receipt;
        decided == undecided::Decided::Waits || (unchecked && receipt)
    }

    #[cfg(test)]
    pub(super) fn with_verdict(wan_verdict: crate::muxbus::wan_verify::WanVerdict) -> Self {
        Self { reagent_verified: None, reagent_expired: false, reagent_delivery: None, repeat_of: None, wan_row: Default::default(), wan_store: None, wan_verdict, may_be_a_copy: false }
    }
}

impl ClaimStep {
    fn word(self) -> &'static str {
        match self {
            ClaimStep::Claimed => "claimed",
            ClaimStep::HeldHere => "held here",
            ClaimStep::GivenBack => "given back",
        }
    }
}

/// One log line per claimed relay message and per hold or give-back: its id, sender, agent and how long it had
/// waited at the relay when it was claimed (the relay's `created_at` to the relay's `delivered_at` of the claim, both
/// the relay's own clock, so the time this host spends on the messages before it in a batch is not counted), a warning
/// past [`SLOW_CLAIM_SECS`]. It never carries the message text. It exists to tell where the time of a late notice goes
/// (the relay, or the pull, or a hold on this host), which no other record on this host shows. A claim time the relay
/// gave no readable value for is taken as now.
pub(super) fn log_claim(inj: &PendingInj, agent_id: &str, claimed_at: &str, step: ClaimStep) {
    let created_ms = inj.created_at.as_deref().and_then(delivery_status::notes::parse_created_at);
    let claimed_ms = delivery_status::notes::parse_created_at(claimed_at).unwrap_or_else(now_ms);
    let Some(waited) = delivery_status::notes::relay_wait_secs(created_ms, claimed_ms) else { return };
    let source = inj.source_agent.as_deref().unwrap_or("?");
    if waited > SLOW_CLAIM_SECS {
        tracing::warn!(injection_id = %inj.id, agent_id = %agent_id, source = %source, waited_secs = waited, "cloud_subscriber: relay message {} late", step.word());
    } else {
        tracing::info!(injection_id = %inj.id, agent_id = %agent_id, source = %source, waited_secs = waited, "cloud_subscriber: relay message {}", step.word());
    }
}

/// Claim `all_ids`. `Err` is the outcome that ends the call: nothing was claimed. The token is the
/// one the claim was made with, which a rejected agent credential changes to the shared one.
#[allow(clippy::too_many_arguments)]
pub(super) async fn claim(
    base: &str,
    agent_id: &str,
    token: &str,
    http: &reqwest::Client,
    mstore: &Arc<Store>,
    all_ids: &[String],
    mut agent_token: String,
    mut using_per_agent: bool,
) -> Result<(AckResp, String), AgentSyncOutcome> {
    let ack_url = format!("{}/reactive/ack", base);
    // Names this claim. When its answer is lost on the way, the relay has already marked the messages claimed; asking
    // once more under the same name is answered with what was claimed, where a new claim would be refused.
    let attempt = uuid::Uuid::new_v4().to_string();
    let mut asked_again = false;
    let claimed: AckResp = loop {
        // For telling a 409 from before a Take over apart (note_not_holder_since).
        let claim_resp_started = std::time::Instant::now();
        let claim_resp = match http
            .post(&ack_url)
            .header("Authorization", format!("Bearer {}", agent_token))
            .header("X-Agent-ID", agent_id)
            .header("X-Agent-Instance", crate::muxbus::wan_lease::instance_id())
            .json(&serde_json::json!({ "injection_ids": all_ids, "attempt": attempt }))
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                if !asked_again {
                    asked_again = true;
                    tracing::warn!(agent_id = %agent_id, error = %e, "cloud_subscriber: claim got no answer, asking once more");
                    continue;
                }
                tracing::warn!(agent_id = %agent_id, error = %e, "cloud_subscriber: claim request failed");
                delivery_status::pull_failed(agent_id, "couldn't claim messages from the relay");
                return Err(AgentSyncOutcome::Ok); // nothing claimed — retried on the next wake/poll
            }
        };

        if is_credential_rejected(claim_resp.status()) {
            if using_per_agent {
                // Same reasoning as the /reactive/pending branch above:
                // invalidate and retry THIS claim immediately with the
                // shared token, rather than reconnecting the whole session
                // or leaving this agent's already-fetched pending
                // injections unclaimed until an unrelated broadcast fires.
                invalidate_rejected_credential(agent_id, claim_resp.status(), mstore);
                agent_token = shared_token_now(mstore, token).await;
                using_per_agent = false;
                continue;
            }
            return Err(shared_token_rejection_outcome(claim_resp.status(), agent_id));
        }
        if claim_resp.status() == reqwest::StatusCode::CONFLICT {
            // The relay's lease fence on acks (the lease changed hands between
            // this pull and this claim): same handling as a 409 on the pull —
            // claim nothing, and fence the local holder (ReAgent P1 on #3746).
            let body = claim_resp.json::<serde_json::Value>().await.unwrap_or_default();
            if let Some(where_) = crate::muxbus::wan_lease::note_not_holder_since(agent_id, &body, claim_resp_started) {
                crate::backend::agent_admission::fence_agent_named(agent_id, &where_);
            }
            return Err(AgentSyncOutcome::Ok);
        }
        if !claim_resp.status().is_success() {
            tracing::warn!(
                status = %claim_resp.status(),
                agent_id = %agent_id,
                "cloud_subscriber: claim request non-2xx"
            );
            delivery_status::pull_failed(agent_id, format!("the relay answered {} to a message claim", claim_resp.status().as_u16()));
            return Err(AgentSyncOutcome::Ok); // nothing claimed — retried on the next wake/poll
        }

        break match claim_resp.json().await {
            Ok(b) => b,
            Err(e) => {
                // The answer was lost on the way here: ask once more, as the same claim.
                if !asked_again {
                    asked_again = true;
                    tracing::warn!(agent_id = %agent_id, error = %e, "cloud_subscriber: claim answer unreadable, asking once more");
                    continue;
                }
                log_claim_answer_lost(agent_id, all_ids, &e);
                return Err(AgentSyncOutcome::Ok);
            }
        };
    };
    Ok((claimed, agent_token))
}

/// Say which messages may be marked claimed at the relay with nothing delivered here.
///
/// The server processed the claim (status was 2xx) before its body failed to parse: some subset of `all_ids` may now be
/// flipped to "delivered" server-side with no local delivery and no way for us to release them, since we don't know which
/// ids succeeded or their delivered_at stamp (required by /reactive/release). We deliberately do NOT guess (e.g. via
/// /reactive/status) and release whatever looks delivered: some of `all_ids` may have been legitimately claimed and
/// delivered by a *different* concurrent poller (another channel/seat racing for the same agent_id), and blindly releasing
/// those would reintroduce the exact duplicate-delivery bug this exists to fix. Logging every affected id loudly is the
/// safe tradeoff: rare silent message loss here, never a resurrected duplicate.
fn log_claim_answer_lost(agent_id: &str, all_ids: &[String], e: &reqwest::Error) {
    tracing::error!(
        agent_id = %agent_id,
        injection_ids = ?all_ids,
        error = %e,
        "cloud_subscriber: parse claim response failed — these injections may be claimed server-side with no local delivery and cannot be safely auto-recovered"
    );
}

/// Drop the per-agent credential a claim was rejected with: a 403 (binding mismatch) records its
/// failure, any other rejection clears only the cached token.
fn invalidate_rejected_credential(agent_id: &str, status: reqwest::StatusCode, mstore: &Arc<Store>) {
    if status == reqwest::StatusCode::FORBIDDEN {
        crate::muxbus::agent_credentials::invalidate_binding_mismatched_credential(agent_id, mstore);
    } else {
        crate::muxbus::agent_credentials::invalidate_cached_token(agent_id, mstore);
    }
    tracing::warn!(
        agent_id = %agent_id,
        status = %status,
        "cloud_subscriber: per-agent credential rejected on claim — invalidated, retrying with shared token",
    );
}

/// `agent_id`'s WAN keypair on this install, as (public key, seed): what opens a body sealed to it.
pub(super) fn wan_keys(agent_id: &str) -> Option<([u8; 32], [u8; 32])> {
    let wan = crate::backend::storage::wan_identity::global()?;
    let key = wan.agent_key_load(agent_id).ok().flatten()?;
    let seed: [u8; 32] = agentmux_common::jekt_sign::decode_key(&key.private_key)?.try_into().ok()?;
    Some((key.public_key_bytes()?, seed))
}

/// Opens the sealed bodies among `injections`, in place, so that the signature check and everything after it read
/// the text as it was sent. A sealed body that does not open here (no key for the agent on this install, sealed to
/// another install's copy of it, or changed) is taken out before the claim, and stays at the relay. How many were
/// taken out.
pub(super) fn open_bodies(
    agent_id: &str,
    injections: &mut Vec<PendingInj>,
    keys: impl Fn(&str) -> Option<([u8; 32], [u8; 32])>,
) -> usize {
    use crate::muxbus::body_seal::{self, OpenError};
    let before = injections.len();
    injections.retain_mut(|inj| {
        if !body_seal::is_sealed(&inj.message) {
            return true;
        }
        let opened = match keys(agent_id) {
            None => Err("no WAN key for this agent on this install"),
            Some((public, seed)) => body_seal::open(&inj.message, &public, &seed, agent_id).map_err(|e| match e {
                OpenError::OtherKey => "sealed to another install's copy of this agent",
                OpenError::Failed => "did not open",
            }),
        };
        match opened {
            Ok(text) => {
                inj.message = text;
                true
            }
            Err(why) => {
                if first_time_seen(&inj.id) {
                    tracing::warn!(injection_id = %inj.id, agent_id = %agent_id, why, "cloud_subscriber: a sealed message did not open; left at the relay");
                }
                false
            }
        }
    });
    before - injections.len()
}

/// Whether `id` is new to this process: a message left at the relay is offered on every pull, and says why once.
fn first_time_seen(id: &str) -> bool {
    static SEEN: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> = std::sync::LazyLock::new(Default::default);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if seen.len() >= 512 {
        seen.clear();
    }
    seen.insert(id.to_string())
}

/// Check one claimed message: a reagent signature, and the WAN signature of a same-account agent.
pub(super) async fn verify(
    inj: &PendingInj,
    agent_id: &str,
    token: &str,
    http: &reqwest::Client,
    mstore: &Arc<Store>,
) -> Checked {
    let reagent_verified = reagent_verdict(inj, agent_id, now_unix_secs());
    let reagent_expired = reagent_expired(inj, agent_id, now_unix_secs());
    // A verified signed message that already reached this agent under another delivery id is a second copy (the
    // sender retried a call the relay had in fact taken, or a captured notice was sent again): not delivered again.
    let reagent_delivery = match (reagent_verified, &inj.reagent_msg_id) {
        (Some(true), Some(msg_id)) => Some((msg_id.clone(), agent_id.to_string(), inj.id.clone())),
        _ => None,
    };
    let repeat_of = reagent_delivery
        .as_ref()
        .and_then(|(msg_id, agent, inj_id)| reagent_age::delivered_under_another(msg_id, agent, inj_id, now_unix_secs()));

    // W3-S (§2.3): a same-account agent's WAN signature, verified here —
    // before transcript-request resolution, and against the POLLED
    // agent, never a row field. Every "couldn't check" is `None` and the
    // message is delivered as today; only an active failure is
    // `Some(false)`.
    let wan_row = crate::muxbus::wan_verify::CarriedRow {
        wan_sig: inj.wan_sig.clone(),
        wan_msg_id: inj.wan_msg_id.clone(),
        wan_ts_secs: inj.wan_ts_secs,
        wan_source_agent: inj.wan_source_agent.clone(),
        wan_target_agent: inj.wan_target_agent.clone(),
        wan_source_host: inj.wan_source_host.clone(),
        wan_source_channel: inj.wan_source_channel.clone(),
        wan_key_fp: inj.wan_key_fp.clone(),
        sender_same_account: inj.sender_same_account,
        priority: inj.priority.clone(),
    };
    let wan_store = crate::backend::storage::wan_identity::global();
    let wan_verdict = match (&wan_store, &inj.wan_sig) {
        (Some(wan), Some(_)) => match wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()) {
            Ok(own) => {
                let base_url = crate::muxbus::relay::rest_base_url();
                let dir_token = shared_token_now(mstore, token).await;
                let dir = crate::muxbus::wan_verify::Directory {
                    base_url: &base_url,
                    http,
                    token: &dir_token,
                    budget: &crate::muxbus::wan_verify::GLOBAL_BUDGET,
                };
                crate::muxbus::wan_verify::verify(
                    wan,
                    &own.instance_id,
                    agent_id,
                    inj.source_agent.as_deref().unwrap_or(""),
                    &wan_row,
                    &inj.message,
                    now_unix_secs(),
                    &dir,
                )
                .await
            }
            Err(e) => crate::muxbus::wan_verify::WanVerdict::unchecked(crate::muxbus::wan_verify::NO_OWN_INSTANCE, e.to_string()),
        },
        (None, Some(_)) => crate::muxbus::wan_verify::WanVerdict::unchecked("wan_no_local_store", "no wan.db attached"),
        (_, None) => crate::muxbus::wan_verify::WanVerdict::default(),
    };
    log_wan_outcome(inj, &wan_verdict);
    Checked { reagent_verified, reagent_expired, reagent_delivery, repeat_of, wan_row, wan_store, wan_verdict, may_be_a_copy: false }
}

/// The verdict on a reagent-signed message; `None` when it carries no complete signature.
pub(super) fn reagent_verdict(inj: &PendingInj, agent_id: &str, now: i64) -> Option<bool> {
    // Verify a reagent-signed WAN message (see PendingInj's doc comment)
    // before delivery. Only attempted when every one of the four
    // signing fields is present — a partial set (e.g. a sig but no
    // key_id) is treated the same as "not signed," not "signed but
    // broken," since a legitimate sender always sends all four
    // together. This verdict never changes TRUST; it renders as `SIG=`.
    // `Some(false)` — a signature present but failed, or valid only
    // under an untrusted key — forces TIER=sensitive (see
    // InjectionRequest::reagent_verified,
    // SPEC_JEKT_SENSITIVE_TIER_NARROWING_2026_08_15.md, and
    // https://docs.agentmux.ai/internals/jekt-protocol/).
    // `verify_trusted_reagent_jekt` yields `Some(true)` only
    // under the trusted production key; a signature under any other
    // registered key is `Some(false)`. `req.reagent_key_id` in `request` must still be carried
    // through from `inj` so the marker's `SIG=` label and the SIG=verified
    // rule-1b exception render correctly (reagentx P0 on PR #2576 — it
    // wasn't, so relaxation silently never activated for
    // the desktop app's WS delivery path despite `reagent_verified`
    // being computed correctly).
    //
    // Anti-replay (reagentx P1 on PR #2570): a captured, validly-signed
    // (reagent_sig, reagent_key_id, reagent_msg_id, reagent_ts_secs,
    // message) tuple could otherwise be resubmitted under a brand-new
    // injection `id` indefinitely and still render SIG=verified — same
    // class of gap host-tier's `verify_jekt_signature` closed with
    // `JEKT_SIG_MAX_AGE_SECS`. `REAGENT_SIG_MAX_AGE_SECS` is wider
    // (600s vs. 300s) because this is real network delivery, not a
    // same-machine call. A notice the relay held for a host that was off
    // is older than that when it arrives: it is judged by `reagent_age`
    // (its age when the relay accepted it, and a bound at delivery), not
    // by delivery time alone, which read a genuine late notice as a
    // forgery. A second copy of one already delivered is dropped by the
    // caller (`Checked::repeat_of`), not rendered as a forgery.
    reagent_checks(inj, agent_id, now).map(|(age_ok, signature_ok)| OriginSig::judge(age_ok, signature_ok).verdict())
}

/// Whether a reagent-signed message's signature is genuine (under the trusted key) and fails only the age rules:
/// it renders `SIG=expired`, not `SIG=invalid`. It is still `reagent_verified == Some(false)`, so it is still
/// `TIER=sensitive` and still needs a stop.
pub(super) fn reagent_expired(inj: &PendingInj, agent_id: &str, now: i64) -> bool {
    reagent_checks(inj, agent_id, now).map(|(age_ok, signature_ok)| OriginSig::judge(age_ok, signature_ok)) == Some(OriginSig::Expired)
}

/// What the age rules and the signature each say of a reagent-signed message, as (age ok, signature verifies
/// under the trusted key); `None` when it carries no complete signature.
fn reagent_checks(inj: &PendingInj, agent_id: &str, now: i64) -> Option<(bool, bool)> {
    match (&inj.reagent_sig, &inj.reagent_key_id, &inj.reagent_msg_id, inj.reagent_ts_secs) {
        (Some(sig), Some(key_id), Some(msg_id), Some(ts_secs)) => {
            // The relay's own record of when it accepted the message: a notice that waited for a host that
            // was off is judged by its age when it was accepted, within a bound at delivery, and once.
            let accepted_secs = inj.created_at.as_deref().and_then(delivery_status::notes::parse_created_at).map(|ms| ms / 1000);
            Some((
                reagent_age::age_ok(ts_secs, accepted_secs, now),
                agentmux_common::jekt_sign::verify_trusted_reagent_jekt(
                    key_id,
                    msg_id,
                    inj.source_agent.as_deref().unwrap_or(""),
                    agent_id,
                    ts_secs,
                    &inj.message,
                    sig,
                ),
            ))
        }
        _ => None,
    }
}

/// One line to the log for the WAN signature outcome of `inj`.
fn log_wan_outcome(inj: &PendingInj, wan_verdict: &crate::muxbus::wan_verify::WanVerdict) {
    // Every "couldn't check" renders exactly like an unsigned message
    // (`TRUST=network-claimed`), so say which one happened at a level
    // that is actually recorded. One line per WAN jekt.
    if inj.wan_sig.is_some() {
        let (verified, reason, detail) =
            (wan_verdict.verified, wan_verdict.reason.unwrap_or(""), wan_verdict.detail.as_deref().unwrap_or(""));
        if verified == Some(false) {
            tracing::warn!(injection_id = %inj.id, source = ?inj.source_agent, reason, "wan verify: signature FAILED");
        } else if !detail.is_empty() {
            // A check that couldn't run for a known cause (directory
            // refused or unreachable, no local store): the one line that
            // reports it, at `warn` — `wan_verify::get_json` no longer
            // logs each attempt.
            tracing::warn!(
                injection_id = %inj.id,
                source = ?inj.source_agent,
                verified = ?verified,
                reason,
                detail,
                same_account = ?inj.sender_same_account,
                "wan verify: outcome"
            );
        } else {
            tracing::info!(
                injection_id = %inj.id,
                source = ?inj.source_agent,
                verified = ?verified,
                reason,
                same_account = ?inj.sender_same_account,
                "wan verify: outcome"
            );
        }
    } else if inj.reagent_sig.is_none() {
        tracing::info!(injection_id = %inj.id, source = ?inj.source_agent, "wan verify: arrived without a WAN signature");
    }
}

/// A claimed message that is a Jekt v2 receipt is taken here: checked against what this machine sent, kept, and never
/// delivered. `true` when it was one (whether or not it counted).
pub(super) fn take_receipt(inj: &PendingInj, checked: &Checked) -> bool {
    use crate::backend::jekt_receipts::{self, Proof, Taken};
    if !inj.message.starts_with(jekt_receipts::PREFIX) {
        return false;
    }
    let verdict = &checked.wan_verdict;
    let proven = verdict.verified == Some(true);
    let proof = Proof {
        agent: inj.source_agent.as_deref().unwrap_or(""),
        install: None,
        key: verdict.instance_key.as_deref().copied().filter(|_| proven),
    };
    match jekt_receipts::take(&inj.message, &proof) {
        Taken::Kept(kept) => {
            tracing::info!(injection_id = %inj.id, state = ?kept.state, "cloud_subscriber: a receipt for a message sent from here");
            tell_sender_of(&inj.message, &kept);
        }
        Taken::Dropped(why) => tracing::debug!(injection_id = %inj.id, why, "cloud_subscriber: a receipt was dropped"),
        Taken::NotAReceipt => {}
    }
    true
}

/// The agent whose message `receipt` is about hears of it when it ended badly (`jekt_receipts::tell_sender`).
fn tell_sender_of(receipt: &str, kept: &crate::backend::jekt_receipts::Kept) {
    let Some(msg) = crate::backend::jekt_receipts::msg_of(receipt) else { return };
    crate::backend::jekt_receipts::tell_sender(&crate::backend::reactive::get_global_handler(), &msg, kept);
}

/// The deadline the relay passed on from the sender. Not the relay's own limit, which it puts on a message that came with none: a
/// message handed out just before that is still delivered, and one that has to wait here waits as long as any other.
pub(super) fn passed_on_deadline(inj: &PendingInj) -> Option<i64> {
    let at = |raw: &Option<String>| raw.as_deref().and_then(delivery_status::notes::parse_created_at);
    let hold = i64::try_from(crate::muxbus::relay_watch::RELAY_HOLD_MS).unwrap_or(i64::MAX);
    let limit = at(&inj.created_at).map(|came| came.saturating_add(hold));
    at(&inj.expires_at).filter(|ends| limit.is_none_or(|limit| ends.abs_diff(limit) > 1_000))
}

/// The receipt owed for a claimed envelope that was refused as `Expired`: what it asked for, read as of the second before its
/// deadline. Its signature and its age passed before that refusal. `None` when it asked for none, or does not open then either.
pub(super) fn owed_when_expired(inj: &PendingInj, polled: &str, checked: &Checked) -> Option<Owed> {
    let before = crate::backend::jekt_v2::pinned_by(&inj.message)?.expires?.checked_sub(1)?;
    let (message, v2) = open_envelope_at(inj, polled, checked, before).ok()??;
    owed_receipt(&InjectionRequest { source_agent: inj.source_agent.clone(), message, v2, ..Default::default() })
}

/// Whether `deadline` has passed, `since` after the relay gave the claim the time `claimed_at`. Counted from the relay's
/// clock, so a wrong one on this computer ends no message. A claim time that can't be read is taken as this computer's.
pub(super) fn past_deadline(deadline: Option<i64>, claimed_at: &str, since: std::time::Duration) -> bool {
    let Some(deadline) = deadline else { return false };
    let since = i64::try_from(since.as_millis()).unwrap_or(i64::MAX);
    let now = delivery_status::notes::parse_created_at(claimed_at).map_or_else(now_ms, |at| at.saturating_add(since));
    deadline <= now
}

/// The receipt a relayed message is owed (`Owed::of`), taken before it is delivered or held.
pub(super) use crate::backend::jekt_receipts::Owed;

/// The receipt `req` is owed, if its signed envelope asked for one.
pub(super) fn owed_receipt(req: &InjectionRequest) -> Option<Owed> {
    Owed::of(req)
}

/// A message came after its deadline: its sender gets the receipt it is owed for how the message stands here, which is `expired`
/// unless another copy of it was taken. `false` when there is none to send, or how it stands can't be read.
pub(super) fn tell_late(owed: Option<Owed>) -> bool {
    let Some(owed) = owed else { return false };
    match crate::backend::jekt_dedup::came_late(&owed, now_unix_secs()) {
        Ok((state, reason)) => {
            owed.transmit(state, reason);
            true
        }
        Err(e) => {
            tracing::warn!(error = %e, "cloud_subscriber: a message came late, and whether a copy of it was taken can't be read; its claim goes back");
            false
        }
    }
}

/// The message was delivered to its agent: send its sender the `delivered` receipt. Quiet when it can't be made; it never fails
/// the delivery.
pub(super) fn send_delivered(owed: Option<Owed>) {
    if let Some(o) = owed {
        o.send(crate::backend::jekt_receipts::State::Delivered);
    }
}

/// A relayed message went to its agent: its sender is told it arrived, as are the copies a resend replaced. One that only
/// waits in the agent's queue is told when it is written; until then its sender hears `accepted`.
pub(super) fn landed(hooks: &dyn crate::muxbus::server_hooks::ServerHooks, mstore: &Store, owed: Option<Owed>, id: Option<&str>) {
    if id.is_some_and(|id| hooks.waits_in_a_queue(mstore, id)) {
        send_accepted(owed);
    } else {
        send_delivered(owed);
        crate::backend::jekt_receipts::resend_landed(mstore, id);
    }
}

/// The message was kept here for its agent to receive later: send its sender the `accepted` receipt (a message delivered at
/// once gets `delivered` and no `accepted`). The held row carries the receipt on, so how it ends is told too.
pub(super) fn send_accepted(owed: Option<Owed>) {
    if let Some(o) = owed {
        o.send(crate::backend::jekt_receipts::State::Accepted);
    }
}

/// A claimed message's words and what its Jekt v2 envelope proved (`backend::jekt_v2`).
pub(super) type Opened = (String, Option<crate::backend::jekt_v2::Delivery>);

/// Open the Jekt v2 envelope a claimed message's text may be: checked against the key its WAN signature was proved with, so
/// the agent reads the envelope's words and the marker shows what the envelope's signature proves. `Ok(None)` for a message
/// that is not an envelope; a message with no key to check it against gives its words and no envelope's values. `Err` for an
/// envelope that fails a check: it is not delivered.
pub(super) fn open_envelope(inj: &PendingInj, target: &str, checked: &Checked) -> Result<Option<Opened>, jekt_core::Refusal> {
    open_envelope_at(inj, target, checked, now_unix_secs())
}

/// [`open_envelope`], with its times judged as of `now`, in seconds.
fn open_envelope_at(inj: &PendingInj, target: &str, checked: &Checked, now: i64) -> Result<Option<Opened>, jekt_core::Refusal> {
    use crate::backend::jekt_v2::{self, Expect, Inbound, QuoteTie};
    // Asked here as well as at delivery: a late message gets a note in front of it before it is delivered.
    if crate::backend::contact_requests::is_contact_request(&inj.message) {
        return Err(jekt_core::Refusal::UnknownRecipient);
    }
    if !inj.message.starts_with(jekt_v2::PREFIX) {
        return Ok(None);
    }
    let verdict = &checked.wan_verdict;
    let key = verdict.agent_key.filter(|_| verdict.verified == Some(true));
    // A sender on this account is the same person: its instance, as the account's key directory has it, is the key a quote is checked against.
    let quote_tie = verdict.instance_key.as_deref().filter(|_| verdict.verified == Some(true) && inj.sender_same_account == Some(true)).map(|key| QuoteTie { key: *key, person: None });
    let seal_secret = jekt_v2::install_seal_secret();
    let expect = Expect {
        msgid: inj.wan_msg_id.as_deref().unwrap_or(""),
        source: inj.source_agent.as_deref().unwrap_or(""),
        target,
        key: key.as_ref().map(|k| &k[..]),
        now,
        window_secs: agentmux_common::jekt_windows::WAN_SIG_MAX_AGE_SECS,
        quote_tie,
        seal_secret: seal_secret.as_ref(),
    };
    match jekt_v2::open(&inj.message, &expect) {
        Inbound::Plain => Ok(None),
        Inbound::Unsigned(text) => Ok(Some((text, None))),
        Inbound::V2 { text, delivery } => Ok(Some((text, Some(delivery)))),
        Inbound::Refused(why) => Err(why),
    }
}

/// The request a claimed message is delivered as. Its envelope is checked against `polled`, the name the message was pulled
/// for and so the one it was addressed to; it goes to `target`, the name the pane has now.
pub(super) fn opened_request(inj: &PendingInj, polled: &str, target: &str, checked: &Checked, mstore: &Arc<Store>) -> Result<InjectionRequest, jekt_core::Refusal> {
    let opened = open_envelope(inj, polled, checked)?;
    Ok(request(inj, target, checked, mstore, opened.as_ref()))
}

/// Put an opened envelope's words and values on the request: what the message says, its priority, and the marker's `V=2` fields.
fn apply_opened(req: &mut InjectionRequest, opened: Option<&Opened>) {
    let Some((text, delivery)) = opened else { return };
    req.message = text.clone();
    if let Some(d) = delivery {
        req.priority = Some(d.priority.to_string());
        if d.reply == "none" {
            req.reply = Some("none".to_string());
        }
        // The envelope's signed expiry is a deadline here as the relay's is: a message held for later is dropped, and its sender told
        // `expired`, rather than delivered after it.
        if let Some(at) = d.expires.map(|secs| secs.saturating_mul(1000)) {
            req.expires_at_ms = Some(req.expires_at_ms.map_or(at, |relay| relay.min(at)));
        }
        req.v2 = Some(d.clone());
    }
}

/// The request a claimed message is delivered as, with the verdicts, its transcript-request fields and a
/// note when it was late. `opened`: what its envelope held, when it was one.
pub(super) fn request(inj: &PendingInj, target: &str, checked: &Checked, mstore: &Arc<Store>, opened: Option<&Opened>) -> InjectionRequest {
    let mut req = InjectionRequest {
        reagent_verified: checked.reagent_verified,
        reagent_expired: checked.reagent_expired,
        wan_verified: checked.wan_verdict.verified,
        wan_instance: checked.wan_verdict.instance.clone(),
        wan_reason: checked.wan_verdict.reason.map(str::to_string),
        wan_detail: checked.wan_verdict.detail.clone(),
        sender_proof: checked.wan_verdict.instance.as_ref().filter(|_| checked.wan_verdict.verified == Some(true)).and_then(|i| crate::backend::jekt_sender::wan_proof(checked.wan_store.as_deref(), &i.id, &checked.wan_row)).map(Box::new),
        ..wan_request(inj, target)
    };
    apply_opened(&mut req, opened);
    // Phase C (muxspect Phase B/C conversation visibility,
    // SPEC_JEKT_TRANSCRIPT_REQUEST_TIER_RULES_2026_08_22.md): this WAN
    // delivery path calls `Handler::inject_message` directly and never
    // goes through `server/reactive.rs::handle_reactive_inject`/HTTP at
    // all — without also resolving these two fields HERE, a
    // WAN-delivered `transcript_request` would silently skip both the
    // forced-TIER=sensitive rule and the escalate-forcing rule
    // entirely, not just get a weaker version of them.
    crate::muxbus::server_hooks::hooks().resolve_transcript_request_tier_fields(mstore, &mut req);
    // Marked only after the verdicts and the transcript-request fields have read the message as sent.
    let created_ms = inj.created_at.as_deref().and_then(delivery_status::notes::parse_created_at);
    let late = delivery_status::notes::delayed_prefix(created_ms, now_ms());
    let copy = if checked.may_be_a_copy { undecided::MAY_BE_A_COPY } else { "" };
    if !late.is_empty() || !copy.is_empty() {
        req.message = format!("{late}{copy}{}", req.message);
    }
    req
}

/// Fetch the files sent with `inj` into `req`. A relay that cannot be reached gives the claim back.
#[allow(clippy::too_many_arguments)]
pub(super) async fn attach_files(
    base: &str,
    http: &reqwest::Client,
    agent_token: &str,
    agent_id: &str,
    inj: &PendingInj,
    req: &mut InjectionRequest,
    delivered_at: &str,
    mstore: &Store,
) -> Result<(), GivenBack> {
    // Files sent with it: fetched now that the claim is ours. A relay that
    // can't be reached gives the claim back, for a retry with its files.
    if let Some(files) = inj.files.clone() {
        if let Err(e) =
            crate::muxbus::server_hooks::hooks().fetch_files(base, http, agent_token, agent_id, req, files, inj.wan_msg_id.as_deref()).await
        {
            tracing::warn!(injection_id = %inj.id, error = %e, "cloud_subscriber: files not fetched; releasing for a retry");
            release(base, http, agent_token, agent_id, &inj.id, delivered_at, mstore).await;
            return Err(GivenBack);
        }
        crate::muxbus::server_hooks::hooks().prepare_files(req).await;
    }
    Ok(())
}

/// A verified signed notice this agent already got under another delivery id: the sender signs once and may send
/// twice (a retry of a call the relay had taken), and a replay looks the same. Neither is shown: one warning names
/// both ids, and the caller delivers nothing. False for every other message.
pub(super) fn is_repeat(inj: &PendingInj, agent_id: &str, checked: &Checked) -> bool {
    let Some(delivered_as) = &checked.repeat_of else { return false };
    tracing::warn!(
        injection_id = %inj.id,
        delivered_as = %delivered_as,
        agent_id = %agent_id,
        "cloud_subscriber: a signed notice already delivered to this agent came again under another delivery id; not delivered again"
    );
    true
}

/// The review, checks or merge event `inj` makes once it is accepted (`backend::pr_flow`): only when its
/// signature verified under the trusted key and is fresh, and it was pulled for the agent it is delivered to.
pub(super) fn pr_flow(inj: &PendingInj, checked: &Checked, req: &InjectionRequest) -> Vec<crate::backend::pr_flow::Accepted> {
    pr_flow_of(inj, checked.reagent_verified == Some(true), &req.target_agent)
}

/// [`pr_flow`] for a notice whose verdict is already read as `genuine`.
fn pr_flow_of(inj: &PendingInj, genuine: bool, agent: &str) -> Vec<crate::backend::pr_flow::Accepted> {
    let notice = crate::backend::pr_flow::Notice { id: &inj.id, agent, text: &inj.message, genuine };
    crate::backend::pr_flow::accept_now(inj.flow.as_ref(), &notice)
}

/// Note a signature as seen, and the PR event the notice made, once its message is delivered.
pub(super) fn record_delivered(checked: &Checked, pr_flow: &[crate::backend::pr_flow::Accepted]) {
    crate::backend::pr_flow::note_all(pr_flow);
    if let Some((msg_id, agent, inj_id)) = &checked.reagent_delivery {
        reagent_age::record_delivered(msg_id, agent, inj_id, now_unix_secs());
    }
    if let Some(wan) = &checked.wan_store {
        crate::muxbus::wan_verify::record_delivered(wan, &checked.wan_verdict, &checked.wan_row, now_unix_secs());
    }
}

/// When the relay received `inj`, in ms: the clock every notice of a pull is ordered by.
fn made_at_ms(inj: &PendingInj) -> Option<i64> {
    inj.created_at.as_deref().and_then(delivery_status::notes::parse_created_at)
}

/// Before the notices of a pull are handled one by one: what the genuine ones say about their pull requests, so
/// each is read against the newest word on its PR (`backend::pr_latest`), whichever of them is handled first.
pub(super) fn observe_pulled(injections: &[PendingInj], claimed: &std::collections::HashSet<String>, agent_id: &str, target: &str) {
    let now = now_unix_secs();
    for inj in injections.iter().filter(|inj| claimed.contains(&inj.id)) {
        let Some(made) = made_at_ms(inj) else { continue };
        let genuine = reagent_verdict(inj, agent_id, now) == Some(true);
        crate::backend::pr_latest::observe(&pr_flow_of(inj, genuine, target), made);
    }
}

/// A review or CI notice that was out of date when it came (its PR merged, or a notice made after it named a newer
/// commit) is not delivered: it would start a turn on news the agent already has. Its events still reach the cards
/// and the map, and it is added to `set_aside` for the one note the agent gets. Whether `inj` was set aside.
pub(super) fn set_aside_if_overtaken(
    inj: &PendingInj,
    checked: &Checked,
    target: &str,
    set_aside: &mut Vec<delivery_status::notes::ExpiredItem>,
) -> bool {
    use crate::backend::pr_flow::Accepted;
    let Some(made) = made_at_ms(inj) else { return false };
    let events = pr_flow_of(inj, checked.reagent_verified == Some(true), target);
    if !crate::backend::pr_latest::overtaken(&events, made) {
        return false;
    }
    let (pr, kind) = match events.first() {
        Some(Accepted::Review(e)) => (e.pr.number, delivery_status::notes::ExpiredKind::Review),
        Some(Accepted::Checks(e)) => (e.pr.number, delivery_status::notes::ExpiredKind::Ci),
        _ => return false,
    };
    tracing::info!(injection_id = %inj.id, agent_id = %target, pr, "cloud_subscriber: a notice already overtaken by a merge or a newer commit; not delivered");
    record_delivered(checked, &events);
    set_aside.push(delivery_status::notes::ExpiredItem {
        from: inj.source_agent.clone().unwrap_or_default(),
        pr: Some(pr.to_string()),
        created_at: inj.created_at.clone(),
        kind,
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    // A signature made offline under the production `reagent-v1` key over ("msg-1", "github-consumer", "agentx",
    // 1000, "hello"): the same fixture as `server/tests/reactive/verify_reagent_signature_tests.rs`.
    const SIG: &str = "FCFjcvAzla329a39u8fFxOvRWaH1R2fUn8RsGtP9RaIbLbaS3aXgAQ7YB4ssWV5TDvAeGrwSkHfoeGi11iCPBg==";
    const SIGNED_AT: i64 = 1_000;

    fn notice(id: &str, created_at: Option<&str>, sig: &str) -> PendingInj {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "source_agent": "github-consumer",
            "message": "hello",
            "created_at": created_at,
            "reagent_sig": sig,
            "reagent_key_id": "reagent-v1",
            "reagent_msg_id": "msg-1",
            "reagent_ts_secs": SIGNED_AT,
        }))
        .unwrap()
    }

    // 1970-01-01T00:16:45Z, five seconds after the signature was made.
    const ACCEPTED: &str = "1970-01-01T00:16:45Z";

    #[test]
    fn a_notice_signed_and_accepted_together_and_delivered_twenty_minutes_later_verifies() {
        // Signed 16:46, accepted 16:46, delivered 17:06.
        assert_eq!(reagent_verdict(&notice("inj-1", Some(ACCEPTED), SIG), "agentx", SIGNED_AT + 20 * 60), Some(true));
    }

    #[test]
    fn a_relay_time_that_does_not_fit_falls_back_to_the_delivery_time_rule() {
        let late = SIGNED_AT + 20 * 60;
        // No time from the relay (an older relay).
        assert_eq!(reagent_verdict(&notice("inj-1", None, SIG), "agentx", late), Some(false));
        // Accepted in the future, or before it was signed (beyond skew).
        assert_eq!(reagent_verdict(&notice("inj-1", Some("1970-01-01T01:00:00Z"), SIG), "agentx", late), Some(false));
        assert_eq!(reagent_verdict(&notice("inj-1", Some("1970-01-01T00:00:00Z"), SIG), "agentx", late), Some(false));
        // Accepted more than ten minutes after it was signed.
        assert_eq!(reagent_verdict(&notice("inj-1", Some("1970-01-01T00:27:00Z"), SIG), "agentx", late), Some(false));
        // Fresh at delivery needs no time from the relay.
        assert_eq!(reagent_verdict(&notice("inj-1", None, SIG), "agentx", SIGNED_AT + 60), Some(true));
    }

    #[test]
    fn a_notice_past_the_longest_hold_is_not_trusted_whatever_the_relay_says() {
        let at_the_end = SIGNED_AT + agentmux_common::jekt_windows::SIG_MAX_HOLD_SECS;
        assert_eq!(reagent_verdict(&notice("inj-1", Some(ACCEPTED), SIG), "agentx", at_the_end), Some(true));
        assert_eq!(reagent_verdict(&notice("inj-1", Some(ACCEPTED), SIG), "agentx", at_the_end + 1), Some(false));
    }

    #[test]
    fn a_genuine_signature_that_fails_only_the_age_rules_is_expired_not_invalid() {
        let late = SIGNED_AT + 20 * 60;
        // No time from the relay: past the delivery-time window, signature genuine. Still `Some(false)`, so still
        // sensitive and stopped; only the label differs.
        let held = notice("inj-1", None, SIG);
        assert_eq!(reagent_verdict(&held, "agentx", late), Some(false));
        assert!(reagent_expired(&held, "agentx", late));
        // Past the longest hold, whatever the relay says.
        assert!(reagent_expired(&notice("inj-1", Some(ACCEPTED), SIG), "agentx", SIGNED_AT + agentmux_common::jekt_windows::SIG_MAX_HOLD_SECS + 1));
        // Not expired: it verifies, or its signature is not genuine, or it carries none.
        assert!(!reagent_expired(&notice("inj-1", Some(ACCEPTED), SIG), "agentx", late));
        assert!(!reagent_expired(&notice("inj-1", None, "AAAA"), "agentx", late));
        assert!(!reagent_expired(&notice("inj-1", None, SIG), "agenty", late));
        let mut unsigned = notice("inj-1", None, SIG);
        unsigned.reagent_sig = None;
        assert!(!reagent_expired(&unsigned, "agentx", late));
    }

    #[test]
    fn a_second_copy_of_a_delivered_signed_message_still_verifies_and_is_dropped_not_shown_as_forged() {
        let now = SIGNED_AT + 20 * 60;
        // Not delivered yet: neither copy is a repeat, so a first attempt that never reached the agent does not
        // use up its retry.
        assert_eq!(reagent_age::delivered_under_another("msg-1", "agentx", "inj-retry", now), None);
        // The first copy is delivered.
        assert_eq!(reagent_verdict(&notice("inj-first", Some(ACCEPTED), SIG), "agentx", now), Some(true));
        reagent_age::record_delivered("msg-1", "agentx", "inj-first", now);
        // The second, under another delivery id: still a genuine signature, and a repeat of the first.
        assert_eq!(reagent_verdict(&notice("inj-retry", Some(ACCEPTED), SIG), "agentx", now + 10), Some(true));
        assert_eq!(reagent_age::delivered_under_another("msg-1", "agentx", "inj-retry", now + 10).as_deref(), Some("inj-first"));
        // The same delivery claimed again (a release and re-claim) is not.
        assert_eq!(reagent_age::delivered_under_another("msg-1", "agentx", "inj-first", now + 10), None);
        // Another recipient of the same signed id is not.
        assert_eq!(reagent_age::delivered_under_another("msg-1", "agenty", "inj-retry", now + 10), None);
    }

    fn flow_notice(message: &str, flow: serde_json::Value) -> PendingInj {
        serde_json::from_value(serde_json::json!({ "id": "inj-1", "source_agent": "github-consumer", "message": message, "flow": flow })).unwrap()
    }

    #[test]
    fn a_flow_object_of_any_shape_parses_and_is_applied_only_to_a_genuine_notice_about_its_pr() {
        let object = serde_json::json!({ "kind": "checks", "repo_id": 9, "pr": 64, "state": "failing", "head": "abcdef0" });
        let text = "[ci failed] PR #64: a title";
        // The pull still parses when the object is a shape this build does not know.
        for odd in [serde_json::json!("x"), serde_json::json!([1, 2]), serde_json::json!(null), serde_json::json!({ "kind": 3 })] {
            assert!(pr_flow_of(&flow_notice(text, odd), true, "lazo").is_empty());
        }
        assert_eq!(pr_flow_of(&flow_notice(text, object.clone()), true, "lazo").len(), 1);
        // A forged, stale or unsigned notice (not `Some(true)`) shows nothing.
        assert!(pr_flow_of(&flow_notice(text, object.clone()), false, "lazo").is_empty());
        // Another PR's number in the signed text, or none in its first line: nothing.
        assert!(pr_flow_of(&flow_notice("[ci failed] PR #65: a title", object.clone()), true, "lazo").is_empty());
        assert!(pr_flow_of(&flow_notice("hello", object), true, "lazo").is_empty());
        // A row with no object at all (an older relay, or a notice with no state) is an ordinary notice.
        let plain: PendingInj = serde_json::from_value(serde_json::json!({ "id": "inj-1", "message": text })).unwrap();
        assert!(plain.flow.is_none() && pr_flow_of(&plain, true, "lazo").is_empty());
    }

    #[test]
    fn a_bad_or_missing_signature_is_judged_exactly_as_before() {
        let now = SIGNED_AT + 20 * 60;
        // Wrong signature: present and failing.
        assert_eq!(reagent_verdict(&notice("inj-1", Some(ACCEPTED), "AAAA"), "agentx", now), Some(false));
        // Another agent's target: the signature covers who it was for.
        assert_eq!(reagent_verdict(&notice("inj-1", Some(ACCEPTED), SIG), "agenty", now), Some(false));
        // No signature at all is no verdict.
        let mut unsigned = notice("inj-1", Some(ACCEPTED), SIG);
        unsigned.reagent_sig = None;
        assert_eq!(reagent_verdict(&unsigned, "agentx", now), None);
    }

    fn checked(genuine: bool) -> Checked {
        Checked {
            reagent_verified: Some(genuine),
            reagent_expired: false,
            reagent_delivery: None,
            repeat_of: None,
            wan_row: Default::default(),
            wan_store: None,
            wan_verdict: Default::default(),
            may_be_a_copy: false,
        }
    }

    const SENDER_SEED: [u8; 32] = [5; 32];
    const INSTANCE: &str = "abcdefghijklmnopqrstuvwxyz";

    fn sender_key() -> [u8; 32] {
        ed25519_dalek::SigningKey::from_bytes(&SENDER_SEED).verifying_key().to_bytes()
    }

    /// A claimed message whose text is a Jekt v2 envelope from `beeb` to `lazo`, made now.
    fn enveloped(text: &str) -> PendingInj {
        enveloped_ago(text, 0, None)
    }

    /// [`enveloped`], made `ago` seconds ago and good for `expires_in`.
    fn enveloped_ago(text: &str, ago: i64, expires_in: Option<u64>) -> PendingInj {
        let out = crate::backend::jekt_v2::Outgoing {
            msgid: "msg-0001-abcd",
            source: "beeb",
            target: "lazo",
            instance_id: INSTANCE,
            created: now_unix_secs() - ago,
            text,
            priority: Some("urgent"),
            terms: crate::backend::jekt_v2::Terms { reply: Some("none"), expires_in, ..Default::default() },
            in_reply_to: None,
        };
        let wire = crate::backend::jekt_v2::wrap(&out, &SENDER_SEED).unwrap();
        serde_json::from_value(serde_json::json!({ "id": "inj-1", "source_agent": "beeb", "message": wire, "wan_msg_id": "msg-0001-abcd" })).unwrap()
    }

    fn proved(verified: Option<bool>, key: Option<[u8; 32]>) -> Checked {
        let mut c = checked(false);
        c.wan_verdict = crate::muxbus::wan_verify::WanVerdict { verified, agent_key: key, ..Default::default() };
        c
    }

    #[test]
    fn an_envelope_from_a_sender_whose_wan_signature_verified_is_opened_and_its_values_are_proved() {
        let inj = enveloped("the plan, as written");
        let (text, delivery) = open_envelope(&inj, "lazo", &proved(Some(true), Some(sender_key()))).unwrap().unwrap();
        assert_eq!(text, "the plan, as written");
        let delivery = delivery.expect("a checked envelope proves its values");
        assert_eq!((delivery.priority, delivery.reply), ("urgent", "none"));
        let mut req = InjectionRequest { message: inj.message.clone(), ..Default::default() };
        apply_opened(&mut req, Some(&(text, Some(delivery))));
        assert_eq!((req.message.as_str(), req.priority.as_deref(), req.reply.as_deref()), ("the plan, as written", Some("urgent"), Some("none")));
        assert!(req.v2.is_some());
    }

    #[test]
    fn an_envelope_with_no_verified_key_is_unwrapped_to_its_words_and_proves_nothing() {
        let inj = enveloped("hello");
        for checked in [proved(None, None), proved(Some(false), None), proved(Some(false), Some(sender_key()))] {
            let (text, delivery) = open_envelope(&inj, "lazo", &checked).unwrap().unwrap();
            assert_eq!((text.as_str(), delivery), ("hello", None));
        }
    }

    #[test]
    fn an_envelope_to_a_former_name_is_delivered_to_the_name_the_pane_has_now() {
        let inj = enveloped("sent to the old name");
        let mstore = Arc::new(Store::open_in_memory().unwrap());
        let checked = proved(Some(true), Some(sender_key()));
        let req = opened_request(&inj, "lazo", "lazo-renamed", &checked, &mstore).unwrap();
        assert_eq!((req.target_agent.as_str(), req.message.as_str()), ("lazo-renamed", "sent to the old name"));
        assert!(req.v2.is_some());
        // Its receipt goes out under the name the sender wrote to: from any other, the sender drops it.
        assert_eq!(owed_receipt(&req).map(|owed| owed.from).as_deref(), Some("lazo"));
        // Addressed to another name than the one it was pulled for: refused as before.
        assert_eq!(opened_request(&inj, "someone", "lazo", &checked, &mstore).unwrap_err(), jekt_core::Refusal::Malformed);
    }

    #[test]
    fn a_contact_request_is_not_delivered_however_the_relay_carries_it() {
        let request = r#"{"envelope":{"contact":{"type":"request"}},"sig":{}}"#;
        for message in [request.to_string(), format!("{}{request}", crate::backend::jekt_v2::PREFIX)] {
            let mut inj = enveloped("hello");
            inj.message = message;
            assert_eq!(open_envelope(&inj, "lazo", &proved(Some(true), Some(sender_key()))).unwrap_err(), jekt_core::Refusal::UnknownRecipient);
        }
    }

    #[test]
    fn an_envelope_that_fails_a_check_is_refused() {
        use jekt_core::Refusal;
        let inj = enveloped("hello");
        // Signed by another key than the one the WAN signature proved.
        let other = ed25519_dalek::SigningKey::from_bytes(&[6; 32]).verifying_key().to_bytes();
        assert_eq!(open_envelope(&inj, "lazo", &proved(Some(true), Some(other))).unwrap_err(), Refusal::SignatureInvalid);
        // Not the message id the transport carries, or not for this agent.
        let mut other_id = enveloped("hello");
        other_id.wan_msg_id = Some("msg-9999-wxyz".into());
        assert_eq!(open_envelope(&other_id, "lazo", &proved(Some(true), Some(sender_key()))).unwrap_err(), Refusal::Malformed);
        assert_eq!(open_envelope(&inj, "someone", &proved(Some(true), Some(sender_key()))).unwrap_err(), Refusal::Malformed);
    }

    #[test]
    fn a_signed_envelope_past_its_deadline_is_refused_and_its_sender_can_still_be_told() {
        let (late, proven) = (enveloped_ago("hello", 600, Some(60)), proved(Some(true), Some(sender_key())));
        assert_eq!(open_envelope(&late, "lazo", &proven).unwrap_err(), jekt_core::Refusal::Expired);
        let owed = owed_when_expired(&late, "lazo", &proven).expect("it asked for a receipt");
        assert_eq!((owed.msg.as_str(), owed.from.as_str(), owed.to.as_str()), ("msg-0001-abcd", "lazo", "beeb"));
        let other = ed25519_dalek::SigningKey::from_bytes(&[6; 32]).verifying_key().to_bytes();
        assert!(owed_when_expired(&late, "lazo", &proved(Some(true), Some(other))).is_none(), "nothing is told for one that is not proven");
    }

    #[test]
    fn a_message_that_is_not_an_envelope_is_left_as_it_is() {
        let plain: PendingInj = serde_json::from_value(serde_json::json!({ "id": "inj-2", "message": "hello" })).unwrap();
        assert!(open_envelope(&plain, "lazo", &proved(Some(true), Some(sender_key()))).unwrap().is_none());
    }

    fn pr_notice(id: &str, text: &str, flow: serde_json::Value, created_at: &str) -> PendingInj {
        serde_json::from_value(serde_json::json!({
            "id": id, "source_agent": "github-consumer", "message": text, "flow": flow, "created_at": created_at,
        }))
        .unwrap()
    }

    #[test]
    fn a_ci_notice_a_merge_came_after_is_set_aside_and_the_merge_notice_is_not() {
        let ci = pr_notice(
            "ci",
            "[ci passed] PR #8001: t",
            serde_json::json!({ "kind": "checks", "repo_id": 7001, "pr": 8001, "state": "passing", "head": "abcdef0" }),
            "2026-12-07T10:00:00Z",
        );
        let merged = pr_notice(
            "merge",
            "[merged] PR #8001: t",
            serde_json::json!({ "kind": "merge", "repo_id": 7001, "pr": 8001, "state": "merged" }),
            "2026-12-07T10:00:30Z",
        );
        // `observe_pulled` reads the signature itself, which no test notice carries: observe as a genuine pull would.
        for inj in [&ci, &merged] {
            crate::backend::pr_latest::observe(&pr_flow_of(inj, true, "lazo"), made_at_ms(inj).unwrap());
        }
        let mut set_aside = Vec::new();
        assert!(set_aside_if_overtaken(&ci, &checked(true), "lazo", &mut set_aside));
        assert!(!set_aside_if_overtaken(&merged, &checked(true), "lazo", &mut set_aside));
        assert_eq!(set_aside.len(), 1);
        assert_eq!((set_aside[0].pr.as_deref(), set_aside[0].kind), (Some("8001"), delivery_status::notes::ExpiredKind::Ci));
    }

    #[test]
    fn a_notice_that_did_not_verify_or_has_no_time_is_never_set_aside() {
        let text = "[ci passed] PR #8002: t";
        let flow = serde_json::json!({ "kind": "checks", "repo_id": 7001, "pr": 8002, "state": "passing", "head": "abcdef0" });
        let merge = serde_json::json!({ "kind": "merge", "repo_id": 7001, "pr": 8002, "state": "merged" });
        let ci = pr_notice("ci", text, flow.clone(), "2026-12-07T10:00:00Z");
        let merged = pr_notice("merge", "[merged] PR #8002: t", merge, "2026-12-07T10:00:30Z");
        crate::backend::pr_latest::observe(&pr_flow_of(&merged, true, "lazo"), made_at_ms(&merged).unwrap());
        let mut set_aside = Vec::new();
        assert!(!set_aside_if_overtaken(&ci, &checked(false), "lazo", &mut set_aside), "forged or unsigned: shown as before");
        let undated: PendingInj = serde_json::from_value(serde_json::json!({ "id": "x", "message": text, "flow": flow })).unwrap();
        assert!(!set_aside_if_overtaken(&undated, &checked(true), "lazo", &mut set_aside));
        assert!(set_aside.is_empty());
    }

    fn arrived(asked: bool, text: &str, from: Option<&str>) -> InjectionRequest {
        use crate::backend::jekt_v2::{Delivery, Due};
        InjectionRequest {
            target_agent: "lazo".into(),
            source_agent: from.map(str::to_string),
            message: text.into(),
            delivery_tier: Some("wan".into()),
            v2: Some(Delivery {
                chain: None,
                kind: "work",
                reply: "optional",
                priority: "normal",
                expires: None,
                due: asked.then(|| Box::new(Due { msg: "msg-owed-0001".into(), env: "hash".into(), digest: "digest".into(), to: "lazo".into() })),
                quote: None,
                order: None, service: None,
            }),
            ..Default::default()
        }
    }

    #[test]
    fn a_receipt_is_owed_for_a_relayed_message_only_when_its_envelope_asked_and_names_a_sender() {
        let owed = owed_receipt(&arrived(true, "hello", Some("beeb"))).unwrap();
        assert_eq!((owed.msg.as_str(), owed.env.as_str(), owed.from.as_str(), owed.to.as_str()), ("msg-owed-0001", "hash", "lazo", "beeb"));
        assert!(owed_receipt(&arrived(false, "hello", Some("beeb"))).is_none(), "the sender did not ask");
        assert!(owed_receipt(&arrived(true, "hello", None)).is_none(), "no sender to answer");
        let text = format!("{}x", crate::backend::jekt_receipts::PREFIX);
        assert!(owed_receipt(&arrived(true, &text, Some("beeb"))).is_none(), "no receipt for a receipt");
        assert!(owed_receipt(&InjectionRequest { source_agent: Some("beeb".into()), ..Default::default() }).is_none(), "a version 1 message");
    }

    #[test]
    fn an_envelopes_expiry_is_the_requests_deadline_and_the_earlier_of_it_and_the_relays_wins() {
        let opened = |expires| Some((String::from("hello"), Some(crate::backend::jekt_v2::Delivery { expires, ..arrived(true, "hello", Some("beeb")).v2.unwrap() })));
        let mut req = InjectionRequest::default();
        apply_opened(&mut req, opened(Some(1_796_000_900)).as_ref());
        assert_eq!(req.expires_at_ms, Some(1_796_000_900_000), "the envelope's seconds, in milliseconds");
        let mut req = InjectionRequest { expires_at_ms: Some(1_796_000_500_000), ..Default::default() };
        apply_opened(&mut req, opened(Some(1_796_000_900)).as_ref());
        assert_eq!(req.expires_at_ms, Some(1_796_000_500_000), "the relay's own deadline is earlier");
        let mut req = InjectionRequest { expires_at_ms: Some(1_796_001_500_000), ..Default::default() };
        apply_opened(&mut req, opened(Some(1_796_000_900)).as_ref());
        assert_eq!(req.expires_at_ms, Some(1_796_000_900_000), "the envelope's is earlier");
        let mut req = InjectionRequest { expires_at_ms: Some(7), ..Default::default() };
        apply_opened(&mut req, opened(None).as_ref());
        assert_eq!(req.expires_at_ms, Some(7), "an envelope with no expiry changes nothing");
    }

    #[test]
    fn the_receipt_made_for_a_relayed_message_goes_from_its_agent_to_its_sender_and_wants_no_answer() {
        let out = crate::backend::jekt_receipts::request("lazo", "beeb", "line".into());
        assert_eq!((out.source_agent.as_deref(), out.target_agent.as_str(), out.message.as_str()), (Some("lazo"), "beeb", "line"));
        assert_eq!((out.reply.as_deref(), out.delivery_tier.as_deref()), (Some("none"), Some("host")));
    }
}
