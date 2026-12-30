// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Message` with action `receipt` (`GET /api/v1/agent/message-receipt?msgid=`): where a Jekt v2 message the calling agent sent
//! stands, from the receipts that checked (`backend::jekt_receipts`): `sent` (none has come), `resending` (with the attempts made and
//! the time of the next), `accepted`, `delivered`, `delivered (probably)`, `refused` with its reason, `expired` or `gave up`. Only the agent that sent a message is told its state.

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};

use super::folder_overlap_ask::{asker_named, refuse, Refusal};
use super::*;
use crate::server::caller::Caller;

#[derive(Debug, Deserialize)]
pub(crate) struct ReceiptQuery {
    pub msgid: String,
}

/// What the sender is told about `msgid`.
pub(crate) fn answer(sender: &str, msgid: &str) -> Result<Value, Refusal> {
    let msgid = msgid.trim();
    if msgid.is_empty() {
        return Err(refuse(StatusCode::BAD_REQUEST, "Message receipt needs msgid: the id Message send answered with"));
    }
    match crate::backend::jekt_receipts::status(sender, msgid) {
        Some(s) => Ok(json!({ "msgid": msgid, "to": s.to, "state": s.state, "reason": s.reason, "at": s.at, "attempts": s.attempts, "next_attempt_at": s.next_at })),
        // A message queued at the cloud relay has no Jekt v2 receipt: the relay watch knows it
        // by either id (the injection id the send answered with, or the origin message id) and
        // says only what it can honestly say — still queued (`sent`), or its window passed
        // unconfirmed (`gave up`); never accepted or delivered.
        None => match crate::muxbus::relay_watch::receipt_of(sender, msgid) {
            Some(r) => Ok(json!({
                "msgid": msgid,
                "to": r.to,
                "state": r.state,
                "injection_id": r.injection_id,
                "origin_msgid": r.msgid,
                "note": if r.state == "gave up" {
                    "queued at the cloud relay and its window passed with no word from the target: treat it as not received"
                } else {
                    "queued at the cloud relay, unconfirmed: no receipt has come back"
                },
            })),
            None => Ok(json!({
                "msgid": msgid,
                "state": "unknown",
                "note": "this machine has no Jekt v2 message with that id from you: it went as version 1, it is older than this machine remembers, or it was not yours",
            })),
        },
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct CancelBody {
    pub msgid: String,
}

/// What the sender is told after it cancels `msgid` (Jekt 2.1, section 4.1): `cancelled` when this machine will send it no more; else
/// where it stands and why it was not cancelled. A copy already on its way may still be delivered.
pub(crate) fn cancelled(sender: &str, msgid: &str) -> Result<Value, Refusal> {
    let msgid = msgid.trim();
    if msgid.is_empty() {
        return Err(refuse(StatusCode::BAD_REQUEST, "Message cancel needs msgid: the id Message send answered with"));
    }
    let Some(s) = crate::backend::jekt_outbox::cancel(sender, msgid, agentmux_common::time::now_secs()) else {
        return Ok(json!({
            "msgid": msgid,
            "state": "unknown",
            "cancelled": false,
            "note": "this machine has no Jekt v2 message with that id from you, so there is nothing to cancel (a message queued at the cloud relay cannot be called back)",
        }));
    };
    let done = s.state == "cancelled";
    let note = match (done, s.state) {
        (true, _) => "no more attempts will be made; a copy already on its way may still be delivered, and Message receipt will say so if it is",
        (false, "delivered" | "delivered (probably)" | "refused" | "expired" | "gave up") => "it had already ended, so there was nothing to cancel",
        _ => "it is not kept for resending (its peer takes no copies, or it went by another route), so nothing was cancelled",
    };
    Ok(json!({ "msgid": msgid, "to": s.to, "state": s.state, "cancelled": done, "attempts": s.attempts, "note": note }))
}

pub(crate) async fn handle_message_cancel(State(state): State<AppState>, caller: Option<Extension<Caller>>, Json(body): Json<CancelBody>) -> Response {
    let caller = caller.map(|Extension(c)| c);
    let run = || -> Result<Value, Refusal> {
        let asker = asker_named(&state, caller.as_ref(), "no agent token: Message cancel ends an agent's own message")?;
        cancelled(&asker.slug, &body.msgid)
    };
    match run() {
        Ok(body) => Json(body).into_response(),
        Err(r) => (r.status, Json(json!({ "error": r.message }))).into_response(),
    }
}

/// [`answer`], and what is known of a message held here for another computer's agent: one that never went as Jekt v2 has no
/// receipt, and one that went before being held has no later one.
pub(crate) fn answer_for(store: &crate::backend::storage::store::Store, sender: &str, msgid: &str) -> Result<Value, Refusal> {
    let told = answer(sender, msgid)?;
    let open = told["state"] == "unknown";
    // Also what the watch on a relay copy says once its window passed: a copy held here says more.
    let gave_up = told["state"] == "gave up";
    if !open && !gave_up && told["state"] != "sent" {
        return Ok(told);
    }
    let msgid = msgid.trim();
    // A held row goes by the message's own id, which the relay watch's answer names when asked by the relay's.
    let named = told["origin_msgid"].as_str();
    let mut found = store.jekt_peer_message(sender, named.unwrap_or(msgid));
    // A second relay copy goes under "<id>-again" and its row is under <id>. A sender's own id may end so too.
    if let (Ok(None), Some(first)) = (&found, named.and_then(|id| id.strip_suffix("-again"))) {
        found = store.jekt_peer_message(sender, first);
    }
    match found {
        Ok(Some((to, state, at))) if open || gave_up || state != "held" => Ok(json!({ "msgid": msgid, "to": to, "state": state, "at": at.map(|ms| ms / 1000) })),
        _ => Ok(told),
    }
}

pub(crate) async fn handle_message_receipt(State(state): State<AppState>, caller: Option<Extension<Caller>>, Query(q): Query<ReceiptQuery>) -> Response {
    let caller = caller.map(|Extension(c)| c);
    let run = || -> Result<Value, Refusal> {
        let asker = asker_named(&state, caller.as_ref(), "no agent token: Message receipt tells an agent where its own message stands")?;
        answer_for(&state.mstore, &asker.slug, &q.msgid)
    };
    match run() {
        Ok(body) => Json(body).into_response(),
        Err(r) => (r.status, Json(json!({ "error": r.message }))).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relay_queued_message_is_found_by_either_id_for_its_sender_only() {
        crate::muxbus::relay_watch::seed_for_test("beeb", "parlo", "inj-k-receipt-1", Some("origin-receipt-1"));
        for asked in ["inj-k-receipt-1", "origin-receipt-1"] {
            let told = answer("beeb", asked).unwrap();
            assert_eq!((told["state"].as_str(), told["to"].as_str(), told["injection_id"].as_str()), (Some("sent"), Some("parlo"), Some("inj-k-receipt-1")), "{asked}: {told}");
            assert_eq!(answer("korp", asked).unwrap()["state"], "unknown", "another agent is told nothing of it");
        }
    }

    #[test]
    fn a_message_kept_for_resending_is_cancelled_by_its_sender_only_and_one_that_ended_is_left_as_it_is() {
        use crate::backend::jekt_receipts as r;
        // Cancel reads the real clock, so the message is dated from it.
        let now = agentmux_common::time::now_secs();
        r::record("msg-cancel-1", "h1", "beeb", "parlo", None, now);
        assert_eq!(cancelled("beeb", "msg-cancel-1").unwrap()["cancelled"], false, "not in the outbox: nothing to cancel");
        r::put_in_outbox("msg-cancel-1", now + 86_400, true, 0);
        assert_eq!(cancelled("korp", "msg-cancel-1").unwrap()["state"], "unknown", "another agent cannot cancel it");
        let told = cancelled("beeb", "msg-cancel-1").unwrap();
        assert_eq!((told["state"].as_str(), told["cancelled"].as_bool()), (Some("cancelled"), Some(true)), "{told}");
        assert_eq!(answer("beeb", "msg-cancel-1").unwrap()["state"], "cancelled");
        assert_eq!(crate::backend::jekt_outbox::step("msg-cancel-1", now + 100), crate::backend::jekt_outbox::Step::Done, "no more attempts");
        assert_eq!(cancelled("beeb", "msg-never-sent").unwrap()["state"], "unknown");
        assert_eq!(cancelled("beeb", " ").err().unwrap().status, StatusCode::BAD_REQUEST);
    }

    #[test]
    fn a_message_is_told_to_its_sender_only_and_an_unknown_one_says_so() {
        assert_eq!(answer("beeb", "msg-receipt-never-sent").unwrap()["state"], "unknown");
        assert_eq!(answer("beeb", "  ").err().unwrap().status, StatusCode::BAD_REQUEST);
        crate::backend::jekt_receipts::record("msg-receipt-route-1", "hash", "beeb", "parlo", None, 1_790_000_000);
        let told = answer("beeb", "msg-receipt-route-1").unwrap();
        assert_eq!((told["state"].as_str(), told["to"].as_str()), (Some("sent"), Some("parlo")));
        assert_eq!(answer("korp", "msg-receipt-route-1").unwrap()["state"], "unknown", "another agent is told nothing of it");
    }
}
