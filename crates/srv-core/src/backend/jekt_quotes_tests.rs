// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use ed25519_dalek::SigningKey;
use jekt_core::quote::{check_quote, QuoteContext, QuoteStatus};

const NOW: i64 = 1_796_000_000;
const SEED: [u8; 32] = [11; 32];

fn instance() -> SigningKey {
    SigningKey::from_bytes(&SEED)
}

#[test]
fn only_the_numbers_of_a_person_header_are_read_as_a_time() {
    assert_eq!(mark_seconds("[USER:FROM=user TS=1796030203]\nhi"), Some(1_796_030_203));
    assert_eq!(mark_seconds("[USER:FROM=user VIA=chat TS=1796030203]\nhi"), Some(1_796_030_203));
    for not_a_person in ["[JEKT:FROM=agent1 TS=1796030203]\nhi", "[BROADCAST:FROM=user VIA=swarm TS=1]\nx", "[USER:FROM=user TS=]\nhi", "hi"] {
        assert_eq!(mark_seconds(not_a_person), None, "{not_a_person}");
    }
}

#[test]
fn a_quote_carries_the_words_this_machine_heard_and_the_message_it_was_made_for() {
    record("quote-a1", "person-1", "yes, ship it", NOW - 60);
    let quote = attest("quote-a1", &(NOW - 60).to_string(), "msg-00000001", "parlo", NOW, &SEED).unwrap();
    assert_eq!(quote["text"], "yes, ship it");
    assert_eq!(quote["person"], "person-1");
    assert_eq!(quote["agent"], "quote-a1");
    assert_eq!((quote["msg"].as_str(), quote["to"].as_str()), (Some("msg-00000001"), Some("parlo")));
    // The receiver's check (draft 8.4) accepts it against the instance's key, and only for that message and recipient.
    let ctx = |msg_id, to_agent| QuoteContext { msg_id, to_agent, now: NOW, skew_secs: 30 };
    let key = instance().verifying_key();
    assert_eq!(check_quote(&quote, Some(&key), &ctx("msg-00000001", "parlo")), QuoteStatus::PersonAttested);
    assert_eq!(check_quote(&quote, Some(&key), &ctx("msg-00000002", "parlo")), QuoteStatus::Invalid);
    assert_eq!(check_quote(&quote, Some(&key), &ctx("msg-00000001", "other")), QuoteStatus::Invalid);
}

#[test]
fn each_quote_has_its_own_nonce() {
    record("quote-a2", "p", "go", NOW - 5);
    let first = attest("quote-a2", &(NOW - 5).to_string(), "msg-00000001", "parlo", NOW, &SEED).unwrap();
    let second = attest("quote-a2", &(NOW - 5).to_string(), "msg-00000001", "parlo", NOW, &SEED).unwrap();
    assert_ne!(first["nonce"], second["nonce"]);
}

#[test]
fn a_message_that_is_not_in_the_record_is_refused() {
    record("quote-a3", "p", "go", NOW - 5);
    let refused = |agent: &str, id: &str| attest(agent, id, "msg-00000001", "parlo", NOW, &SEED).unwrap_err();
    assert!(refused("quote-a3", &(NOW - 4).to_string()).contains("no message your person typed"));
    assert!(refused("quote-nobody", &(NOW - 5).to_string()).contains("no message your person typed"));
    assert!(refused("quote-a3", "yes, ship it").contains("number after TS="), "words are not an id");
}

#[test]
fn what_a_person_typed_to_one_agent_cannot_be_quoted_by_another() {
    record("quote-a4", "p", "private to a4", NOW - 5);
    assert!(attest("quote-a5", &(NOW - 5).to_string(), "msg-00000001", "parlo", NOW, &SEED).is_err());
}

#[test]
fn a_message_older_than_seven_days_is_refused() {
    record("quote-a6", "p", "old", NOW - MAX_QUOTE_AGE_SECS - 1);
    record("quote-a6", "p", "edge", NOW - MAX_QUOTE_AGE_SECS);
    assert!(attest("quote-a6", &(NOW - MAX_QUOTE_AGE_SECS - 1).to_string(), "msg-00000001", "parlo", NOW, &SEED).unwrap_err().contains("seven days"));
    assert!(attest("quote-a6", &(NOW - MAX_QUOTE_AGE_SECS).to_string(), "msg-00000001", "parlo", NOW, &SEED).is_ok());
}

#[test]
fn two_messages_in_one_second_name_neither() {
    record("quote-a7", "p", "one", NOW - 5);
    record("quote-a7", "p", "two", NOW - 5);
    assert!(find("quote-a7", &(NOW - 5).to_string(), NOW).unwrap_err().contains("more than one"));
}

