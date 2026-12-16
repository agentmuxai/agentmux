// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const NOW: i64 = 1_000_000;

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
    note(c, "a", NOW, &Ended::NotAMemberThere, 0);
    note(c, "a", NOW, &Ended::Failed("store".into()), 0);
    assert_eq!(line(c, NOW + 1), None);
    note(c, "a", NOW, &Ended::Synced, 0);
    assert!(line(c, NOW + STALE_MS).is_some());
    assert_eq!(line(c, NOW + STALE_MS + 1), None, "it was too long ago to claim");
    forget(c);
}
