// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::sync::Arc;

use agentmux_common::message_terms::MessageTerms;
use serde_json::json;

use super::*;
use crate::server::lan_gate::classify::{forget_directory_for_test, seed_directory_for_test, Dir};
use crate::server::lan_gate::jekt;
use crate::server::tests::test_state;
use crate::backend::storage::wan_identity::pairings::{Made, Pairing, Relation};

fn now() -> i64 {
    agentmux_common::time::now_secs()
}

fn machine() -> (AppState, tempfile::TempDir, Arc<WanIdentityStore>) {
    let state = test_state();
    let dir = tempfile::tempdir().unwrap();
    let wan = Arc::new(WanIdentityStore::open(&dir.path().join("wan.db")).unwrap());
    wan.instance_ensure("host-a").unwrap();
    state.mstore.set_wan_identity(wan.clone());
    (state, dir, wan)
}

/// Another install's public key and id. A seed of these tests' own: what the directory said of an install is shared by every test.
fn install(n: u8) -> ([u8; 32], String) {
    let mut seed = [n; 32];
    seed[0] = 0xB5;
    let public = ed25519_dalek::SigningKey::from_bytes(&seed).verifying_key().to_bytes();
    (public, agentmux_common::jekt_sign::wan_instance_id(&public))
}

fn own_pairing(wan: &WanIdentityStore, install_id: &str) {
    let pairing = Pairing { install_id: install_id.into(), public_key: String::new(), host_hint: "stockroom".into(), person_id: "loc:a".into(), person_name: "Pat".into(), nickname: "pat".into(), relation: Relation::Own, made: Made::Code, paired_at: now(), last_seen_at: now(), seal: String::new() };
    wan.lan_pairing_put(&pairing).unwrap();
}

fn delivered(msg: &str, trust: &str, proof: Option<SenderProof>) -> Delivered {
    Delivered { msg: msg.to_string(), from: "pats-agent".to_string(), digest: "digest".to_string(), trust: trust.to_string(), quote: None, quote_status: None, chain: None, chain_status: None, conflict: false, at: now(), proof }
}

/// A message `source` sends on the strength of the one it was delivered as `act_on`.
fn acting(source: &str, act_on: &str) -> InjectionRequest {
    InjectionRequest {
        target_agent: "korp".into(),
        source_agent: Some(source.into()),
        message: "done".into(),
        delivery_tier: Some("host".into()),
        terms: Some(Box::new(MessageTerms { act_on: Some(act_on.into()), ..Default::default() })),
        ..Default::default()
    }
}

#[tokio::test]
async fn a_message_is_not_acted_on_once_its_computer_is_unpaired() {
    let (state, _d, wan) = machine();
    let (_, id) = install(1);
    own_pairing(&wan, &id);
    let mut arrived = InjectionRequest { target_agent: "korp".into(), source_agent: Some("pats-agent".into()), message: "please look".into(), delivery_tier: Some("lan".into()), lan_origin: LanOrigin::Install(id.clone()), ..Default::default() };
    jekt::late(&state, ReactiveAuthVia::LanKey, &mut arrived).await.unwrap();
    let proof = arrived.sender_proof.map(|p| *p);
    assert!(matches!(&proof, Some(SenderProof::Lan { install, .. }) if *install == id), "the gate notes the computer: {proof:?}");
    jekt_delivered::note(&["standing-unpair"], delivered("standing-unpair-1", "network-claimed", proof));
    let send = || acting("standing-unpair", "standing-unpair-1");
    assert_eq!(gate(&state, ReactiveAuthVia::FullAuthKey, &mut send()).await, None, "paired: as before");
    crate::server::lan_pairing::ops::end(&state, &id, "me").unwrap();
    let refused = gate(&state, ReactiveAuthVia::FullAuthKey, &mut send()).await.expect("unpaired since");
    assert!(refused["error"].as_str().unwrap().contains("no longer trusted"), "{refused}");
}

/// The other person's agent signs with a key their computer shared over the pairing, never one pinned as one of my own.
#[tokio::test]
async fn another_persons_message_is_acted_on_while_paired_and_not_after() {
    let (state, _d, wan) = machine();
    let (_, id) = install(8);
    let theirs = Pairing { install_id: id.clone(), public_key: String::new(), host_hint: "stockroom".into(), person_id: "loc:bbbbbbbbbbbb".into(), person_name: "Bea".into(), nickname: "bea".into(), relation: Relation::Other, made: Made::Code, paired_at: now(), last_seen_at: now(), seal: String::new() };
    wan.lan_pairing_put(&theirs).unwrap();
    wan.lan_shares_set("loc:bbbbbbbbbbbb", "agent", &["korp".to_string()], now()).unwrap();
    wan.lan_person_agents_set(&id, &[("beas-agent".to_string(), "beas-key".to_string())], now()).unwrap();
    let mut arrived = InjectionRequest { target_agent: "korp".into(), source_agent: Some("beas-agent".into()), message: "please look".into(), delivery_tier: Some("lan".into()), lan_origin: LanOrigin::Install(id.clone()), lan_verified: Some(true), ..Default::default() };
    jekt::late(&state, ReactiveAuthVia::LanKey, &mut arrived).await.unwrap();
    assert!(arrived.lan_person.is_some());
    let proof = arrived.sender_proof.map(|p| *p);
    jekt_delivered::note(&["standing-person"], delivered("standing-person-1", "person-verified", proof));
    let send = || acting("standing-person", "standing-person-1");
    assert_eq!(gate(&state, ReactiveAuthVia::FullAuthKey, &mut send()).await, None, "paired: it goes");
    crate::server::lan_pairing::ops::end(&state, &id, "me").unwrap();
    let refused = gate(&state, ReactiveAuthVia::FullAuthKey, &mut send()).await.expect("the pairing ended");
    assert!(refused["error"].as_str().unwrap().contains("no longer trusted"), "{refused}");
}

