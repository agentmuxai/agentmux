// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Two machines pairing, message by message, with no network: the real signed messages, the real sessions on each side, and the records they
//! end in, then the sealing the pairing makes possible (`SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` sections 4, 9 and 12).

use std::net::IpAddr;
use std::sync::Arc;

use super::code::{self, Party};
use super::record::{self, peer_of, Mine};
use super::session::{Phase, Refusal, Registry};
use super::wire::{self, AcceptData, AnswerData, HelloData, Head, Opened, RevealData, SealData, Signed};
use crate::backend::lan_seal;
use crate::backend::storage::wan_identity::pairings::{Pairing, Relation};
use crate::backend::storage::wan_identity::WanIdentityStore;

const NOW: i64 = 1_000;

struct Machine {
    reg: Registry,
    wan: Arc<WanIdentityStore>,
    _dir: tempfile::TempDir,
    id: String,
    seed: [u8; 32],
    key: [u8; 32],
    person: String,
    name: String,
}

fn machine(person: &str, name: &str) -> Machine {
    let dir = tempfile::tempdir().unwrap();
    let wan = Arc::new(WanIdentityStore::open(&dir.path().join("wan.db")).unwrap());
    let i = wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).unwrap();
    Machine { reg: Registry::new(), wan, _dir: dir, id: i.instance_id, seed: i.private_key, key: i.public_key, person: person.into(), name: name.into() }
}

impl Machine {
    fn head(&self, sid: &str, to: &str) -> Head {
        Head { sid: sid.into(), from: self.id.clone(), to: to.into(), ts: NOW }
    }
    fn mine(&self) -> Mine<'_> {
        Mine { install_id: &self.id, key: &self.key, seed: &self.seed, person_id: &self.person, name: &self.name }
    }
}

fn ip(n: u8) -> Option<IpAddr> {
    Some(IpAddr::from([192, 0, 2, n]))
}

/// What the asking machine's hello says of it.
fn hello_of(a: &Machine, to: &str, sid: &str, nonce: &[u8; 16]) -> Signed {
    let (seal_pub, seal_sig) = lan_seal::offer(&a.seed).unwrap();
    wire::sign(&a.seed, wire::HELLO, &a.head(sid, to), &HelloData { person_id: a.person.clone(), name: a.name.clone(), host: "host-a".into(), commit: code::commitment(nonce), seal_pub, seal_sig, account_proof: String::new() })
}

fn accept_of(b: &Machine, to: &str, sid: &str, nonce: &[u8; 16]) -> Signed {
    let (seal_pub, seal_sig) = lan_seal::offer(&b.seed).unwrap();
    wire::sign(&b.seed, wire::ACCEPT, &b.head(sid, to), &AcceptData { person_id: b.person.clone(), name: b.name.clone(), host: "host-b".into(), nonce: hex::encode(nonce), seal_pub, seal_sig, account_proof: String::new() })
}

/// Both machines up to the point where each knows its code: A asked, B pressed Pair, the nonces are exchanged. Returns A's code and B's.
fn exchange(a: &mut Machine, b: &mut Machine, sid: &str) -> (String, String) {
    let (na, nb) = ([1u8; 16], [2u8; 16]);
    a.reg.ask(NOW, sid.into(), &b.id, ip(2), na).unwrap();
    // B receives the hello.
    let hello: Opened<HelloData> = wire::open(&hello_of(a, &b.id, sid, &na), wire::HELLO, &b.id, NOW).unwrap();
    let d = hello.data;
    let peer = peer_of(&hello.head.from, hello.key, &d.person_id, &d.name, &d.host, &d.seal_pub, &d.seal_sig).unwrap();
    b.reg.on_hello(NOW, sid.into(), ip(1), peer, d.commit).unwrap();
    // The person on B presses Pair: B's nonce goes to A.
    b.reg.accept(sid, nb, NOW).unwrap();
    let accept: Opened<AcceptData> = wire::open(&accept_of(b, &a.id, sid, &nb), wire::ACCEPT, &a.id, NOW).unwrap();
    let d = accept.data;
    let peer = peer_of(&accept.head.from, accept.key, &d.person_id, &d.name, &d.host, &d.seal_pub, &d.seal_sig).unwrap();
    let na_back = a.reg.on_accept(sid, peer, code::Nonce::try_from(hex::decode(&d.nonce).unwrap()).unwrap(), Party { id: &a.id, key: &a.key }, NOW).unwrap();
    // A reveals its nonce; B opens the commitment and knows the code.
    let reveal = wire::sign(&a.seed, wire::REVEAL, &a.head(sid, &b.id), &RevealData { nonce: hex::encode(na_back) });
    let opened: Opened<RevealData> = wire::open(&reveal, wire::REVEAL, &b.id, NOW).unwrap();
    b.reg.on_reveal(sid, &opened.head.from, code::Nonce::try_from(hex::decode(&opened.data.nonce).unwrap()).unwrap(), Party { id: &b.id, key: &b.key }, NOW).unwrap();
    b.reg.show_here(sid, NOW).unwrap();
    (a.reg.get(sid).unwrap().code.unwrap(), b.reg.get(sid).unwrap().code.unwrap())
}

