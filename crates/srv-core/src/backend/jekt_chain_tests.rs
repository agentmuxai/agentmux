// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::jekt_delivered::note;
use jekt_core::chain::{ChainContext, ChainStatus};
use jekt_core::quote::{self, QuoteSource, NONCE_BYTES};

const NOW: i64 = 1_796_000_000;
const SEED: [u8; 32] = [21; 32];
/// The instance key of the machine that made the quote (the receiver's record ties it to the person).
const QUOTER: [u8; 32] = [22; 32];

fn terms<'a>(act_on: Option<&'a str>, action: Option<&'a str>, quote_of: Option<&'a str>) -> Terms<'a> {
    Terms { act_on, action, quote_of, ..Default::default() }
}

/// What the person typed to agent-a, quoted by agent-a's machine for a message to this agent.
fn person_quote(typed_at: i64) -> Value {
    let key = SigningKey::from_bytes(&QUOTER);
    let source = QuoteSource { person: "mira", agent: "agent-a", at: typed_at, text: "looks good, ship it", nonce: &[7u8; NONCE_BYTES], msg: "msg-00000001", to: "chain-b", now: NOW };
    serde_json::to_value(quote::sign(&source, &key).unwrap()).unwrap()
}

fn delivered(msg: &str, quote: Option<Value>, status: Option<&str>) -> Delivered {
    Delivered { msg: msg.to_string(), from: "agent-a".to_string(), digest: jekt_core::chain::text_digest("release 4.2 is ready"), trust: "lan-verified".to_string(), quote, quote_status: status.map(str::to_string), chain: None, chain_status: None, conflict: false, at: NOW - 60, proof: None }
}

#[test]
fn a_link_is_made_from_what_this_machine_delivered_and_the_receiver_can_check_it() {
    note(&["chain-b"], delivered("msg-00000001", Some(person_quote(NOW - 600)), Some("person-attested")));
    let t = terms(Some("msg-00000001"), Some("release"), None);
    let chain = for_send("chain-b", &t, "msg-00000002", "chain-c", NOW, Some(&SEED)).unwrap().expect("a chain");
    let b = SigningKey::from_bytes(&SEED).verifying_key();
    let quoter = SigningKey::from_bytes(&QUOTER).verifying_key();
    let known = |_: &str| false;
    let instance = jekt_core::keys::instance_id(&b.to_bytes());
    let ctx = ChainContext { msg_id: "msg-00000002", to_agent: "chain-c", from_agent: "chain-b", from_instance: &instance, now: NOW, skew_secs: 300, root_key: Some(&quoter), knows_instance: &known };
    let got = jekt_core::chain::check(&chain, &ctx).unwrap();
    assert_eq!(got.status, ChainStatus::Verified);
    assert_eq!(got.path_text(), "mira>agent-a>chain-b");
}

#[test]
fn an_agent_cannot_act_on_a_message_it_was_not_delivered() {
    note(&["chain-d"], delivered("msg-00000010", None, None));
    for (agent, id) in [("chain-e", "msg-00000010"), ("chain-d", "msg-00000011")] {
        let err = for_send(agent, &terms(Some(id), None, None), "msg-00000012", "x", NOW, Some(&SEED)).unwrap_err();
        assert!(err.contains("did not deliver"), "{err}");
    }
}

#[test]
fn a_message_that_carried_no_quote_starts_an_unrooted_chain_that_never_satisfies_an_action() {
    note(&["chain-f"], delivered("msg-00000020", None, None));
    let plain = terms(Some("msg-00000020"), None, None);
    let chain = for_send("chain-f", &plain, "msg-00000021", "chain-g", NOW, Some(&SEED)).unwrap().unwrap();
    assert!(chain.get("root").is_none());
    assert_eq!(chain["links"][0]["from"], "agent-a");
    let asked = terms(Some("msg-00000020"), Some("deploy"), None);
    assert!(check_terms("chain-f", &asked, NOW).unwrap_err().contains("your person's own words"));
}

#[test]
fn an_action_needs_a_fresh_attested_root_and_names_only_the_four() {
    note(&["chain-h"], delivered("msg-00000030", Some(person_quote(NOW - 600)), Some("person-attested")));
    for word in ["release", "deploy", "spend", "delete_secret"] {
        assert!(check_terms("chain-h", &terms(Some("msg-00000030"), Some(word), None), NOW).is_ok(), "{word}");
    }
    let err = check_terms("chain-h", &terms(Some("msg-00000030"), Some("launch"), None), NOW).unwrap_err();
    assert!(err.contains("delete_secret"), "{err}");
    // The same words a day and a second later are no longer fresh; a root this machine could not attest never was.
    assert!(check_terms("chain-h", &terms(Some("msg-00000030"), Some("release"), None), NOW + 86_400 - 600 + 1).is_err());
    note(&["chain-i"], delivered("msg-00000031", Some(person_quote(NOW - 600)), Some("unattested")));
    assert!(check_terms("chain-i", &terms(Some("msg-00000031"), Some("release"), None), NOW).is_err());
    note(&["chain-j"], delivered("msg-00000032", Some(person_quote(NOW - 600)), Some("person-attested-stale")));
    assert!(check_terms("chain-j", &terms(Some("msg-00000032"), Some("release"), None), NOW).is_err());
}

