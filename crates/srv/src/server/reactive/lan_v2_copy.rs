// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A copy of a Jekt v2 message this machine already took (Jekt 2.1, section 4.4): the sender sent it again because it did not hear
//! how the first ended. The copy is not delivered and not refused as replayed; it is answered from this machine's record of the
//! message (`backend::jekt_dedup`), with a new receipt for the attempt it is.

use super::{now_unix_secs, InjectionRequest};
use crate::backend::jekt_dedup::Answer;
use crate::backend::jekt_receipts::Owed;

/// The answer to give the sender of `req` when `req` is a copy of a message already taken: `Err` with it, never delivered. `Ok`
/// for a first copy, and for a message that did not ask for receipts (it has no outbox on the sender's side and no copy to answer).
/// While the record can't be read the message waits, as it does for its claim (`replay::reserve_in_turn`).
pub(super) async fn answer_copy(req: &InjectionRequest) -> Result<(), serde_json::Value> {
    if req.delivery_tier.as_deref() != Some("lan") || req.lan_verified != Some(true) {
        return Ok(());
    }
    let Some(owed) = Owed::of(req) else { return Ok(()) };
    let mut patience = super::replay::Patience::new();
    loop {
        match record_of(req, &owed, now_unix_secs()) {
            Ok((answer, claimed)) => return answered(req, &owed, answer, claimed),
            Err(why) => patience.again(req, &why).await?,
        }
    }
}

/// What this machine's records say of the copy `req` is, and whether another copy is on its way here.
fn record_of(req: &InjectionRequest, owed: &Owed, now: i64) -> Result<(Answer, bool), super::replay::Wait> {
    let answer = crate::backend::jekt_dedup::answer_for(&owed.to, &owed.from, &owed.msg, &owed.digest, &owed.env, now)
        .map_err(|e| super::replay::Wait::Store(e.to_string()))?;
    with_claim(answer, || super::replay::claimed(req, now))
}

/// Only a first copy asks whether another is `claimed`. Any other has its answer, and a receipt counts as given once it is read from the
/// record: it goes out whatever else can't be read.
fn with_claim(answer: Answer, claimed: impl FnOnce() -> Result<bool, super::replay::Wait>) -> Result<(Answer, bool), super::replay::Wait> {
    let claimed = matches!(answer, Answer::First) && claimed()?;
    Ok((answer, claimed))
}

