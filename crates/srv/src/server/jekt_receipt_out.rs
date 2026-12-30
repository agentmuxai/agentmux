// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//! Sending a Jekt v2 receipt for a message that was delivered here (draft part 1 section 7.4, part 3). Only for a message
//! whose signed envelope asked for one (`receipt: true`), and only to the sender it came from.

use super::AppState;
use crate::backend::jekt_receipts::{self, State};
use crate::backend::reactive::types::InjectionRequest;


/// The message that carries a receipt line from the agent the message was for to the agent that sent it. `None` when `req`
/// is not one that is owed a receipt: no sender is named.
fn receipt_request(req: &InjectionRequest, line: String) -> Option<InjectionRequest> {
    let sender = req.source_agent.as_deref().filter(|s| !s.is_empty() && *s != "cron")?;
    let install = match &req.lan_origin {
        crate::backend::reactive::types::LanOrigin::Install(id) => id.as_str(),
        _ => "",
    };
    Some(jekt_receipts::request_to(req.target_for_sender(), sender, install, line))
}

/// Whether `req` was delivered here and its signed envelope asked for a receipt: the receipt it is owed.
fn owed(req: &InjectionRequest) -> Option<(String, String)> {
    if req.message.starts_with(jekt_receipts::PREFIX) || req.delivery_tier.as_deref() != Some("lan") {
        return None;
    }
    let due = req.v2.as_ref()?.due.as_deref()?;
    Some((due.msg.clone(), due.env.clone()))
}

/// `req` was delivered to its agent: send the sender its `delivered` receipt, when one is owed. Never waits and never fails the
/// delivery: it is made and sent on its own.
pub(super) fn delivered(state: &AppState, req: &InjectionRequest) {
    jekt_receipts::resend_landed(&state.mstore, req.request_id.as_deref());
    let Some((msg, env)) = owed(req) else { return };
    if let Some(owed) = jekt_receipts::Owed::of(req) {
        crate::backend::jekt_dedup::note(&owed, State::Delivered, None, agentmux_common::time::now_secs()); // a copy of it is now answered from the record
    }
    let Some(shell) = receipt_request(req, String::new()) else { return };
    let state = state.clone();
    tokio::spawn(async move {
        let Ok(me) = super::lan_pairing::me(&state).await else { return };
        let at = agentmux_common::time::now_secs();
        let Some(line) = jekt_receipts::make(&me.seed, &msg, &env, State::Delivered, None, at) else { return };
        send(&state, InjectionRequest { message: line, ..shell }, &msg).await;
    });
}

async fn send(state: &AppState, out: InjectionRequest, msg: &str) {
    let answer = Box::pin(super::reactive::deliver(state, super::ReactiveAuthVia::FullAuthKey, "", out)).await;
    tracing::debug!(msg, success = answer.get("success").and_then(|v| v.as_bool()), "a delivered receipt was sent");
}

/// Ask the relay whether the injection `id` that agent `from` sent was picked up (`relay_watch`'s delivery check).
pub(crate) fn delivered_at_relay(from: String, id: String) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<bool>> + Send>> {
    Box::pin(async move {
        let state = super::jekt_cold::relay_state()?;
        let credential = crate::muxbus::relay::relay_token(&from, &state.id_store, &state.http_client).await?;
        crate::muxbus::relay::injection_delivered(&crate::muxbus::relay::rest_base_url(), &state.http_client, &credential.token, &from, &id).await
    })
}

/// Send a receipt the relay's delivery path made (a message that came by the cloud relay), in the background. Nothing is
/// sent before the relay has been given the server's state.
pub(super) fn send_relayed(req: InjectionRequest) {
    let Some(state) = super::jekt_cold::relay_state() else { return };
    let state = state.clone();
    tokio::spawn(async move {
        send(&state, req, "relayed").await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::jekt_v2::{Delivery, Due};

    fn arrived(tier: &str, asked: bool, text: &str) -> InjectionRequest {
        InjectionRequest {
            target_agent: "jack-target".into(),
            source_agent: Some("jack-sender".into()),
            message: text.into(),
            delivery_tier: Some(tier.into()),
            v2: Some(Delivery {
                chain: None,
                kind: "work",
                reply: "optional",
                priority: "normal",
                expires: None,
                due: asked.then(|| Box::new(Due { msg: "msg-owed-0001".into(), env: "hash".into(), digest: "digest".into(), to: "jack-target".into() })),
                quote: None,
                order: None, service: None,
            }),
            ..Default::default()
        }
    }

    #[test]
    fn a_receipt_is_owed_only_to_a_lan_message_whose_envelope_asked_for_one() {
        assert_eq!(owed(&arrived("lan", true, "hello")), Some(("msg-owed-0001".to_string(), "hash".to_string())));
        assert_eq!(owed(&arrived("lan", false, "hello")), None, "the sender did not ask");
        assert_eq!(owed(&arrived("host", true, "hello")), None, "not from a LAN peer");
        let text = format!("{}x", jekt_receipts::PREFIX);
        assert_eq!(owed(&arrived("lan", true, &text)), None, "no receipt for a receipt");
        let plain = InjectionRequest { delivery_tier: Some("lan".into()), ..Default::default() };
        assert_eq!(owed(&plain), None, "a version 1 message has no envelope to ask");
    }

    #[test]
    fn the_receipt_goes_from_the_receiving_agent_to_the_sending_agent_and_wants_no_answer() {
        let out = receipt_request(&arrived("lan", true, "hello"), "line".into()).unwrap();
        assert_eq!((out.source_agent.as_deref(), out.target_agent.as_str()), (Some("jack-target"), "jack-sender"));
        assert_eq!((out.message.as_str(), out.reply.as_deref(), out.delivery_tier.as_deref()), ("line", Some("none"), Some("host")));
        let mut unsourced = arrived("lan", true, "hello");
        unsourced.source_agent = None;
        assert!(receipt_request(&unsourced, "line".into()).is_none());
    }

    #[test]
    fn another_persons_receipt_names_my_agent_as_they_wrote_it_never_by_its_id() {
        let other = crate::backend::reactive::types::LanPerson {
            id: "loc:person".into(),
            name: "Bea".into(),
            handle: "bea".into(),
            relation: crate::backend::message_origin::OriginRelation::Other,
            paired: true,
        };
        let id = uuid::Uuid::new_v4().to_string();
        let req = InjectionRequest { target_agent: id, marker_target: Some("jack-target".into()), lan_person: Some(other), ..arrived("lan", true, "hello") };
        assert_eq!(receipt_request(&req, "line".into()).unwrap().source_agent.as_deref(), Some("jack-target"));
        assert_eq!(jekt_receipts::Owed::of(&req).unwrap().from, "jack-target");
    }
}
