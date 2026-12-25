// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The store side of "done means" (SPEC_KANBAN_DONE_MEANS_2026_12_22.md §3, §5, §6, §9).

use super::*;
use crate::backend::storage::work_card_prs::{CardPrState, PrReport, PrSource};
use crate::backend::storage::work_queue::{ClaimFilter, WorkItem};

fn store() -> (Store, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    (s, dir)
}

/// A task filed and claimed by `a`.
fn claimed(s: &Store, id: &str) {
    s.work_queue_enqueue(&WorkItem {
        id: id.into(),
        title: format!("task {id}"),
        payload: "do it".into(),
        kind: "build".into(),
        target_agent: String::new(),
        target_group: String::new(),
        priority: 0,
        state: String::new(),
        claimed_by: String::new(),
        target_agent_uid: String::new(),
        claimed_by_uid: String::new(),
        claim_expires: None,
        attempts: 0,
        max_attempts: 3,
        created_by: "filer".into(),
        created_by_uid: String::new(),
        created_at: 1,
        updated_at: 1,
        not_before: None,
        result: String::new(),
    })
    .unwrap();
    s.work_card_ensure(id, 1).unwrap();
    let filter = ClaimFilter { kind: None, agent_id: "a".into(), agent_uid: String::new(), groups: vec![] };
    s.work_queue_claim(&filter, 5000, 60_000).unwrap().unwrap();
}

fn evidence(text: &str) -> (PointKind, String) {
    (PointKind::Evidence, text.to_string())
}

fn merged_point() -> (PointKind, String) {
    (PointKind::Merged, String::new())
}

fn said(point: usize, evidence: &str) -> Answer {
    Answer { point, evidence: evidence.to_string() }
}

fn pr(s: &Store, id: &str, state: CardPrState) {
    let merged_at = (state == CardPrState::Merged).then_some(7000);
    // A report no newer than the one the card holds is ignored.
    let updated_at = merged_at.map_or(7000, |at| at + 100);
    let report = PrReport { repo: "o/r".into(), number: 41, state, head: Some("h".into()), opened_at: Some(6000), merged_at, updated_at };
    s.work_card_pr_link(id, "o/r", 41, PrSource::Holder, 6000).unwrap();
    s.work_card_pr_apply(id, &report, PrSource::Read, 7000).unwrap();
}

fn hand_in_and_review(s: &Store, id: &str, answers: &[Answer]) -> Judged {
    let judged = s.work_done_judge(id, Some(answers)).unwrap();
    s.work_submit(id, "a", "", 1, "r", 8000).unwrap().unwrap();
    s.work_done_record(id, "b1", &judged, "a", 8000).unwrap();
    judged
}

fn card_done(s: &Store, id: &str) -> Option<CardDone> {
    s.work_board_get(id).unwrap().unwrap().card.done
}

#[test]
fn a_card_without_points_is_untouched() {
    let (s, _d) = store();
    claimed(&s, "t1");
    assert_eq!(s.work_done_judge("t1", None).unwrap(), Judged::NoPoints);
    assert_eq!(s.work_done_judge("t1", Some(&[])).unwrap(), Judged::NoPoints);
    assert!(card_done(&s, "t1").is_none());
    assert!(s.work_done_merge_closes("t1", true).unwrap());
}

#[test]
fn a_point_keeps_its_id_while_its_words_stay_and_an_id_is_never_used_twice() {
    let (s, _d) = store();
    claimed(&s, "t1");
    let first = s.work_done_set("t1", &[evidence("a"), evidence("b")], false).unwrap();
    assert_eq!(first.iter().map(|p| p.id).collect::<Vec<_>>(), vec![1, 2]);
    let reordered = s.work_done_set("t1", &[evidence("b"), evidence("a")], false).unwrap();
    assert_eq!(reordered.iter().map(|p| p.id).collect::<Vec<_>>(), vec![2, 1]);
    s.work_done_set("t1", &[evidence("a")], false).unwrap();
    let again = s.work_done_set("t1", &[evidence("a"), evidence("b")], false).unwrap();
    assert_eq!(again.iter().map(|p| p.id).collect::<Vec<_>>(), vec![1, 3]);
    assert_eq!(s.work_done_lines("t1").unwrap(), vec!["1. a", "2. b"]);
}

