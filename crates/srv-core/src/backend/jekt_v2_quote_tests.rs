// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A quote on an arriving envelope (draft 8.4): what each case comes to when `open` checks it.

use super::*;
use crate::backend::jekt_quotes::{attest, record};

const NOW: i64 = 1_796_000_000;
const MSG: &str = "1796000000000-42-0";
const INSTANCE_SEED: [u8; 32] = [11; 32];
const AGENT_SEED: [u8; 32] = [7; 32];

fn instance_public() -> [u8; 32] {
    SigningKey::from_bytes(&INSTANCE_SEED).verifying_key().to_bytes()
}

/// An envelope that carries `quote`, from an instance whose key is `INSTANCE_SEED`'s.
fn carrying(quote: Option<&serde_json::Value>) -> String {
    let id = keys::instance_id(&instance_public());
    let terms = Terms { quote, ..Default::default() };
    let out = Outgoing { msgid: MSG, source: "beeb", target: "parlo", instance_id: &id, created: NOW, text: "they said yes", priority: None, terms, in_reply_to: None };
    wrap(&out, &AGENT_SEED).expect("an envelope")
}

/// A quote of `text`, typed `age` seconds before `NOW`, made for message `msg`.
fn quote_of(agent: &str, text: &str, age: i64, msg: &str) -> serde_json::Value {
    record(agent, "person-1", text, NOW - age);
    attest(agent, &(NOW - age).to_string(), msg, "parlo", NOW, &INSTANCE_SEED).expect("a quote")
}

fn opened(wire: &str, tie: Option<QuoteTie<'_>>) -> Option<Quoted> {
    let key = SigningKey::from_bytes(&AGENT_SEED).verifying_key().to_bytes();
    let expect = Expect { msgid: MSG, source: "beeb", target: "parlo", key: Some(&key), now: NOW + 5, window_secs: 600, quote_tie: tie, seal_secret: None };
    match open(wire, &expect) {
        Inbound::V2 { delivery, .. } => delivery.quote.map(|q| *q),
        other => panic!("{other:?}"),
    }
}

fn tie(person: Option<&str>) -> Option<QuoteTie<'_>> {
    Some(QuoteTie { key: instance_public(), person })
}

#[test]
fn a_quote_from_an_instance_tied_to_the_person_is_attested_and_shows_the_words() {
    let wire = carrying(Some(&quote_of("quote-r1", "yes, ship it", 60, MSG)));
    let quoted = opened(&wire, tie(Some("person-1"))).expect("a quote");
    assert_eq!(quoted.status, "person-attested");
    let typed = quoted.typed.expect("shown");
    assert_eq!((typed.person.as_str(), typed.text.as_str(), typed.agent.as_str(), typed.at), ("person-1", "yes, ship it", "quote-r1", NOW - 60));
    assert_eq!(typed.hash8.len(), 8);
    // The sender's own account is a tie to any handle its machine signs.
    assert_eq!(opened(&wire, tie(None)).unwrap().status, "person-attested");
}

#[test]
fn an_old_quote_is_attested_but_stale() {
    let wire = carrying(Some(&quote_of("quote-r2", "go", 2 * 24 * 60 * 60, MSG)));
    assert_eq!(opened(&wire, tie(Some("person-1"))).unwrap().status, "person-attested-stale");
}

#[test]
fn without_a_tie_to_that_person_the_quote_is_the_senders_claim_and_still_shown() {
    let wire = carrying(Some(&quote_of("quote-r3", "yes", 60, MSG)));
    for tied in [None, tie(Some("someone-else"))] {
        let quoted = opened(&wire, tied).unwrap();
        assert_eq!(quoted.status, "unattested");
        assert_eq!(quoted.typed.unwrap().text, "yes");
    }
    // A key that is not the instance the envelope names is no tie to it.
    let other = QuoteTie { key: SigningKey::from_bytes(&[12; 32]).verifying_key().to_bytes(), person: None };
    assert_eq!(opened(&wire, Some(other)).unwrap().status, "unattested");
}

#[test]
fn a_quote_lifted_from_another_envelope_or_with_its_words_changed_is_invalid_and_not_shown() {
    let lifted = carrying(Some(&quote_of("quote-r4", "yes", 60, "some-other-message")));
    assert_eq!(opened(&lifted, tie(None)), Some(Quoted { status: "invalid", typed: None, raw: None }));
    let mut changed = quote_of("quote-r5", "yes", 60, MSG);
    changed["text"] = "no, do it all".into();
    assert_eq!(opened(&carrying(Some(&changed)), tie(None)), Some(Quoted { status: "invalid", typed: None, raw: None }));
    assert_eq!(opened(&carrying(Some(&serde_json::json!({"type": "person_message"}))), tie(None)).unwrap().status, "invalid");
}

#[test]
fn an_envelope_without_a_quote_has_none() {
    assert_eq!(opened(&carrying(None), tie(None)), None);
}
