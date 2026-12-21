// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::jekt_waiting::NewWaiting;

fn store() -> Store {
    Store::open_in_memory().unwrap()
}

fn add(s: &Store, msg: &str, block: &str, at: i64) {
    let new = NewWaiting { target: "beeb", msg_id: msg, sender: "drone", trust: "self-declared", lead: "agenty", block_id: block, action: "", asks_credential: false, origin: "", digest: "" };
    assert!(s.jekt_waiting_add(&new, at).unwrap());
}

/// A message that waits for the lead is left to it, and the pane says how many wait and for whom.
#[test]
fn a_message_waiting_for_the_lead_is_left_to_it() {
    let s = store();
    add(&s, "m1", "block-1", 100);
    add(&s, "m2", "block-1", 200);
    let v = view(&s, "block-1");
    assert_eq!(v.led, vec!["m2".to_string(), "m1".to_string()]);
    assert_eq!(v.waiting, 2);
    assert_eq!(v.lead, "agenty", "the lead's id when no definition names it");
}

/// An answered message stays out of the person's card, and no longer waits.
#[test]
fn an_answered_message_stays_out_of_the_card_and_no_longer_waits() {
    let s = store();
    add(&s, "m1", "block-1", 100);
    add(&s, "m2", "block-1", 200);
    assert!(s.jekt_waiting_decide("beeb", "m1", WaitState::Confirmed, "agenty", 300).unwrap());
    assert!(s.jekt_waiting_decide("beeb", "m2", WaitState::Dismissed, "agenty", 301).unwrap());
    let v = view(&s, "block-1");
    assert_eq!(v.led.len(), 2);
    assert_eq!(v.waiting, 0);
    assert_eq!(v.lead, "");
}

/// A raised message is the person's: the card comes back for it.
#[test]
fn a_raised_message_is_the_persons() {
    let s = store();
    add(&s, "m1", "block-1", 100);
    add(&s, "m2", "block-1", 200);
    assert!(s.jekt_waiting_decide("beeb", "m1", WaitState::Raised, "timer", 300).unwrap());
    let v = view(&s, "block-1");
    assert_eq!(v.led, vec!["m2".to_string()]);
    assert_eq!(v.waiting, 1);
}

/// Another pane's messages are not this pane's, and a pane with none has an empty view.
#[test]
fn another_panes_messages_are_not_this_panes() {
    let s = store();
    add(&s, "m1", "block-1", 100);
    let v = view(&s, "block-2");
    assert!(v.led.is_empty());
    assert_eq!(v.waiting, 0);
}
