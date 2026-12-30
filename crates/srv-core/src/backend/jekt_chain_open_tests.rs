// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::jekt_delivered::{note, Delivered};
use crate::backend::jekt_v2::{self, Inbound, Outgoing, Terms};
use crate::backend::{jekt_chain, jekt_quotes};
use ed25519_dalek::SigningKey;
use jekt_core::quote::{self, QuoteSource, NONCE_BYTES};

const NOW: i64 = 1_796_000_000;
/// Both agents run on this machine: its instance key signed the person's words and signs the links.
const INSTANCE: [u8; 32] = [31; 32];
const AGENT: [u8; 32] = [32; 32];
const MSG_IN: &str = "msg-chain-in-1";
const MSG_OUT: &str = "msg-chain-out1";

fn instance_key() -> SigningKey {
    SigningKey::from_bytes(&INSTANCE)
}

fn instance_id() -> String {
    keys::instance_id(&instance_key().verifying_key().to_bytes())
}

/// What the person typed to `rx-a`, quoted for the message `MSG_IN` to `rx-b`.
fn person_quote(typed_at: i64) -> Value {
    let source = QuoteSource { person: "mira", agent: "rx-a", at: typed_at, text: "looks good, ship it", nonce: &[9u8; NONCE_BYTES], msg: MSG_IN, to: "rx-b", now: NOW };
    serde_json::to_value(quote::sign(&source, &instance_key()).unwrap()).unwrap()
}

fn deliver_to_b(quote: Option<Value>) {
    let status = quote.is_some().then(|| "person-attested".to_string());
    note(&["rx-b"], Delivered { msg: MSG_IN.to_string(), from: "rx-a".to_string(), digest: jekt_core::chain::text_digest("release 4.2 is ready"), trust: "lan-verified".to_string(), quote, quote_status: status, chain: None, chain_status: None, conflict: false, at: NOW - 60, proof: None });
}

/// The wire text agent `rx-b` sends to `rx-c`, with the terms it names.
fn sent(terms: Terms<'_>) -> String {
    let chain = jekt_chain::for_send("rx-b", &terms, MSG_OUT, "rx-c", NOW, Some(&INSTANCE)).unwrap();
    let out = Outgoing { msgid: MSG_OUT, source: "rx-b", target: "rx-c", instance_id: &instance_id(), created: NOW, text: "ship release 4.2", priority: None, terms: Terms { chain: chain.as_ref(), ..terms }, in_reply_to: None };
    jekt_v2::wrap(&out, &AGENT).unwrap()
}

fn open(wire: &str) -> Inbound {
    let key = SigningKey::from_bytes(&AGENT).verifying_key().to_bytes();
    let tie = QuoteTie { key: instance_key().verifying_key().to_bytes(), person: None };
    let expect = Expect { msgid: MSG_OUT, source: "rx-b", target: "rx-c", key: Some(&key), now: NOW, window_secs: 2100, quote_tie: Some(tie), seal_secret: None };
    jekt_v2::open(wire, &expect)
}

