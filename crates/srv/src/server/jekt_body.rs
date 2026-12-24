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
//! A lease that advertises [`jekt_v2::FEATURE`] gets the message as a Jekt v2 envelope in its text (`backend::jekt_v2`), signed
//! with the sending agent's WAN key, and that text is what is sealed and what the WAN signature covers. A message the envelope
//! can't hold, or that would no longer fit once wrapped, goes as written.
//!
//! `jekt:require_sealed` (on unless the person turns it off): a Jekt v2 message to a lease that offers no sealing key is not sent, and the
//! sender is told why in a sentence; it is never sent in the clear instead (Jekt v2 part 5, section 3). Off, such a message goes as an
//! envelope with its words in it, as before.
//!
//! The signature covers the message's priority (`jekt_sign::sign_wan_jekt_v2`) when the lease advertises
//! [`WAN_V2_FEATURE`]; a lease that doesn't gets the signature as before.

use std::borrow::Cow;
use std::future::Future;

use crate::backend::jekt_seal::{Recipient, SealOffer};
use crate::backend::jekt_v2;
use crate::backend::reactive::types::InjectionRequest;
use agentmux_common::jekt_sign::WAN_V2_FEATURE;
use crate::muxbus::relay::EnvelopeSigner;
use crate::muxbus::wan_lease::{HeldBy, Holder};
use crate::muxbus::{body_seal, wan_lease};

/// What goes to the relay for one message.
#[derive(Debug)]
pub(crate) struct Outgoing<'r> {
    /// The message to put in the relay request: sealed to its target when the target's lease offers a key.
    pub message: Cow<'r, str>,
    /// Whether the WAN signature covers the priority: the target's lease advertises it.
    pub priority_signed: bool,
    /// The text the WAN signature covers when it is not the request's message: the Jekt v2 envelope.
    pub signed_text: Option<String>,
    /// The install the envelope's body is sealed to, when it is: a receipt for this copy comes from there.
    pub sealed_to: Option<String>,
}

impl Outgoing<'_> {
    /// Notes, as this copy leaves for the relay, where a receipt for it may come from: the install it is sealed to, else whichever
    /// install the relay reaches. Not called for a copy that is not sent; nothing for a message that goes as written.
    pub(crate) fn note_leaving(&self, msgid: &str) {
        if self.signed_text.is_none() {
            return;
        }
        match self.sealed_to.as_deref() {
            Some(install) => crate::backend::jekt_receipts::note_install(msgid, install),
            None => crate::backend::jekt_receipts::note_route_without_install(msgid),
        }
    }
}

/// What a message needs to be sent as an envelope: the key it is signed with, and the time it is made.
pub(crate) type EnvelopeSend<'a> = (&'a EnvelopeSigner, i64, &'a str);

/// The message as a signed Jekt v2 envelope, when it can be one: it has an id, no files, and its words and id fit the envelope.
/// `Err` is the sentence to tell the sender when the chain it asked for cannot be made: nothing is sent then.
fn envelope_text(req: &InjectionRequest, (signer, now, msgid): EnvelopeSend<'_>, seal_to: Option<&jekt_v2::SealTo>) -> Result<Option<String>, String> {
    if req.cloud_files.is_some() || req.files.is_some() || req.message.starts_with(jekt_v2::PREFIX) || req.message.starts_with(crate::backend::jekt_receipts::PREFIX) {
        return Ok(None);
    }
    let Some(msgid) = Some(msgid).filter(|m| !m.is_empty()) else { return Ok(None) };
    let Some(source) = req.source_agent.as_deref() else { return Ok(None) };
    let terms = jekt_v2::Terms::of(req);
    let quote = crate::backend::jekt_quotes::for_send(source, terms.quote_of, msgid, &req.target_agent, now, Some(&signer.instance_seed));
    // The chain a message that acts on another carries (Jekt 2.2). One that cannot be made is not sent as words in its place: the
    // sender is told why.
    let chain = crate::backend::jekt_chain::for_send(source, &terms, msgid, &req.target_agent, now, Some(&signer.instance_seed))
        .map_err(|why| format!("Not sent: {why}"))?;
    let out = jekt_v2::Outgoing {
        msgid,
        source,
        target: &req.target_agent,
        instance_id: &signer.instance_id,
        created: now,
        text: &req.message,
        priority: req.priority.as_deref(),
        terms: jekt_v2::Terms { quote: quote.as_ref(), chain: chain.as_ref(), ..terms },
        in_reply_to: req.in_reply_to.as_deref(),
    };
    Ok(jekt_v2::wrap_sealed(&out, &signer.seed, seal_to))
}

