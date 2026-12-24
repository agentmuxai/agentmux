// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::jobs::caps::local_day_start_ms;
use crate::backend::notify::router::quiet_hours_until;
use chrono_tz::America::Los_Angeles;
use chrono_tz::Europe::Berlin;
use chrono_tz::UTC;

fn utc_ms(day: u32, hour: u32, minute: u32) -> i64 {
    Utc.with_ymd_and_hms(2026, 12, day, hour, minute, 0).unwrap().timestamp_millis()
}

/// The server's clock is UTC, the person is in Los Angeles, and it is 01:00 there.
#[test]
fn quiet_hours_are_the_persons_night_and_not_the_servers() {
    let one_at_night = utc_ms(22, 9, 0);
    assert_eq!(quiet_hours_until("22:00-08:00", one_at_night, Zone::Named(UTC)), None, "09:00 on the server's clock");
    assert_eq!(quiet_hours_until("22:00-08:00", one_at_night, Zone::Named(Los_Angeles)), Some(utc_ms(22, 16, 0)), "held until 08:00 there");
    // Their afternoon, 14:30, is the server's 22:30.
    let afternoon = utc_ms(22, 22, 30);
    assert!(quiet_hours_until("22:00-08:00", afternoon, Zone::Named(UTC)).is_some());
    assert_eq!(quiet_hours_until("22:00-08:00", afternoon, Zone::Named(Los_Angeles)), None);
}

/// Two zones that are never on the same day at this moment, so the test fails on any computer that uses its own.
#[test]
fn everything_local_goes_by_the_persons_zone() {
    let now = utc_ms(22, 10, 30);
    for (name, midnight, words) in [("Pacific/Kiritimati", utc_ms(22, 10, 0), "Wed 00:30"), ("Pacific/Pago_Pago", utc_ms(21, 11, 0), "Mon 23:30")] {
        let _there = test_zone::person_in(name);
        assert_eq!(local_day_start_ms(now), midnight, "{name}: the day a daily limit counts");
        assert_eq!(format(now, "%a %H:%M").as_deref(), Some(words), "{name}");
        assert_eq!(schedule_zone_name(), name, "{name}: a schedule that names no zone");
    }
}

#[test]
fn without_a_page_a_schedule_that_names_no_zone_is_read_in_utc() {
    assert_eq!(zone(), Zone::Computer);
    assert_eq!(schedule_zone_name(), "UTC");
}

#[test]
fn a_wall_clock_time_that_a_clock_change_skips_or_repeats_is_handled() {
    let la = Zone::Named(Los_Angeles);
    let at = |month, day, hour| NaiveDate::from_ymd_opt(2026, month, day).unwrap().and_hms_opt(hour, 30, 0).unwrap();
    assert_eq!(la.instant_of(at(3, 8, 2)), None, "02:30 does not exist that night");
    let twice = la.instant_of(at(11, 1, 1)).unwrap();
    assert_eq!(la.wall_clock(twice), Some(at(11, 1, 1)));
    assert_eq!(la.wall_clock(twice + 3_600_000), Some(at(11, 1, 1)), "the first of the two");
}

#[test]
fn pages_open_together_never_move_the_zone_back_and_forth() {
    let (laptop, _out1) = WshRpcEngine::new();
    let (phone, _out2) = WshRpcEngine::new();
    let mut pages = Pages::default();
    assert!(pages.say("laptop", Arc::downgrade(&laptop), Los_Angeles, None), "the first page's zone is taken");
    assert!(!pages.say("laptop", Arc::downgrade(&laptop), Los_Angeles, Some(Los_Angeles)), "nothing to change");
    assert!(!pages.say("phone", Arc::downgrade(&phone), Berlin, Some(Los_Angeles)), "a page in the saved zone is open");
    assert!(!pages.say("phone", Arc::downgrade(&phone), Berlin, Some(Los_Angeles)), "however often it says so");
    // The laptop's page is closed: the phone's next word counts.
    drop(laptop);
    assert!(pages.say("phone", Arc::downgrade(&phone), Berlin, Some(Los_Angeles)));
    // The laptop comes back while the phone's page is open.
    let (laptop, _out3) = WshRpcEngine::new();
    assert!(!pages.say("laptop-2", Arc::downgrade(&laptop), Los_Angeles, Some(Berlin)));
}

#[test]
fn a_page_that_moves_to_another_zone_takes_the_person_with_it() {
    let (laptop, _out) = WshRpcEngine::new();
    let mut pages = Pages::default();
    assert!(pages.say("laptop", Arc::downgrade(&laptop), Los_Angeles, None));
    assert!(pages.say("laptop", Arc::downgrade(&laptop), Berlin, Some(Los_Angeles)), "the same page, now in Berlin");
}

#[test]
fn a_name_that_is_no_zone_is_refused_and_this_kind_of_server_keeps_its_own_clock() {
    let store = Store::open_in_memory().unwrap();
    let (engine, _out) = WshRpcEngine::new();
    for name in ["", "  ", "Mars/Olympus", "pst", "+02:00"] {
        assert!(page_said(&store, "c", &engine, name).is_err(), "{name:?}");
    }
    // The tests run as Desktop, which goes by the computer's clock.
    assert_eq!(page_said(&store, "c", &engine, "America/Los_Angeles"), Ok(()));
    assert_eq!(zone(), Zone::Computer);
    assert_eq!(store.person_zone_get().unwrap(), None);
}

#[test]
fn the_saved_zone_is_one_row_that_is_replaced() {
    let store = Store::open_in_memory().unwrap();
    assert_eq!(store.person_zone_get().unwrap(), None);
    store.person_zone_set("America/Los_Angeles", 1).unwrap();
    store.person_zone_set("Europe/Berlin", 2).unwrap();
    assert_eq!(store.person_zone_get().unwrap().as_deref(), Some("Europe/Berlin"));
}