#[test]
fn a_reworded_point_loses_its_mark() {
    let (s, _d) = store();
    claimed(&s, "t1");
    s.work_done_set("t1", &[evidence("a")], false).unwrap();
    hand_in_and_review(&s, "t1", &[said(1, "the test")]);
    assert_eq!(card_done(&s, "t1").unwrap().met, 1);
    s.work_done_set("t1", &[evidence("a, on Linux too")], true).unwrap();
    let done = card_done(&s, "t1").unwrap();
    assert_eq!(done.met, 0);
    assert!(done.holder_changed, "the card says the holder changed them");
}

#[test]
fn a_hand_in_with_a_point_unanswered_is_refused_and_writes_nothing() {
    let (s, _d) = store();
    claimed(&s, "t1");
    s.work_done_set("t1", &[evidence("a"), evidence("b")], false).unwrap();
    let Judged::Refused(why) = s.work_done_judge("t1", Some(&[said(1, "x")])).unwrap() else { panic!("expected a refusal") };
    assert!(why.contains("point 2 has no evidence (b)"), "{why}");
    assert_eq!(card_done(&s, "t1").unwrap().met, 0);
}

#[test]
fn a_bad_answer_is_refused() {
    let (s, _d) = store();
    claimed(&s, "t1");
    s.work_done_set("t1", &[evidence("a")], false).unwrap();
    for bad in [said(2, "x"), said(0, "x"), said(1, "  ")] {
        assert!(matches!(s.work_done_judge("t1", Some(&[bad])).unwrap(), Judged::Refused(_)));
    }
}

#[test]
fn every_point_answered_goes_through_and_the_card_shows_who_said_what() {
    let (s, _d) = store();
    claimed(&s, "t1");
    s.work_done_set("t1", &[evidence("a")], false).unwrap();
    let judged = hand_in_and_review(&s, "t1", &[said(1, "the empty-run test")]);
    assert_eq!(judged, Judged::Accept { wait: false, claims: vec![(1, "the empty-run test".to_string())] });
    let done = card_done(&s, "t1").unwrap();
    assert_eq!((done.met, done.waiting, done.unanswered), (1, false, false));
    assert_eq!((done.points[0].evidence.as_str(), done.points[0].by.as_str()), ("the empty-run test", "a"));
    assert!(s.work_done_unmet("t1").unwrap().is_empty());
}

#[test]
fn a_caller_that_sends_no_done_is_marked_unanswered() {
    let (s, _d) = store();
    claimed(&s, "t1");
    s.work_done_set("t1", &[evidence("a")], false).unwrap();
    assert_eq!(s.work_done_judge("t1", None).unwrap(), Judged::Unanswered);
    s.work_submit("t1", "a", "", 1, "r", 8000).unwrap().unwrap();
    s.work_done_record("t1", "b1", &Judged::Unanswered, "a", 8000).unwrap();
    assert!(card_done(&s, "t1").unwrap().unanswered);
}

