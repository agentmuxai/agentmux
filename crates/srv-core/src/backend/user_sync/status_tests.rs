// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const NOW: i64 = 1_000_000;

#[test]
fn a_round_that_had_something_refused_does_not_count_as_holding_the_same() {
    let c = "status-refused";
    note(c, "a", NOW, &Ended::Synced, 0);
    assert!(same_lately(c, "a", NOW + 1));
    refused(c, "a", &[]);
    assert!(same_lately(c, "a", NOW + 1), "nothing was refused");
    refused(c, "a", &["fork".to_string()]);
    assert!(!same_lately(c, "a", NOW + 1));
    forget(c);
}

#[test]
fn nothing_is_said_before_a_round_and_the_line_follows_what_the_machines_that_answered_left_behind() {
    let c = "status-1";
    assert_eq!(line(c, NOW), None, "no round yet");
    note(c, "a", NOW, &Ended::Synced, 0);
    assert_eq!(line(c, NOW + 1), Some(Line::InSync { at_ms: NOW }));
    note(c, "b", NOW + 5, &Ended::Synced, 12);
    assert_eq!(line(c, NOW + 6), Some(Line::Behind { by: 12, at_ms: NOW + 5 }), "the machine that holds the most decides");
    note(c, "b", NOW + 10, &Ended::Synced, 0);
    assert_eq!(line(c, NOW + 11), Some(Line::InSync { at_ms: NOW + 10 }));
    forget(c);
    assert_eq!(line(c, NOW + 12), None);
}

#[test]
fn a_machine_that_lacks_a_change_made_here_is_not_called_in_sync() {
    let c = "status-unsent";
    note(c, "a", NOW, &Ended::Synced, 0);
    unsent(c, "a", 2);
    note(c, "b", NOW + 1, &Ended::Synced, 0);
    assert_eq!(line(c, NOW + 2), Some(Line::Unsent { by: 2, at_ms: NOW + 1 }), "one machine that has it does not speak for the other");
    note(c, "a", NOW + 3, &Ended::Synced, 0);
    assert_eq!(line(c, NOW + 4), Some(Line::InSync { at_ms: NOW + 3 }));
    forget(c);
}

#[test]
fn a_restore_that_a_round_put_right_is_said_for_an_hour_and_not_when_nothing_was_taken_back() {
    let c = "status-restored";
    assert_eq!(restored(c, NOW), None, "none yet");
    note_restored(c, 0, "a", NOW);
    assert_eq!(restored(c, NOW), None, "nothing taken back is not a restore");
    note_restored(c, 3, "a", NOW);
    assert_eq!(restored(c, NOW + RESTORED_MS), Some(Restored { count: 3, by: "a".into(), at_ms: NOW }));
    assert_eq!(restored(c, NOW + RESTORED_MS + 1), None, "an hour later it is not said any more");
    note_restored(c, 3, "a", NOW);
    forget(c);
    assert_eq!(restored(c, NOW), None, "stopping the Vault here forgets it");
}

#[test]
fn a_machine_that_did_not_answer_is_only_noted_when_none_did() {
    let c = "status-2";
    note(c, "a", NOW, &Ended::Unreachable("no route".into()), 9);
    assert_eq!(line(c, NOW + 1), Some(Line::Unreachable { at_ms: NOW }));
    note(c, "b", NOW + 2, &Ended::Synced, 0);
    assert_eq!(line(c, NOW + 3), Some(Line::InSync { at_ms: NOW + 2 }), "one that answered is enough to say what it left");
    note(c, "b", NOW + 4, &Ended::PeerIdle, 0);
    assert_eq!(line(c, NOW + 5), Some(Line::Unreachable { at_ms: NOW + 4 }), "its next round did not reach it");
    forget(c);
}

#[test]
fn a_round_that_says_nothing_of_the_machines_is_not_noted_and_an_old_line_is_not_shown() {
    let c = "status-3";
    note(c, "a", NOW, &Ended::NotActive, 0);
    note(c, "a", NOW, &Ended::Failed("store".into()), 0);
    refused(c, "a", &["skew".to_string()]);
    assert_eq!(line(c, NOW + 1), None);
    note(c, "a", NOW, &Ended::Synced, 0);
    assert!(line(c, NOW + STALE_MS).is_some());
    assert_eq!(line(c, NOW + STALE_MS + 1), None, "it was too long ago to claim");
    forget(c);
}

#[test]
fn a_round_outcome_is_told_only_when_it_changes_and_a_missing_agent_comes_before_a_missing_key() {
    let c = "status-4";
    assert!(ended_changed(c, "a", "idle"), "the first word of a machine");
    assert!(!ended_changed(c, "a", "idle"), "the same again");
    assert!(ended_changed(c, "a", "synced"));
    assert!(ended_changed(c, "a", "idle"), "it stopped answering again");
    assert!(ended_changed(c, "b", "idle"), "another machine");
    forget(c);
    assert!(ended_changed(c, "a", "idle"), "forgotten with the collection");
    forget(c);
    assert_eq!(first_block(false, false), None);
    assert_eq!(first_block(false, true), Some(Block::NoKey));
    assert_eq!(first_block(true, true), Some(Block::NoAgent));
}

