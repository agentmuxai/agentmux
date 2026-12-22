// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const NOW: i64 = 1_800_000_000_000;
const DAY: i64 = 86_400_000;

fn store_at(dir: &tempfile::TempDir) -> Store {
    Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap()
}

fn new_offer<'a>(source: &'a str, receiver: &'a str, pass: &'a str, text: &'a str, now_ms: i64) -> NewOffer<'a> {
    NewOffer {
        source_agent: source,
        receiver_agent: receiver,
        source_note: "cache.md",
        source_version: "v1",
        text,
        kind: kind::FACT,
        intent: intent::SHARE,
        reason: "it is about the receiver's area",
        source_dream_id: pass,
        source_op_id: "op1",
        now_ms,
    }
}

fn placed(s: &Store, n: &NewOffer<'_>) -> Offer {
    match s.offer_place(n).unwrap() {
        Placed::Placed(o) => o,
        Placed::Refused(why) => panic!("refused: {why}"),
    }
}

fn refused(s: &Store, n: &NewOffer<'_>) -> &'static str {
    match s.offer_place(n).unwrap() {
        Placed::Placed(o) => panic!("placed: {o:?}"),
        Placed::Refused(why) => why,
    }
}

#[test]
fn an_offer_is_recorded_open_for_thirty_days_and_read_back() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    let o = placed(&s, &new_offer("src", "rcv", "pass1", "Clean the cache weekly.", NOW));
    assert_eq!(o.state, state::OFFERED);
    assert_eq!(o.expires_at_ms, NOW + 30 * DAY);
    assert_eq!(o.decided_at_ms, 0);
    assert_eq!(s.offer_get(&o.id).unwrap(), Some(o.clone()));
    assert_eq!(s.offer_get("nope").unwrap(), None);
}

#[test]
fn an_offer_from_and_to_the_same_agent_or_with_nothing_in_it_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    assert!(refused(&s, &new_offer("a", "a", "p", "text", NOW)).contains("one agent to another"));
    assert!(refused(&s, &new_offer("a", "", "p", "text", NOW)).contains("one agent to another"));
    assert!(refused(&s, &new_offer("a", "b", "p", "   ", NOW)).contains("some text"));
    assert!(refused(&s, &new_offer("a", "b", "", "text", NOW)).contains("inside a pass"));
    let long = "x".repeat(MAX_OFFER_CHARS + 1);
    assert!(refused(&s, &new_offer("a", "b", "p", &long, NOW)).contains("never longer"));
    let mut bad = new_offer("a", "b", "p", "text", NOW);
    bad.kind = "memo";
    assert!(refused(&s, &bad).contains("fact or a pointer"));
    let mut bad = new_offer("a", "b", "p", "text", NOW);
    bad.intent = "give";
    assert!(refused(&s, &bad).contains("shared or handed over"));
    assert!(s.offers_recent(10).unwrap().is_empty());
}

#[test]
fn a_pass_makes_at_most_six_offers() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    for i in 0..MAX_PER_SOURCE_PASS {
        placed(&s, &new_offer("src", &format!("r{i}"), "pass1", "A fact.", NOW));
    }
    assert!(refused(&s, &new_offer("src", "r9", "pass1", "A fact.", NOW)).contains("as many offers as a pass"));
    placed(&s, &new_offer("src", "r9", "pass2", "A fact.", NOW));
}

#[test]
fn an_agent_has_at_most_twenty_open_offers_and_an_expired_one_does_not_count() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    for i in 0..MAX_OPEN_PER_AGENT {
        placed(&s, &new_offer("src", "rcv", &format!("pass{i}"), &format!("Fact number {i}."), NOW));
    }
    assert!(refused(&s, &new_offer("src", "rcv", "pass-x", "One more fact.", NOW)).contains("open offers"));
    // Thirty-one days on, the twenty have run out and make room.
    placed(&s, &new_offer("src", "rcv", "pass-y", "One more fact.", NOW + 31 * DAY));
}

