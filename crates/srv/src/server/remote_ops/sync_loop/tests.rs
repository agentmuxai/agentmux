// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The loop's decisions without a network: which members are on the LAN, when a round is due, what is remembered of
// one, and how a peer's answer is read.

use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

use super::*;

fn plan(collection: &str, members: &[&str], fingerprint: &str) -> Plan {
    Plan { collection: collection.into(), kind: "kanban".into(), members: members.iter().map(|m| m.to_string()).collect(), fingerprint: fingerprint.into() }
}

fn seen(install_id: &str, host: &str) -> Seen {
    Seen { install_id: install_id.into(), host: host.into() }
}

fn round(ended: Ended, pulled: usize) -> Round {
    Round { ended, entries_taken: 0, entries_given: 0, keys_taken: 0, reissued: 0, pulled, kept_local: 0, conflicts: 0, pushed: 0, refused: Vec::new(), skewed: Vec::new(), rewound: false, taken_back: 0, behind: 0, peer_asks: false, unsent: 0, set_aside: false }
}

#[test]
fn only_members_that_are_on_the_lan_are_asked() {
    let plans = [plan("kanban.main", &["m-a", "m-b"], "f1"), plan("kanban.other", &["m-c"], "f2")];
    let lan = [seen("m-a", "Area54"), seen("", "no-id"), seen("m-z", "stranger")];
    let t = targets(&plans, &lan);
    assert_eq!(t.len(), 1);
    assert_eq!((t[0].collection.as_str(), t[0].machine.as_str(), t[0].host.as_str()), ("kanban.main", "m-a", "Area54"));
}

#[test]
fn a_machine_that_does_not_say_which_install_it_is_matches_no_member() {
    let plans = [plan("kanban.main", &[""], "f1")];
    assert!(targets(&plans, &[seen("", "x")]).is_empty());
}

#[test]
fn a_round_is_due_when_never_run_changed_or_old_and_not_otherwise() {
    let now = Instant::now();
    assert!(due(None, "f", now));
    let l = remember(&round(Ended::Synced, 0), "f", now, 0);
    assert!(!due(Some(&l), "f", now + Duration::from_secs(30)), "nothing changed and it is recent");
    assert!(due(Some(&l), "g", now + Duration::from_secs(30)), "what this machine holds changed");
    assert!(due(Some(&l), "f", now + RESYNC), "after a while, to heal a lost push");
}

#[test]
fn a_round_that_took_something_is_looked_at_again_so_it_goes_on_to_the_others() {
    let now = Instant::now();
    let l = remember(&round(Ended::Synced, 3), "f", now, 0);
    assert!(due(Some(&l), "f", now + Duration::from_secs(15)));
}

#[test]
fn a_peer_that_did_not_finish_is_left_alone_until_its_retry_time() {
    let now = Instant::now();
    for ended in [Ended::Unreachable("no route".into()), Ended::NotAMemberThere, Ended::Distrusted("x".into()), Ended::Failed("x".into())] {
        let l = remember(&round(ended, 0), "f", now, 0);
        assert!(!due(Some(&l), "g", now + RETRY_FIRST - Duration::from_secs(1)), "even if this machine changed");
        assert!(due(Some(&l), "g", now + RETRY_FIRST), "the first failure is asked again within the minute");
    }
}

#[test]
fn a_peer_that_keeps_failing_is_asked_less_often_up_to_five_minutes_and_a_finished_round_starts_again() {
    let now = Instant::now();
    let waits: Vec<u64> = (1..=8).map(|n| retry_after(n).as_secs()).collect();
    assert_eq!(waits, vec![30, 60, 120, 240, 300, 300, 300, 300]);
    let mut l = remember(&round(Ended::PeerIdle, 0), "f", now, 0);
    for expected in [1, 2, 3] {
        assert_eq!(l.failures, expected);
        l = remember(&round(Ended::Unreachable("no route".into()), 0), "f", now, l.failures);
    }
    assert!(due(Some(&l), "g", now + retry_after(4)));
    assert!(!due(Some(&l), "g", now + retry_after(4) - Duration::from_secs(1)));
    let l = remember(&round(Ended::Synced, 0), "f", now, l.failures);
    assert_eq!(l.failures, 0, "a round that finished ends the run of failures");
}