/// The rest: B's person typed the code and answered `b_says`, A's person answered `a_says`, the records were exchanged. Returns the pairing each side keeps.
fn finish(a: &mut Machine, b: &mut Machine, sid: &str, a_says: Relation, b_says: Relation) -> (Pairing, Pairing) {
    b.reg.confirm_compare(sid, true, NOW).unwrap();
    assert_eq!(b.reg.my_answer(sid, b_says, NOW).unwrap(), None);
    let answer = wire::sign(&b.seed, wire::ANSWER, &b.head(sid, &a.id), &AnswerData { relation: b_says, seal: None, proof: b.reg.proof_of(sid) });
    let opened: Opened<AnswerData> = wire::open(&answer, wire::ANSWER, &a.id, NOW).unwrap();
    a.reg.on_their_answer(sid, &opened.head.from, opened.data.relation, &opened.data.proof, NOW).unwrap();
    // A answers: the lower of the two is the relation, and A's record goes with the answer.
    let lower = a.reg.my_answer(sid, a_says, NOW).unwrap().expect("both answers are known on A");
    let peer_b = a.reg.peer(sid).unwrap();
    let record_a = record::sign(&a.mine(), &peer_b, lower, NOW).unwrap();
    let final_answer = wire::sign(&a.seed, wire::ANSWER, &a.head(sid, &b.id), &AnswerData { relation: a_says, seal: Some(record_a.clone()), proof: String::new() });
    // B receives it: both answers known, A's record checked, B's own sent back.
    let opened: Opened<AnswerData> = wire::open(&final_answer, wire::ANSWER, &b.id, NOW).unwrap();
    let relation_b = b.reg.on_final_answer(sid, &opened.head.from, opened.data.relation).unwrap();
    assert_eq!(relation_b, lower, "both sides record the same relation");
    let peer_a = b.reg.peer(sid).unwrap();
    record::check(&b.mine(), &peer_a, relation_b, opened.data.seal.as_ref().unwrap()).unwrap();
    let at_b = record::pairing_of(&peer_a, &peer_a.person_id, relation_b, &record_a, "", NOW).unwrap();
    b.wan.lan_pairing_put(&at_b).unwrap();
    b.reg.done(sid, NOW);
    let record_b = record::sign(&b.mine(), &peer_a, relation_b, NOW).unwrap();
    let seal = wire::sign(&b.seed, wire::SEAL, &b.head(sid, &a.id), &SealData { seal: record_b });
    // A receives the last message.
    let opened: Opened<SealData> = wire::open(&seal, wire::SEAL, &a.id, NOW).unwrap();
    assert_eq!(a.reg.relation_of(sid), Some(lower));
    record::check(&a.mine(), &peer_b, lower, &opened.data.seal).unwrap();
    let at_a = record::pairing_of(&peer_b, &peer_b.person_id, lower, &opened.data.seal, "", NOW).unwrap();
    a.wan.lan_pairing_put(&at_a).unwrap();
    a.reg.done(sid, NOW);
    (at_a, at_b)
}