#[test]
fn a_merged_point_waits_in_review_until_the_pull_request_merges() {
    let (s, _d) = store();
    claimed(&s, "t1");
    s.work_done_set("t1", &[evidence("a"), merged_point()], false).unwrap();
    pr(&s, "t1", CardPrState::Open);
    let judged = hand_in_and_review(&s, "t1", &[said(1, "x")]);
    assert!(matches!(judged, Judged::Accept { wait: true, .. }));
    assert!(card_done(&s, "t1").unwrap().waiting);
    assert_eq!(s.work_done_waiting().unwrap(), vec!["t1".to_string()]);
    assert!(!s.work_done_merge_closes("t1", false).unwrap(), "not merged yet");
    pr(&s, "t1", CardPrState::Merged);
    assert!(s.work_done_merge_closes("t1", false).unwrap());
    assert!(!s.work_done_merge_closes("t1", true).unwrap(), "it asked for a review: it stays for the person");
    assert!(s.work_done_end_wait("t1").unwrap());
    assert!(!s.work_done_end_wait("t1").unwrap(), "once");
    assert!(s.work_done_waiting().unwrap().is_empty());
}

#[test]
fn a_merge_does_not_close_a_task_whose_evidence_is_missing() {
    let (s, _d) = store();
    claimed(&s, "t1");
    s.work_done_set("t1", &[evidence("a")], false).unwrap();
    pr(&s, "t1", CardPrState::Merged);
    assert!(!s.work_done_merge_closes("t1", true).unwrap());
    assert!(!s.work_done_merge_closes("t1", false).unwrap());
}

#[test]
fn the_third_round_on_one_point_holds_the_task_and_attempts_stay() {
    let (s, _d) = store();
    claimed(&s, "t1");
    s.work_done_set("t1", &[evidence("a"), evidence("b")], false).unwrap();
    let ids: Vec<i64> = s.work_done_points("t1").unwrap().iter().map(|p| p.id).collect();
    for n in 1..=3 {
        hand_in_and_review(&s, "t1", &[said(1, "x"), said(2, "y")]);
        let round = s.work_done_round("t1", &ids[1..], "still not").unwrap().unwrap();
        assert_eq!((round.n, round.hold), (n, n == 3));
        s.work_send_back("t1", 9000, 60_000).unwrap().unwrap();
        let t = s.work_board_get("t1").unwrap().unwrap();
        assert_eq!((t.item.attempts, t.item.max_attempts), (1, 3), "a round is not an attempt");
        let done = t.card.done.unwrap();
        assert_eq!((done.met, done.rounds), (0, n), "a send-back clears the marks");
        assert_eq!(done.sent_back, "point 2: still not");
    }
    s.work_done_hold("t1", 9100).unwrap().unwrap();
    let t = s.work_board_get("t1").unwrap().unwrap();
    assert_eq!((t.item.state.as_str(), t.item.claimed_by.as_str(), t.item.target_agent.as_str()), ("held", "", "a"));
}

#[test]
fn a_point_on_its_way_back_counts_no_second_round_and_is_named_once() {
    let (s, _d) = store();
    claimed(&s, "t1");
    s.work_done_set("t1", &[evidence("a")], false).unwrap();
    let ids: Vec<i64> = s.work_done_points("t1").unwrap().iter().map(|p| p.id).collect();
    hand_in_and_review(&s, "t1", &[said(1, "x")]);
    let why = "point 1 (a) is not met. Not yet";
    assert_eq!(s.work_done_round("t1", &ids, why).unwrap().map(|r| r.n), Some(1));
    assert_eq!(s.work_done_round("t1", &ids, why).unwrap(), None);
    let done = card_done(&s, "t1").unwrap();
    assert_eq!((done.rounds, done.sent_back.as_str()), (1, why));
}

#[test]
fn a_send_back_that_names_no_point_is_an_ordinary_one() {
    let (s, _d) = store();
    claimed(&s, "t1");
    s.work_done_set("t1", &[evidence("a")], false).unwrap();
    assert_eq!(s.work_done_round("t1", &[], "rename it").unwrap(), None);
    assert_eq!(card_done(&s, "t1").unwrap().rounds, 0);
}

