// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A service envelope on arrival (Jekt v2 draft, part 4): what `open_with` makes of it against a registry.

use super::*;
use crate::backend::jekt_services::Services;
use jekt_core::envelope::Tier;
use jekt_core::service::Entry;

const NOW: i64 = 1_796_000_000;
const MSG: &str = "svc-0000001";
const SERVICE_SEED: [u8; 32] = [7; 32];

fn service_key() -> SigningKey {
    SigningKey::from_bytes(&SERVICE_SEED)
}

fn registry(max_tier: Tier) -> Services {
    Services(vec![Entry {
        name: "ci".into(),
        keys: vec![service_key().verifying_key()],
        kinds: vec![Kind::Info, Kind::Status, Kind::Result],
        max_tier,
        to: vec!["*".into()],
    }])
}

fn service_envelope() -> Envelope {
    let from = Sender { agent: "ci".into(), key: keys::key_id(&service_key().verifying_key().to_bytes()), instance: "abcdefghijklmnopqrstuvwxyz".into() };
    let mut env = Envelope::new(MSG, from, Recipient { agent: "parlo".into(), instance: None }, NOW, Kind::Status, "the build passed");
    env.reply = Reply::Never;
    env.service = Some("ci".into());
    env.crit = Some(vec!["service".into()]);
    env
}

fn signed(env: &Envelope) -> String {
    let wire = envelope::sign(env, &service_key()).expect("signs");
    format!("{PREFIX}{}", serde_json::to_string(&wire.to_value()).unwrap())
}

fn expect<'a>() -> Expect<'a> {
    Expect { msgid: MSG, source: "ci", target: "parlo", key: None, now: NOW + 5, window_secs: 600, quote_tie: None, seal_secret: None }
}

fn refused(wire: &str, registry: &Services) -> Refusal {
    match open_with(wire, &expect(), registry) {
        Inbound::Refused(why) => why,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_service_envelope_from_a_registered_key_opens_as_that_service_with_the_entrys_tier() {
    match open_with(&signed(&service_envelope()), &expect(), &registry(Tier::Info)) {
        Inbound::V2 { text, delivery } => {
            assert_eq!(text, "the build passed");
            assert_eq!(delivery.reply, "none");
            assert!(delivery.due.is_none() && delivery.quote.is_none(), "a service takes no receipt and carries no quote");
            let admitted = delivery.service.expect("admitted as a service");
            assert_eq!((admitted.name.as_str(), admitted.tier), ("ci", Tier::Info));
        }
        other => panic!("{other:?}"),
    }
    let Inbound::V2 { delivery, .. } = open_with(&signed(&service_envelope()), &expect(), &registry(Tier::Coord)) else { panic!("opens") };
    assert_eq!(delivery.service.unwrap().tier, Tier::Coord);
}

#[test]
fn a_service_the_registry_does_not_hold_or_a_key_it_does_not_list_is_not_certified() {
    assert_eq!(refused(&signed(&service_envelope()), &Services(Vec::new())), Refusal::NotCertified, "an empty registry accepts no service");
    let mut other_key = registry(Tier::Info);
    other_key.0[0].keys = vec![SigningKey::from_bytes(&[9; 32]).verifying_key()];
    assert_eq!(refused(&signed(&service_envelope()), &other_key), Refusal::NotCertified);
    let transport = SigningKey::from_bytes(&[3; 32]).verifying_key().to_bytes();
    // A key the transport proved changes nothing: the registry's key is the one that is checked.
    let with_transport_key = Expect { key: Some(&transport), ..expect() };
    assert!(matches!(open_with(&signed(&service_envelope()), &with_transport_key, &registry(Tier::Info)), Inbound::V2 { .. }));
    assert!(matches!(open_with(&signed(&service_envelope()), &with_transport_key, &Services(Vec::new())), Inbound::Refused(Refusal::NotCertified)));
}

#[test]
fn a_kind_or_a_recipient_the_entry_does_not_allow_is_not_permitted() {
    let mut work = service_envelope();
    work.kind = Kind::Work;
    assert_eq!(refused(&signed(&work), &registry(Tier::Info)), Refusal::NotPermitted);
    let mut narrow = registry(Tier::Info);
    narrow.0[0].to = vec!["someone-else".into()];
    assert_eq!(refused(&signed(&service_envelope()), &narrow), Refusal::NotPermitted);
}

#[test]
fn a_service_envelope_that_breaks_the_rules_of_part_4_is_malformed_or_refused() {
    // The rules of section 2 that the sender must keep (`crit`, `reply`, no receipt or quote) are jekt-core's: it will not sign
    // a service envelope that breaks them, and its vectors cover them. What is checked here is what this machine adds.
    let wire = signed(&service_envelope());
    assert_eq!(refused(&wire.replace("the build passed", "the build FAILED"), &registry(Tier::Info)), Refusal::SignatureInvalid);
    let wrong_sender = Expect { source: "someone", ..expect() };
    assert!(matches!(open_with(&wire, &wrong_sender, &registry(Tier::Info)), Inbound::Refused(Refusal::Malformed)), "the transport names another sender");
}

#[test]
fn a_declared_sensitive_notice_stays_sensitive() {
    let mut careful = service_envelope();
    careful.tier = Tier::Sensitive;
    let Inbound::V2 { delivery, .. } = open_with(&signed(&careful), &expect(), &registry(Tier::Info)) else { panic!("opens") };
    assert_eq!(delivery.service.unwrap().tier, Tier::Sensitive);
}