#[test]
fn a_text_is_not_offered_twice_to_an_agent_while_open_or_for_ninety_days_after_a_decline() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    let first = placed(&s, &new_offer("src", "rcv", "p1", "Same words.", NOW));
    assert!(refused(&s, &new_offer("src", "rcv", "p2", "Same words.", NOW + DAY)).contains("already open"));
    placed(&s, &new_offer("src", "other", "p2", "Same words.", NOW + DAY));
    assert!(s.offer_move(&first.id, state::DECLINED, &Outcome { reason: "not my area", ..Default::default() }, NOW + 2 * DAY).unwrap());
    assert!(refused(&s, &new_offer("src", "rcv", "p3", "Same words.", NOW + 90 * DAY)).contains("declined"));
    placed(&s, &new_offer("src", "rcv", "p4", "Same words.", NOW + 2 * DAY + 91 * DAY));
}

#[test]
fn a_fact_is_never_offered_back_to_the_agent_it_came_from() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    let o = placed(&s, &new_offer("a", "b", "p1", "A shared fact.", NOW));
    assert!(s.offer_move(&o.id, state::ACCEPTED, &Outcome::default(), NOW + DAY).unwrap());
    assert!(refused(&s, &new_offer("b", "a", "p2", "A shared fact.", NOW + 2 * DAY)).contains("came from that agent"));
    placed(&s, &new_offer("b", "c", "p2", "A shared fact.", NOW + 2 * DAY));
}

#[test]
fn a_receiver_is_given_its_open_offers_oldest_first_up_to_the_limit() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    let mut ids = Vec::new();
    for i in 0..10i64 {
        ids.push(placed(&s, &new_offer("src", "rcv", &format!("p{i}"), &format!("Fact {i}."), NOW + i * 1000)).id);
    }
    placed(&s, &new_offer("src", "other", "pz", "Fact for another.", NOW));
    let got = s.offers_open_for("rcv", NOW + 5000, RECEIVER_PASS_LIMIT).unwrap();
    assert_eq!(got.iter().map(|o| o.id.clone()).collect::<Vec<_>>(), ids[..8]);
    // A decided one is no longer open, and the next in line takes its place.
    assert!(s.offer_move(&ids[0], state::DECLINED, &Outcome::default(), NOW + 6000).unwrap());
    let got = s.offers_open_for("rcv", NOW + 6000, RECEIVER_PASS_LIMIT).unwrap();
    assert_eq!(got.iter().map(|o| o.id.clone()).collect::<Vec<_>>(), ids[1..9]);
    // And one past its thirty days is not given even before the sweep marks it.
    assert!(s.offers_open_for("rcv", NOW + 31 * DAY, RECEIVER_PASS_LIMIT).unwrap().is_empty());
}

#[test]
fn an_offer_moves_only_the_ways_the_states_allow_and_keeps_what_the_receiver_recorded() {
    assert!(can_move(state::OFFERED, state::ACCEPTED));
    assert!(can_move(state::OFFERED, state::MERGED));
    assert!(can_move(state::OFFERED, state::DECLINED));
    assert!(can_move(state::OFFERED, state::EXPIRED));
    assert!(can_move(state::OFFERED, state::WITHDRAWN));
    assert!(can_move(state::ACCEPTED, state::UNDONE));
    assert!(can_move(state::MERGED, state::UNDONE));
    assert!(!can_move(state::OFFERED, state::UNDONE));
    assert!(!can_move(state::DECLINED, state::ACCEPTED));
    assert!(!can_move(state::EXPIRED, state::ACCEPTED));
    assert!(!can_move(state::UNDONE, state::ACCEPTED));
    assert!(!can_move(state::ACCEPTED, state::DECLINED));

    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    let o = placed(&s, &new_offer("src", "rcv", "p1", "Clean the cache weekly.", NOW));
    let out = Outcome { reason: "kept as a new note", receiver_dream_id: "d9", receiver_op_id: "o9", receipt: "cache-weekly.md@abc" };
    assert!(s.offer_move(&o.id, state::ACCEPTED, &out, NOW + DAY).unwrap());
    let got = s.offer_get(&o.id).unwrap().unwrap();
    assert_eq!((got.state.as_str(), got.receiver_dream_id.as_str(), got.receiver_op_id.as_str(), got.receipt.as_str()), (state::ACCEPTED, "d9", "o9", "cache-weekly.md@abc"));
    assert_eq!((got.outcome_reason.as_str(), got.decided_at_ms), ("kept as a new note", NOW + DAY));
    // A second pass deciding the same offer is told no, and the first decision stands.
    assert!(!s.offer_move(&o.id, state::DECLINED, &Outcome::default(), NOW + 2 * DAY).unwrap());
    assert_eq!(s.offer_get(&o.id).unwrap().unwrap().state, state::ACCEPTED);
    // An undo moves it on and leaves the receipt it recorded.
    assert!(s.offer_move(&o.id, state::UNDONE, &Outcome::default(), NOW + 3 * DAY).unwrap());
    let got = s.offer_get(&o.id).unwrap().unwrap();
    assert_eq!((got.state.as_str(), got.receipt.as_str()), (state::UNDONE, "cache-weekly.md@abc"));
    assert!(!s.offer_move("nope", state::DECLINED, &Outcome::default(), NOW).unwrap());
}

