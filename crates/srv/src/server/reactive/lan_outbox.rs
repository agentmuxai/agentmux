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
        if body.get("held").and_then(|h| h.as_bool()) == Some(true) {
            return;
        }
        jekt_outbox::refused(msg, body.get("refused_reason").and_then(|r| r.as_str()), now_unix_secs());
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
    let Some((url, auth_key)) = state.lan_discovery.find_agent_all(&req.target_agent, &state.http_client).await.into_iter().next() else {
        jekt_outbox::postpone(msg, now + PEER_ABSENT_RETRY_SECS, now);
        return;
    };
    let Some(again) = lan_v2::wrap_again(state, row, req.clone()) else {
        tracing::warn!(msg, "a message in the outbox can no longer be put in an envelope; it is ended");
        jekt_outbox::ended(msg, now);
        return;
    };
    let signed = lan_v2::sign_and_log(&state.mstore, &row.caller_uid, again, &url);
    let peer = ForwardPeer {
        url: &url,
        auth_key: &auth_key,
        kind: "lan-peer",
        channel: None,
        trust: EchoTrust { delivery_tier: "lan", sig_verified: None, reagent_verified: None, lan_verified: req.lan_verified, channel_verified: req.channel_verified },
    };
    let outcome = forward_inject_to_peer(state, &req, &signed, peer).await;
    match &outcome {
        ForwardOutcome::Stale | ForwardOutcome::NoAnswer => state.lan_discovery.evict_agent(&req.target_agent),
        ForwardOutcome::Refused(_) => end_if_refused(&signed, &outcome),
        _ => {}
    }
    tracing::info!(msg, attempt = row.state.attempts + 1, answered = matches!(outcome, ForwardOutcome::Delivered(_)), "a message in the outbox was sent again");
    jekt_outbox::changed(msg, now_unix_secs());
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
    fn a_refusal_settles_the_message_and_a_peer_that_kept_it_has_not_refused() {
        let held = sent("outbox-held-1");
        end_if_refused(&held, &ForwardOutcome::Refused(serde_json::json!({ "held": true, "refused_reason": "agent_stopped" })));
        assert!(jekt_receipts::state_of("outbox-held-1").is_none(), "the peer's own receipt says what became of it");
        let refused = sent("outbox-refused-1");
        end_if_refused(&refused, &ForwardOutcome::Refused(serde_json::json!({ "refused_reason": "jekt_v2_not_permitted" })));
        let kept = jekt_receipts::state_of("outbox-refused-1").unwrap();
        assert_eq!((kept.state, kept.reason.as_deref()), (jekt_receipts::State::Refused, Some("not_permitted")));
        let files = sent("outbox-files-1");
        end_if_refused(&files, &ForwardOutcome::Refused(serde_json::json!({ "files_refused": true })));
        assert_eq!(jekt_receipts::state_of("outbox-files-1").unwrap().reason, None, "no reason is made up");
        let answered = sent("outbox-ok-1");
        end_if_refused(&answered, &ForwardOutcome::Stale);
        assert!(jekt_receipts::state_of("outbox-ok-1").is_none());
    }
}
