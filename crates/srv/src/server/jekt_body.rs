// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The message a jekt carries through the cloud relay, as it is sent, and how it is signed.
//!
//! When the lease of the agent a message is for offers a sealing key and says its install opens sealed bodies
//! (`body_seal::FEATURE`), the message goes to the relay sealed to that key (`muxbus::body_seal`), after the key is
//! checked against the agent's record in the account's key directory. The sender's WAN signature is made over the
//! text as written. A lease that offers no key or doesn't say it opens sealed bodies (an older AgentMux) gets the
//! text as before, and so does a send with no lease answer to go by. A message that can't be sealed to a key that
//! was offered is not sent: the sender is told why, in a sentence.
//!
//! The signature covers the message's priority (`jekt_sign::sign_wan_jekt_v2`) when the lease advertises
//! [`WAN_V2_FEATURE`]; a lease that doesn't gets the signature as before.

use std::borrow::Cow;
use std::future::Future;

use crate::backend::jekt_seal::{Recipient, SealOffer};
use crate::backend::reactive::types::InjectionRequest;
use agentmux_common::jekt_sign::WAN_V2_FEATURE;
use crate::muxbus::wan_lease::{HeldBy, Holder};
use crate::muxbus::{body_seal, wan_lease};

/// What goes to the relay for one message.
#[derive(Debug)]
pub(crate) struct Outgoing<'r> {
    /// The message to put in the relay request: sealed to its target when the target's lease offers a key.
    pub message: Cow<'r, str>,
    /// Whether the WAN signature covers the priority: the target's lease advertises it.
    pub priority_signed: bool,
}

/// How `req` goes to the relay, from its target's lease. `Err` is the sentence to tell the sender, when it can't be sent
/// that way; nothing is sent then.
pub(crate) async fn for_relay<'r>(
    state: &super::AppState,
    base: &str,
    token: &str,
    source: &str,
    req: &'r InjectionRequest,
) -> Result<Outgoing<'r>, String> {
    let holder = wan_lease::holder(base, &req.target_agent, source, token, &state.http_client).await;
    wire_message(req, &holder, |held, offer| async move {
        super::jekt_cloud::recipient(state, base, &req.target_agent, &held.channel, &offer, "messages").await
    })
    .await
}

