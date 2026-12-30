// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::jekt_waiting::NewWaiting;

fn store() -> Store {
    Store::open_in_memory().unwrap()
}

fn add(s: &Store, msg: &str, block: &str, at: i64) {
    let new = NewWaiting { target: "beeb", msg_id: msg, sender: "drone", trust: "self-declared", lead: "agenty", block_id: block, action: "", asks_credential: false, origin: "", digest: "", failed: Default::default() };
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

/// A message passed to the person is named for the last day, so a window that opened after it arrived still draws its card.
#[test]
fn a_message_passed_to_the_person_is_named_for_a_day() {
    let s = store();
    add(&s, "m1", "block-1", 100);
    add(&s, "m2", "block-1", 200);
    assert!(s.jekt_waiting_decide("beeb", "m1", WaitState::Raised, "agenty", 1_000).unwrap());
    assert_eq!(view_at(&s, "block-1", 1_000 + 60).raised, vec!["m1".to_string()]);
    assert!(view_at(&s, "block-1", 1_000 + RAISED_FOR_SECS + 1).raised.is_empty(), "a day later it is history");
    assert!(view_at(&s, "block-2", 1_000 + 60).raised.is_empty());
}

/// A pane with a message waiting, or one passed to the person lately, is announced at start; one that was answered is not.
#[test]
fn the_panes_with_something_open_are_the_ones_announced_at_start() {
    let s = store();
    add(&s, "m1", "block-1", 100);
    add(&s, "m2", "block-2", 100);
    add(&s, "m3", "block-3", 100);
    assert!(s.jekt_waiting_decide("beeb", "m2", WaitState::Raised, "timer", 900).unwrap());
    assert!(s.jekt_waiting_decide("beeb", "m3", WaitState::Dismissed, "agenty", 900).unwrap());
    let mut open = s.jekt_waiting_open_blocks(500).unwrap();
    open.sort();
    assert_eq!(open, vec!["block-1".to_string(), "block-2".to_string()]);
    assert_eq!(s.jekt_waiting_open_blocks(1_000).unwrap(), vec!["block-1".to_string()], "a raised one from before `since` is history");
}

/// What the person put away stays away: the view no longer names it, in this window or one that opens later, and the pane with nothing
/// else open is no longer in the snapshot.
#[test]
fn a_message_the_person_put_away_is_not_named_again() {
    let s = store();
    let now = agentmux_common::time::now_secs() as i64;
    add(&s, "m1", "block-1", now - 100);
    add(&s, "m2", "block-2", now - 100);
    assert!(s.jekt_waiting_decide("beeb", "m1", WaitState::Raised, "timer", now - 50).unwrap());
    assert!(s.jekt_waiting_decide("beeb", "m2", WaitState::Raised, "timer", now - 50).unwrap());
    assert_eq!(view(&s, "block-1").raised, vec!["m1".to_string()]);
    seen(&s, "block-1", &["m1".to_string(), "m2".to_string()]);
    assert!(view(&s, "block-1").raised.is_empty());
    assert_eq!(view(&s, "block-2").raised, vec!["m2".to_string()], "another pane's message is not put away by this pane's call");
    // What has no record yet is listed for the whole process, so panes of other tests can be here too.
    let open: Vec<_> = snapshot(&s, "").into_iter().map(|v| v.block_id).filter(|id| ["block-1", "block-2"].contains(&id.as_str())).collect();
    assert_eq!(open, vec!["block-2".to_string()]);
}

/// A window that opens after srv has been running a while asks how the panes stand: every pane with something open, or one pane.
#[test]
fn the_snapshot_names_every_open_pane_or_the_one_asked_for() {
    let s = store();
    let now = agentmux_common::time::now_secs() as i64;
    add(&s, "m1", "block-1", now - 10);
    add(&s, "m2", "block-2", now - 10);
    let mut all: Vec<_> = snapshot(&s, "").into_iter().map(|v| (v.block_id, v.waiting)).filter(|(_, waiting)| *waiting > 0).collect();
    all.sort();
    assert_eq!(all, vec![("block-1".to_string(), 1), ("block-2".to_string(), 1)]);
    let one = snapshot(&s, "block-1");
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].block_id, "block-1");
    assert_eq!(snapshot(&s, "block-9")[0].waiting, 0, "a pane with nothing open has an empty view");
}

