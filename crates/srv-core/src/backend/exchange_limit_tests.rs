// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const NOW: i64 = 1_800_000_000_000;
const LIMITS: Limits = Limits { max: DEFAULT_MAX, window_ms: DEFAULT_WINDOW_MINUTES * 60_000 };

fn send(e: &mut Exchanges, a: &str, b: &str, n: usize, at: i64) -> Verdict {
    e.admit(a, b, &format!("m{n}"), at, LIMITS, 0)
}

#[test]
fn the_thirteenth_message_of_a_pair_in_the_window_is_the_first_one_refused() {
    let mut e = Exchanges::default();
    for n in 0..DEFAULT_MAX {
        let (from, to) = if n % 2 == 0 { ("agent1", "agent2") } else { ("agent2", "agent1") };
        assert_eq!(send(&mut e, from, to, n, NOW + n as i64 * 1000), Verdict::Counted, "message {n}");
    }
    let Verdict::Tripped { count, last_ids, first } = send(&mut e, "agent1", "agent2", 12, NOW + 20_000) else { panic!("not tripped") };
    assert_eq!((count, first), (DEFAULT_MAX, true));
    assert_eq!(last_ids, vec!["m11".to_string(), "m10".to_string(), "m9".to_string()], "the newest ids, newest first");
    let again = send(&mut e, "agent2", "agent1", 13, NOW + 21_000);
    assert!(matches!(again, Verdict::Tripped { first: false, .. }), "the leaders are told once: {again:?}");
}

#[test]
fn the_window_slides_so_old_messages_stop_counting() {
    let mut e = Exchanges::default();
    for n in 0..DEFAULT_MAX {
        send(&mut e, "agent1", "agent2", n, NOW);
    }
    assert!(matches!(send(&mut e, "agent1", "agent2", 20, NOW + 1000), Verdict::Tripped { .. }));
    assert_eq!(send(&mut e, "agent1", "agent2", 21, NOW + LIMITS.window_ms + 1), Verdict::Counted, "fifteen minutes on");
}

#[test]
fn a_reset_for_either_agent_starts_the_count_again() {
    for who in ["agent1", "agent2"] {
        let mut e = Exchanges::default();
        for n in 0..DEFAULT_MAX {
            send(&mut e, "agent1", "agent2", n, NOW + n as i64);
        }
        e.reset(who, NOW + 1000);
        assert_eq!(send(&mut e, "agent1", "agent2", 30, NOW + 2000), Verdict::Counted, "after a reset for {who}");
        // The messages before it no longer count: another twelve are allowed in all.
        for n in 31..(31 + DEFAULT_MAX - 1) {
            assert_eq!(send(&mut e, "agent1", "agent2", n, NOW + 3000), Verdict::Counted);
        }
        assert!(matches!(send(&mut e, "agent1", "agent2", 99, NOW + 4000), Verdict::Tripped { first: true, .. }), "told again after a reset");
    }
}

#[test]
fn a_person_speaking_in_either_agents_pane_is_a_reset_the_caller_passes() {
    let mut e = Exchanges::default();
    for n in 0..DEFAULT_MAX {
        send(&mut e, "agent1", "agent2", n, NOW + n as i64);
    }
    assert!(matches!(e.admit("agent1", "agent2", "x", NOW + 100, LIMITS, 0), Verdict::Tripped { .. }));
    assert_eq!(e.admit("agent1", "agent2", "y", NOW + 200, LIMITS, NOW + 150), Verdict::Counted, "the person spoke at +150");
}

#[test]
fn two_pairs_are_counted_apart_and_a_pair_has_one_count_in_either_direction() {
    let mut e = Exchanges::default();
    for n in 0..DEFAULT_MAX {
        let (from, to) = if n % 3 == 0 { ("agent2", "agent1") } else { ("agent1", "agent2") };
        send(&mut e, from, to, n, NOW + n as i64);
    }
    assert!(matches!(send(&mut e, "agent2", "agent1", 50, NOW + 100), Verdict::Tripped { .. }), "one count for agent1 and agent2");
    assert_eq!(send(&mut e, "agent1", "agent3", 51, NOW + 100), Verdict::Counted, "agent1 and agent3 are another pair");
    assert_eq!(send(&mut e, "agent2", "agent3", 52, NOW + 100), Verdict::Counted, "and so are agent2 and agent3");
}

#[test]
fn the_limits_follow_the_settings_and_zero_turns_it_off() {
    let mut extra = HashMap::new();
    assert_eq!(limits(&extra), LIMITS);
    extra.insert(SETTING_MAX.to_string(), serde_json::json!(3));
    extra.insert(SETTING_WINDOW_MINUTES.to_string(), serde_json::json!(5));
    let three = limits(&extra);
    assert_eq!((three.max, three.window_ms), (3, 300_000));
    extra.insert(SETTING_WINDOW_MINUTES.to_string(), serde_json::json!(-1));
    assert_eq!(limits(&extra).window_ms, LIMITS.window_ms, "a window that is not above zero is the default");
    let mut e = Exchanges::default();
    let off = Limits { max: 0, ..LIMITS };
    for n in 0..50 {
        assert_eq!(e.admit("agent1", "agent2", &format!("m{n}"), NOW, off, 0), Verdict::Counted);
    }
}

#[test]
fn an_agent_may_message_itself_and_a_blank_name_counts_nothing() {
    let mut e = Exchanges::default();
    for n in 0..30 {
        assert_eq!(e.admit("agent1", "agent1", &format!("m{n}"), NOW, LIMITS, 0), Verdict::Counted);
        assert_eq!(e.admit("", "agent1", &format!("b{n}"), NOW, LIMITS, 0), Verdict::Counted);
    }
}

#[test]
fn a_person_speaking_is_remembered_by_pane() {
    person_spoke("exl-pane-a");
    assert!(last_spoke_in(&["exl-pane-a".to_string(), "exl-pane-b".to_string()]) > 0);
    assert_eq!(last_spoke_in(&["exl-pane-never".to_string()]), 0);
    assert_eq!(last_spoke_in(&[]), 0);
}
