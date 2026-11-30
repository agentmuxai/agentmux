// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn b(input: u64, read: u64, write: u64, output: u64, reasoning: u64) -> Buckets {
    Buckets { uncached_input: input, cache_read: read, cache_write_5m: write, cache_write_1h: 0, output, reasoning }
}

fn identity() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    (dir, s)
}

#[test]
fn the_cards_figure_is_the_sum_of_its_buckets_with_the_hit_rate_beside_it() {
    let t = CardTokens::from_counts(4, &b(100, 800, 100, 50, 25), &Buckets::default(), false);
    assert_eq!((t.total, t.fresh_input, t.cache_read, t.cache_write, t.output, t.thinking, t.calls), (1075, 100, 800, 100, 50, Some(25), 4));
    assert_eq!(t.cache_hit, Some(0.8));
}

#[test]
fn nothing_read_is_a_zero_rate_and_no_input_at_all_has_none() {
    assert_eq!(CardTokens::from_counts(1, &b(10, 0, 0, 5, 0), &Buckets::default(), false).cache_hit, Some(0.0));
    let empty = CardTokens::from_counts(0, &Buckets::default(), &Buckets::default(), false);
    assert_eq!((empty.cache_hit, empty.thinking, empty.after_release, empty.total), (None, None, None, 0));
}

#[test]
fn the_figure_at_release_does_not_move_and_what_came_after_is_its_own_line() {
    let t = CardTokens::from_counts(9, &b(1, 2, 3, 4, 0), &b(5, 5, 0, 2, 0), true);
    assert_eq!((t.total, t.after_release, t.is_final), (10, Some(12), true));
}

#[test]
fn the_ledger_adds_and_the_seen_calls_come_back() {
    let (_dir, s) = identity();
    let key = SpendKey { work_id: "w".into(), stage: "progress".into(), agent: "a".into(), host: "h".into(), provider: "claude".into(), model: "m".into(), cause: String::new(), basis: "held".into() };
    let add = |calls, buckets, at| SpendAdd { key: key.clone(), calls, buckets, at };
    let call = CountedCall { zone: "zone".into(), id: "msg|req".into(), at: 10, key: key.clone(), counted: b(1, 2, 3, 4, 0) };
    s.work_spend_apply(&[add(1, b(1, 2, 3, 4, 0), 10)], &[], std::slice::from_ref(&call)).unwrap();
    s.work_spend_apply(&[add(0, b(0, 0, 0, 6, 0), 20), add(1, b(1, 0, 0, 1, 0), 30)], &[], &[]).unwrap();
    let sums = s.work_spend_sums(&["w".into(), "other".into()]).unwrap();
    assert_eq!(sums["w"], (2, b(2, 2, 3, 11, 0), Buckets::default()));
    assert!(!sums.contains_key("other"));
    assert_eq!(s.work_spend_call("zone", "msg|req"), CallKnown::Counted(call.clone()));
    assert_eq!((s.work_spend_call("zone", "other"), s.work_spend_call("elsewhere", "msg|req")), (CallKnown::No, CallKnown::No));
    // The call grows: what is kept for it is what was counted last, and its first time stays.
    let grown = CountedCall { counted: b(1, 2, 3, 9, 0), at: 99, ..call.clone() };
    s.work_spend_apply(&[], &[], std::slice::from_ref(&grown)).unwrap();
    assert_eq!(s.work_spend_call("zone", "msg|req"), CallKnown::Counted(CountedCall { counted: b(1, 2, 3, 9, 0), ..call }));
    let (first, last): (i64, i64) = s.conn().lock().unwrap().query_row("SELECT first_at, last_at FROM db_work_spend", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!((first, last), (10, 30));
}

#[test]
fn spend_after_release_is_kept_apart_from_the_final_figure() {
    let (_dir, s) = identity();
    let key = |stage: &str| SpendKey { work_id: "w".into(), stage: stage.into(), agent: "a".into(), host: "h".into(), provider: "claude".into(), model: "m".into(), cause: String::new(), basis: "held".into() };
    s.work_spend_apply(&[SpendAdd { key: key("review"), calls: 1, buckets: b(1, 1, 1, 1, 0), at: 1 }, SpendAdd { key: key(AFTER_RELEASE), calls: 1, buckets: b(2, 0, 0, 3, 0), at: 2 }], &[], &[]).unwrap();
    let (calls, counted, late) = s.work_spend_sums(&["w".into()]).unwrap().remove("w").unwrap();
    assert_eq!((calls, counted.total(), late.total()), (1, 4, 5));
}

#[test]
fn a_counted_call_is_kept_for_ninety_days_and_then_let_go() {
    let (_dir, s) = identity();
    let day = 24 * 3600 * 1000;
    let key = SpendKey { work_id: "w".into(), stage: "progress".into(), agent: "a".into(), host: "h".into(), provider: "claude".into(), model: "m".into(), cause: String::new(), basis: "held".into() };
    let call = |id: &str, at: i64| CountedCall { zone: "z".into(), id: id.into(), at, key: key.clone(), counted: Buckets::default() };
    s.work_spend_apply(&[], &[], &[call("old", 0)]).unwrap();
    s.work_spend_apply(&[], &[], &[call("mid", 80 * day)]).unwrap();
    assert!(s.work_spend_call("z", "old") != CallKnown::No, "89 days on, still known");
    s.work_spend_apply(&[], &[], &[call("new", 91 * day)]).unwrap();
    assert!(s.work_spend_call("z", "old") == CallKnown::No && s.work_spend_call("z", "mid") != CallKnown::No && s.work_spend_call("z", "new") != CallKnown::No);
}

#[test]
fn a_call_a_first_build_kept_without_where_it_was_counted_is_known_but_unreadable() {
    let (_dir, s) = identity();
    s.conn().lock().unwrap().execute("INSERT INTO db_work_spend_calls (zone, id, at) VALUES ('z', 'm', 5)", []).unwrap();
    assert_eq!(s.work_spend_call("z", "m"), CallKnown::Unreadable);
}

#[test]
fn counts_moved_from_overhead_to_a_task_leave_no_empty_row_behind() {
    let (_dir, s) = identity();
    let key = |work: &str, stage: &str, basis: &str| SpendKey { work_id: work.into(), stage: stage.into(), agent: "a".into(), host: "h".into(), provider: "claude".into(), model: "m".into(), cause: String::new(), basis: basis.into() };
    let overhead = key("", "2026-11-30", "unattributed");
    let named = key("w", "progress", "named");
    let add = |k: &SpendKey, calls, buckets| SpendAdd { key: k.clone(), calls, buckets, at: 1 };
    s.work_spend_apply(&[add(&overhead, 2, b(10, 20, 0, 4, 0))], &[], &[]).unwrap();
    s.work_spend_apply(&[], &[SpendMove { from: overhead.clone(), to: named.clone(), calls: 1, buckets: b(4, 5, 0, 1, 0), at: 2 }], &[]).unwrap();
    let sums = s.work_spend_sums(&["w".into(), "".into()]).unwrap();
    assert_eq!(sums["w"], (1, b(4, 5, 0, 1, 0), Buckets::default()));
    assert_eq!(sums[""], (1, b(6, 15, 0, 3, 0), Buckets::default()));
    s.work_spend_apply(&[], &[SpendMove { from: overhead.clone(), to: named, calls: 1, buckets: b(6, 15, 0, 3, 0), at: 3 }], &[]).unwrap();
    assert!(!s.work_spend_sums(&["".into()]).unwrap().contains_key(""), "the emptied row is gone");
}