/// [`for_relay`] with the lease answer and the checked key given.
async fn wire_message<'r, F, Fut>(req: &'r InjectionRequest, holder: &Holder, recipient: F) -> Result<Outgoing<'r>, String>
where
    F: FnOnce(HeldBy, SealOffer) -> Fut,
    Fut: Future<Output = Result<Recipient, String>>,
{
    let plain = |priority_signed| Ok(Outgoing { message: Cow::Borrowed(&req.message), priority_signed });
    let Holder::Other(held) = holder else { return plain(false) };
    let priority_signed = held.features.iter().any(|f| f == WAN_V2_FEATURE);
    let Some(offer) = held.seal.as_ref().filter(|_| held.features.iter().any(|f| f == body_seal::FEATURE)) else {
        return plain(priority_signed);
    };
    let target = &req.target_agent;
    let to = recipient(held.clone(), offer.clone()).await.map_err(|why| format!("{target} {why}; nothing was sent"))?;
    let message = body_seal::seal(&req.message, &to, target).map(Cow::Owned).map_err(|e| format!("{e}; nothing was sent to {target}"))?;
    Ok(Outgoing { message, priority_signed })
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentmux_common::jekt_sign::{generate_wan_keypair, WanKeyRecord};

    fn req(message: &str) -> InjectionRequest {
        InjectionRequest { target_agent: "lazo".into(), message: message.into(), source_agent: Some("beeb".into()), ..Default::default() }
    }

    /// The receiving agent's keys, its lease offer, and the key a sender takes from the offer once it checks out.
    fn receiver() -> (([u8; 32], [u8; 32]), SealOffer, Recipient) {
        let (public, private) = generate_wan_keypair([1; 32]);
        let record = WanKeyRecord::certify(&[9; 32], "lazo", "stable", &public, "starpower", 1_792_000_000).unwrap();
        let offer = crate::backend::jekt_seal::offer(&record.instance_id, "lazo", &public, &private).unwrap();
        let to = crate::backend::jekt_seal::check_offer(&offer, &record, "lazo").unwrap();
        ((public, private), offer, to)
    }

    fn held(offer: Option<SealOffer>) -> Holder {
        let features = vec![body_seal::FEATURE.to_string(), WAN_V2_FEATURE.to_string()];
        Holder::Other(HeldBy { desc: "computer starpower".into(), channel: "stable".into(), seal: offer, features })
    }

    async fn sent(req: &InjectionRequest, holder: &Holder, to: &Recipient) -> Result<String, String> {
        wire_message(req, holder, |_, _| std::future::ready(Ok(to.clone()))).await.map(|out| out.message.into_owned())
    }

    #[tokio::test]
    async fn a_lease_that_offers_a_key_gets_the_message_sealed_and_the_receiver_reads_it_as_written() {
        let (keys, offer, to) = receiver();
        let request = req("the plan, as written");
        let wire = sent(&request, &held(Some(offer)), &to).await.unwrap();
        assert!(body_seal::is_sealed(&wire) && !wire.contains("plan"), "{wire}");
        assert_eq!(body_seal::open(&wire, &keys.0, &keys.1, "lazo").as_deref(), Ok("the plan, as written"));
    }

    #[tokio::test]
    async fn a_lease_with_no_key_gets_the_message_as_before() {
        let (_, _, to) = receiver();
        let request = req("hello");
        assert_eq!(sent(&request, &held(None), &to).await.as_deref(), Ok("hello"), "an older receiver");
        // No lease answer to go by, or a lease that is not another install's.
        for other in [Holder::Free, Holder::Yours, Holder::Unknown, Holder::Unsupported, Holder::Unreachable] {
            assert_eq!(sent(&request, &other, &to).await.as_deref(), Ok("hello"), "{other:?}");
        }
    }

    #[tokio::test]
    async fn a_lease_that_offers_a_key_but_does_not_say_it_opens_bodies_gets_the_message_as_before() {
        // An AgentMux that seals files offers a key and has no way to open a sealed body.
        let (_, offer, to) = receiver();
        let older = Holder::Other(HeldBy { seal: Some(offer), features: vec!["files-cloud-v1".into()], ..Default::default() });
        assert_eq!(sent(&req("hello"), &older, &to).await.as_deref(), Ok("hello"));
    }

    #[tokio::test]
    async fn the_signature_covers_the_priority_only_for_a_lease_that_advertises_it() {
        let (_, offer, to) = receiver();
        let request = req("hello");
        let out = |holder: Holder| {
            let to = to.clone();
            let request = request.clone();
            async move { wire_message(&request, &holder, move |_, _| std::future::ready(Ok(to))).await.unwrap().priority_signed }
        };
        assert!(out(held(Some(offer.clone()))).await);
        // An install that seals bodies and does not sign priority, one with no key, and no lease answer.
        let seals_only = Holder::Other(HeldBy { seal: Some(offer.clone()), features: vec![body_seal::FEATURE.into()], ..Default::default() });
        let signs_only = Holder::Other(HeldBy { features: vec![WAN_V2_FEATURE.into()], ..Default::default() });
        assert!(!out(seals_only).await);
        assert!(out(signs_only).await, "independent of the sealing key");
        for other in [Holder::Free, Holder::Yours, Holder::Unknown, Holder::Unsupported, Holder::Unreachable] {
            assert!(!out(other).await);
        }
    }

    #[tokio::test]
    async fn a_key_that_was_offered_but_does_not_check_out_means_nothing_is_sent() {
        let (_, offer, _) = receiver();
        let request = req("hello");
        let refused = wire_message(&request, &held(Some(offer)), |_, _| {
            std::future::ready(Err("has no key in the account's key directory yet; try again in a minute".to_string()))
        })
        .await;
        assert_eq!(refused.unwrap_err(), "lazo has no key in the account's key directory yet; try again in a minute; nothing was sent");
    }

    #[tokio::test]
    async fn a_message_that_cannot_be_made_to_fit_is_refused_with_its_size_and_the_limit() {
        let (keys, offer, to) = receiver();
        // 9,000 random 7-bit characters: no shorter than a sealed message can carry, even deflated.
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let noise: String = (0..9000)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                char::from(((state >> 32) & 0x7f) as u8)
            })
            .collect();
        let said = sent(&req(&noise), &held(Some(offer.clone())), &to).await.unwrap_err();
        assert!(
            said.contains("9000 bytes") && said.contains(&format!("at most {}", body_seal::MAX_FRAME_BYTES - 1)) && said.ends_with("nothing was sent to lazo"),
            "{said}"
        );
        // The longest a send can be goes through whole when it is ordinary text.
        let fits = "the plan, step by step, with who owns each. ".repeat(body_seal::MAX_BODY_BYTES / 44);
        let wire = sent(&req(&fits), &held(Some(offer)), &to).await.unwrap();
        assert!(wire.len() <= crate::muxbus::relay::MAX_RELAY_MESSAGE_BYTES);
        assert_eq!(body_seal::open(&wire, &keys.0, &keys.1, "lazo").as_deref(), Ok(fits.as_str()));
    }
}