#[test]
fn a_round_with_a_refused_change_is_not_in_sync() {
    let c = "status-4";
    note(c, "a", NOW, &Ended::Synced, 0);
    refused(c, "a", &["skew".to_string()]);
    assert_eq!(line(c, NOW + 1), Some(Line::Refused { clock: true, at_ms: NOW }));
    note(c, "b", NOW + 2, &Ended::Synced, 3);
    assert_eq!(line(c, NOW + 3), Some(Line::Refused { clock: true, at_ms: NOW }), "another machine being behind does not hide it");
    note(c, "a", NOW + 4, &Ended::Synced, 0);
    refused(c, "a", &[]);
    assert_eq!(line(c, NOW + 5), Some(Line::Behind { by: 3, at_ms: NOW + 4 }), "its next round took everything");
    refused(c, "b", &["fork".to_string()]);
    assert_eq!(line(c, NOW + 6), Some(Line::Refused { clock: false, at_ms: NOW + 2 }));
    note(c, "b", NOW + 7, &Ended::Distrusted("an answer over the cap".into()), 0);
    assert_eq!(line(c, NOW + 8), Some(Line::Refused { clock: false, at_ms: NOW + 7 }), "an answer this machine will not take is not in sync either");
    forget(c);
}

#[test]
fn a_round_that_waited_for_a_person_reached_nobody() {
    let collection = "collection-paused-round";
    note(collection, "machine-b", 1_000, &Ended::Paused, 0);
    assert!(reached(collection, 1_000).is_empty());
}

#[test]
fn a_computer_that_no_longer_shares_is_said_so_until_a_later_round() {
    let c = "status-left-out";
    note(c, "a", NOW, &Ended::Synced, 0);
    note(c, "a", NOW + 1, &Ended::NotAMemberThere, 0);
    assert_eq!(line(c, NOW + 1), None, "not said after one such answer, and the line before it is taken down");
    note(c, "a", NOW + 1, &Ended::NotAMemberThere, 0);
    let said = Some(Line::NotListed { peer: "a".to_string(), at_ms: NOW + 1 });
    assert_eq!(line(c, NOW + 2), said);
    assert_eq!(line(c, NOW + STALE_MS + 60_000), said, "it may be asked again only that much later");
    assert!(reached(c, NOW + 2).is_empty(), "it is not one that was reached");
    note(c, "b", NOW + 3, &Ended::Synced, 0);
    assert!(matches!(line(c, NOW + 4), Some(Line::NotListed { .. })), "another in sync does not hide it");
    note(c, "a", NOW + 5, &Ended::Synced, 0);
    assert_eq!(line(c, NOW + 6), Some(Line::InSync { at_ms: NOW + 5 }));
    note(c, "a", NOW + 7, &Ended::NotAMemberThere, 0);
    assert!(!matches!(line(c, NOW + 8), Some(Line::NotListed { .. })), "the answers have to be in a row");
    forget(c);
}

#[test]
fn what_the_pane_is_told_changes_when_a_computer_stops_answering_and_not_with_the_time() {
    let c = "status-told";
    note(c, "a", NOW, &Ended::Synced, 0);
    let all = |_: &str| true;
    assert!(changed_since_told(c, NOW + 1, all), "the first word");
    note(c, "a", NOW + 10, &Ended::Synced, 0);
    assert!(!changed_since_told(c, NOW + 11, all), "only later");
    note(c, "a", NOW + 20, &Ended::Unreachable("no route".into()), 0);
    assert!(changed_since_told(c, NOW + 21, all));
    assert!(!changed_since_told(c, NOW + 22, all));
    note(c, "a", NOW + 30, &Ended::Synced, 0);
    assert!(changed_since_told(c, NOW + 31, all), "it answers again");
    assert!(changed_since_told(c, NOW + 31 + STALE_MS, all), "an old line is taken down");
    forget(c);
}

#[test]
fn the_pane_is_told_again_when_the_time_it_counts_from_is_minutes_old() {
    let c = "status-told-time";
    let all = |_: &str| true;
    note(c, "a", NOW, &Ended::Synced, 0);
    assert!(changed_since_told(c, NOW, all));
    note(c, "a", NOW + TELL_AGAIN_MS, &Ended::Synced, 0);
    assert!(!changed_since_told(c, NOW + TELL_AGAIN_MS, all));
    note(c, "a", NOW + TELL_AGAIN_MS + 1, &Ended::Synced, 0);
    assert!(changed_since_told(c, NOW + TELL_AGAIN_MS + 1, all), "counted from the time it was told, not from the last look");
    forget(c);
}

#[test]
fn a_computer_that_is_no_longer_listed_does_not_hide_a_later_change_from_the_pane() {
    let c = "status-told-removed";
    for _ in 0..2 {
        note(c, "gone", NOW, &Ended::NotAMemberThere, 0);
    }
    note(c, "a", NOW, &Ended::Synced, 0);
    let listed = |peer: &str| peer == "a";
    assert!(changed_since_told(c, NOW + 1, listed));
    note(c, "a", NOW + 2, &Ended::Synced, 0);
    unsent(c, "a", 1);
    assert!(changed_since_told(c, NOW + 3, listed), "a change made here is not on the other computer yet");
    forget(c);
}