#[tokio::test]
async fn an_own_computer_with_no_pairing_is_still_trusted_and_an_unknown_one_is_not() {
    let (state, _d, wan) = machine();
    let (_, pinned) = install(2);
    let (_, listed) = install(3);
    let (_, stranger) = install(4);
    // Pinned before the gate first ran: trusted without a pairing for its grace.
    wan.agent_instance_pin_get_or_set("pats-agent", "stable", &pinned, "stockroom", now()).unwrap();
    seed_directory_for_test(&listed, Dir::Live);
    state.mstore.lan_peer_pubkey_pin_get_or_set("pats-agent", "pats-key").unwrap();
    let from = |install: &str| delivered("standing-own-1", "lan-verified", Some(lan_proof(&state, install, None, "pats-agent", true)));
    assert_eq!(still_trusted(&state, &from(&pinned)).await, Ok(()));
    assert_eq!(still_trusted(&state, &from(&listed)).await, Ok(()));
    assert!(still_trusted(&state, &from(&stranger)).await.unwrap_err().contains("no longer trusted"));
    // No key on record: enough to refuse a message that was proven, and nothing to one that never was.
    let keyless = |trust: &str| delivered("standing-own-2", trust, Some(lan_proof(&state, &listed, None, "nobody-pinned", true)));
    assert!(why(&state, keyless("lan-verified")).await.contains("no record of the key"));
    assert_eq!(why(&state, keyless("network-claimed")).await, "");
    forget_directory_for_test(&listed);
}

/// The sentence the agent is told, or nothing when the sender is still trusted.
async fn why(state: &AppState, d: Delivered) -> String {
    still_trusted(state, &d).await.err().unwrap_or_default()
}

#[tokio::test]
async fn a_sender_or_signer_that_was_removed_or_revoked_since_is_not_acted_on() {
    let (state, _d, wan) = machine();

    // An agent of this computer, deleted since.
    let mut def = crate::backend::storage::agents::test_agent_def("uid-standing", "Standing", "claude", "agent", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    let here = delivered("standing-here-1", "host-verified", Some(SenderProof::Here { uid: "uid-standing".into() }));
    assert_eq!(why(&state, here.clone()).await, "");
    assert!(state.mstore.agent_def_delete("uid-standing").unwrap());
    assert!(why(&state, here).await.contains("deleted"));

    // A WAN sender whose name is pinned elsewhere since, then one whose computer is revoked.
    let (_, first) = install(5);
    let (_, second) = install(6);
    let wan_from = |install: &str| delivered("standing-wan-1", "wan-verified", Some(SenderProof::Wan { install: install.into(), agent: "pats-agent".into(), channel: "stable".into(), key_fp: "fp".into(), pinned: false }));
    wan.agent_instance_pin_get_or_set("pats-agent", "stable", &first, "stockroom", now()).unwrap();
    assert_eq!(why(&state, wan_from(&first)).await, "");
    assert!(why(&state, wan_from(&second)).await.contains("pinned to another"));
    wan.known_instance_observe(&first, "stockroom", now()).unwrap();
    wan.known_instance_record_revocation_check(&first, true, now()).unwrap();
    assert!(why(&state, wan_from(&first)).await.contains("revoked"));

    // The computer that signed the person's words it carries, whoever sent the message.
    let (public, signer) = install(7);
    let mut quoting = delivered("standing-quote-1", "host-verified", None);
    quoting.quote = Some(json!({ "key": agentmux_common::jekt_sign::wan_key_fingerprint(&public) }));
    assert_eq!(why(&state, quoting.clone()).await, "");
    wan.known_instance_observe(&signer, "stockroom", now()).unwrap();
    wan.known_instance_record_revocation_check(&signer, true, now()).unwrap();
    assert!(why(&state, quoting).await.contains("person's words"));

    // Proven across a network with no record of where from.
    assert!(why(&state, delivered("standing-none-1", "lan-verified", None)).await.contains("no record"));
}

#[test]
fn a_held_message_keeps_who_sent_it() {
    let proof = SenderProof::Lan { install: "i1".into(), person: None, agent: "pats-agent".into(), key: Some("k".into()) };
    let req = InjectionRequest { target_agent: "korp".into(), source_agent: Some("pats-agent".into()), message: "hi".into(), delivery_tier: Some("lan".into()), lan_verified: Some(true), sender_proof: Some(Box::new(proof.clone())), ..Default::default() };
    let row = crate::server::jekt_hold::held_row(&req, "standing-held-1".into(), 1);
    let back = crate::backend::reactive::held_request::request_from_held(&row);
    assert_eq!(back.sender_proof.map(|p| *p), Some(proof));
}
