// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::notices::*;
use crate::backend::storage::store::Store;
use crate::backend::storage::vault::VaultActivityRow;
use crate::backend::vault::seal;

const NOW: i64 = 10_000_000_000;

fn store() -> Store {
    seal::use_test_key();
    let s = Store::open_in_memory().unwrap();
    s.apply_identity_schema_for_tests().unwrap();
    s
}

fn used(s: &Store, agent: &str, entry: &str, at: i64, host: &str) {
    let row = VaultActivityRow {
        entry_id: entry.into(),
        entry_label: format!("label of {entry}"),
        actor: format!("agent:{agent}"),
        actor_kind: "agent".into(),
        action: "filled a web form".into(),
        outcome: "done".into(),
        host: host.into(),
        at,
        ..Default::default()
    };
    s.vault_activity_add(&row).unwrap();
}

fn kinds(s: &Store) -> Vec<(&'static str, String, String)> {
    let mut v: Vec<_> = list(s, NOW).unwrap().into_iter().map(|n| (n.kind, n.agent, n.entry_id)).collect();
    v.sort();
    v
}

#[test]
fn an_agents_first_use_of_an_entry_is_one_notice_and_a_second_use_is_not_another() {
    let s = store();
    used(&s, "builder", "e1", NOW - 5_000, "host-a");
    used(&s, "builder", "e1", NOW - 4_000, "host-a");
    assert_eq!(kinds(&s), vec![(FIRST, "builder".to_string(), "e1".to_string())]);
}

#[test]
fn a_first_use_older_than_the_window_is_no_notice() {
    let s = store();
    used(&s, "builder", "e1", NOW - WINDOW_MS - 1, "host-a");
    used(&s, "builder", "e1", NOW - 1_000, "host-a");
    assert!(kinds(&s).is_empty());
}

#[test]
fn a_burst_of_uses_of_one_entry_is_a_notice_and_the_same_uses_spread_out_are_not() {
    let s = store();
    used(&s, "old", "e0", NOW - WINDOW_MS - 10, "host-a");
    for i in 0..BURST_USES as i64 {
        used(&s, "old", "e0", NOW - 100_000 + i * 1_000, "host-a");
    }
    assert_eq!(kinds(&s), vec![(BURST, "old".to_string(), "e0".to_string())]);
    let s = store();
    used(&s, "old", "e0", NOW - WINDOW_MS - 10, "host-a");
    for i in 0..BURST_USES as i64 {
        used(&s, "old", "e0", NOW - 3_000_000 + i * BURST_MS, "host-a");
    }
    assert!(kinds(&s).is_empty());
}

#[test]
fn a_burst_can_start_before_the_display_window_and_anchor_inside_it() {
    let s = store();
    let since = NOW - WINDOW_MS;
    for i in 0..(BURST_USES - 1) as i64 {
        used(&s, "old", "e0", since - 7_000 + i * 1_000, "host-a");
    }
    used(&s, "old", "e0", since, "host-a");

    let notices = list(&s, NOW).unwrap();
    let burst = notices.iter().find(|n| n.kind == BURST).unwrap();
    assert_eq!((burst.at, burst.detail.as_str()), (since, "8"));
}

#[test]
fn a_use_from_another_host_than_the_earlier_ones_is_a_notice_naming_it() {
    let s = store();
    used(&s, "old", "e0", NOW - WINDOW_MS - 10, "host-a");
    used(&s, "old", "e0", NOW - 9_000, "host-a");
    used(&s, "old", "e0", NOW - 3_000, "host-b");
    let n = list(&s, NOW).unwrap();
    assert_eq!(n.len(), 1);
    assert_eq!((n[0].kind, n[0].detail.as_str(), n[0].at), (HOST, "host-b", NOW - 3_000));
}

