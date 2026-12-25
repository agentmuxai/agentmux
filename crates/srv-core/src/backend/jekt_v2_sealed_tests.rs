// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A sealed body on arrival (Jekt v2 draft, part 5): what `open` makes of an envelope whose text is sealed to this install.

use super::*;

const NOW: i64 = 1_796_000_000;
const MSG: &str = "sealed-0000001";

fn agent() -> SigningKey {
    SigningKey::from_bytes(&[7; 32])
}

fn install() -> SigningKey {
    SigningKey::from_bytes(&[9; 32])
}

fn envelope(id: &str, text: &str) -> Envelope {
    let from = Sender { agent: "beeb".into(), key: keys::key_id(&agent().verifying_key().to_bytes()), instance: "abcdefghijklmnopqrstuvwxyz".into() };
    let to = Recipient { agent: "parlo".into(), instance: Some(keys::instance_id(&install().verifying_key().to_bytes())) };
    let mut env = Envelope::new(id, from, to, NOW, Kind::Info, text);
    env.reply = Reply::Never;
    env
}

fn sealed_to(env: &mut Envelope, install_key: &SigningKey) {
    env.seal_body(&jekt_core::seal::seal_key_of(&install_key.verifying_key())).expect("seals");
}

fn wire(env: &Envelope) -> String {
    let signed = envelope::sign(env, &agent()).expect("signs");
    format!("{PREFIX}{}", serde_json::to_string(&signed.to_value()).unwrap())
}

fn expect<'a>(key: &'a [u8], secret: Option<&'a [u8; 32]>) -> Expect<'a> {
    Expect { msgid: MSG, source: "beeb", target: "parlo", key: Some(key), now: NOW + 5, window_secs: 600, quote_tie: None, seal_secret: secret }
}

fn refused(wire: &str, expect: &Expect<'_>) -> Refusal {
    match open(wire, expect) {
        Inbound::Refused(why) => why,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_body_sealed_to_this_install_opens_to_its_text_and_the_wire_does_not_carry_it() {
    let mut env = envelope(MSG, "the plan: ship on Friday");
    sealed_to(&mut env, &install());
    let text = wire(&env);
    assert!(!text.contains("Friday"), "the wire holds a ciphertext, not the words");
    let key = agent().verifying_key().to_bytes();
    let secret = jekt_core::seal::secret_of(&install());
    match open(&text, &expect(&key, Some(&secret))) {
        Inbound::V2 { text, delivery } => {
            assert_eq!(text, "the plan: ship on Friday");
            assert_eq!((delivery.kind, delivery.reply), ("info", "none"));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_install_with_no_secret_or_another_installs_refuses_a_sealed_body() {
    let mut env = envelope(MSG, "private words");
    sealed_to(&mut env, &install());
    let text = wire(&env);
    let key = agent().verifying_key().to_bytes();
    assert_eq!(refused(&text, &expect(&key, None)), Refusal::UnsupportedBody);
    let other = jekt_core::seal::secret_of(&SigningKey::from_bytes(&[10; 32]));
    assert!(matches!(open(&text, &expect(&key, Some(&other))), Inbound::Refused(_)), "another install's secret opens nothing");
}

#[test]
fn a_sealed_body_moved_into_another_envelope_does_not_open() {
    let mut original = envelope("sealed-0000002", "for the first message only");
    sealed_to(&mut original, &install());
    let mut moved = envelope(MSG, "");
    moved.body = original.body.clone();
    let key = agent().verifying_key().to_bytes();
    let secret = jekt_core::seal::secret_of(&install());
    assert!(matches!(open(&wire(&moved), &expect(&key, Some(&secret))), Inbound::Refused(_)), "the ciphertext is bound to the envelope it was made for");
}

#[test]
fn a_plain_body_still_opens_with_or_without_a_secret() {
    let env = envelope(MSG, "plain words");
    let key = agent().verifying_key().to_bytes();
    let secret = jekt_core::seal::secret_of(&install());
    for s in [None, Some(&secret)] {
        assert!(matches!(open(&wire(&env), &expect(&key, s)), Inbound::V2 { ref text, .. } if text == "plain words"));
    }
}

/// With no key to check the sender against (its key could not be proven now), a sealed body is still opened with this install's own secret, so
/// the message is not lost. What comes out is `Unsigned`: the words of a message nothing proved, shown as version 1 with every mark of an
/// unproven sender. Opening proves nothing of who sealed it (anyone may seal to a public key).
fn unkeyed(secret: Option<&[u8; 32]>) -> Expect<'_> {
    Expect { msgid: MSG, source: "beeb", target: "parlo", key: None, now: NOW + 5, window_secs: 600, quote_tie: None, seal_secret: secret }
}

#[test]
fn a_sealed_body_with_no_key_to_check_it_against_opens_as_unsigned_words_and_nothing_more() {
    let mut env = envelope(MSG, "the plan: ship on Friday");
    sealed_to(&mut env, &install());
    let secret = jekt_core::seal::secret_of(&install());
    assert_eq!(open(&wire(&env), &unkeyed(Some(&secret))), Inbound::Unsigned("the plan: ship on Friday".into()));
}

#[test]
fn a_sealed_body_with_no_key_is_refused_when_it_cannot_be_opened_for_this_envelope() {
    let mut env = envelope(MSG, "private words");
    sealed_to(&mut env, &install());
    let text = wire(&env);
    assert_eq!(refused(&text, &unkeyed(None)), Refusal::UnsupportedBody, "no secret here");
    let other = jekt_core::seal::secret_of(&SigningKey::from_bytes(&[10; 32]));
    assert!(matches!(open(&text, &unkeyed(Some(&other))), Inbound::Refused(_)), "another install's secret opens nothing");
    let mut original = envelope("sealed-0000002", "for the first message only");
    sealed_to(&mut original, &install());
    let mut moved = envelope(MSG, "");
    moved.body = original.body.clone();
    let secret = jekt_core::seal::secret_of(&install());
    assert!(matches!(open(&wire(&moved), &unkeyed(Some(&secret))), Inbound::Refused(_)), "the ciphertext is bound to its own envelope");
}

#[test]
fn a_sealed_body_with_no_key_must_still_agree_with_the_transport_about_who_sent_what_to_whom() {
    let mut env = envelope(MSG, "private words");
    sealed_to(&mut env, &install());
    let text = wire(&env);
    let secret = jekt_core::seal::secret_of(&install());
    for (id, source, target) in [("sealed-0000009", "beeb", "parlo"), (MSG, "lazo", "parlo"), (MSG, "beeb", "lazo")] {
        let expect = Expect { msgid: id, source, target, ..unkeyed(Some(&secret)) };
        assert_eq!(refused(&text, &expect), Refusal::Malformed, "{id} {source} {target}");
    }
}

#[test]
fn a_key_that_does_not_check_still_refuses_a_sealed_body_the_secret_could_open() {
    let mut env = envelope(MSG, "private words");
    sealed_to(&mut env, &install());
    let secret = jekt_core::seal::secret_of(&install());
    let wrong = SigningKey::from_bytes(&[11; 32]).verifying_key().to_bytes();
    assert_eq!(refused(&wire(&env), &expect(&wrong, Some(&secret))), Refusal::SignatureInvalid, "decrypting is never a reason to believe it");
}