/// `answer` to the copy `req` is, as `owed` names it: the receipt it earns is sent, and the sender gets the one line that says so.
/// `claimed`: another copy is on its way to being taken here.
fn answered(req: &InjectionRequest, owed: &Owed, answer: Answer, claimed: bool) -> Result<(), serde_json::Value> {
    use crate::backend::jekt_receipts::State;
    let request_id = req.request_id.clone().unwrap_or_default();
    let said = |what: &str| {
        Err(serde_json::json!({
            "success": true,
            "copy": true,
            "copy_answer": what,
            "request_id": request_id,
            "timestamp": agentmux_common::time::now_ms_u64(),
        }))
    };
    match answer {
        Answer::First if claimed => said("in progress"),
        Answer::First => Ok(()),
        Answer::Silent => said("answered before"),
        Answer::Receipt { state, reason } => {
            tracing::info!(source = ?req.source_agent, msg = %owed.msg, state = ?state, "a copy of a message already taken was answered");
            owed.transmit(state, reason);
            said(match state {
                State::Accepted => "accepted",
                State::Delivered => "delivered",
                State::Refused => "refused",
                State::Expired => "expired",
            })
        }
        Answer::Refuse(why) => {
            tracing::warn!(source = ?req.source_agent, msg = %owed.msg, code = why.code(), "a copy of a message was refused");
            owed.transmit(State::Refused, Some(why));
            Err(serde_json::json!({
                "success": false,
                "refused": true,
                "refused_reason": format!("jekt_v2_{}", why.code()),
                "request_id": request_id,
                "error": format!("refused: a copy of a message this machine already took ({})", why.code()),
                "timestamp": agentmux_common::time::now_ms_u64(),
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::jekt_receipts::State;
    use crate::backend::jekt_v2::{Delivery, Due};

    fn arrived(tier: &str, verified: bool, asked: bool) -> InjectionRequest {
        InjectionRequest {
            target_agent: "beeb".into(),
            source_agent: Some("agenty".into()),
            request_id: Some("msg-copy-0001".into()),
            delivery_tier: Some(tier.into()),
            lan_verified: Some(verified),
            v2: Some(Delivery {
                chain: None,
                kind: "work",
                reply: "optional",
                priority: "normal",
                expires: None,
                due: asked.then(|| Box::new(Due { msg: "msg-copy-0001".into(), env: "env-2".into(), digest: "digest".into(), to: "beeb".into() })),
                quote: None,
                order: None, service: None,
            }),
            ..Default::default()
        }
    }

    fn owed() -> Owed {
        Owed { msg: "msg-copy-0001".into(), env: "env-2".into(), from: "beeb".into(), to: "agenty".into(), digest: "digest".into(), expires: None, install: String::new() }
    }

    #[tokio::test]
    async fn only_a_verified_lan_message_that_asked_for_receipts_is_looked_up() {
        // With no record store attached, nothing is a copy: the first copy goes on.
        assert!(answer_copy(&arrived("lan", true, true)).await.is_ok());
        assert!(answer_copy(&arrived("lan", false, true)).await.is_ok(), "an unproven message is not answered");
        assert!(answer_copy(&arrived("host", true, true)).await.is_ok());
        assert!(answer_copy(&arrived("lan", true, false)).await.is_ok(), "the sender asked for no receipts");
    }

    #[test]
    fn a_first_copy_goes_on_unless_another_copy_is_on_its_way() {
        let req = arrived("lan", true, true);
        assert!(answered(&req, &owed(), Answer::First, false).is_ok());
        let said = answered(&req, &owed(), Answer::First, true).unwrap_err();
        assert_eq!((said["success"].as_bool(), said["copy"].as_bool()), (Some(true), Some(true)), "answered, not delivered");
    }

    #[test]
    fn a_receipt_is_given_although_the_delivered_messages_cannot_be_read() {
        use crate::server::reactive::replay::Wait;
        let unreadable = || Err(Wait::Store("disk I/O error".into()));
        let receipt = Answer::Receipt { state: State::Delivered, reason: None };
        assert!(matches!(with_claim(receipt, unreadable), Ok((Answer::Receipt { .. }, false))));
        assert!(matches!(with_claim(Answer::First, unreadable), Err(Wait::Store(_))), "a first copy waits");
        assert!(matches!(with_claim(Answer::First, || Ok(true)), Ok((Answer::First, true))));
    }

    #[test]
    fn a_copy_that_earns_no_receipt_is_answered_with_the_one_line_and_nothing_is_delivered() {
        let req = arrived("lan", true, true);
        let said = answered(&req, &owed(), Answer::Silent, false).unwrap_err();
        assert_eq!(said["copy_answer"], "answered before");
        assert_eq!(said["request_id"], "msg-copy-0001");
        let said = answered(&req, &owed(), Answer::Receipt { state: State::Delivered, reason: None }, false).unwrap_err();
        assert_eq!((said["success"].as_bool(), said["copy_answer"].as_str()), (Some(true), Some("delivered")));
    }

    #[test]
    fn a_refused_copy_says_why_in_the_answer() {
        let req = arrived("lan", true, true);
        let said = answered(&req, &owed(), Answer::Refuse(crate::backend::jekt_dedup::Refusal::Replayed), false).unwrap_err();
        assert_eq!((said["success"].as_bool(), said["refused"].as_bool()), (Some(false), Some(true)));
        assert_eq!(said["refused_reason"], "jekt_v2_replayed");
    }
}
