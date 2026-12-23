// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The rows of the hand-in table (SPEC_KANBAN_DONE_MEANS_2026_12_22.md §5).

use serde_json::json;

use super::*;

fn point(id: i64, kind: PointKind, text: &str) -> Point {
    Point { id, kind, text: text.to_string() }
}

fn mark(point: i64, state: &str) -> GateMark {
    GateMark {
        board: "b".into(),
        gate: gate_id(point),
        work_id: "w".into(),
        state: state.into(),
        by: "sable".into(),
        at: 1,
        note: String::new(),
        evidence: "the test".into(),
        head_key: String::new(),
        quote_person: String::new(),
        quote_text: String::new(),
        quote_at: None,
    }
}

fn pr(state: &str, checks: &str) -> WorkCardPr {
    WorkCardPr { repo: "o/r".into(), number: 1, state: state.into(), checks: checks.into(), source: "holder".into(), ..Default::default() }
}

fn refused(out: HandIn) -> String {
    match out {
        HandIn::Refuse(why) => why,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn a_card_without_points_hands_in_as_before() {
    assert_eq!(hand_in(&[], &[], &[]), HandIn::Proceed);
}

#[test]
fn every_point_met_proceeds() {
    let points = [point(1, PointKind::Evidence, "a"), point(2, PointKind::Merged, "")];
    assert_eq!(hand_in(&points, &[mark(1, mark_state::PASSED)], &[pr("merged", "none")]), HandIn::Proceed);
}

#[test]
fn an_evidence_point_without_evidence_or_marked_failed_is_refused_by_number() {
    let points = [point(7, PointKind::Evidence, "an empty run files no card"), point(8, PointKind::Evidence, "tried")];
    let why = refused(hand_in(&points, &[mark(8, mark_state::FAILED)], &[]));
    assert!(why.contains("point 1 has no evidence (an empty run files no card)"), "{why}");
    assert!(why.contains("point 2 is not met (tried)"), "{why}");
}

#[test]
fn a_checked_point_with_no_pull_request_is_refused_rather_than_waited_on_forever() {
    let points = [point(1, PointKind::Merged, "")];
    assert!(refused(hand_in(&points, &[], &[])).contains("point 1 needs a linked pull request (Pull request merged)"));
    // A link too weak to close a task is no link here.
    let weak = WorkCardPr { source: "read".into(), ..pr("merged", "passing") };
    assert!(refused(hand_in(&points, &[], &[weak])).contains("needs a linked pull request"));
}

#[test]
fn a_checked_point_not_yet_true_waits() {
    assert_eq!(hand_in(&[point(1, PointKind::Merged, "")], &[], &[pr("open", "passing")]), HandIn::Wait);
    for waiting in ["none", "pending", "cancelled"] {
        assert_eq!(hand_in(&[point(1, PointKind::Checks, "")], &[], &[pr("open", waiting)]), HandIn::Wait, "{waiting}");
    }
}

#[test]
fn failing_checks_are_refused() {
    assert!(refused(hand_in(&[point(1, PointKind::Checks, "")], &[], &[pr("open", "failing")])).contains("point 1 is not met (Checks pass)"));
}

#[test]
fn a_closed_pull_request_keeps_waiting_and_another_one_can_carry_the_work() {
    let points = [point(1, PointKind::Merged, ""), point(2, PointKind::Checks, "")];
    assert_eq!(hand_in(&points, &[], &[pr("closed", "failing")]), HandIn::Wait);
    assert_eq!(hand_in(&points, &[], &[pr("closed", "failing"), pr("merged", "none")]), HandIn::Proceed);
}

#[test]
fn a_reviewer_can_fail_a_checked_point() {
    let points = [point(1, PointKind::Merged, "")];
    assert!(refused(hand_in(&points, &[mark(1, mark_state::FAILED)], &[pr("merged", "passing")])).contains("is not met"));
}

#[test]
fn done_when_reads_sentences_and_checks() {
    let given = [json!("  A run that matches nothing\nfiles no card "), json!({ "check": "merged" }), json!({ "check": "checks" })];
    assert_eq!(
        parse_points(&given).unwrap(),
        vec![
            (PointKind::Evidence, "A run that matches nothing files no card".to_string()),
            (PointKind::Merged, String::new()),
            (PointKind::Checks, String::new()),
        ]
    );
    for bad in [json!(""), json!({ "check": "evidence" }), json!({ "check": "shipped" }), json!(3), json!("x".repeat(MAX_POINT_CHARS + 1))] {
        assert!(parse_points(std::slice::from_ref(&bad)).is_err(), "{bad}");
    }
    assert!(parse_points(&vec![json!("a"); MAX_POINTS + 1]).is_err());
}

#[test]
fn a_reason_names_points_by_number() {
    assert_eq!(points_named("Point 3: a card is still filed"), vec![3]);
    assert_eq!(points_named("points 2 and 1 are not met"), vec![1, 2]);
    assert_eq!(points_named("points 1, 2, 4"), vec![1, 2, 4]);
    assert_eq!(points_named("there are 3 failures at this point"), Vec::<usize>::new());
    assert_eq!(points_named("point 9"), Vec::<usize>::new());
}
