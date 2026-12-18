// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Sending a message again (Jekt 2.1, section 4.2): a Jekt v2 message to a LAN peer is kept in the outbox
//! (`backend::jekt_outbox`) as it was sent, and this loop makes the next attempt when its delay has passed and no receipt has
//! settled it: the same id, the same words, a new `created` and `attempt`, and a new signature (`lan_v2::wrap_again`). A message
//! that ends with nothing learned is told to its sending agent once (`gave up`).
//!
//! One sender for a message: while a message is in the outbox the hold for a silent or down peer (`peer_hold`) leaves it alone.

use std::time::Duration;

use super::*;
use crate::backend::jekt_outbox::{self, Row, Step};

/// How often the outbox is looked at, and how many entries one look takes up.
const EVERY: Duration = Duration::from_secs(5);
const PER_PASS: usize = 8;
/// A message whose peer is not on the LAN now is asked about again after this many seconds, and no attempt is counted.
const PEER_ABSENT_RETRY_SECS: i64 = 30;

/// Look at the outbox every few seconds. Installed after `AppState` exists.
pub(crate) fn install(state: &AppState) {
    let state = state.clone();
    tokio::spawn(async move {
        loop {
            pass(&state).await;
            tokio::time::sleep(EVERY).await;
        }
    });
}

/// One look: what is due is sent again, ended, or looked at again later.
pub(crate) async fn pass(state: &AppState) {
    let now = now_unix_secs();
    let rows = tokio::task::spawn_blocking(move || jekt_outbox::due(now, PER_PASS)).await.unwrap_or_default();
    for row in rows {
        settle(state, &row, now).await;
    }
}

async fn settle(state: &AppState, row: &Row, now: i64) {
    let msg = row.state.msg.as_str();
    match jekt_outbox::step(msg, now) {
        Step::Send => send_again(state, row, now).await,
        Step::Wait | Step::Done => jekt_outbox::changed(msg, now),
        Step::End(how) => {
            tracing::info!(msg, how, "a Jekt v2 message ended with no receipt that settled it");
            crate::backend::jekt_receipts::tell_ended(&crate::backend::reactive::get_global_handler(), msg, how);
            jekt_outbox::ended(msg, now);
        }
    }
}

/// A refusal of an attempt of `sent` (this machine's own, or the peer's in its answer) ends the message: no receipt will come for it,
/// so it is not sent again. A peer that kept the message (`held`) has not refused it: it sends the receipt itself.
fn end_if_refused(sent: &InjectionRequest, outcome: &ForwardOutcome) {
    if let (ForwardOutcome::Refused(body), Some(msg)) = (outcome, sent.request_id.as_deref()) {
        let reason = body.get("refused_reason").and_then(|r| r.as_str());
        // A full receiver (`busy`) has said nothing about the message: it stays on its schedule, as a `busy` receipt leaves it.
        if body.get("held").and_then(|h| h.as_bool()) == Some(true) || matches!(reason, Some("busy" | "jekt_v2_busy")) {
            return;
        }
        jekt_outbox::refused(msg, reason, now_unix_secs());
    }
}

/// What came of the first attempt of `sent`: it is ended when refused. True when the peer gave no answer.
pub(super) fn first_attempt_ended_or_silent(sent: &InjectionRequest, outcome: &ForwardOutcome) -> bool {
    end_if_refused(sent, outcome);
    matches!(outcome, ForwardOutcome::NoAnswer)
}

/// The next attempt of `row`, to the peer that has its agent now. Nothing is counted when the peer is not found.
async fn send_again(state: &AppState, row: &Row, now: i64) {
    let msg = row.state.msg.as_str();
    let Ok(req) = serde_json::from_str::<InjectionRequest>(&row.request) else {
        tracing::warn!(msg, "an outbox row could not be read; it is ended");
        jekt_outbox::ended(msg, now);
        return;
    };
    let candidates = state.lan_discovery.find_agent_all(&req.target_agent, &state.http_client).await;
    if candidates.is_empty() {
        jekt_outbox::postpone(msg, now + PEER_ABSENT_RETRY_SECS, now);
        return;
    }
    // As the first attempt does: an AgentMux this one is not paired with is passed over for another that has the agent.
    let mut unpaired = None;
    for (url, auth_key) in candidates {
        let Some((signed, outcome)) = try_candidate(state, row, &req, &url, &auth_key).await else {
            tracing::warn!(msg, "a message in the outbox can no longer be put in an envelope; it is ended");
            jekt_outbox::ended(msg, now);
            return;
        };
        if matches!(&outcome, ForwardOutcome::Refused(b) if b.get("refused_reason").and_then(|r| r.as_str()) == Some("not_paired")) {
            unpaired = Some((signed, outcome));
            continue;
        }
        match &outcome {
            ForwardOutcome::Stale | ForwardOutcome::NoAnswer => state.lan_discovery.evict_agent(&req.target_agent),
            ForwardOutcome::Refused(_) => end_if_refused(&signed, &outcome),
            _ => {}
        }
        unpaired = None;
        tracing::info!(msg, attempt = row.state.attempts + 1, answered = matches!(outcome, ForwardOutcome::Delivered(_)), "a message in the outbox was sent again");
        break;
    }
    if let Some((signed, outcome)) = unpaired {
        end_if_refused(&signed, &outcome);
    }
    jekt_outbox::changed(msg, now_unix_secs());
}