#[test]
fn offers_nobody_decided_in_thirty_days_expire() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    let old = placed(&s, &new_offer("src", "rcv", "p1", "An old fact.", NOW));
    let fresh = placed(&s, &new_offer("src", "rcv", "p2", "A fresh fact.", NOW + 20 * DAY));
    assert_eq!(s.offers_expire(NOW + 31 * DAY).unwrap(), 1);
    assert_eq!(s.offer_get(&old.id).unwrap().unwrap().state, state::EXPIRED);
    assert_eq!(s.offer_get(&fresh.id).unwrap().unwrap().state, state::OFFERED);
    assert_eq!(s.offers_expire(NOW + 31 * DAY).unwrap(), 0);
}

#[test]
fn a_fact_offer_is_withdrawn_when_its_source_note_changes_and_a_pointer_is_left() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    let fact = placed(&s, &new_offer("src", "r1", "p1", "The first wording.", NOW));
    let same = placed(&s, &new_offer("src", "r2", "p1", "The first wording.", NOW));
    let mut pointer = new_offer("src", "r3", "p1", "cache.md: how the cache is cleaned", NOW);
    pointer.kind = kind::POINTER;
    let pointer = placed(&s, &pointer);
    let mut elsewhere = new_offer("src", "r4", "p1", "Another note's words.", NOW);
    elsewhere.source_note = "other.md";
    let elsewhere = placed(&s, &elsewhere);
    let still = content_hash("The first wording.");
    assert_eq!(s.offers_withdraw_changed("src", "cache.md", &still, NOW + DAY).unwrap(), 0);
    assert_eq!(s.offers_withdraw_changed("src", "cache.md", &content_hash("A second wording."), NOW + DAY).unwrap(), 2);
    for id in [&fact.id, &same.id] {
        let got = s.offer_get(id).unwrap().unwrap();
        assert_eq!((got.state.as_str(), got.outcome_reason.as_str()), (state::WITHDRAWN, "the source note changed"));
    }
    assert_eq!(s.offer_get(&pointer.id).unwrap().unwrap().state, state::OFFERED);
    assert_eq!(s.offer_get(&elsewhere.id).unwrap().unwrap().state, state::OFFERED);
}

#[test]
fn a_source_is_told_what_became_of_its_offers_and_the_tab_reads_the_newest_first() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    let a = placed(&s, &new_offer("src", "r1", "p1", "First fact.", NOW));
    let b = placed(&s, &new_offer("src", "r2", "p1", "Second fact.", NOW + 1000));
    placed(&s, &new_offer("else", "r1", "p9", "Someone else's fact.", NOW + 2000));
    assert!(s.offer_move(&a.id, state::MERGED, &Outcome::default(), NOW + 10 * DAY).unwrap());
    let ids = |v: Vec<Offer>| v.into_iter().map(|o| o.id).collect::<Vec<_>>();
    assert_eq!(ids(s.offers_of_source("src", 0).unwrap()), [b.id.clone(), a.id.clone()]);
    // Since a later time, only what was decided then is listed: the merge, not the untouched offer made before it.
    assert_eq!(ids(s.offers_of_source("src", NOW + 5 * DAY).unwrap()), [a.id.clone()]);
    assert_eq!(s.offers_recent(2).unwrap().len(), 2);
    assert_eq!(s.offers_recent(10).unwrap().len(), 3);
    assert_eq!(s.offers_recent(10).unwrap()[0].source_agent, "else");
}

