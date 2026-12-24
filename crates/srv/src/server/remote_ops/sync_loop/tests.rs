// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The loop's decisions without a network: which members are on the LAN, when a round is due, what is remembered of
// one, and how a peer's answer is read.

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