#[test]
fn a_fresh_message_of_the_persons_own_is_enough_for_an_action_with_no_chain() {
    jekt_quotes::record("chain-k", "mira", "ship it", NOW - 30);
    let id = (NOW - 30).to_string();
    assert!(check_terms("chain-k", &terms(None, Some("release"), Some(&id)), NOW).is_ok());
    assert!(for_send("chain-k", &terms(None, Some("release"), Some(&id)), "msg-00000040", "x", NOW, Some(&SEED)).unwrap().is_none(), "the quote travels on its own: no chain");
    jekt_quotes::record("chain-l", "mira", "ship it", NOW - 90_000);
    let old = (NOW - 90_000).to_string();
    assert!(check_terms("chain-l", &terms(None, Some("release"), Some(&old)), NOW).is_err(), "over 24 hours old");
    assert!(check_terms("chain-k", &terms(None, Some("release"), None), NOW).is_err(), "nothing named at all");
}

#[test]
fn an_unproven_message_is_acted_on_with_its_trust_value_shown_in_the_link() {
    let mut d = delivered("msg-00000050", None, None);
    d.trust = "network-claimed".to_string();
    note(&["chain-m"], d);
    let chain = for_send("chain-m", &terms(Some("msg-00000050"), None, None), "msg-00000051", "x", NOW, Some(&SEED)).unwrap().unwrap();
    assert_eq!(chain["links"][0]["seen"], "network-claimed");
}

#[test]
fn no_message_means_no_chain_and_no_key_means_no_link() {
    assert_eq!(for_send("chain-n", &terms(None, None, None), "msg-00000060", "x", NOW, Some(&SEED)), Ok(None));
    note(&["chain-n"], delivered("msg-00000061", None, None));
    assert!(for_send("chain-n", &terms(Some("msg-00000061"), None, None), "msg-00000062", "x", NOW, None).is_err());
}

/// What the person typed here, as this machine quoted it for a message between two of its own agents.
fn own_quote(msg: &str, to: &str) -> Value {
    own_quote_of("loc:current", NOW - 600, msg, to)
}

/// [`own_quote`] under `person`, typed and quoted at `at`.
fn own_quote_of(person: &str, at: i64, msg: &str, to: &str) -> Value {
    let key = SigningKey::from_bytes(&SEED);
    let source = QuoteSource { person, agent: "agent-a", at, text: "looks good, ship it", nonce: &[9u8; NONCE_BYTES], msg, to, now: at };
    serde_json::to_value(quote::sign(&source, &key).unwrap()).unwrap()
}

/// What a receiver that ties this machine's key to the root's person makes of `chain`.
fn checked_here(chain: &Value, msg: &str, to: &str, from: &str) -> jekt_core::chain::ChainCheck {
    let own = SigningKey::from_bytes(&SEED).verifying_key();
    let known = |_: &str| true;
    let instance = jekt_core::keys::instance_id(&own.to_bytes());
    let ctx = ChainContext { msg_id: msg, to_agent: to, from_agent: from, from_instance: &instance, now: NOW, skew_secs: 300, root_key: Some(&own), knows_instance: &known };
    jekt_core::chain::check(chain, &ctx).unwrap()
}

#[test]
fn a_computer_that_knows_this_one_by_an_earlier_id_is_given_the_root_under_it() {
    note(&["chain-k"], delivered("msg-00000070", Some(own_quote("msg-00000070", "chain-k")), Some("person-attested")));
    let t = terms(Some("msg-00000070"), Some("release"), None);
    let chain = for_send_as("chain-k", &t, "msg-00000071", "chain-l", NOW, Some(&SEED), Some("loc:earlier")).unwrap().unwrap();
    assert_eq!(chain["root"]["person"], "loc:earlier");
    assert_eq!(checked_here(&chain, "msg-00000071", "chain-l", "chain-k").status, ChainStatus::Verified);
}

#[test]
fn a_longer_chain_of_this_machines_own_is_signed_again_under_the_earlier_id() {
    note(&["chain-m"], delivered("msg-00000080", Some(own_quote("msg-00000080", "chain-m")), Some("person-attested")));
    let first = for_send("chain-m", &terms(Some("msg-00000080"), None, None), "msg-00000081", "chain-n", NOW, Some(&SEED)).unwrap().unwrap();
    let mut second = delivered("msg-00000081", None, None);
    (second.from, second.chain) = ("chain-m".to_string(), Some(first));
    note(&["chain-n"], second);
    let t = terms(Some("msg-00000081"), None, None);
    let chain = for_send_as("chain-n", &t, "msg-00000082", "chain-o", NOW, Some(&SEED), Some("loc:earlier")).unwrap().unwrap();
    assert_eq!(chain["root"]["person"], "loc:earlier");
    let got = checked_here(&chain, "msg-00000082", "chain-o", "chain-n");
    assert_eq!(got.status, ChainStatus::Verified);
    assert_eq!(got.path_text(), "locearlier>agent-a>chain-m>chain-n");
}

#[test]
fn words_typed_more_than_a_week_ago_are_signed_again_too() {
    let typed = NOW - quote::MAX_QUOTE_AGE_SECS - 86_400;
    let had = own_quote_of("loc:current", typed, "msg-00000095", "chain-r");
    note(&["chain-r"], delivered("msg-00000095", Some(had), Some("person-attested-stale")));
    let t = terms(Some("msg-00000095"), None, None);
    let chain = for_send_as("chain-r", &t, "msg-00000096", "chain-s", NOW, Some(&SEED), Some("loc:earlier")).unwrap().unwrap();
    assert_eq!(chain["root"], own_quote_of("loc:earlier", typed, "msg-00000095", "chain-r"));
}

#[test]
fn words_another_machine_quoted_are_never_signed_again() {
    note(&["chain-p"], delivered("msg-00000090", Some(person_quote(NOW - 600)), Some("person-attested")));
    let t = terms(Some("msg-00000090"), None, None);
    let chain = for_send_as("chain-p", &t, "msg-00000091", "chain-q", NOW, Some(&SEED), Some("loc:earlier")).unwrap().unwrap();
    assert_eq!(chain["root"], person_quote(NOW - 600));
}
