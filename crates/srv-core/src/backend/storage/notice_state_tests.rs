// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const NOW: i64 = 100 * 24 * 60 * 60 * 1000;

fn store() -> Store {
    Store::open_in_memory().unwrap()
}

fn ids(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn nothing_is_kept_until_a_notice_is_acted_on() {
    assert!(store().notice_list().unwrap().is_empty());
}

#[test]
fn telling_counts_only_the_subjects_that_were_not_told_before() {
    let s = store();
    assert_eq!(s.notice_told("vault-review", &ids(&["a", "b"]), NOW).unwrap(), 2);
    assert_eq!(s.notice_told("vault-review", &ids(&["a", "b"]), NOW).unwrap(), 0);
    assert_eq!(s.notice_told("vault-review", &ids(&["b", "c", "c"]), NOW).unwrap(), 1);
    let kept = s.notice_list().unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].told, ids(&["a", "b", "c"]));
    assert!(kept[0].dismissed.is_empty());
}

#[test]
fn dismissing_keeps_the_subjects_and_counts_them_as_told() {
    let s = store();
    s.notice_told("vault-review", &ids(&["a"]), NOW).unwrap();
    s.notice_dismiss("vault-review", &ids(&["a", "b"]), NOW).unwrap();
    let k = &s.notice_list().unwrap()[0];
    assert_eq!(k.dismissed, ids(&["a", "b"]));
    assert_eq!(k.told, ids(&["a", "b"]));
    // What was dismissed is not new when it is told again; something else is.
    assert_eq!(s.notice_told("vault-review", &ids(&["a", "z"]), NOW).unwrap(), 1);
}

#[test]
fn dismissing_twice_does_not_repeat_a_subject() {
    let s = store();
    s.notice_dismiss("k", &ids(&["a"]), NOW).unwrap();
    s.notice_dismiss("k", &ids(&["a", "b"]), NOW).unwrap();
    assert_eq!(s.notice_list().unwrap()[0].dismissed, ids(&["a", "b"]));
}

#[test]
fn a_snooze_is_a_time_or_a_version_and_a_dismissal_ends_it() {
    let s = store();
    s.notice_snooze("k", NOW + 1000, "", NOW).unwrap();
    let k = &s.notice_list().unwrap()[0];
    assert_eq!((k.snooze_until_ms, k.snooze_version.as_str()), (NOW + 1000, ""));
    s.notice_snooze("k", 0, "0.60.83", NOW).unwrap();
    let k = &s.notice_list().unwrap()[0];
    assert_eq!((k.snooze_until_ms, k.snooze_version.as_str()), (0, "0.60.83"));
    s.notice_dismiss("k", &ids(&["a"]), NOW).unwrap();
    let k = &s.notice_list().unwrap()[0];
    assert_eq!((k.snooze_until_ms, k.snooze_version.as_str()), (0, ""));
}

#[test]
fn kinds_are_kept_apart() {
    let s = store();
    s.notice_told("one", &ids(&["a"]), NOW).unwrap();
    s.notice_dismiss("two", &ids(&["a"]), NOW).unwrap();
    let kept = s.notice_list().unwrap();
    assert_eq!(kept.iter().map(|k| k.key.as_str()).collect::<Vec<_>>(), ["one", "two"]);
    assert!(kept[0].dismissed.is_empty());
    assert!(kept[1].told == ids(&["a"]));
}

#[test]
fn an_empty_key_keeps_nothing_and_a_long_subject_is_cut() {
    let s = store();
    assert_eq!(s.notice_told("", &ids(&["a"]), NOW).unwrap(), 0);
    s.notice_dismiss("  ", &ids(&["a"]), NOW).unwrap_or(());
    let long = "x".repeat(500);
    s.notice_told("k", &[long], NOW).unwrap();
    assert_eq!(s.notice_list().unwrap().iter().find(|k| k.key == "k").unwrap().told[0].chars().count(), MAX_SUBJECT);
}

#[test]
fn only_the_most_recent_kinds_are_kept() {
    let s = store();
    for i in 0..(MAX_KEYS + 5) {
        s.notice_told(&format!("k{i:03}"), &ids(&["a"]), NOW + i).unwrap();
    }
    let kept = s.notice_list().unwrap();
    assert_eq!(kept.len() as i64, MAX_KEYS);
    assert!(kept.iter().all(|k| k.key != "k000"));
    assert!(kept.iter().any(|k| k.key == format!("k{:03}", MAX_KEYS + 4)));
}