/// How `req` goes to the relay, from its target's lease. `Err` is the sentence to tell the sender, when it can't be sent
/// that way; nothing is sent then.
pub(crate) async fn for_relay<'r>(
    state: &super::AppState,
    base: &str,
    token: &str,
    source: &str,
    req: &'r InjectionRequest,
    v2: Option<EnvelopeSend<'_>>,
) -> Result<Outgoing<'r>, String> {
    let holder = wan_lease::holder(base, &req.target_agent, source, token, &state.http_client).await;
    let require_sealed = require_sealed(state);
    wire_message(req, &holder, v2, require_sealed, |held, offer| async move {
        super::jekt_cloud::recipient(state, base, &req.target_agent, &held.channel, &offer, "messages").await
    })
    .await
}

/// The `jekt:require_sealed` policy for the relay route: on unless the person set it to `false`.
fn require_sealed(state: &super::AppState) -> bool {
    policy(state.config_watcher.get_full_config().settings.jekt_require_sealed)
}

/// The setting's meaning: absent is on.
fn policy(setting: Option<bool>) -> bool {
    setting != Some(false)
}

/// [`for_relay`] with the lease answer and the checked key given. With `require_sealed`, an envelope that would go to a lease with
/// no sealing key is refused instead of sent.
async fn wire_message<'r, F, Fut>(
    req: &'r InjectionRequest,
    holder: &Holder,
    v2: Option<EnvelopeSend<'_>>,
    require_sealed: bool,
    recipient: F,
) -> Result<Outgoing<'r>, String>
where
    F: FnOnce(HeldBy, SealOffer) -> Fut,
    Fut: Future<Output = Result<Recipient, String>>,
{
    let local = |priority_signed| Ok(Outgoing { message: Cow::Borrowed(&req.message), priority_signed, signed_text: None, sealed_to: None });
    // A message that asks for a sensitive action goes to another machine only as a signed envelope (Jekt 2.2, section 7): never as words.
    let asks_action = jekt_v2::Terms::of(req).action.is_some();
    let not_an_envelope = || format!("{} cannot be sent a signed Jekt v2 envelope now, and a message that asks for a `sensitive_action` goes only as one, never as plain words; nothing was sent", req.target_agent);
    let plain = |priority_signed| if asks_action { Err(not_an_envelope()) } else { local(priority_signed) };
    let Holder::Other(held) = holder else { return plain(false) };
    let has = |feature: &str| held.features.iter().any(|f| f == feature);
    let priority_signed = has(WAN_V2_FEATURE);
    // An envelope for a receiver that opens one, signed here; whatever it would not fit through goes as written.
    let envelope = |seal_to: Option<&jekt_v2::SealTo>| match v2.filter(|_| has(jekt_v2::FEATURE)) {
        Some(v2) => envelope_text(req, v2, seal_to),
        None => Ok(None),
    };
    let Some(offer) = held.seal.as_ref().filter(|_| has(body_seal::FEATURE)) else {
        return match envelope(None)?.filter(|text| text.len() <= crate::muxbus::relay::MAX_RELAY_MESSAGE_BYTES) {
            Some(_) if require_sealed => Err(format!(
                "{} has no key to seal a message to, so a signed Jekt v2 message would cross the relay unsealed; nothing was sent (jekt:require_sealed is on)",
                req.target_agent
            )),
            Some(text) => Ok(Outgoing { message: Cow::Owned(text.clone()), priority_signed, signed_text: Some(text), sealed_to: None }),
            None => plain(priority_signed),
        };
    };
    let target = &req.target_agent;
    let to = recipient(held.clone(), offer.clone()).await.map_err(|why| format!("{target} {why}; nothing was sent"))?;
    // A receiver that opens a sealed body gets the envelope's own body sealed to its install (part 5), inside the sealing of the whole
    // message: the relay and a hold see the routing fields and ciphertext either way. An envelope that would not fit that way goes as
    // written, sealed as a whole as before; it is never sent with its words in the clear.
    let seal_to = to.install.as_ref().filter(|_| has(jekt_v2::FEATURE_SEALED)).map(|i| jekt_v2::SealTo { instance: i.id.clone(), public: i.public });
    let made = envelope(seal_to.as_ref())?;
    if let Some(text) = made {
        if let Ok(sealed) = body_seal::seal(&text, &to, target) {
            return Ok(Outgoing { message: Cow::Owned(sealed), priority_signed, signed_text: Some(text), sealed_to: seal_to.map(|to| to.instance) });
        }
    }
    if asks_action {
        return Err(not_an_envelope());
    }
    let message = body_seal::seal(&req.message, &to, target).map(Cow::Owned).map_err(|e| format!("{e}; nothing was sent to {target}"))?;
    Ok(Outgoing { message, priority_signed, signed_text: None, sealed_to: None })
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
        wire_message(req, holder, None, false, |_, _| std::future::ready(Ok(to.clone()))).await.map(|out| out.message.into_owned())
    }

    #[tokio::test]
    async fn a_lease_that_offers_a_key_gets_the_message_sealed_and_the_receiver_reads_it_as_written() {
        let (keys, offer, to) = receiver();
        let request = req("the plan, as written");
        let wire = sent(&request, &held(Some(offer)), &to).await.unwrap();
        assert!(body_seal::is_sealed(&wire) && !wire.contains("plan"), "{wire}");
        assert_eq!(body_seal::open(&wire, &keys.0, &keys.1, "lazo").as_deref(), Ok("the plan, as written"));
    }

    fn signer() -> EnvelopeSigner {
        EnvelopeSigner { seed: [3; 32], instance_id: "abcdefghijklmnopqrstuvwxyz".into(), instance_seed: [4; 32] }
    }

    fn with_v2(offer: Option<SealOffer>) -> Holder {
        Holder::Other(HeldBy {
            seal: offer,
            channel: "stable".into(),
            features: vec![body_seal::FEATURE.into(), WAN_V2_FEATURE.into(), jekt_v2::FEATURE.into()],
            ..Default::default()
        })
    }

    /// What the receiving install checks an envelope from `signer()` against.
    fn opened(text: &str) -> jekt_v2::Inbound {
        let key = ed25519_dalek::SigningKey::from_bytes(&signer().seed).verifying_key().to_bytes();
        let expect = jekt_v2::Expect { msgid: "msg-0001-abcd", source: "beeb", target: "lazo", key: Some(&key), now: 1_792_000_100, window_secs: 2100, quote_tie: None, seal_secret: None };
        jekt_v2::open(text, &expect)
    }

    fn envelope_request(message: &str) -> InjectionRequest {
        InjectionRequest { request_id: Some("msg-0001-abcd".into()), ..req(message) }
    }

    #[tokio::test]
    async fn a_lease_that_opens_envelopes_gets_a_signed_envelope_that_is_sealed_and_signed_over() {
        let (keys, offer, to) = receiver();
        let (s, request) = (signer(), envelope_request("the plan, as written"));
        let out = wire_message(&request, &with_v2(Some(offer)), Some((&s, 1_792_000_100, "msg-0001-abcd")), false, |_, _| std::future::ready(Ok(to))).await.unwrap();
        let signed = out.signed_text.expect("the WAN signature covers the envelope");
        assert!(signed.starts_with(jekt_v2::PREFIX));
        assert!(body_seal::is_sealed(&out.message) && !out.message.contains("plan"), "{}", out.message);
        // What the receiver opens is what the WAN signature covers, and its envelope checks out.
        assert_eq!(body_seal::open(&out.message, &keys.0, &keys.1, "lazo").as_deref(), Ok(signed.as_str()));
        assert!(matches!(opened(&signed), jekt_v2::Inbound::V2 { ref text, .. } if text == "the plan, as written"));
    }

    fn with_sealed(offer: Option<SealOffer>) -> Holder {
        let mut holder = with_v2(offer);
        if let Holder::Other(held) = &mut holder {
            held.features.push(jekt_v2::FEATURE_SEALED.into());
        }
        holder
    }

    #[tokio::test]
    async fn a_lease_that_opens_sealed_bodies_gets_an_envelope_whose_body_is_sealed_to_its_install() {
        let (keys, offer, to) = receiver();
        let (s, request) = (signer(), envelope_request("the plan, as written"));
        let send = |holder: Holder, to: Recipient| {
            let (s, request) = (signer(), request.clone());
            async move {
                let out = wire_message(&request, &holder, Some((&s, 1_792_000_100, "msg-0001-abcd")), false, |_, _| std::future::ready(Ok(to))).await.unwrap();
                (out.signed_text, out.message.into_owned())
            }
        };
        let (signed, message) = send(with_sealed(Some(offer.clone())), to.clone()).await;
        let signed = signed.expect("the WAN signature covers the envelope");
        let body = envelope_of(&signed)["body"].clone();
        assert!(body.get("text").is_none() && body.get("sealed").is_some(), "{body}");
        assert!(!signed.contains("plan"), "the envelope holds a ciphertext, not the words");
        // The whole message is sealed too, as before; what the receiver opens from it is the envelope.
        assert_eq!(body_seal::open(&message, &keys.0, &keys.1, "lazo").as_deref(), Ok(signed.as_str()));
        // The install the lease's key record is for opens the body; an install with no secret refuses it.
        let secret = jekt_v2::seal_secret_of(&[9; 32]);
        let agent_key = ed25519_dalek::SigningKey::from_bytes(&s.seed).verifying_key().to_bytes();
        let expect = |secret| jekt_v2::Expect { msgid: "msg-0001-abcd", source: "beeb", target: "lazo", key: Some(&agent_key), now: 1_792_000_100, window_secs: 2100, quote_tie: None, seal_secret: secret };
        assert!(matches!(jekt_v2::open(&signed, &expect(Some(&secret))), jekt_v2::Inbound::V2 { ref text, .. } if text == "the plan, as written"));
        assert!(matches!(jekt_v2::open(&signed, &expect(None)), jekt_v2::Inbound::Refused(_)));
        // A lease that does not say it opens sealed bodies gets the words in the envelope, as before.
        let older = send(with_v2(Some(offer)), to).await.0.expect("an envelope");
        assert_eq!(envelope_of(&older)["body"]["text"], "the plan, as written");
    }

    /// The envelope object inside a wire text.
    fn envelope_of(wire: &str) -> serde_json::Value {
        let signed: serde_json::Value = serde_json::from_str(wire.strip_prefix(jekt_v2::PREFIX).unwrap()).unwrap();
        signed["envelope"].clone()
    }

    #[tokio::test]
    async fn an_envelope_carries_the_quote_of_what_the_person_typed_only_when_the_agent_asked_for_one() {
        let now = 1_792_000_100;
        crate::backend::jekt_quotes::record("quote-sender", "person-7", "yes, ship it", now - 90);
        let terms = agentmux_common::message_terms::MessageTerms { quote_of: Some((now - 90).to_string()), ..Default::default() };
        let request = InjectionRequest { source_agent: Some("quote-sender".into()), terms: Some(Box::new(terms)), ..envelope_request("the person said yes") };
        let send = |request: InjectionRequest| async move {
            wire_message(&request, &with_v2(None), Some((&signer(), now, "msg-0001-abcd")), false, |_, _| async { Err("never asked".to_string()) }).await.unwrap().signed_text.expect("an envelope")
        };
        let quote = envelope_of(&send(request).await)["quote"].clone();
        assert_eq!((quote["text"].as_str(), quote["person"].as_str()), (Some("yes, ship it"), Some("person-7")));
        assert_eq!((quote["msg"].as_str(), quote["to"].as_str()), (Some("msg-0001-abcd"), Some("lazo")));
        assert_eq!(quote["agent"], "quote-sender");
        assert!(envelope_of(&send(envelope_request("hello")).await).get("quote").is_none());
        // A quote that cannot be made (nothing was typed at that time) leaves the quote off; the message still goes.
        let missing = agentmux_common::message_terms::MessageTerms { quote_of: Some((now - 91).to_string()), ..Default::default() };
        let unfounded = InjectionRequest { terms: Some(Box::new(missing)), ..envelope_request("hello") };
        assert!(envelope_of(&send(unfounded).await).get("quote").is_none());
    }

    #[tokio::test]
    async fn the_receipt_install_check_lifts_only_for_a_copy_that_leaves_for_the_relay() {
        let (s, id) = (signer(), "msg-leaves-0001");
        let request = InjectionRequest { request_id: Some(id.into()), ..req("the plan, as written") };
        let at = Some((&s, 1_792_000_100, id));
        let never = |_: HeldBy, _: SealOffer| async { Err::<Recipient, String>("never asked".to_string()) };
        // Refused here (no key to seal to): nothing is sent, so the check stands.
        wire_message(&request, &with_v2(None), at, true, never).await.unwrap_err();
        assert_eq!(crate::backend::jekt_receipts::install_check_lifted(id), Some(false));
        // Made, and not yet on its way.
        let out = wire_message(&request, &with_v2(None), at, false, never).await.unwrap();
        assert_eq!(crate::backend::jekt_receipts::install_check_lifted(id), Some(false));
        // On its way, to whichever install the relay reaches.
        out.note_leaving(id);
        assert_eq!(crate::backend::jekt_receipts::install_check_lifted(id), Some(true));
    }

    #[tokio::test]
    async fn a_lease_without_a_key_gets_the_envelope_as_it_is_when_require_sealed_is_off() {
        let (s, request) = (signer(), envelope_request("hello"));
        let out = wire_message(&request, &with_v2(None), Some((&s, 1_792_000_100, "msg-0001-abcd")), false, |_, _| async { Err("never asked".to_string()) }).await.unwrap();
        assert_eq!(Some(out.message.as_ref()), out.signed_text.as_deref());
        assert!(matches!(opened(&out.message), jekt_v2::Inbound::V2 { .. }));
    }

    #[test]
    fn require_sealed_is_on_unless_the_person_turned_it_off() {
        assert!(policy(None) && policy(Some(true)) && !policy(Some(false)));
        let settings: crate::backend::wconfig::SettingsType = serde_json::from_str("{}").unwrap();
        assert!(policy(settings.jekt_require_sealed), "a settings file that does not mention it");
    }

    #[tokio::test]
    async fn with_require_sealed_on_an_envelope_for_a_lease_with_no_key_is_refused_and_nothing_is_sent() {
        let (s, request) = (signer(), envelope_request("the plan, as written"));
        let at = Some((&s, 1_792_000_100, "msg-0001-abcd"));
        let refused = wire_message(&request, &with_v2(None), at, true, |_, _| async { Err("never asked".to_string()) }).await.unwrap_err();
        assert!(refused.starts_with("lazo has no key to seal a message to") && refused.contains("nothing was sent"), "{refused}");
        assert!(!refused.contains("plan"), "the sentence does not repeat the words");
        // Off, the same message goes as an envelope with its words in it.
        let sent = wire_message(&request, &with_v2(None), at, false, |_, _| async { Err("never asked".to_string()) }).await.unwrap();
        assert!(sent.message.contains("plan") && sent.signed_text.is_some());
    }

    #[tokio::test]
    async fn require_sealed_on_leaves_a_sealed_envelope_and_a_message_that_is_not_an_envelope_alone() {
        let (keys, offer, to) = receiver();
        let (s, request) = (signer(), envelope_request("the plan, as written"));
        let at = Some((&s, 1_792_000_100, "msg-0001-abcd"));
        // A lease that offers a key: sealed, as with the policy off.
        let out = wire_message(&request, &with_v2(Some(offer)), at, true, |_, _| std::future::ready(Ok(to.clone()))).await.unwrap();
        let signed = out.signed_text.expect("an envelope");
        assert_eq!(body_seal::open(&out.message, &keys.0, &keys.1, "lazo").as_deref(), Ok(signed.as_str()));
        // A lease that does not read envelopes gets the message as written: that is not a Jekt v2 message, so the policy is not asked.
        let out = wire_message(&request, &held(None), at, true, |_, _| async { Err("never asked".to_string()) }).await.unwrap();
        assert_eq!((out.message.as_ref(), out.signed_text), ("the plan, as written", None));
        // With no signer to make an envelope with, the message goes as written too.
        let out = wire_message(&request, &with_v2(None), None, true, |_, _| async { Err("never asked".to_string()) }).await.unwrap();
        assert_eq!((out.message.as_ref(), out.signed_text), ("the plan, as written", None));
    }

    #[tokio::test]
    async fn a_message_goes_as_written_when_the_receiver_does_not_open_envelopes_or_nothing_can_sign_one() {
        let (_, _, to) = receiver();
        let (s, request) = (signer(), envelope_request("hello"));
        let none = |_: HeldBy, _: SealOffer| std::future::ready(Ok(to.clone()));
        // A lease that does not advertise the feature.
        let out = wire_message(&request, &held(None), Some((&s, 1_792_000_100, "msg-0001-abcd")), false, none).await.unwrap();
        assert_eq!((out.message.as_ref(), out.signed_text), ("hello", None));
        // A feature-advertising lease with nothing to sign with (the key was not published), a message that is already an envelope,
        // one with files, and one with no id.
        let carrying = InjectionRequest { message: format!("{}{{}}", jekt_v2::PREFIX), ..envelope_request("") };
        let files = InjectionRequest { cloud_files: Some(Default::default()), ..envelope_request("hello") };
        for (request, signer) in [(&request, None), (&carrying, Some((&s, 1, "msg-0001-abcd"))), (&files, Some((&s, 1, "msg-0001-abcd"))), (&req("hello"), Some((&s, 1, "")))] {
            let out = wire_message(request, &with_v2(None), signer, false, |_, _| async { Err("never asked".to_string()) }).await.unwrap();
            assert_eq!((out.message.as_ref(), out.signed_text), (request.message.as_str(), None));
        }
    }

    #[tokio::test]
    async fn a_message_that_fits_only_as_written_goes_as_written() {
        let (keys, offer, to) = receiver();
        let (s, plain) = (signer(), "the plan, step by step, with who owns each. ".repeat(body_seal::MAX_BODY_BYTES / 44));
        let request = envelope_request(&plain);
        let out = wire_message(&request, &with_v2(Some(offer)), Some((&s, 1_792_000_100, "msg-0001-abcd")), false, |_, _| std::future::ready(Ok(to))).await.unwrap();
        // The envelope would not fit once sealed: the message goes sealed as it was, and the WAN signature covers that.
        assert!(out.signed_text.is_none());
        assert_eq!(body_seal::open(&out.message, &keys.0, &keys.1, "lazo").as_deref(), Ok(plain.as_str()));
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
            async move { wire_message(&request, &holder, None, false, move |_, _| std::future::ready(Ok(to))).await.unwrap().priority_signed }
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
        let refused = wire_message(&request, &held(Some(offer)), None, false, |_, _| {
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

    fn asking(terms: agentmux_common::message_terms::MessageTerms) -> InjectionRequest {
        InjectionRequest { terms: Some(Box::new(terms)), ..envelope_request("go") }
    }

    #[tokio::test]
    async fn a_message_that_asks_for_a_sensitive_action_never_goes_as_words_whatever_the_lease_says() {
        let (_, offer, to) = receiver();
        let request = asking(agentmux_common::message_terms::MessageTerms { action: Some("release".into()), ..Default::default() });
        // No lease answer to go by (some of these still go to the relay), and a lease that does not open envelopes.
        for other in [Holder::Free, Holder::Yours, Holder::Unknown, Holder::Unsupported, Holder::Unreachable, held(Some(offer))] {
            let said = sent(&request, &other, &to).await.unwrap_err();
            assert!(said.ends_with("nothing was sent"), "{other:?}: {said}");
        }
    }

    #[tokio::test]
    async fn a_chain_that_cannot_be_made_is_told_to_the_sender_and_the_message_is_not_sent_without_it() {
        let (_, offer, to) = receiver();
        let (s, request) = (signer(), asking(agentmux_common::message_terms::MessageTerms { act_on: Some("never-delivered-here".into()), ..Default::default() }));
        let said = wire_message(&request, &with_v2(Some(offer)), Some((&s, 1_792_000_100, "msg-0001-abcd")), false, |_, _| std::future::ready(Ok(to))).await.unwrap_err();
        assert!(said.starts_with("Not sent: "), "{said}");
    }
}
