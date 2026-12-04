// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const BODY: &str = r#"{"is_available":true,"balance_infos":[{"currency":"USD","total_balance":"110.00","granted_balance":"10.00","topped_up_balance":"100.00"}]}"#;

fn reading(total: f64, at_ms: i64) -> Reading {
    Reading { is_available: true, balances: vec![Balance { currency: "USD".into(), total, granted: 0.0, topped_up: total }], at_ms }
}

/// The balance is process-wide state: these tests run one after the other.
fn lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    forget();
    guard
}

#[test]
fn the_answer_is_read_with_its_amounts_as_numbers() {
    let r = parse(BODY, 5).unwrap();
    assert!(r.is_available);
    assert_eq!(r.balances, vec![Balance { currency: "USD".into(), total: 110.0, granted: 10.0, topped_up: 100.0 }]);
    assert!(parse("{}", 0).is_err() && parse("nope", 0).is_err());
    assert!(parse(r#"{"balance_infos":[]}"#, 0).is_err());
}

#[test]
fn what_the_balance_falls_by_is_the_spend_and_a_top_up_is_not() {
    let _g = lock();
    let day = 20_790 * DAY_MS;
    observe(reading(100.0, day + 1_000), "key-a");
    observe(reading(97.5, day + 2_000), "key-a");
    observe(reading(150.0, day + 3_000), "key-a");
    observe(reading(149.0, day + 4_000), "key-a");
    let shown = view_at(day + 5_000).unwrap();
    assert_eq!(shown["balances"][0]["balance"], json!(149.0));
    assert_eq!(shown["balances"][0]["spent_today"], json!(3.5), "2.5 and 1.0 fell; the 52.5 rise was a top-up");
    assert_eq!(shown["since"], json!(day + 1_000));
}

#[test]
fn a_new_utc_day_starts_the_count_again() {
    let _g = lock();
    let day = 20_790 * DAY_MS;
    observe(reading(100.0, day + 1_000), "key-a");
    observe(reading(90.0, day + 2_000), "key-a");
    observe(reading(89.0, day + DAY_MS + 5_000), "key-a");
    let shown = view_at(day + DAY_MS + 6_000).unwrap();
    assert_eq!(shown["balances"][0]["spent_today"], json!(0.0));
    assert_eq!(shown["since"], json!(day + DAY_MS + 5_000));
}

#[test]
fn nothing_is_shown_before_a_reading_and_no_key_is_in_the_answer() {
    let _g = lock();
    assert!(view().is_none());
    observe(reading(5.0, 1_000), "key-a");
    let text = view_at(2_000).unwrap().to_string();
    assert!(!text.contains("sk-") && !text.to_lowercase().contains("bearer"));
}

#[test]
fn a_replaced_key_is_another_account_and_starts_the_count_again() {
    let _g = lock();
    let day = 20_790 * DAY_MS;
    observe(reading(100.0, day + 1_000), "key-a");
    observe(reading(90.0, day + 2_000), "key-a");
    observe(reading(10.0, day + 3_000), "key-b");
    let shown = view_at(day + 3_500).unwrap();
    assert_eq!(shown["balances"][0]["balance"], json!(10.0));
    assert_eq!(shown["balances"][0]["spent_today"], json!(0.0), "100 to 10 across two accounts is no spend");
    observe(reading(9.0, day + 4_000), "key-b");
    assert_eq!(view_at(day + 4_500).unwrap()["balances"][0]["spent_today"], json!(1.0));
}

#[test]
fn yesterdays_spend_is_not_shown_as_todays_after_midnight() {
    let _g = lock();
    let day = 20_790 * DAY_MS;
    observe(reading(100.0, day + 1_000), "key-a");
    observe(reading(95.0, day + 2_000), "key-a");
    assert_eq!(view_at(day + 3_000).unwrap()["balances"][0]["spent_today"], json!(5.0));
    let next = view_at(day + DAY_MS + 60_000).unwrap();
    assert_eq!(next["balances"][0]["spent_today"], json!(0.0), "no reading of the new day has come");
    assert_eq!(next["balances"][0]["balance"], json!(95.0), "the balance itself is the last one read");
    assert_eq!(next["read_at"], json!(day + 2_000));
}

#[test]
fn the_identity_of_a_key_tells_two_keys_apart_and_is_not_the_key() {
    let a = identity_of("sk-aaaa");
    assert_ne!(a, identity_of("sk-bbbb"));
    assert_eq!(a, identity_of("sk-aaaa"));
    assert!(!a.contains("sk-") && a.len() == 16);
}
