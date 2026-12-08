// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn signed(source: &str, target: &str, msgid: &str) -> InjectionRequest {
    InjectionRequest {
        source_agent: Some(source.to_string()),
        target_agent: target.to_string(),
        request_id: Some(msgid.to_string()),
        message: "hello".to_string(),
        sig_verified: Some(true),
        ..Default::default()
    }
}

fn made_at(ts: Option<i64>) -> InjectionRequest {
    InjectionRequest { ts_secs: ts, ..signed("agentx", "agenty", "m-1") }
}

/// A process that started at 5,000 s: what a captured copy from before it looks like to its empty memory.
fn started_at_5000() -> Seen {
    Seen { started_at: Some(5_000), ..Default::default() }
}

#[test]
fn a_message_signed_before_the_start_is_refused_for_one_window_after_it() {
    let mut seen = started_at_5000();
    for (ts, now) in [(4_999, 5_000), (4_000, 5_001), (4_990, 5_000 + WINDOW_SECS - 1)] {
        let mut copy = made_at(Some(ts));
        assert!(seen.reserve(&mut copy, now).is_none(), "ts {ts} at {now}");
        assert_eq!(copy.sig_verified, Some(false), "ts {ts} at {now}");
    }
    // Every kind of verified verdict fails, not only the host's.
    let mut lan = InjectionRequest { sig_verified: None, lan_verified: Some(true), ..made_at(Some(4_000)) };
    seen.reserve(&mut lan, 5_100);
    assert_eq!(lan.lan_verified, Some(false));
}

#[test]
fn a_message_signed_at_or_after_the_start_and_one_with_no_time_are_counted_as_before() {
    let mut seen = started_at_5000();
    for (ts, id) in [(Some(5_000), "m-1"), (Some(5_030), "m-2"), (None, "m-3")] {
        let mut copy = InjectionRequest { ts_secs: ts, request_id: Some(id.into()), ..made_at(None) };
        assert!(seen.reserve(&mut copy, 5_040).unwrap().first, "{ts:?}");
        assert_eq!(copy.sig_verified, Some(true), "{ts:?}");
    }
}

#[test]
fn after_one_window_a_message_from_before_the_start_is_left_to_its_own_freshness_check() {
    let mut seen = started_at_5000();
    let mut old = made_at(Some(4_000));
    assert!(seen.reserve(&mut old, 5_000 + WINDOW_SECS).is_some());
    assert_eq!(old.sig_verified, Some(true), "the signature checks (its age) refuse it long before this");
}

#[test]
fn an_unsigned_message_is_not_touched_during_the_warm_up_and_an_unknown_start_refuses_nothing() {
    let mut seen = started_at_5000();
    let mut unsigned = InjectionRequest { sig_verified: None, ..made_at(Some(4_000)) };
    assert!(seen.reserve(&mut unsigned, 5_001).is_none());
    assert_eq!(unsigned.sig_verified, None);
    let mut unknown = Seen::default();
    let mut copy = made_at(Some(1));
    assert!(unknown.reserve(&mut copy, 5_001).unwrap().first);
    assert_eq!(copy.sig_verified, Some(true));
}

#[test]
fn a_signed_message_counts_once_and_fails_the_second_time() {
    let mut seen = Seen::default();
    let mut first = signed("agentx", "agenty", "m-1");
    assert!(seen.reserve(&mut first, 1_000).unwrap().first);
    assert_eq!(first.sig_verified, Some(true));

    let mut again = signed("AgentX", "AgentY", "m-1");
    assert!(!seen.reserve(&mut again, 1_100).unwrap().first);
    assert_eq!(again.sig_verified, Some(false));
}

#[test]
fn two_copies_arriving_together_cannot_both_pass() {
    // Reserving is the check: the second copy fails before the first is delivered.
    let mut seen = Seen::default();
    let mut first = signed("agentx", "agenty", "m-1");
    let mut second = signed("agentx", "agenty", "m-1");
    assert!(seen.reserve(&mut first, 1_000).unwrap().first);
    assert!(!seen.reserve(&mut second, 1_000).unwrap().first);
    assert_eq!(second.sig_verified, Some(false));
}

#[test]
fn a_released_reservation_lets_the_message_through_again() {
    let mut seen = Seen::default();
    let mut forwarded = signed("agentx", "agenty", "m-1");
    let key = seen.reserve(&mut forwarded, 1_000).unwrap();
    seen.release(&key);
    let mut back = signed("agentx", "agenty", "m-1");
    assert!(seen.reserve(&mut back, 1_001).unwrap().first);
    assert_eq!(back.sig_verified, Some(true));
}

#[test]
fn a_later_copy_delivered_keeps_the_entry_when_the_first_fails() {
    // The first copy is still on a slow path when a second is delivered here
    // (unverified); the first then fails. A third copy still fails.
    let mut seen = Seen::default();
    let first = seen.reserve(&mut signed("agentx", "agenty", "m-1"), 1_000).unwrap();
    let second = seen.reserve(&mut signed("agentx", "agenty", "m-1"), 1_001).unwrap();
    seen.taken(&second);
    seen.release(&first);
    let mut third = signed("agentx", "agenty", "m-1");
    assert!(!seen.reserve(&mut third, 1_002).unwrap().first);
    assert_eq!(third.sig_verified, Some(false));
}