#[test]
fn a_host_marked_fine_stays_quiet_while_it_goes_on_being_used_and_a_host_seen_before_the_window_is_not_new() {
    let s = store();
    used(&s, "old", "e0", NOW - WINDOW_MS - 10, "host-a");
    used(&s, "old", "e0", NOW - WINDOW_MS - 5, "host-b");
    used(&s, "old", "e0", NOW - 9_000, "host-b");
    assert!(list(&s, NOW).unwrap().iter().all(|n| n.kind != HOST), "a host used before the window is not new");
    used(&s, "old", "e0", NOW - 8_000, "host-c");
    assert_eq!(list(&s, NOW).unwrap().iter().filter(|n| n.kind == HOST).count(), 1);
    fine(&s, "old", "e0", HOST, "host-c", NOW - 7_000).unwrap();
    used(&s, "old", "e0", NOW - 3_000, "host-c");
    assert!(list(&s, NOW).unwrap().iter().all(|n| n.kind != HOST), "a later use from the accepted host is no new notice");
}

#[test]
fn this_is_fine_hides_a_notice_until_something_newer_stands_out() {
    let s = store();
    used(&s, "builder", "e1", NOW - 5_000, "host-a");
    fine(&s, "agent:builder", "e1", FIRST, "", NOW - 1_000).unwrap();
    assert!(kinds(&s).is_empty());
    used(&s, "old", "e2", NOW - 500, "host-a");
    assert_eq!(kinds(&s), vec![(FIRST, "old".to_string(), "e2".to_string())]);
    assert!(fine(&s, "builder", "e1", "bogus", "", NOW).is_err());
    assert!(fine(&s, "", "e1", FIRST, "", NOW).is_err());
}

#[test]
fn host_baseline_includes_uses_by_other_agents() {
    let s = store();
    used(&s, "older", "e1", NOW - WINDOW_MS - 1, "host-a");
    used(&s, "builder", "e1", NOW - 1_000, "host-b");
    let notices = list(&s, NOW).unwrap();
    assert_eq!(notices.iter().filter(|n| n.kind == HOST).map(|n| n.detail.as_str()).collect::<Vec<_>>(), vec!["host-b"]);
}

#[test]
fn host_fines_are_scoped_to_the_dismissed_host() {
    let s = store();
    used(&s, "old", "e1", NOW - WINDOW_MS - 1, "host-a");
    used(&s, "old", "e1", NOW - 2_000, "host-b");
    used(&s, "old", "e1", NOW - 1_000, "host-c");
    fine(&s, "old", "e1", HOST, "host-b", NOW).unwrap();
    let notices = list(&s, NOW).unwrap();
    assert!(notices.iter().all(|n| n.detail != "host-b"));
    assert!(notices.iter().any(|n| n.detail == "host-c"));
}

#[test]
fn dismissing_a_burst_does_not_reappear_for_a_later_use_in_the_same_burst() {
    let s = store();
    used(&s, "old", "e1", NOW - WINDOW_MS - 1, "host-a");
    for i in 0..BURST_USES as i64 {
        used(&s, "old", "e1", NOW - 10_000 + i * 1_000, "host-a");
    }
    let anchor = list(&s, NOW).unwrap().into_iter().find(|n| n.kind == BURST).unwrap().at;
    fine(&s, "old", "e1", BURST, "", NOW).unwrap();
    used(&s, "old", "e1", NOW - 1_000, "host-a");
    assert!(list(&s, NOW).unwrap().iter().all(|n| n.kind != BURST), "the same burst remains dismissed");
    assert!(anchor < NOW - 1_000);
}

#[test]
fn a_refused_use_and_a_persons_use_are_no_notice() {
    let s = store();
    let mut row = VaultActivityRow { entry_id: "e1".into(), entry_label: "x".into(), actor: "agent:builder".into(), actor_kind: "agent".into(), action: "filled a web form".into(), outcome: "refused: pace".into(), at: NOW - 100, ..Default::default() };
    s.vault_activity_add(&row).unwrap();
    row.actor = "you".into();
    row.actor_kind = "person".into();
    row.outcome = "done".into();
    row.at = NOW - 90;
    s.vault_activity_add(&row).unwrap();
    assert!(kinds(&s).is_empty());
}
