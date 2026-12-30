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

/// How long past its end a message's note is still tried for a sender that is not here.
const TELL_FOR_SECS: i64 = 24 * 60 * 60;

async fn settle(state: &AppState, row: &Row, now: i64) {
    let msg = row.state.msg.as_str();
    if let Some(how) = row.tell.as_deref() {
        return tell_owed(row, how, now);
    }
    match jekt_outbox::step(msg, now) {
        Step::Send => send_again(state, row, now).await,
        Step::Wait | Step::Done => jekt_outbox::changed(msg, now),
        Step::End(how) => {
            tracing::info!(msg, how, "a Jekt v2 message ended with no receipt that settled it");
            tell_then_end(row, how, now);
        }
    }
}

/// The note `row` still owes its sender. A receipt may have come since it was owed: a message since delivered has nothing to tell,
/// and one refused or expired is told with that receipt's own note.
fn tell_owed(row: &Row, how: &str, now: i64) {
    use crate::backend::jekt_receipts::{state_of, State};
    let msg = row.state.msg.as_str();
    match state_of(msg).map(|kept| kept.state) {
        Some(State::Delivered) => jekt_outbox::ended(msg, now),
        Some(State::Refused | State::Expired) => tell_then_end(row, "refused", now),
        _ => tell_then_end(row, how, now),
    }
}

/// Tell the sending agent `how` the message of `row` ended, and end the row. A sender that is not here is told at a later pass.
fn tell_then_end(row: &Row, how: &str, now: i64) {
    let msg = row.state.msg.as_str();
    let told = crate::backend::jekt_receipts::tell_ended(&crate::backend::reactive::get_global_handler(), msg, how);
    if told || now >= row.state.expires.saturating_add(TELL_FOR_SECS) {
        jekt_outbox::ended(msg, now);
    } else {
        jekt_outbox::owe_note(msg, how, now);
    }
}

/// A refusal of an attempt of `sent` (this machine's own, or the peer's in its answer) ends the message: no receipt will come for it,
/// so it is not sent again. A peer that kept the message (`held`) has not refused it: it sends the receipt itself. True when this
/// refusal is the message's verdict.
fn end_if_refused(sent: &InjectionRequest, outcome: &ForwardOutcome) -> bool {
    if let (ForwardOutcome::Refused(body), Some(msg)) = (outcome, sent.request_id.as_deref()) {
        let reason = body.get("refused_reason").and_then(|r| r.as_str());
        // A full receiver (`busy`) has said nothing about the message: it stays on its schedule, as a `busy` receipt leaves it.
        if body.get("held").and_then(|h| h.as_bool()) == Some(true) || matches!(reason, Some("busy" | "jekt_v2_busy")) {
            return false;
        }
        return jekt_outbox::refused(msg, reason, now_unix_secs());
    }
    false
}

/// Whether a peer's answer to an attempt says it delivered the message to its agent: `success`, not held, and for the answer to a
/// copy (it already had the message) only when it says `delivered`. A refusal, a held message, a receipt, an unsure copy answer and
/// the relay's "queued" answer (a peer that sent the message on to the cloud relay: no receiver has it yet) say nothing of the kind.
pub(super) fn answered_as_delivered(body: &serde_json::Value) -> bool {
    let said = |key: &str| body.get(key).and_then(|v| v.as_bool());
    said("success") == Some(true)
        && body.get("lan_peers").is_none()
        && said("held") != Some(true)
        && said("receipt") != Some(true)
        && match body.get("copy_answer").and_then(|v| v.as_str()) {
            None => said("copy") != Some(true),
            Some(answer) => answer == "delivered",
        }
}

/// An attempt of `sent` that its peer answered as delivered settles the message as `delivered (probably)`: the peer that has the
/// agent said so itself, and a receipt, which a peer may never get back to this machine, would only say it again. Nothing is sent
/// again after it. A verdict a receipt gave (a terminal one) is never replaced.
fn settle_if_answered_delivered(sent: &InjectionRequest, outcome: &ForwardOutcome) {
    let (ForwardOutcome::Delivered(body), Some(msg)) = (outcome, sent.request_id.as_deref()) else { return };
    if answered_as_delivered(body) && crate::backend::jekt_receipts::delivered_here(msg, now_unix_secs()) {
        tracing::info!(msg, "a Jekt v2 message was answered as delivered by its peer: settled without a receipt");
        jekt_outbox::changed(msg, now_unix_secs());
    }
}