#[test]
fn only_the_first_copy_releases_the_entry() {
    let mut seen = Seen::default();
    let _first = seen.reserve(&mut signed("agentx", "agenty", "m-1"), 1_000).unwrap();
    let second = seen.reserve(&mut signed("agentx", "agenty", "m-1"), 1_001).unwrap();
    seen.release(&second);
    let mut third = signed("agentx", "agenty", "m-1");
    seen.reserve(&mut third, 1_002);
    assert_eq!(third.sig_verified, Some(false));
}

#[test]
fn a_taken_first_copy_is_never_released() {
    let mut seen = Seen::default();
    let first = seen.reserve(&mut signed("agentx", "agenty", "m-1"), 1_000).unwrap();
    seen.taken(&first);
    seen.release(&first);
    let mut again = signed("agentx", "agenty", "m-1");
    seen.reserve(&mut again, 1_001);
    assert_eq!(again.sig_verified, Some(false));
}

#[test]
fn every_verified_verdict_fails_and_others_are_left_alone() {
    let mut seen = Seen::default();
    let mut first = signed("agentx", "agenty", "m-1");
    first.lan_verified = Some(true);
    seen.reserve(&mut first, 1_000);

    let mut again = signed("agentx", "agenty", "m-1");
    again.lan_verified = Some(true);
    seen.reserve(&mut again, 1_001);
    assert_eq!(again.sig_verified, Some(false));
    assert_eq!(again.lan_verified, Some(false));
    assert_eq!(again.channel_verified, None);
}

#[test]
fn another_message_id_sender_or_target_is_a_different_message() {
    let mut seen = Seen::default();
    seen.reserve(&mut signed("agentx", "agenty", "m-1"), 1_000);
    for mut other in [signed("agentx", "agenty", "m-2"), signed("korp", "agenty", "m-1"), signed("agentx", "korp", "m-1")] {
        assert!(seen.reserve(&mut other, 1_001).unwrap().first);
        assert_eq!(other.sig_verified, Some(true));
    }
}

#[test]
fn unsigned_messages_are_ignored() {
    let mut seen = Seen::default();
    let mut unsigned = signed("agentx", "agenty", "m-1");
    unsigned.sig_verified = None;
    assert!(seen.reserve(&mut unsigned, 1_000).is_none());
    assert!(seen.entries.is_empty());
    assert_eq!(unsigned.sig_verified, None);
}

#[test]
fn a_signed_message_without_an_id_or_sender_fails() {
    // It can't be counted, so each copy would pass again (#5346).
    let mut seen = Seen::default();
    let mut no_id = signed("agentx", "agenty", "");
    no_id.jekt_sig = Some("sig".to_string());
    no_id.lan_verified = Some(true);
    assert!(seen.reserve(&mut no_id, 1_000).is_none());
    assert_eq!(no_id.sig_verified, Some(false));
    assert_eq!(no_id.lan_verified, Some(false));
    let mut no_source = signed("", "agenty", "m-1");
    no_source.channel_sig_v2 = Some("sig".to_string());
    seen.reserve(&mut no_source, 1_000);
    assert_eq!(no_source.sig_verified, Some(false));
    assert!(seen.entries.is_empty());
}

#[test]
fn an_entry_ends_after_the_window() {
    let mut seen = Seen::default();
    seen.reserve(&mut signed("agentx", "agenty", "m-1"), 1_000);
    let mut later = signed("agentx", "agenty", "m-1");
    assert!(seen.reserve(&mut later, 1_000 + WINDOW_SECS + 1).unwrap().first);
    assert_eq!(later.sig_verified, Some(true));
}

#[test]
fn a_full_memory_of_live_entries_fails_a_new_message_and_evicts_none() {
    let mut seen = Seen::default();
    for i in 0..MAX_ENTRIES {
        seen.reserve(&mut signed("agentx", "agenty", &format!("m-{i}")), 1_000);
    }
    let mut new = signed("agentx", "agenty", "m-new");
    assert!(seen.reserve(&mut new, 1_001).is_none());
    assert_eq!(new.sig_verified, Some(false));
    assert_eq!(seen.entries.len(), MAX_ENTRIES);
    let mut oldest = signed("agentx", "agenty", "m-0");
    seen.reserve(&mut oldest, 1_001);
    assert_eq!(oldest.sig_verified, Some(false), "still counted");
}

#[test]
fn the_memory_stays_bounded() {
    let mut seen = Seen::default();
    for i in 0..(MAX_ENTRIES + 10) {
        seen.reserve(&mut signed("agentx", "agenty", &format!("m-{i}")), 1_000 + i as i64);
    }
    assert!(seen.entries.len() <= MAX_ENTRIES);
    let mut newest = signed("agentx", "agenty", &format!("m-{}", MAX_ENTRIES + 9));
    assert!(!seen.reserve(&mut newest, 1_000 + MAX_ENTRIES as i64 + 9).unwrap().first);
}
