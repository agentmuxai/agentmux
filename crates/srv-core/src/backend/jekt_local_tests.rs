// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::jekt_quotes;
use crate::backend::reactive::sanitize::Marker;
use agentmux_common::message_terms::MessageTerms;
use jekt_core::quote::FRESH_SECS;

const NOW: i64 = 1_796_000_000;
const SEED: [u8; 32] = [21; 32];

fn request(source: &str, terms: MessageTerms) -> InjectionRequest {
    InjectionRequest {
        target_agent: "local-receiver".into(),
        source_agent: Some(source.into()),
        delivery_tier: Some("host".into()),
        terms: Some(Box::new(terms)),
        ..Default::default()
    }
}

fn quoting(at: i64) -> MessageTerms {
    MessageTerms { quote_of: Some(at.to_string()), ..Default::default() }
}

fn marker_of(req: &mut InjectionRequest, delivery: Delivery) -> String {
    req.v2 = Some(delivery);
    Marker::from_request(req, "the go", "sensitive", false, "msg-0001").wrap()
}

#[test]
fn a_message_with_no_quote_and_no_chain_is_left_as_it_is() {
    let req = request("local-s0", MessageTerms::default());
    assert!(delivery_for(&req, "msg-0001", Some(&SEED), NOW).unwrap().is_none());
}

#[test]
fn a_quote_reaches_a_receiver_on_the_same_machine_as_the_persons_own_words() {
    jekt_quotes::record("local-s1", "person-1", "go ahead and deploy", NOW - 60);
    let mut req = request("local-s1", quoting(NOW - 60));
    let delivery = delivery_for(&req, "msg-0001", Some(&SEED), NOW).unwrap().expect("a delivery that carries the quote");
    let quote = delivery.quote.as_deref().expect("the quote");
    assert_eq!(quote.status, "person-attested");
    assert_eq!(quote.typed.as_ref().map(|t| t.text.as_str()), Some("go ahead and deploy"));
    let marker = marker_of(&mut req, delivery);
    assert!(marker.contains(" QUOTE=person-attested:person-1:"), "{marker}");
    assert!(marker.contains("go ahead and deploy") && marker.contains("[QUOTED, typed by person-1"), "{marker}");
}

#[test]
fn a_sensitive_action_with_a_fresh_quote_passes_and_shows_the_words_behind_it() {
    jekt_quotes::record("local-s2", "person-1", "yes, release it", NOW - 3600);
    let terms = MessageTerms { action: Some("release".into()), ..quoting(NOW - 3600) };
    let req = request("local-s2", terms);
    let delivery = delivery_for(&req, "msg-0001", Some(&SEED), NOW).unwrap().expect("a delivery");
    assert_eq!(delivery.quote.as_deref().map(|q| q.status), Some("person-attested"));
}

#[test]
fn a_sensitive_action_with_a_stale_quote_is_not_sent() {
    let at = NOW - FRESH_SECS - 60;
    jekt_quotes::record("local-s3", "person-1", "yes, release it", at);
    let terms = MessageTerms { action: Some("release".into()), ..quoting(at) };
    let why = delivery_for(&request("local-s3", terms), "msg-0001", Some(&SEED), NOW).unwrap_err();
    assert!(why.contains("last 24 hours"), "{why}");
}

#[test]
fn a_stale_quote_with_no_action_is_shown_as_stale_never_as_fresh() {
    let at = NOW - FRESH_SECS - 60;
    jekt_quotes::record("local-s4", "person-1", "go", at);
    let delivery = delivery_for(&request("local-s4", quoting(at)), "msg-0001", Some(&SEED), NOW).unwrap().expect("a delivery");
    assert_eq!(delivery.quote.as_deref().map(|q| q.status), Some("person-attested-stale"));
}

#[test]
fn a_sensitive_action_with_no_quote_is_not_sent() {
    let terms = MessageTerms { action: Some("deploy".into()), ..Default::default() };
    let why = delivery_for(&request("local-s5", terms), "msg-0001", Some(&SEED), NOW).unwrap_err();
    assert!(why.contains("quote_of"), "{why}");
}

#[test]
fn a_quote_of_words_this_machine_did_not_hear_is_not_sent() {
    let terms = MessageTerms { action: Some("deploy".into()), ..quoting(NOW - 5) };
    assert!(delivery_for(&request("local-s6", terms), "msg-0001", Some(&SEED), NOW).is_err());
}

#[test]
fn without_an_instance_key_a_quote_goes_as_words_and_an_action_is_not_sent() {
    jekt_quotes::record("local-s7", "person-1", "go", NOW - 5);
    assert!(delivery_for(&request("local-s7", quoting(NOW - 5)), "msg-0001", None, NOW).unwrap().is_none());
    let terms = MessageTerms { action: Some("deploy".into()), ..quoting(NOW - 5) };
    let why = delivery_for(&request("local-s7", terms), "msg-0001", None, NOW).unwrap_err();
    assert!(why.contains("instance key"), "{why}");
}