/// What came of the first attempt of `sent`: it is ended when refused, and settled when answered as delivered. True when the peer
/// gave no answer.
pub(super) fn first_attempt_ended_or_silent(sent: &InjectionRequest, outcome: &ForwardOutcome) -> bool {
    end_if_refused(sent, outcome);
    settle_if_answered_delivered(sent, outcome);
    matches!(outcome, ForwardOutcome::NoAnswer)
}

/// The next attempt of `row`, to the peer that has its agent now. Nothing is counted when the peer is not found.
async fn send_again(state: &AppState, row: &Row, now: i64) {
    let msg = row.state.msg.as_str();
    let Ok(req) = serde_json::from_str::<InjectionRequest>(&row.request) else {
        tracing::warn!(msg, "an outbox row could not be read; it is ended");
        tell_then_end(row, "gave up", now);
        return;
    };
    let candidates = state.lan_discovery.find_agent_all(&req.target_agent, &state.local_http_client).await;
    if candidates.is_empty() {
        jekt_outbox::postpone(msg, now + PEER_ABSENT_RETRY_SECS, now);
        return;
    }
    // As the first attempt does: an AgentMux this one is not paired with is passed over for another that has the agent.
    let mut unpaired = None;
    let mut refused = false;
    for (url, auth_key) in candidates {
        let Some((signed, outcome)) = try_candidate(state, row, &req, &url, &auth_key).await else {
            tracing::warn!(msg, "a message in the outbox can no longer be put in an envelope; it is ended");
            tell_then_end(row, "gave up", now);
            return;
        };
        if matches!(&outcome, ForwardOutcome::Refused(b) if b.get("refused_reason").and_then(|r| r.as_str()) == Some("not_paired")) {
            unpaired = Some((signed, outcome));
            continue;
        }
        match &outcome {
            ForwardOutcome::Stale | ForwardOutcome::NoAnswer => state.lan_discovery.evict_agent(&req.target_agent),
            ForwardOutcome::Refused(_) => refused = end_if_refused(&signed, &outcome),
            ForwardOutcome::Delivered(_) => settle_if_answered_delivered(&signed, &outcome),
            _ => {}
        }
        unpaired = None;
        tracing::info!(msg, attempt = row.state.attempts + 1, answered = matches!(outcome, ForwardOutcome::Delivered(_)), "a message in the outbox was sent again");
        break;
    }
    if let Some((signed, outcome)) = unpaired {
        refused = end_if_refused(&signed, &outcome);
    }
    // The first attempt's refusal is the answer the agent got; a later one's reaches it only as a note.
    if refused {
        tell_then_end(row, "refused", now);
    } else {
        jekt_outbox::changed(msg, now_unix_secs());
    }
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
        trust: EchoTrust { delivery_tier: "lan", sig_verified: None, reagent_verified: None, lan_verified: req.lan_verified, channel_verified: req.channel_verified, person: None },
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

    /// A row of `from`'s message `msg` that still owes its sender the note `gave up`.
    fn owing(msg: &str, from: &str) -> Row {
        jekt_receipts::record(msg, "hash-1", from, "quill", None, 1_790_000_000);
        jekt_receipts::put_in_outbox(msg, 1_790_086_400, true, 0);
        let state = jekt_receipts::to_keep(msg).unwrap();
        Row { state, request: String::new(), caller_uid: String::new(), pin_expires: None, pin_reply_by: None, pin_quote: None, pin_seq: None, pin_chain: None, pin_action: None, told: false, tell: Some("gave up".into()) }
    }

    #[test]
    fn a_note_still_owed_follows_a_receipt_that_came_since() {
        let handler = crate::backend::reactive::get_global_handler();
        handler.register_agent("owedsender", "owed-sender-block", None).unwrap();
        let delivered = owing("owed-delivered-1", "owedsender");
        assert!(jekt_receipts::delivered_here("owed-delivered-1", 1_790_000_100));
        tell_owed(&delivered, "gave up", 1_790_000_200);
        assert!(!handler.holds_system_note("owedsender", "jekt-receipt:quill"), "it arrived: nothing to tell");
        let refused = owing("owed-refused-1", "owedsender");
        assert!(jekt_receipts::refused_here("owed-refused-1", Some("not_permitted"), 1_790_000_100));
        tell_owed(&refused, "gave up", 1_790_000_200);
        assert!(handler.holds_system_note("owedsender", "jekt-receipt:quill"), "the refusal is told");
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
    fn a_peers_own_delivered_answer_settles_the_message_as_probably_delivered() {
        for (msg, body) in [
            ("answer-ok-1", serde_json::json!({ "success": true, "request_id": "answer-ok-1" })),
            ("answer-copy-1", serde_json::json!({ "success": true, "copy": true, "copy_answer": "delivered" })),
        ] {
            let req = sent(msg);
            settle_if_answered_delivered(&req, &ForwardOutcome::Delivered(body.clone()));
            let kept = jekt_receipts::state_of(msg).unwrap();
            assert_eq!((kept.state, kept.probably), (jekt_receipts::State::Delivered, true), "{body}");
            assert!(jekt_receipts::schedule_of(msg).is_some_and(|s| s.terminal), "{body}: it is not sent again");
        }
    }

    #[test]
    fn a_held_a_refused_or_an_unsure_answer_settles_nothing() {
        let bodies = [
            serde_json::json!({ "success": false, "held": true }),
            serde_json::json!({ "success": true, "held": true }),
            serde_json::json!({ "success": true, "copy": true, "copy_answer": "refused" }),
            serde_json::json!({ "success": true, "copy": true, "copy_answer": "accepted" }),
            serde_json::json!({ "success": true, "copy": true, "copy_answer": "answered before" }),
            serde_json::json!({ "success": true, "copy": true, "copy_answer": "in progress" }),
            serde_json::json!({ "success": true, "copy": true }),
            serde_json::json!({ "success": true, "receipt": true }),
            serde_json::json!({ "success": false, "error": "no" }),
            serde_json::json!({}),
            crate::muxbus::relay_watch::queued_answer("relay-queued-1".into(), Some(true), vec![], Some(1800), 7),
            crate::muxbus::relay_watch::queued_answer("relay-queued-2".into(), None, vec!["a peer".into()], None, 7),
        ];
        for (i, body) in bodies.iter().enumerate() {
            assert!(!answered_as_delivered(body), "{body}");
            let msg = format!("answer-none-{i}");
            let req = sent(&msg);
            settle_if_answered_delivered(&req, &ForwardOutcome::Delivered(body.clone()));
            assert!(jekt_receipts::state_of(&msg).is_none(), "{body}");
        }
        let req = sent("answer-silent-1");
        for outcome in [ForwardOutcome::NoAnswer, ForwardOutcome::Stale, ForwardOutcome::Inconclusive, ForwardOutcome::Refused(serde_json::json!({ "success": true }))] {
            settle_if_answered_delivered(&req, &outcome);
        }
        assert!(jekt_receipts::state_of("answer-silent-1").is_none(), "only an answer that says delivered counts");
    }

    #[test]
    fn an_answer_never_replaces_a_verdict_a_receipt_gave_and_never_settles_another_machines_message() {
        let _ = sent("answer-refused-1");
        jekt_receipts::refused_here("answer-refused-1", Some("jekt_v2_not_permitted"), 1_790_000_050);
        assert!(!jekt_receipts::delivered_here("answer-refused-1", 1_790_000_100), "refused stays refused");
        assert_eq!(jekt_receipts::state_of("answer-refused-1").unwrap().state, jekt_receipts::State::Refused);
        assert!(!jekt_receipts::delivered_here("never-sent-1", 1_790_000_100), "a message this machine did not send is left alone");
        assert!(jekt_receipts::state_of("never-sent-1").is_none());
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