#[test]
fn a_machine_that_is_in_no_such_vault_is_told_less_and_less_often_up_to_hours() {
    let waits = |stopped: bool| [1, 2, 6, 40].map(|n| tell_again_after(n, stopped).as_secs());
    assert_eq!(waits(false), [30, 60, 300, 300]);
    assert_eq!(waits(true), [30, 60, 960, 6 * 60 * 60]);
}

#[test]
fn a_member_that_says_it_shares_nothing_is_asked_again_within_a_quarter_of_an_hour() {
    let waits = |left_out: bool| [1, 2, 6, 40].map(|n| member_again_after(n, left_out).as_secs());
    assert_eq!(waits(false), [30, 60, 300, 300]);
    assert_eq!(waits(true), [30, 60, 900, 900]);
}

#[test]
fn a_peer_answer_is_read_as_what_it_says_a_refusal_with_its_code_or_a_machine_that_did_not_answer() {
    let ok: Result<Vec<u32>, CallError> = answer_of(RemoteOpResult::done(json!([1, 2])));
    assert_eq!(ok, Ok(vec![1, 2]));
    let no: Result<Vec<u32>, CallError> = answer_of(RemoteOpResult::refused("not_active"));
    assert_eq!(no, Err(CallError::Refused("not_active".into())));
    let down: Result<Vec<u32>, CallError> = answer_of(RemoteOpResult::failed("couldn't reach that machine: timed out"));
    assert_eq!(down, Err(CallError::Unreachable("couldn't reach that machine: timed out".into())));
    let odd: Result<Vec<u32>, CallError> = answer_of(RemoteOpResult::done(json!({"nope": 1})));
    assert!(matches!(odd, Err(CallError::Refused(code)) if code.starts_with("bad_answer")));
}

#[test]
fn a_machine_that_knocked_is_asked_once_and_a_machine_that_did_not_is_not() {
    knock("m-knocked-test");
    assert!(knocked("m-knocked-test"));
    assert!(!knocked("m-knocked-test"), "the knock is taken when it is read");
    assert!(!knocked("m-never-knocked-test"));
}

#[test]
fn a_restore_is_noted_when_the_round_took_records_back_and_the_hold_is_gone_whatever_the_rounds_ending() {
    let restored = |ended: Ended, taken_back: u64| Round { taken_back, ..round(ended, 0) };
    // A later step (reissue, push, sweep) can fail after the take-back: the restore still happened and is noted.
    assert!(restore_worthy(&restored(Ended::Synced, 3), false));
    assert!(restore_worthy(&restored(Ended::Failed("a push was refused".into()), 3), false));
    assert!(restore_worthy(&restored(Ended::Unreachable("the peer went away".into()), 3), false));
    // Nothing taken back, or the hold still stands: the held notice speaks instead.
    assert!(!restore_worthy(&restored(Ended::Synced, 0), false));
    assert!(!restore_worthy(&restored(Ended::Failed("x".into()), 0), false));
    assert!(!restore_worthy(&restored(Ended::Failed("x".into()), 3), true));
}