#[test]
fn an_open_offer_is_tied_to_the_operation_that_carries_it_out_until_that_is_applied() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    let o = placed(&s, &new_offer("src", "rcv", "p1", "A fact to keep.", NOW));
    assert_eq!(s.offer_of_op("d9", "d9-op0").unwrap(), None);
    assert!(s.offer_link(&o.id, "d9", "d9-op0").unwrap());
    let got = s.offer_of_op("d9", "d9-op0").unwrap().unwrap();
    assert_eq!((got.id.as_str(), got.state.as_str()), (o.id.as_str(), state::OFFERED));
    // Linking does not decide it, and a decided offer is not linked again.
    assert_eq!(s.offers_open_for("rcv", NOW + 1, RECEIVER_PASS_LIMIT).unwrap().len(), 1);
    assert!(s.offer_move(&o.id, state::ACCEPTED, &Outcome::default(), NOW + 2).unwrap());
    assert!(!s.offer_link(&o.id, "d10", "d10-op0").unwrap());
    assert_eq!(s.offer_of_op("d9", "d9-op0").unwrap().unwrap().state, state::ACCEPTED);
    assert!(!s.offer_link("nope", "d9", "d9-op1").unwrap());
}


#[test]
fn an_offer_tied_to_a_dream_still_to_be_decided_is_not_given_to_another_pass_until_that_dream_is_rejected() {
    use crate::backend::storage::dreams::{memory_kind, state as dstate, trigger, Dream};
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    let o = placed(&s, &new_offer("src", "rcv", "p1", "A fact to keep.", NOW));
    for id in ["d1", "d2"] {
        s.dream_insert(&Dream::queued(id, memory_kind::PERSONAL, "rcv", trigger::PERSON, NOW)).unwrap();
    }
    for to in [dstate::RUNNING, dstate::READY] {
        let from = if to == dstate::RUNNING { dstate::QUEUED } else { dstate::RUNNING };
        assert!(s.dream_move("d1", from, to, "", "", NOW + 1).unwrap());
    }
    assert!(s.offer_link(&o.id, "d1", "d1-op0").unwrap());
    // While d1 waits for a person, another pass is not handed the offer and cannot take its operation over.
    assert!(s.offers_open_for("rcv", NOW + 2, RECEIVER_PASS_LIMIT).unwrap().is_empty());
    assert!(!s.offer_link(&o.id, "d2", "d2-op0").unwrap());
    assert_eq!(s.offer_of_op("d1", "d1-op0").unwrap().unwrap().id, o.id);
    // The same pass may link it again; a rejected dream frees it.
    assert!(s.offer_link(&o.id, "d1", "d1-op1").unwrap());
    assert!(s.dream_move("d1", dstate::READY, dstate::REJECTED, "", "person", NOW + 3).unwrap());
    assert_eq!(s.offers_open_for("rcv", NOW + 4, RECEIVER_PASS_LIMIT).unwrap().len(), 1);
    assert!(s.offer_link(&o.id, "d2", "d2-op0").unwrap());
}


#[test]
fn an_offer_is_tied_to_the_pointer_that_replaces_its_fact_and_only_after_a_receiver_kept_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    let o = placed(&s, &new_offer("src", "rcv", "p1", "A fact to hand over.", NOW));
    assert_eq!((o.pointer_dream_id.as_str(), o.pointer_op_id.as_str()), ("", ""));
    assert!(!s.offer_set_pointer(&o.id, "d5", "d5-op0").unwrap(), "nobody holds it yet");
    assert!(s.offer_move(&o.id, state::ACCEPTED, &Outcome::default(), NOW + 1).unwrap());
    assert!(s.offer_set_pointer(&o.id, "d5", "d5-op0").unwrap());
    let got = s.offer_get(&o.id).unwrap().unwrap();
    assert_eq!((got.pointer_dream_id.as_str(), got.pointer_op_id.as_str()), ("d5", "d5-op0"));
    assert!(s.offer_set_pointer(&o.id, "d6", "d6-op0").unwrap(), "a pointer that was never applied is made again");
    assert_eq!(s.offer_get(&o.id).unwrap().unwrap().pointer_op_id, "d6-op0");
    assert!(!s.offer_set_pointer("nope", "d6", "d6-op0").unwrap());
}