/// One attempt of `row` to the peer at `url`: the envelope as sent, and what came of it. `None` when it can no longer be made.
async fn try_candidate(state: &AppState, row: &Row, req: &InjectionRequest, url: &str, auth_key: &str) -> Option<(InjectionRequest, ForwardOutcome)> {
    let again = lan_v2::wrap_again(state, row, req.clone())?;
    let signed = lan_v2::sign_and_log(&state.mstore, &row.caller_uid, again, url);
    let peer = ForwardPeer {
        url,
        auth_key,
        kind: "lan-peer",
        channel: None,
        trust: EchoTrust { delivery_tier: "lan", sig_verified: None, reagent_verified: None, lan_verified: req.lan_verified, channel_verified: req.channel_verified },
    };
    let outcome = forward_inject_to_peer(state, req, &signed, peer).await;
    Some((signed, outcome))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::jekt_receipts;

    fn sent(msg: &str) -> InjectionRequest {
        jekt_receipts::record(msg, "hash-1", "beeb", "parlo", None, 1_790_000_000);
        jekt_receipts::put_in_outbox(msg, 1_790_086_400, true, 0);
        InjectionRequest { request_id: Some(msg.to_string()), ..Default::default() }
    }

    #[test]
    fn a_message_a_full_outbox_will_not_take_is_refused_to_its_sender_and_the_search_ends() {
        let req = InjectionRequest { request_id: Some("outbox-full-1".to_string()), ..Default::default() };
        let body = lan_v2::refusal(&req, &("outbox_full", "full".to_string()));
        assert!(crate::server::jekt_hold::peer_refused(&body), "no other candidate would change it");
        assert_eq!((body["refused_reason"].as_str(), body["request_id"].as_str(), body["success"].as_bool()), (Some("outbox_full"), Some("outbox-full-1"), Some(false)));
        end_if_refused(&req, &ForwardOutcome::Refused(body)); // no row and no ledger entry: nothing to settle
        assert!(jekt_receipts::state_of("outbox-full-1").is_none());
    }

    #[test]
    fn a_refusal_settles_the_message_and_a_peer_that_kept_it_has_not_refused() {
        let held = sent("outbox-held-1");
        end_if_refused(&held, &ForwardOutcome::Refused(serde_json::json!({ "held": true, "refused_reason": "agent_stopped" })));
        assert!(jekt_receipts::state_of("outbox-held-1").is_none(), "the peer's own receipt says what became of it");
        let refused = sent("outbox-refused-1");
        end_if_refused(&refused, &ForwardOutcome::Refused(serde_json::json!({ "refused_reason": "jekt_v2_not_permitted" })));
        let kept = jekt_receipts::state_of("outbox-refused-1").unwrap();
        assert_eq!((kept.state, kept.reason.as_deref()), (jekt_receipts::State::Refused, Some("not_permitted")));
        let full = sent("outbox-busy-1");
        end_if_refused(&full, &ForwardOutcome::Refused(serde_json::json!({ "refused_reason": "jekt_v2_busy" })));
        assert!(jekt_receipts::state_of("outbox-busy-1").is_none(), "a full receiver leaves the message on its schedule");
        let files = sent("outbox-files-1");
        end_if_refused(&files, &ForwardOutcome::Refused(serde_json::json!({ "files_refused": true })));
        assert_eq!(jekt_receipts::state_of("outbox-files-1").unwrap().reason, None, "no reason is made up");
        let answered = sent("outbox-ok-1");
        end_if_refused(&answered, &ForwardOutcome::Stale);
        assert!(jekt_receipts::state_of("outbox-ok-1").is_none());
    }
}