#[test]
fn a_computer_that_says_it_shares_nothing_is_left_alone_until_it_calls_or_a_quarter_of_an_hour_passes() {
    let now = Instant::now();
    let mut l = remember(&round(Ended::NotAMemberThere, 0), "f", now, 0);
    for _ in 0..20 {
        l = remember(&round(Ended::NotAMemberThere, 0), "f", now, l.failures);
    }
    assert!(!due(Some(&l), "g", now + RETRY_LEFT_OUT - Duration::from_secs(1)), "not every five minutes");
    assert!(due(Some(&l), "g", now + RETRY_LEFT_OUT), "and not hours later: it may not be able to call");
    let key = ("vsync-1".to_string(), "m-a".to_string());
    let mut last = HashMap::from([(key.clone(), l)]);

    call_back(&mut last, &[("m-z".into(), None), ("m-a".into(), Some("vsync-2".into()))]);
    assert!(!due(last.get(&key), "g", now + CALL_BACK_AFTER), "another computer, or another Vault");

    call_back(&mut last, &[("m-a".into(), Some("vsync-1".into()))]);
    assert!(!due(last.get(&key), "g", now + CALL_BACK_AFTER - Duration::from_secs(1)), "not at once after a try, or two would go round");
    assert!(due(last.get(&key), "g", now + CALL_BACK_AFTER));
    assert_eq!(last[&key].failures, 0, "its waits start afresh");
}

#[test]
fn a_knock_brings_forward_every_vault_of_that_computer_and_a_call_leaves_other_failures_alone() {
    let now = Instant::now();
    let slow = |n| remember(&round(Ended::NotAMemberThere, 0), "f", now, n);
    let other = remember(&round(Ended::Unreachable("no route".into()), 0), "f", now, 6);
    let key = |c: &str| (c.to_string(), "m-a".to_string());
    let mut last = HashMap::from([(key("one"), slow(20)), (key("two"), slow(20)), (key("away"), other)]);
    call_back(&mut last, &[("m-a".into(), None)]);
    assert!(due(last.get(&key("one")), "g", now + CALL_BACK_AFTER) && due(last.get(&key("two")), "g", now + CALL_BACK_AFTER));
    assert!(!due(last.get(&key("away")), "g", now + CALL_BACK_AFTER), "it did not say it shares nothing");
}

#[test]
fn a_failed_ask_for_offered_vaults_is_made_again_soon_and_less_often_until_a_new_knock() {
    let now = Instant::now();
    let secs = Duration::from_secs;
    assert!(offers_due(None, false, now), "a machine just seen");
    let answered = Asked { at: now, failures: 0 };
    assert!(offers_due(Some(&answered), true, now), "one that knocked is asked at once");
    assert!(!offers_due(Some(&answered), false, now + OFFER_EVERY - secs(1)));
    let failed = Asked { at: now, failures: 1 };
    assert!(!offers_due(Some(&failed), false, now + RETRY_FIRST - secs(1)));
    assert!(offers_due(Some(&failed), false, now + RETRY_FIRST), "not five minutes later");
    let often = Asked { at: now, failures: 9 };
    assert!(!offers_due(Some(&often), false, now + RETRY - secs(1)));
    assert!(offers_due(Some(&often), true, now + RETRY_FIRST), "a knock shortens the wait");
    assert!(!offers_due(Some(&often), true, now + secs(1)));

    let mut failing = failed_ask(Some(&answered), true, now);
    assert_eq!(failing.failures, 1);
    for _ in 0..8 {
        failing = failed_ask(Some(&failing), false, now);
    }
    assert!(!offers_due(Some(&failing), false, now + RETRY - secs(1)), "the knock that started it does not keep it at 30 s");
    assert!(offers_due(Some(&failing), false, now + RETRY));
    assert_eq!(failed_ask(Some(&failing), true, now).failures, 1, "a new knock starts the waits again");
}

/// Red until the gate changes: a computer that has just joined has finished a round with one member, another is listed
/// and never answers, and what arrived should still reach the Vault.
#[test]
fn a_listed_member_that_never_answers_does_not_hold_back_what_another_member_sent() {
    let planned = [plan("vsync-a", &["first", "gone"], "f")];
    let listed = targets(&planned, &[seen("first", "h1"), seen("gone", "h2")]);
    let contacted = BTreeSet::from([("vsync-a".to_string(), "first".to_string())]);
    let mut verified = BTreeSet::new();
    settle_verified(&planned, &listed, &contacted, &mut verified);
    assert!(verified.contains("vsync-a"), "the collection is held back by a member that never answers");
}
