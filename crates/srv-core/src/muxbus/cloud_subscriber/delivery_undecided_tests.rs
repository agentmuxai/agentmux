// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::time::{Duration, Instant};

use super::*;
use crate::muxbus::wan_verify::{NO_OWN_INSTANCE, REVOCATION_UNREADABLE, SEEN_UNREADABLE};

const UNREADABLE: [&str; 3] = [SEEN_UNREADABLE, REVOCATION_UNREADABLE, NO_OWN_INSTANCE];

fn unreadable(reason: &'static str) -> WanVerdict {
    WanVerdict::unchecked(reason, "disk I/O error")
}

fn proven() -> WanVerdict {
    WanVerdict { verified: Some(true), ..Default::default() }
}

fn message(created_at: Option<&str>, expires_at: Option<&str>) -> PendingInj {
    serde_json::from_value(serde_json::json!({ "id": "inj-1", "message": "hello", "created_at": created_at, "expires_at": expires_at })).unwrap()
}

#[test]
fn a_message_waits_until_the_records_have_been_unreadable_for_five_minutes() {
    for reason in UNREADABLE {
        let (mut outage, start) = (Outage::new(), Instant::now());
        let at = |outage: &mut Outage, secs| outage.decide(&unreadable(reason), None, start + Duration::from_secs(secs));
        for secs in [0, 120, 240, 299] {
            assert_eq!(at(&mut outage, secs), Decided::Waits, "{reason} at {secs} s");
        }
        assert_eq!(at(&mut outage, 300), Decided::Unchecked, "{reason}");
    }
}

/// The bound is the outage's, not each message's: one that comes later does not wait again, however long after.
#[test]
fn a_message_that_comes_when_it_has_lasted_does_not_wait() {
    let (mut outage, start) = (Outage::new(), Instant::now());
    for secs in [0, 120, 240] {
        outage.decide(&unreadable(SEEN_UNREADABLE), None, start + Duration::from_secs(secs));
    }
    for secs in [360, 361, 7_200] {
        assert_eq!(outage.decide(&unreadable(SEEN_UNREADABLE), None, start + Duration::from_secs(secs)), Decided::Unchecked, "at {secs} s");
    }
}

#[test]
fn a_read_that_works_ends_it() {
    for read in [proven(), WanVerdict { verified: Some(false), reason: Some("wan_sig_replay"), ..Default::default() }] {
        let (mut outage, start) = (Outage::new(), Instant::now());
        for secs in [0, 200, 400] {
            outage.decide(&unreadable(SEEN_UNREADABLE), None, start + Duration::from_secs(secs));
        }
        assert_eq!(outage.decide(&read, None, start + Duration::from_secs(410)), Decided::AsChecked);
        assert_eq!(outage.decide(&unreadable(SEEN_UNREADABLE), None, start + Duration::from_secs(420)), Decided::Waits, "a new outage: {read:?}");
    }
}

/// A verdict reached before the records were read says nothing about them.
#[test]
fn a_message_whose_checks_never_reached_the_records_does_not_end_it() {
    let (mut outage, start) = (Outage::new(), Instant::now());
    outage.decide(&unreadable(SEEN_UNREADABLE), None, start);
    for other in [WanVerdict::default(), WanVerdict::unchecked("wan_key_unavailable", "503"), WanVerdict { verified: Some(false), reason: Some("wan_sig_stale"), ..Default::default() }] {
        assert_eq!(outage.decide(&other, None, start + Duration::from_secs(200)), Decided::AsChecked);
    }
    assert_eq!(outage.decide(&unreadable(SEEN_UNREADABLE), None, start + Duration::from_secs(300)), Decided::Unchecked);
}

#[test]
fn two_failed_reads_an_hour_apart_are_not_an_hour_of_failing() {
    let (mut outage, start) = (Outage::new(), Instant::now());
    assert_eq!(outage.decide(&unreadable(SEEN_UNREADABLE), None, start), Decided::Waits);
    assert_eq!(outage.decide(&unreadable(SEEN_UNREADABLE), None, start + Duration::from_secs(3_600)), Decided::Waits);
    assert_eq!(outage.decide(&unreadable(SEEN_UNREADABLE), None, start + Duration::from_secs(3_900)), Decided::Unchecked);
}

#[test]
fn a_message_the_relay_is_about_to_drop_is_not_given_back() {
    let decide = |left| Outage::new().decide(&unreadable(SEEN_UNREADABLE), left, Instant::now());
    assert_eq!(decide(Some(LAST_CHANCE_MS + 1)), Decided::Waits);
    assert_eq!(decide(Some(LAST_CHANCE_MS)), Decided::Unchecked);
    assert_eq!(decide(Some(-1)), Decided::Unchecked);
    assert_eq!(decide(None), Decided::Waits, "no time to go by: the five minutes bound it");
}

#[test]
fn the_relay_keeps_a_message_until_its_own_limit_or_the_senders() {
    let claimed = "2026-12-07T10:10:00Z";
    let left = |created, expires| ends_in_ms(&message(created, expires), claimed);
    assert_eq!(left(Some("2026-12-07T10:00:00Z"), None), Some(20 * 60_000), "half an hour from when it came");
    assert_eq!(left(Some("2026-12-07T10:00:00Z"), Some("2026-12-07T10:12:00Z")), Some(2 * 60_000));
    assert_eq!(left(Some("2026-12-07T10:00:00Z"), Some("2026-12-08T10:00:00Z")), Some(20 * 60_000));
    assert_eq!(left(None, Some("2026-12-07T10:12:00Z")), Some(2 * 60_000));
    assert_eq!(left(None, None), None);
    assert_eq!(ends_in_ms(&message(Some("2026-12-07T10:00:00Z"), None), "not a time"), None);
}