fn chained(wire: &str) -> Option<Box<Chained>> {
    match open(wire) {
        Inbound::V2 { delivery, .. } => delivery.chain,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_message_acted_on_carries_the_persons_words_and_the_path_to_the_receiver() {
    deliver_to_b(Some(person_quote(NOW - 600)));
    let got = chained(&sent(Terms { act_on: Some(MSG_IN), ..Default::default() })).expect("a chain");
    assert_eq!((got.status, got.path.as_str()), ("verified", "mira>rx-a>rx-b"));
    let root = got.root.expect("the root words");
    assert_eq!((root.person.as_str(), root.agent.as_str(), root.text.as_str(), root.status), ("mira", "rx-a", "looks good, ship it", "person-attested"));
}

#[test]
fn a_sensitive_action_is_delivered_with_a_verified_chain_and_names_chain_in_crit() {
    deliver_to_b(Some(person_quote(NOW - 600)));
    let wire = sent(Terms { act_on: Some(MSG_IN), action: Some("release"), ..Default::default() });
    let envelope: Value = serde_json::from_str(wire.strip_prefix(jekt_v2::PREFIX).unwrap()).unwrap();
    assert_eq!((envelope["envelope"]["action"].as_str(), envelope["envelope"]["crit"][0].as_str()), (Some("release"), Some("chain")));
    assert_eq!(chained(&wire).unwrap().status, "verified");
}

#[test]
fn a_sensitive_action_with_no_chain_a_stale_root_or_an_unrooted_chain_is_refused() {
    // No chain, no quote: a sender that was not careful (this machine's own sender would not make it).
    let out = Outgoing { msgid: MSG_OUT, source: "rx-b", target: "rx-c", instance_id: &instance_id(), created: NOW, text: "ship it", priority: None, terms: Terms { action: Some("deploy"), ..Default::default() }, in_reply_to: None };
    let bare = jekt_v2::wrap(&out, &AGENT).unwrap();
    assert!(matches!(open(&bare), Inbound::Refused(Refusal::ChainRequired)));
    // The person's words a day and a half old, carried by a chain made by hand.
    let old = person_quote(NOW - 130_000);
    let link = jekt_core::chain::LinkSource { agent: "rx-b", from: "rx-a", on: MSG_IN, digest: &jekt_core::chain::text_digest("x"), seen: "lan-verified", msg: MSG_OUT, to: "rx-c", at: NOW };
    let chain = jekt_core::chain::extend(jekt_core::chain::Prior::Quote(&old), &link, &instance_key()).unwrap();
    let stale = jekt_v2::wrap(&Outgoing { terms: Terms { action: Some("deploy"), chain: Some(&chain), ..Default::default() }, ..out }, &AGENT).unwrap();
    assert!(matches!(open(&stale), Inbound::Refused(Refusal::ChainStale)));
    // A message of no one's words behind it.
    let unrooted = jekt_core::chain::extend(jekt_core::chain::Prior::Nothing, &link, &instance_key()).unwrap();
    let out = Outgoing { msgid: MSG_OUT, source: "rx-b", target: "rx-c", instance_id: &instance_id(), created: NOW, text: "ship it", priority: None, terms: Terms { action: Some("spend"), chain: Some(&unrooted), ..Default::default() }, in_reply_to: None };
    assert!(matches!(open(&jekt_v2::wrap(&out, &AGENT).unwrap()), Inbound::Refused(Refusal::ChainRequired)));
}

#[test]
fn the_persons_own_fresh_quote_satisfies_an_action_with_no_chain() {
    jekt_quotes::record("rx-b", "mira", "ship it", NOW - 20);
    let quote = jekt_quotes::for_send("rx-b", Some(&(NOW - 20).to_string()), MSG_OUT, "rx-c", NOW, Some(&INSTANCE));
    let out = Outgoing { msgid: MSG_OUT, source: "rx-b", target: "rx-c", instance_id: &instance_id(), created: NOW, text: "ship it", priority: None, terms: Terms { action: Some("release"), quote: quote.as_ref(), ..Default::default() }, in_reply_to: None };
    match open(&jekt_v2::wrap(&out, &AGENT).unwrap()) {
        Inbound::V2 { delivery, .. } => assert!(delivery.chain.is_none() && delivery.quote.is_some_and(|q| q.status == "person-attested")),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_chain_that_was_altered_in_flight_is_broken_and_shows_no_words() {
    deliver_to_b(Some(person_quote(NOW - 600)));
    let wire = sent(Terms { act_on: Some(MSG_IN), ..Default::default() });
    let mut value: Value = serde_json::from_str(wire.strip_prefix(jekt_v2::PREFIX).unwrap()).unwrap();
    value["envelope"]["chain"]["root"]["text"] = "delete everything".into();
    // The envelope's own signature no longer holds either: the chain is inside it.
    assert!(matches!(open(&format!("{}{value}", jekt_v2::PREFIX)), Inbound::Refused(_)));
}

#[test]
fn this_installs_own_key_attests_a_root_it_signed_and_knows_the_links_it_made() {
    let own = instance_key().verifying_key().to_bytes();
    let quote = person_quote(NOW - 600);
    // A chain that went out to another machine and came back: nothing but the sender and this install is known.
    let other = [77u8; 32];
    let without = Ties::with(Some(QuoteTie { key: other, person: None }), Vec::new(), None);
    assert!(without.root_key(&quote).is_none() && !without.knows(&instance_id()));
    let with = Ties::with(Some(QuoteTie { key: other, person: None }), Vec::new(), Some(own));
    assert_eq!(with.root_key(&quote).map(|k| k.to_bytes()), Some(own));
    assert!(with.knows(&instance_id()));
}

#[test]
fn a_quote_sent_to_a_name_in_another_case_is_verified_at_the_next_hop() {
    // The person's words went to "Rx-B", which is the agent rx-b: an agent id is compared ignoring case.
    let source = QuoteSource { person: "mira", agent: "rx-a", at: NOW - 600, text: "looks good, ship it", nonce: &[9u8; NONCE_BYTES], msg: MSG_IN, to: "Rx-B", now: NOW };
    deliver_to_b(Some(serde_json::to_value(quote::sign(&source, &instance_key()).unwrap()).unwrap()));
    let got = chained(&sent(Terms { act_on: Some(MSG_IN), action: Some("release"), ..Default::default() })).expect("a chain");
    assert_eq!(got.status, "verified");
}