#[test]
fn two_machines_pair_and_each_keeps_the_other_with_a_key_that_seals() {
    let (mut a, mut b) = (machine("loc:aaaa", "Alex"), machine("loc:bbbb", "Bo"));
    let (code_a, code_b) = exchange(&mut a, &mut b, "s1");
    assert_eq!(code_a, code_b, "both machines show the same six digits");
    assert_eq!(code_a.len(), 6);
    let (at_a, at_b) = finish(&mut a, &mut b, "s1", Relation::Other, Relation::Other);
    assert_eq!((at_a.install_id.as_str(), at_b.install_id.as_str()), (b.id.as_str(), a.id.as_str()));
    assert_eq!((at_a.person_name.as_str(), at_b.person_name.as_str()), ("Bo", "Alex"));
    // The pairing is what lan_seal needs: a message sealed by one opens at the other, and nowhere else.
    let sealed = lan_seal::seal_with(&a.wan, &b.id, b"hello, Bo").unwrap();
    assert_eq!(lan_seal::open_with(&b.wan, &a.id, &sealed).unwrap(), b"hello, Bo");
    let stranger = machine("loc:cccc", "Cy");
    assert!(lan_seal::open_with(&stranger.wan, &a.id, &sealed).is_err());
    // After one of them unpairs, nothing is sealed or opened between them.
    b.wan.lan_pairing_end(&a.id, NOW + 1, "me").unwrap();
    assert_eq!(lan_seal::open_with(&b.wan, &a.id, &sealed).unwrap_err(), lan_seal::SealError::NotPaired);
}

#[test]
fn an_answer_that_does_not_come_from_the_exchange_that_made_the_code_pairs_nothing() {
    let (mut a, mut b) = (machine("loc:aaaa", "Alex"), machine("loc:bbbb", "Bo"));
    exchange(&mut a, &mut b, "s1");
    // A machine that answers without having taken part in the exchange has no proof of the code; one with another session's proof has the wrong one.
    assert!(matches!(a.reg.on_their_answer("s1", &b.id, Relation::Other, "", NOW), Err(Refusal::Ended(_))));
    let (mut a2, mut b2) = (machine("loc:aaaa", "Alex"), machine("loc:bbbb", "Bo"));
    exchange(&mut a2, &mut b2, "s2");
    b2.reg.confirm_compare("s2", true, NOW).unwrap();
    let other_session = b2.reg.proof_of("s2");
    assert!(!other_session.is_empty());
    assert!(matches!(a.reg.on_their_answer("s1", &b.id, Relation::Other, &other_session, NOW), Err(Refusal::OutOfOrder | Refusal::Ended(_))));
    assert!(a.wan.lan_pairings_list().unwrap().is_empty());
}

#[test]
fn the_lower_answer_is_recorded_on_both_sides() {
    for (a_says, b_says, want) in [
        (Relation::Own, Relation::Own, Relation::Own),
        (Relation::Own, Relation::Other, Relation::Other),
        (Relation::Other, Relation::Own, Relation::Other),
        (Relation::Other, Relation::Other, Relation::Other),
    ] {
        let (mut a, mut b) = (machine("loc:aaaa", "Alex"), machine("loc:bbbb", "Bo"));
        exchange(&mut a, &mut b, "s1");
        let (at_a, at_b) = finish(&mut a, &mut b, "s1", a_says, b_says);
        assert_eq!((at_a.relation, at_b.relation), (want, want), "{a_says:?} and {b_says:?}");
    }
}