#[test]
fn words_too_long_or_with_a_control_character_are_not_quoted() {
    record("quote-a8", "p", &"x".repeat(MAX_QUOTE_TEXT_BYTES + 1), NOW - 5);
    assert!(attest("quote-a8", &(NOW - 5).to_string(), "msg-00000001", "parlo", NOW, &SEED).unwrap_err().contains("too long"));
    record("quote-a9", "p", "bell\u{7}", NOW - 5);
    assert!(attest("quote-a9", &(NOW - 5).to_string(), "msg-00000001", "parlo", NOW, &SEED).unwrap_err().contains("control character"));
}

#[test]
fn the_record_keeps_the_newest_few() {
    for n in 0..(PER_AGENT as i64 + 5) {
        record("quote-b1", "p", "m", NOW - 1000 + n);
    }
    assert!(find("quote-b1", &(NOW - 1000).to_string(), NOW).is_err(), "the oldest was dropped");
    assert!(find("quote-b1", &(NOW - 1000 + PER_AGENT as i64 + 4).to_string(), NOW).is_ok());
}

#[test]
fn a_key_of_the_wrong_size_signs_nothing() {
    record("quote-b2", "p", "go", NOW - 5);
    assert!(attest("quote-b2", &(NOW - 5).to_string(), "msg-00000001", "parlo", NOW, &[1, 2, 3]).unwrap_err().contains("instance key"));
}

#[test]
fn an_agent_name_is_matched_without_regard_to_case() {
    record("Quote-B3", "p", "go", NOW - 5);
    assert!(find("quote-b3", &(NOW - 5).to_string(), NOW).is_ok());
}

#[test]
fn an_envelope_made_with_a_quote_carries_it_and_the_receivers_check_passes() {
    use crate::backend::jekt_v2::{wrap, Outgoing, Terms, PREFIX};
    record("quote-w1", "person-w", "do it", NOW - 40);
    let quote = for_send("quote-w1", Some(&(NOW - 40).to_string()), "msg-00000009", "parlo", NOW, Some(&SEED));
    let out = Outgoing {
        msgid: "msg-00000009",
        source: "quote-w1",
        target: "parlo",
        instance_id: "abcdefghijklmnopqrstuvwxyz",
        created: NOW,
        text: "they said do it",
        priority: None,
        terms: Terms { quote: quote.as_ref(), ..Default::default() },
        in_reply_to: None,
    };
    let wire = wrap(&out, &[5; 32]).expect("an envelope");
    let signed: serde_json::Value = serde_json::from_str(wire.strip_prefix(PREFIX).unwrap()).unwrap();
    let carried = &signed["envelope"]["quote"];
    let ctx = QuoteContext { msg_id: "msg-00000009", to_agent: "parlo", now: NOW, skew_secs: 30 };
    assert_eq!(check_quote(carried, Some(&instance().verifying_key()), &ctx), QuoteStatus::PersonAttested);
    assert_eq!(check_quote(carried, None, &ctx), QuoteStatus::Unattested, "with no key tied to the person it is only the sender's claim");
}

#[test]
fn an_agent_can_quote_under_either_name_it_goes_by_and_one_message_noted_twice_is_one_message() {
    let from = crate::backend::message_origin::MessageOrigin::user();
    let marked = format!("[USER:FROM=user TS={}]\nship it", NOW - 20);
    note_person_input(&from, &["quote-live", "quote-stable"], "ship it", &marked);
    note_person_input(&from, &["quote-live"], "ship it", &marked);
    for name in ["quote-live", "Quote-Stable"] {
        assert_eq!(find(name, &(NOW - 20).to_string(), NOW).unwrap().text.as_deref(), Some("ship it"), "{name}");
    }
}

#[test]
fn what_a_person_typed_can_still_be_quoted_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wan.db");
    let key = seal::test_key();
    let id = (NOW - 60).to_string();
    let before = WanIdentityStore::open(&path).unwrap();
    record_in(Some((&before, &key)), "quote-r1", "person-1", "yes, deploy it", NOW - 60);
    drop(before);
    // A new process: nothing in memory, the store opened again.
    record_lock().remove("quote-r1");
    let after = WanIdentityStore::open(&path).unwrap();
    let heard = find_in(Some((&after, &key)), "Quote-R1", &id, NOW).unwrap();
    assert_eq!(heard.text.as_deref(), Some("yes, deploy it"));
    // A row counts only as it was written: under another agent's name it does not open.
    after.conn_for_test().execute("UPDATE person_heard SET agent = 'quote-r2'", []).unwrap();
    assert!(find_in(Some((&after, &key)), "quote-r2", &id, NOW).unwrap_err().contains("no message your person typed"));
}