#[test]
fn a_reviewers_failed_mark_is_a_failed_point() {
    let (s, _d) = store();
    claimed(&s, "t1");
    s.work_done_set("t1", &[evidence("a")], false).unwrap();
    hand_in_and_review(&s, "t1", &[said(1, "x")]);
    let mark = NewMark { board: "b1".into(), gate: "done-1".into(), work_id: "t1".into(), state: "failed".into(), by: "reviewer".into(), ..Default::default() };
    s.factory_gate_mark(&mark, 9000).unwrap();
    assert_eq!(s.work_done_failed("t1").unwrap(), vec![1]);
    assert_eq!(s.work_done_unmet("t1").unwrap(), vec!["point 1 (a)".to_string()]);
}

#[test]
fn the_holder_hears_once_that_the_pull_request_closed() {
    let (s, _d) = store();
    claimed(&s, "t1");
    s.work_done_set("t1", &[merged_point()], false).unwrap();
    assert!(s.work_done_tell_closed("t1", "o/r#41").unwrap());
    assert!(!s.work_done_tell_closed("t1", "o/r#41").unwrap());
    assert!(s.work_done_tell_closed("t1", "o/r#42").unwrap());
}

#[test]
fn points_of_a_task_that_is_gone_are_pruned() {
    let (s, _d) = store();
    claimed(&s, "t1");
    s.work_done_set("t1", &[evidence("a")], false).unwrap();
    s.work_done_set("gone", &[evidence("a")], false).unwrap();
    assert_eq!(s.work_done_prune().unwrap(), 1);
    assert_eq!(s.work_done_points("t1").unwrap().len(), 1);
}

#[test]
fn accepting_and_reopening_each_end_the_wait() {
    let (s, _d) = store();
    claimed(&s, "t1");
    s.work_done_set("t1", &[merged_point()], false).unwrap();
    pr(&s, "t1", CardPrState::Open);
    let wait_again = |state: &str| {
        let conn = s.conn().lock().unwrap();
        conn.execute("UPDATE db_work_done_cards SET waiting = 1 WHERE work_id = 't1'", []).unwrap();
        conn.execute("UPDATE db_work_queue SET state = ?1 WHERE id = 't1'", [state]).unwrap();
    };
    hand_in_and_review(&s, "t1", &[]);
    s.work_accept("t1", 9000).unwrap().unwrap();
    wait_again("review");
    assert_eq!(s.work_done_waiting().unwrap(), vec!["t1".to_string()]);
    s.work_accept("t1", 9100).unwrap().unwrap();
    assert!(!s.work_done_end_wait("t1").unwrap(), "accept ended it");
    wait_again("done");
    s.work_reopen("t1", 9200).unwrap().unwrap();
    assert!(s.work_done_waiting().unwrap().is_empty(), "reopen ended it");
}

#[test]
fn a_task_moved_to_another_board_keeps_its_points_and_their_rounds() {
    let (s, _d) = store();
    let edit = crate::backend::storage::work_boards::BoardEdit { name: Some("Work".into()), ..Default::default() };
    s.work_board_create(&edit, "t", 1).unwrap();
    claimed(&s, "t1");
    s.work_done_set("t1", &[evidence("a"), evidence("b")], false).unwrap();
    let ids: Vec<i64> = s.work_done_points("t1").unwrap().iter().map(|p| p.id).collect();
    s.work_done_round("t1", &ids[1..], "not yet").unwrap();
    s.work_done_hold("t1", 9000).unwrap().unwrap();

    let moved = s.work_task_move("t1", "work", "x", false, 9100).unwrap();
    assert_eq!(s.work_done_lines(&moved.id).unwrap(), vec!["1. a".to_string(), "2. b".to_string()]);
    let done = card_done(&s, &moved.id).unwrap();
    assert_eq!((done.rounds, done.sent_back.as_str()), (1, "point 2: not yet"));
    // A new point takes a number no earlier point on this task has had.
    let points = s.work_done_set(&moved.id, &[evidence("c")], false).unwrap();
    assert!(!ids.contains(&points[0].id), "{points:?}");
}