/// A message srv is delivering counts among those the lead has from before it is visible, and is forgotten when the delivery is over.
#[test]
fn a_message_being_delivered_is_counted_among_those_the_lead_has_until_it_is_settled() {
    let s = store();
    add(&s, "m1", "block-exp", 100);
    let expected = Expected::new(&s, "block-exp", "m2");
    let v = view(&s, "block-exp");
    assert_eq!(v.led, vec!["m2".to_string(), "m1".to_string()], "the card leaves it alone");
    assert_eq!(v.waiting, 1, "it does not wait yet: only a record makes it wait");
    assert!(view(&s, "block-other").led.is_empty(), "another pane is not told");
    // Recorded while still expected: named once.
    add(&s, "m2", "block-exp", 120);
    assert_eq!(view(&s, "block-exp").led.iter().filter(|id| id.as_str() == "m2").count(), 1);
    drop(expected);
    assert_eq!(view(&s, "block-exp").led.len(), 2);
}

/// A message dropped without a record (a failed delivery, or one srv does not record) leaves no trace in the view.
#[test]
fn a_message_that_is_not_recorded_is_forgotten_when_the_delivery_ends() {
    let s = store();
    drop(Expected::new(&s, "block-gone", "m1"));
    assert!(view(&s, "block-gone").led.is_empty());
}

/// An expected message nobody settled does not hide its card for good.
#[test]
fn an_expected_message_that_was_never_settled_stops_counting() {
    let s = store();
    let _stuck = Expected::new(&s, "block-stuck", "m1");
    let now = agentmux_common::time::now_secs() as i64;
    assert_eq!(view_at(&s, "block-stuck", now).led, vec!["m1".to_string()]);
    assert!(view_at(&s, "block-stuck", now + EXPECTED_FOR_SECS + 1).led.is_empty());
}

/// Two different messages under one id: the person's view says where the first stood, until they put it away.
#[test]
fn the_view_names_a_collision_and_where_the_first_message_stood() {
    let s = store();
    let now = agentmux_common::time::now_secs() as i64;
    add(&s, "m1", "block-1", now - 100);
    assert!(s.jekt_waiting_decide("beeb", "m1", WaitState::Dismissed, "agenty", now - 50).unwrap());
    assert!(view(&s, "block-1").collided.is_empty());
    assert!(s.jekt_waiting_collided("beeb", "m1", now - 10).unwrap());
    let v = view(&s, "block-1");
    assert_eq!(v.raised, vec!["m1".to_string()]);
    assert_eq!(v.collided, vec![JektWaitCollision { msg_id: "m1".into(), first: "dismissed".into(), at: now - 10 }]);
    seen(&s, "block-1", &["m1".to_string()]);
    assert!(view(&s, "block-1").collided.is_empty());
}

/// The checks that failed of a message passed to the person are named with it. One that failed none is not listed, and one whose record
/// does not say, or that has no record, is listed with nothing named.
#[test]
fn the_view_names_the_failed_checks_of_what_was_passed_to_the_person() {
    let s = store();
    let now = agentmux_common::time::now_secs() as i64;
    let both = FailedChecks { host: true, lan: true, ..Default::default() };
    for msg in ["m-none", "m-both", "m-old", "m-led"] {
        add(&s, msg, "block-failed", now - 100);
    }
    for msg in ["m-both", "m-led"] {
        s.jekt_waiting_failed("beeb", msg, both).unwrap();
    }
    for msg in ["m-none", "m-both", "m-old"] {
        assert!(s.jekt_waiting_decide("beeb", msg, WaitState::Raised, "timer", now - 50).unwrap());
    }
    s.vault_run_sql_for_tests("UPDATE db_jekt_waiting SET failed_checks = '' WHERE msg_id = 'm-old';");
    name_unrecorded(&s, "block-failed", "m-unrecorded");
    let v = view(&s, "block-failed");
    assert_eq!(v.raised.len(), 4, "{v:?}");
    let named = |msg: &str| v.failed.iter().find(|f| f.msg_id == msg).map(|f| f.checks.join(","));
    assert_eq!(named("m-both").as_deref(), Some("host,lan"));
    assert_eq!(named("m-none"), None, "none failed");
    assert_eq!(named("m-old").as_deref(), Some(""), "the record does not say");
    assert_eq!(named("m-unrecorded").as_deref(), Some(""), "there is no record");
    assert_eq!(named("m-led"), None, "the lead has it: the person has no card for it");
    seen(&s, "block-failed", &["m-both".to_string(), "m-old".to_string(), "m-unrecorded".to_string()]);
    assert!(view(&s, "block-failed").failed.is_empty(), "put away");
}