#[test]
fn a_machine_between_two_others_gives_each_a_different_code_and_nothing_is_paired() {
    // M presents its own key to each side: A believes it is pairing with M, B believes it is pairing with M too, and the codes are made of
    // different installs and different nonces.
    let (mut a, mut b, mut m1, m2) = (machine("loc:aaaa", "Alex"), machine("loc:bbbb", "Bo"), machine("loc:mmmm", "Mal"), machine("loc:mmmm", "Mal"));
    let (na, nm1, nb) = ([1u8; 16], [3u8; 16], [2u8; 16]);
    // A <-> M1.
    a.reg.ask(NOW, "sa".into(), &m1.id, ip(9), na).unwrap();
    let hello = wire::open::<HelloData>(&hello_of(&a, &m1.id, "sa", &na), wire::HELLO, &m1.id, NOW).unwrap();
    let d = hello.data;
    m1.reg.on_hello(NOW, "sa".into(), ip(1), peer_of(&hello.head.from, hello.key, &d.person_id, &d.name, &d.host, &d.seal_pub, &d.seal_sig).unwrap(), d.commit.clone()).unwrap();
    m1.reg.accept("sa", nm1, NOW).unwrap();
    let accept = wire::open::<AcceptData>(&accept_of(&m1, &a.id, "sa", &nm1), wire::ACCEPT, &a.id, NOW).unwrap();
    let d = accept.data;
    a.reg.on_accept("sa", peer_of(&accept.head.from, accept.key, &d.person_id, &d.name, &d.host, &d.seal_pub, &d.seal_sig).unwrap(), nm1, Party { id: &a.id, key: &a.key }, NOW).unwrap();
    // M2 <-> B, with B's hello carrying A's own commitment, which M relayed unchanged.
    let hello_for_b = wire::sign(&m2.seed, wire::HELLO, &m2.head("sb", &b.id), &{
        let (seal_pub, seal_sig) = lan_seal::offer(&m2.seed).unwrap();
        HelloData { person_id: m2.person.clone(), name: m2.name.clone(), host: "host-m".into(), commit: code::commitment(&na), seal_pub, seal_sig, account_proof: String::new() }
    });
    let hello = wire::open::<HelloData>(&hello_for_b, wire::HELLO, &b.id, NOW).unwrap();
    let d = hello.data;
    b.reg.on_hello(NOW, "sb".into(), ip(2), peer_of(&hello.head.from, hello.key, &d.person_id, &d.name, &d.host, &d.seal_pub, &d.seal_sig).unwrap(), d.commit).unwrap();
    b.reg.accept("sb", nb, NOW).unwrap();
    // M relays A's nonce, which opens the commitment it forwarded.
    b.reg.on_reveal("sb", &m2.id, na, Party { id: &b.id, key: &b.key }, NOW).unwrap();
    let shown_on_a = a.reg.get("sa").unwrap().code.unwrap();
    let shown_on_b = b.reg.show_here("sb", NOW).unwrap();
    assert_ne!(shown_on_a, shown_on_b, "the person sees the two screens differ");
    // B's person says the two screens do not match: the session ends, and no pairing is made.
    assert!(matches!(b.reg.confirm_compare("sb", false, NOW), Err(Refusal::Ended(_))));
    assert_eq!(b.reg.get("sb").unwrap().phase, Phase::Failed);
    assert!(b.wan.lan_pairings_list().unwrap().is_empty() && a.wan.lan_pairings_list().unwrap().is_empty());
}

#[test]
fn a_record_that_does_not_hold_never_becomes_a_pairing() {
    let (mut a, mut b) = (machine("loc:aaaa", "Alex"), machine("loc:bbbb", "Bo"));
    exchange(&mut a, &mut b, "s1");
    let peer_b = a.reg.peer("s1").unwrap();
    let peer_a = b.reg.peer("s1").unwrap();
    let genuine = record::sign(&a.mine(), &peer_b, Relation::Other, NOW).unwrap();
    assert!(record::check(&b.mine(), &peer_a, Relation::Other, &genuine).is_ok());
    // Another relation than the two people answered.
    assert!(record::check(&b.mine(), &peer_a, Relation::Own, &genuine).unwrap_err().contains("agree"));
    // A record made for another machine.
    let third = machine("loc:cccc", "Cy");
    let for_third = record::sign(&a.mine(), &peer_of(&third.id, third.key, &third.person, "Cy", "h", &lan_seal::offer(&third.seed).unwrap().0, &lan_seal::offer(&third.seed).unwrap().1).unwrap(), Relation::Other, NOW).unwrap();
    assert!(record::check(&b.mine(), &peer_a, Relation::Other, &for_third).unwrap_err().contains("another machine"));
    // A record signed by a machine that is not the one being paired with.
    let forged = record::sign(&third.mine(), &peer_of(&b.id, b.key, &b.person, "Bo", "h", &lan_seal::offer(&b.seed).unwrap().0, &lan_seal::offer(&b.seed).unwrap().1).unwrap(), Relation::Other, NOW).unwrap();
    assert!(record::check(&b.mine(), &peer_a, Relation::Other, &forged).is_err());
}
