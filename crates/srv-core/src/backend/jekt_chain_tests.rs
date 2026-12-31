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
