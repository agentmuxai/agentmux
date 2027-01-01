// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use serde_json::{json, Value};

use super::*;
use crate::backend::storage::work_board::BoardTask;
use crate::backend::storage::work_boards::BoardEdit;
use crate::backend::storage::work_card_prs::WorkCardPr;
use crate::backend::storage::work_factory::FactoryRecord;
use crate::backend::storage::work_factory_gates::{mark_state, NewMark};
use crate::backend::storage::work_queue::{ClaimFilter, WorkItem};

const NOW: i64 = 1_800_000_000_000;

fn store() -> (Store, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    (s, dir)
}

fn me() -> (&'static str, &'static str) {
    ("uid-a", "agent-a")
}

fn filter() -> ClaimFilter {
    ClaimFilter { agent_id: "agent-a".into(), agent_uid: "uid-a".into(), ..ClaimFilter::default() }
}

fn add(s: &Store, id: &str, kind: &str) {
    add_to(s, id, kind, "", "", "");
}

fn add_to(s: &Store, id: &str, kind: &str, agent: &str, uid: &str, group: &str) {
    s.work_queue_enqueue(&WorkItem {
        id: id.into(),
        title: format!("task {id}"),
        payload: "do it".into(),
        kind: kind.into(),
        target_agent: agent.into(),
        target_group: group.into(),
        priority: 0,
        state: String::new(),
        claimed_by: String::new(),
        target_agent_uid: uid.into(),
        claimed_by_uid: String::new(),
        claim_expires: None,
        attempts: 0,
        max_attempts: 3,
        created_by: "tester".into(),
        created_by_uid: String::new(),
        created_at: 1,
        updated_at: 1,
        not_before: None,
        result: String::new(),
    })
    .unwrap();
    s.work_card_ensure(id, 1).unwrap();
}

fn board(s: &Store) -> Board {
    s.work_board_resolve(None, NOW).unwrap()
}

fn finish(s: &Store, id: &str) {
    let (item, _) = s.work_claim_one(id, &filter(), NOW, LEASE_MS).unwrap().unwrap();
    s.work_submit(&item.id, "agent-a", "uid-a", item.attempts, "done", NOW).unwrap().unwrap();
    s.work_accept(&item.id, NOW).unwrap().unwrap();
}

fn advance(s: &Store, task: &str) -> Result<Value, String> {
    advance_in(s, task, &[])
}

fn advance_in(s: &Store, task: &str, groups: &[&str]) -> Result<Value, String> {
    let groups: Vec<String> = groups.iter().map(|g| (*g).to_string()).collect();
    super::advance(s, &|b| super::super::kanban_counts::graph_for_board(b), me(), &json!({ "task": task }), &groups, &[], NOW).map(|s| s.answer)
}

fn mark(s: &Store, id: &str, gate: &str, state: &str, quote: bool) {
    let b = board(s);
    s.factory_gate_mark(
        &NewMark {
            board: b.id,
            gate: gate.into(),
            work_id: id.into(),
            state: state.into(),
            by: "agent-a".into(),
            quote_person: if quote { "person".into() } else { String::new() },
            quote_text: if quote { "ship it".into() } else { String::new() },
            quote_at: if quote { Some(NOW / 1000) } else { None },
            ..NewMark::default()
        },
        NOW,
    )
    .unwrap();
}

fn cand(id: &str, qualifier: &str, area: &str, state: &str, held: i64) -> SeatCandidate {
    SeatCandidate { id: id.into(), uid: format!("uid-{id}"), qualifier: qualifier.into(), area: area.into(), held, state: state.into(), groups: Vec::new() }
}

#[test]
fn pick_free_names_why_no_agent_of_the_seat_is_idle() {
    let idle = cand("a", "builder", "", "idle", 0);
    assert_eq!(pick_free("builder", &[idle]).unwrap().id, "a");
    assert_eq!(pick_free("builder", &[cand("a", "", "builder", "idle", 0)]).unwrap().id, "a");
    assert_eq!(pick_free("", &[cand("a", "builder", "", "idle", 0)]).unwrap_err(), "none seated");
    assert_eq!(pick_free("builder", &[cand("a", "reviewer", "", "idle", 0)]).unwrap_err(), "none seated");
    assert_eq!(pick_free("builder", &[cand("a", "builder", "", "limited", 0)]).unwrap_err(), "all limited");
    assert_eq!(pick_free("builder", &[cand("a", "builder", "", "signed_out", 0)]).unwrap_err(), "all limited");
    assert_eq!(pick_free("builder", &[cand("a", "builder", "", "working", 0)]).unwrap_err(), "all busy");
    assert_eq!(pick_free("builder", &[cand("a", "builder", "", "idle", 2)]).unwrap_err(), "all busy");
}

#[test]
fn a_computed_gate_blocks_when_the_task_is_one_the_counts_would_count() {
    let rules = super::super::factory_gates::rules_of(&super::super::kanban_counts::graph_for_board(&Board::default()));
    let task = BoardTask {
        item: WorkItem {
            id: "t".into(),
            title: "t".into(),
            payload: String::new(),
            kind: "build".into(),
            target_agent: String::new(),
            target_group: String::new(),
            priority: 0,
            state: work_state::REVIEW.into(),
            claimed_by: String::new(),
            target_agent_uid: String::new(),
            claimed_by_uid: String::new(),
            claim_expires: None,
            attempts: 1,
            max_attempts: 3,
            created_by: "tester".into(),
            created_by_uid: String::new(),
            created_at: 1,
            updated_at: 1,
            not_before: None,
            result: String::new(),
        },
        card: crate::backend::storage::work_board::WorkCard {
            prs: vec![WorkCardPr { state: "open".into(), waits_on: "queue".into(), ..WorkCardPr::default() }],
            ..crate::backend::storage::work_board::WorkCard::default()
        },
    };
    let block = blocking(&task, &rules, &[]).unwrap();
    assert_eq!((block.id.as_str(), block.how, block.who), ("merge-queue", "waiting", "the app computes it"));
}

#[test]
fn advance_names_a_failing_gate_and_a_waiting_one_and_does_not_release() {
    let (s, _d) = store();
    add(&s, "failed", "build");
    finish(&s, "failed");
    mark(&s, "failed", "look-check", mark_state::FAILED, false);
    let err = advance(&s, "failed").unwrap_err();
    assert!(err.contains("look-check") && err.contains("failing") && err.contains("an agent that can see the board"), "{err}");
    assert_eq!(s.work_queue_get("failed").unwrap().unwrap().state, work_state::DONE);

    add(&s, "waiting", "build");
    finish(&s, "waiting");
    let err = advance(&s, "waiting").unwrap_err();
    assert!(err.contains("look-check") && err.contains("waiting"), "{err}");

    add(&s, "clear", "build");
    finish(&s, "clear");
    mark(&s, "clear", "look-check", mark_state::PASSED, false);
    mark(&s, "clear", "operator-word", mark_state::PASSED, true);
    let err = advance(&s, "clear").unwrap_err();
    assert!(err.contains("does not release"), "{err}");
    assert!(!err.contains("look-check"), "{err}");
}

#[test]
fn a_spec_in_review_waits_for_its_approval_and_an_advance_to_done_is_recorded_as_an_accept() {
    let (s, _d) = store();
    for (id, kind) in [("plan", "spec"), ("job", "build")] {
        add(&s, id, kind);
        let (item, _) = s.work_claim_one(id, &filter(), NOW, LEASE_MS).unwrap().unwrap();
        s.work_submit(id, "agent-a", "uid-a", item.attempts, "done", NOW).unwrap().unwrap();
    }
    let err = advance(&s, "plan").unwrap_err();
    assert!(err.contains("spec-approval"), "{err}");
    assert_eq!(s.work_queue_get("plan").unwrap().unwrap().state, work_state::REVIEW);

    assert_eq!(advance(&s, "job").unwrap()["to"], "merged");
    let events = s.work_events("job", 20).unwrap();
    let accepted = events.iter().find(|e| e.kind == "accepted").expect("an accept line");
    assert_eq!((accepted.actor_kind.as_str(), accepted.body.as_str()), ("delegate", "its own work"));
}

/// `wip`'s answer alone, which is what most tests read.
fn wip(s: &Store, who: (&str, &str), body: &Value, now: i64) -> Result<Value, String> {
    super::wip(s, who, body, now).map(|started| started.answer)
}

#[test]
fn a_wip_change_that_adds_a_history_line_tells_the_open_page() {
    let (s, _d) = store();
    plan_of(&s, json!([{ "id": "progress" }]));
    let set = || run(&s, "wip", me(), &json!({ "stage": "progress", "limit": 2 }), &[], &[], NOW).unwrap().changed;
    assert!(set(), "a History line was written");
    assert!(!set(), "nothing changed, so nothing to read again");
}

#[test]
fn an_enforced_limit_refuses_and_an_advisory_one_does_not() {
    let (s, _d) = store();
    add(&s, "sitting", "spec");
    s.work_start_for("sitting", "other", "", NOW, LEASE_MS).unwrap().unwrap();
    let low = wip(&s, me(), &json!({ "stage": "research", "limit": 0, "enforce": true }), NOW).unwrap_err();
    assert!(low.contains("below the 1"), "{low}");

    wip(&s, me(), &json!({ "stage": "research", "limit": 1, "enforce": true }), NOW).unwrap();
    add(&s, "mover", "spec");
    let refused = advance(&s, "mover").unwrap_err();
    assert!(refused.contains("research") && refused.contains("limit of 1"), "{refused}");
    assert_eq!(s.work_queue_get("mover").unwrap().unwrap().state, work_state::OPEN);

    wip(&s, me(), &json!({ "stage": "research", "limit": 1, "enforce": false }), NOW).unwrap();
    let moved = advance(&s, "mover").unwrap();
    assert_eq!(moved["to"], "research");
    assert_eq!(moved["by"], "agent-a");
    let row = s.work_queue_get("mover").unwrap().unwrap();
    assert_eq!(row.claimed_by, "agent-a");
    let ev = s.work_events("mover", 10).unwrap();
    let line = ev.iter().find(|e| e.kind == "factory_advance").unwrap();
    assert_eq!((line.actor.as_str(), line.actor_kind.as_str()), ("agent-a", "agent"));
}

#[test]
fn held_stage_skips_the_claim_and_records_the_caller() {
    let (s, _d) = store();
    add(&s, "spec", "spec");
    finish(&s, "spec");
    add(&s, "back", "build");
    add(&s, "ready", "build");
    assert!(s.work_deps_set("ready", &["spec".into()]).unwrap().is_none());
    let held = hold_stage(&s, me(), &json!({ "stage": "backlog", "reason": "freeze" }), NOW).unwrap();
    assert_eq!(held["by"], "agent-a");
    let b = board(&s);
    let ev = s.work_board_events(&b.id, 5).unwrap();
    assert_eq!((ev[0].kind.as_str(), ev[0].actor.as_str(), ev[0].actor_kind.as_str()), ("factory_hold", "agent-a", "agent"));

    let took = s.work_queue_claim(&filter(), NOW, LEASE_MS).unwrap().unwrap();
    assert_eq!(took.id, "ready");
    assert!(s.work_queue_claim(&filter(), NOW, LEASE_MS).unwrap().is_none(), "the backlog task stays while the stage is held");

    release_stage(&s, me(), &json!({ "stage": "backlog" }), NOW).unwrap();
    let next = s.work_queue_claim(&filter(), NOW, LEASE_MS).unwrap().unwrap();
    assert_eq!(next.id, "back");
    let missing = hold_stage(&s, me(), &json!({ "stage": "nope", "reason": "x" }), NOW).unwrap_err();
    assert!(missing.contains("no stage"), "{missing}");
}

#[test]
fn assign_next_starts_an_idle_agent_of_the_seat_and_says_why_otherwise() {
    let (s, _d) = store();
    let b = board(&s);
    s.factory_stage_put_seat(&b.id, "backlog", "builder", "agent-a", NOW).unwrap();
    add(&s, "job", "build");
    let none = assign_next(&s, &|b| super::super::kanban_counts::graph_for_board(b), me(), &json!({ "stage": "backlog" }), &[], NOW).unwrap();
    assert!(none.undo.is_none());
    assert_eq!(none.answer["why"], "none seated");
    assert_eq!(s.work_queue_get("job").unwrap().unwrap().state, work_state::OPEN);

    let busy = assign_next(
        &s,
        &|b| super::super::kanban_counts::graph_for_board(b),
        me(),
        &json!({ "stage": "backlog" }),
        &[cand("bee", "builder", "", "working", 0)],
        NOW,
    )
    .unwrap();
    assert_eq!(busy.answer["why"], "all busy");

    s.work_assign("job", "outsider", "", NOW).unwrap();
    let aimed = assign_next(
        &s,
        &|b| super::super::kanban_counts::graph_for_board(b),
        me(),
        &json!({ "stage": "backlog" }),
        &[cand("bee", "builder", "", "idle", 0)],
        NOW,
    )
    .unwrap_err();
    assert!(aimed.contains("aimed at another agent"), "{aimed}");

    s.work_assign("job", "", "", NOW).unwrap();
    let started = assign_next(
        &s,
        &|b| super::super::kanban_counts::graph_for_board(b),
        me(),
        &json!({ "stage": "backlog" }),
        &[cand("first", "builder", "", "idle", 0), cand("second", "builder", "", "idle", 0)],
        NOW,
    )
    .unwrap();
    assert_eq!(started.answer["agent"], "first");
    assert_eq!(started.answer["by"], "agent-a");
    assert_eq!(started.undo.as_ref().map(|u| u.agent.as_str()), Some("first"));
    assert_eq!(s.work_queue_get("job").unwrap().unwrap().claimed_by, "first");
    let line = s.work_events("job", 10).unwrap().into_iter().find(|e| e.kind == "factory_assign").unwrap();
    assert_eq!(line.actor, "agent-a");
}

#[test]
fn a_stage_move_on_a_board_the_caller_cannot_see_is_refused() {
    let (s, _d) = store();
    let b = board(&s);
    s.work_board_edit(&b.id, &BoardEdit { agents: Some(vec!["someone-else".into()]), ..BoardEdit::default() }, NOW).unwrap();
    let hidden = wip(&s, me(), &json!({ "stage": "research", "limit": 1 }), NOW).unwrap_err();
    assert!(hidden.contains("FORBIDDEN") && hidden.contains("not one you can see"), "{hidden}");
    let held = hold_stage(&s, me(), &json!({ "stage": "backlog", "reason": "freeze" }), NOW).unwrap_err();
    assert!(held.contains("FORBIDDEN"), "{held}");
}

#[test]
fn advance_refuses_a_task_aimed_at_another_agent_or_another_group() {
    let (s, _d) = store();
    add_to(&s, "aimed", "spec", "other", "uid-other", "");
    let err = advance(&s, "aimed").unwrap_err();
    assert!(err.contains("aimed at another agent"), "{err}");
    assert_eq!(s.work_queue_get("aimed").unwrap().unwrap().state, work_state::OPEN);

    add_to(&s, "mine", "spec", "agent-a", "", "");
    let moved = advance(&s, "mine").unwrap();
    assert_eq!(moved["to"], "research");

    add_to(&s, "grouped", "spec", "", "", "builders");
    let outside = advance(&s, "grouped").unwrap_err();
    assert!(outside.contains("group builders") && outside.contains("aren't in"), "{outside}");
    assert_eq!(s.work_queue_get("grouped").unwrap().unwrap().state, work_state::OPEN);
    let inside = advance_in(&s, "grouped", &["builders"]).unwrap();
    assert_eq!(inside["to"], "research");
}

#[test]
fn a_seat_on_wip_is_what_assign_next_matches_and_neither_write_clears_the_other() {
    let (s, _d) = store();
    hold_stage(&s, me(), &json!({ "stage": "backlog", "reason": "freeze" }), NOW).unwrap();
    wip(&s, me(), &json!({ "stage": "backlog", "limit": 4, "enforce": false }), NOW).unwrap();
    let seated = wip(&s, me(), &json!({ "stage": "backlog", "seat": "builder" }), NOW).unwrap();
    assert_eq!(seated["seat"], "builder");
    let b = board(&s);
    let op = s.factory_stage_get(&b.id, "backlog").unwrap().unwrap();
    assert_eq!((op.seat.as_str(), op.wip, op.held_reason.as_str()), ("builder", Some(4), "freeze"));

    add(&s, "job", "build");
    release_stage(&s, me(), &json!({ "stage": "backlog" }), NOW).unwrap();
    let started = assign_next(
        &s,
        &|b| super::super::kanban_counts::graph_for_board(b),
        me(),
        &json!({ "stage": "backlog" }),
        &[cand("bee", "builder", "", "idle", 0)],
        NOW,
    )
    .unwrap();
    assert_eq!(started.answer["agent"], "bee");

    wip(&s, me(), &json!({ "stage": "backlog", "limit": 2 }), NOW).unwrap();
    let kept = s.factory_stage_get(&b.id, "backlog").unwrap().unwrap();
    assert_eq!((kept.seat.as_str(), kept.wip), ("builder", Some(2)));
}

#[test]
fn assign_next_does_not_start_an_agent_the_board_leaves_out() {
    let (s, _d) = store();
    let b = board(&s);
    s.factory_stage_put_seat(&b.id, "backlog", "builder", "agent-a", NOW).unwrap();
    s.work_board_edit(&b.id, &BoardEdit { agents: Some(vec!["agent-a".into()]), ..BoardEdit::default() }, NOW).unwrap();
    add(&s, "hidden", "build");
    let left = assign_next(&s, &|b| super::super::kanban_counts::graph_for_board(b), me(), &json!({ "stage": "backlog" }), &[cand("bee", "builder", "", "idle", 0)], NOW).unwrap();
    assert_eq!(left.answer["why"], "none seated");
    assert!(left.undo.is_none());
    assert_eq!(s.work_queue_get("hidden").unwrap().unwrap().state, work_state::OPEN);
}

#[test]
fn assign_next_keeps_a_group_aim_unless_the_agent_is_in_it() {
    let (s, _d) = store();
    let b = board(&s);
    s.factory_stage_put_seat(&b.id, "backlog", "builder", "agent-a", NOW).unwrap();
    add_to(&s, "painted", "build", "", "", "painters");
    let skipped = assign_next(&s, &|b| super::super::kanban_counts::graph_for_board(b), me(), &json!({ "stage": "backlog" }), &[cand("bee", "builder", "", "idle", 0)], NOW).unwrap();
    assert_eq!(skipped.answer["why"], "none in the group");
    let row = s.work_queue_get("painted").unwrap().unwrap();
    assert_eq!(row.state, work_state::OPEN);
    assert_eq!(row.target_group, "painters");

    let mut member = cand("bee", "builder", "", "idle", 0);
    member.groups = vec!["painters".into()];
    let started = assign_next(&s, &|b| super::super::kanban_counts::graph_for_board(b), me(), &json!({ "stage": "backlog" }), &[member], NOW).unwrap();
    assert_eq!(started.answer["agent"], "bee");
    assert_eq!(s.work_queue_get("painted").unwrap().unwrap().claimed_by, "bee");
}

#[test]
fn a_failed_note_puts_the_group_aim_back() {
    let (s, _d) = store();
    let b = board(&s);
    s.factory_stage_put_seat(&b.id, "backlog", "builder", "agent-a", NOW).unwrap();
    add_to(&s, "painted", "build", "", "", "painters");
    let mut member = cand("bee", "builder", "", "idle", 0);
    member.groups = vec!["painters".into()];
    let started = assign_next(&s, &|b| super::super::kanban_counts::graph_for_board(b), me(), &json!({ "stage": "backlog" }), &[member], NOW).unwrap();
    let held = s.work_queue_get("painted").unwrap().unwrap();
    assert_eq!(held.state, work_state::CLAIMED);
    assert_eq!(held.target_group, "");
    let undo = started.undo.unwrap();
    assert_eq!(undo.was_group, "painters");
    undo_start(&s, &undo, "agent-a", NOW + 1);
    let back = s.work_queue_get("painted").unwrap().unwrap();
    assert_eq!(back.state, work_state::OPEN);
    assert_eq!(back.target_group, "painters");
    assert_eq!(back.claimed_by, "");
    assert_eq!(back.attempts, 0);
}

#[test]
fn a_start_is_the_hold_the_ledger_reads_until_the_note_fails() {
    let (s, _d) = store();
    let b = board(&s);
    s.factory_stage_put_seat(&b.id, "backlog", "builder", "agent-a", NOW).unwrap();
    add(&s, "job", "build");
    let started = assign_next(&s, &|b| super::super::kanban_counts::graph_for_board(b), me(), &json!({ "stage": "backlog" }), &[cand("bee", "builder", "", "idle", 0)], NOW).unwrap();
    let line = s.work_events("job", 10).unwrap().into_iter().find(|e| e.kind == "started").unwrap();
    assert_eq!((line.body.as_str(), line.actor.as_str()), ("on bee", "agent-a"));
    assert_eq!(s.work_holds_at("bee", NOW).unwrap(), vec!["job".to_string()]);
    undo_start(&s, &started.undo.unwrap(), "agent-a", NOW);
    assert!(s.work_holds_at("bee", NOW + 1).unwrap().is_empty());
}

#[test]
fn a_hand_in_ends_the_hold() {
    let (s, _d) = store();
    add(&s, "job", "build");
    let graph = |b: &crate::backend::storage::work_boards::Board| super::super::kanban_counts::graph_for_board(b);
    super::advance(&s, &graph, me(), &json!({ "task": "job" }), &[], &[], NOW).unwrap();
    let started = s.work_events("job", 10).unwrap().into_iter().find(|e| e.kind == "started").unwrap();
    assert_eq!(started.body, "on agent-a");
    assert_eq!(s.work_holds_at("agent-a", NOW).unwrap(), vec!["job".to_string()]);
    super::advance(&s, &graph, me(), &json!({ "task": "job" }), &[], &[], NOW + 1).unwrap();
    assert!(s.work_events("job", 10).unwrap().iter().any(|e| e.kind == "submitted"));
    assert!(s.work_holds_at("agent-a", NOW + 1).unwrap().is_empty());
}

#[test]
fn a_task_that_failed_and_was_retried_can_be_advanced_again() {
    let (s, _d) = store();
    add(&s, "again", "build");
    for _ in 0..3 {
        let (item, _) = s.work_claim_one("again", &filter(), NOW, LEASE_MS).unwrap().unwrap();
        s.work_queue_release("again", "agent-a", "uid-a", item.attempts, "broke", NOW).unwrap().unwrap();
    }
    assert_eq!(s.work_queue_get("again").unwrap().unwrap().state, work_state::FAILED);
    // Reading it records how it ended, for its token figures.
    s.work_board_get("again").unwrap().unwrap();
    s.work_retry("again", NOW).unwrap().unwrap();
    assert_eq!(advance(&s, "again").unwrap()["to"], "progress");
}

#[test]
fn advance_waits_for_earlier_work_and_for_its_start_time() {
    let (s, _d) = store();
    add(&s, "spec", "spec");
    add(&s, "job", "build");
    assert!(s.work_deps_set("job", &["spec".into()]).unwrap().is_none());
    let early = advance(&s, "job").unwrap_err();
    assert!(early.contains("starts after") && early.contains("task spec"), "{early}");
    assert_eq!(s.work_queue_get("job").unwrap().unwrap().state, work_state::OPEN);
    finish(&s, "spec");
    let started = advance(&s, "job").unwrap();
    assert_eq!(started["to"], "progress");

    add(&s, "later", "build");
    s.conn().lock().unwrap().execute("UPDATE db_work_queue SET not_before = ?1 WHERE id = 'later'", rusqlite::params![NOW + 1]).unwrap();
    let soon = advance(&s, "later").unwrap_err();
    assert!(soon.contains("start time"), "{soon}");
    assert_eq!(s.work_queue_get("later").unwrap().unwrap().state, work_state::OPEN);
}

#[test]
fn advance_asks_for_media_before_a_ui_task_is_handed_in() {
    let (s, _d) = store();
    add(&s, "job", "build");
    advance(&s, "job").unwrap();
    let attempt = s.work_queue_get("job").unwrap().unwrap().attempts;
    s.work_card_edit("job", None, Some(true), None, None, NOW).unwrap();
    s.work_ui_set("job", Some(true), None, attempt, NOW).unwrap();
    let refused = advance(&s, "job").unwrap_err();
    assert!(refused.contains("handed in with media"), "{refused}");
    assert_eq!(s.work_queue_get("job").unwrap().unwrap().state, work_state::CLAIMED);
    s.work_ui_set("job", None, Some("no screen here"), attempt, NOW).unwrap();
    let handed = advance(&s, "job").unwrap();
    assert_eq!(handed["to"], "review");
}

#[test]
fn assign_next_skips_a_task_whose_start_time_has_not_come() {
    let (s, _d) = store();
    let b = board(&s);
    s.factory_stage_put_seat(&b.id, "backlog", "builder", "agent-a", NOW).unwrap();
    add(&s, "later", "build");
    s.conn().lock().unwrap().execute("UPDATE db_work_queue SET not_before = ?1 WHERE id = 'later'", rusqlite::params![NOW + 1]).unwrap();
    let none = assign_next(&s, &|b| super::super::kanban_counts::graph_for_board(b), me(), &json!({ "stage": "backlog" }), &[cand("bee", "builder", "", "idle", 0)], NOW).unwrap();
    assert_eq!(none.answer["why"], "no waiting task");
    assert_eq!(s.work_queue_get("later").unwrap().unwrap().state, work_state::OPEN);

    add(&s, "ready", "build");
    let started = assign_next(&s, &|b| super::super::kanban_counts::graph_for_board(b), me(), &json!({ "stage": "backlog" }), &[cand("bee", "builder", "", "idle", 0)], NOW).unwrap();
    assert_eq!(started.answer["agent"], "bee");
    assert_eq!(s.work_queue_get("ready").unwrap().unwrap().claimed_by, "bee");
    assert_eq!(s.work_queue_get("later").unwrap().unwrap().state, work_state::OPEN);
}

#[test]
fn assign_next_follows_a_user_id_when_the_name_has_changed() {
    let (s, _d) = store();
    let b = board(&s);
    s.factory_stage_put_seat(&b.id, "backlog", "builder", "agent-a", NOW).unwrap();
    add_to(&s, "job", "build", "bee", "uid-real", "");
    let mut impostor = cand("bee", "builder", "", "idle", 0);
    impostor.uid = "uid-other".into();
    let stolen = assign_next(&s, &|b| super::super::kanban_counts::graph_for_board(b), me(), &json!({ "stage": "backlog" }), &[impostor], NOW).unwrap_err();
    assert!(stolen.contains("aimed at another agent"), "{stolen}");
    let waiting = s.work_queue_get("job").unwrap().unwrap();
    assert_eq!(waiting.state, work_state::OPEN);
    assert_eq!((waiting.target_agent.as_str(), waiting.target_agent_uid.as_str()), ("bee", "uid-real"));

    let mut impostor = cand("bee", "builder", "", "idle", 0);
    impostor.uid = "uid-other".into();
    let mut renamed = cand("renamed", "builder", "", "idle", 0);
    renamed.uid = "uid-real".into();
    let started = assign_next(
        &s,
        &|b| super::super::kanban_counts::graph_for_board(b),
        me(),
        &json!({ "stage": "backlog" }),
        &[impostor, renamed],
        NOW,
    )
    .unwrap();
    assert_eq!(started.answer["agent"], "renamed");
    let row = s.work_queue_get("job").unwrap().unwrap();
    assert_eq!(row.claimed_by, "renamed");
    assert_eq!(row.claimed_by_uid, "uid-real");
    assert_eq!(row.target_agent_uid, "uid-real");
}

#[test]
fn assign_next_says_why_when_the_aimed_agent_is_not_free() {
    let (s, _d) = store();
    let b = board(&s);
    s.factory_stage_put_seat(&b.id, "backlog", "builder", "agent-a", NOW).unwrap();
    add(&s, "job", "build");
    s.work_assign("job", "bee", "uid-bee", NOW).unwrap();
    let busy = assign_next(&s, &|b| super::super::kanban_counts::graph_for_board(b), me(), &json!({ "stage": "backlog" }), &[cand("bee", "builder", "", "working", 0)], NOW).unwrap();
    assert_eq!(busy.answer["why"], "all busy");
    assert_eq!(s.work_queue_get("job").unwrap().unwrap().state, work_state::OPEN);

    let wrong = assign_next(&s, &|b| super::super::kanban_counts::graph_for_board(b), me(), &json!({ "stage": "backlog" }), &[cand("bee", "reviewer", "", "idle", 0)], NOW).unwrap();
    assert_eq!(wrong.answer["why"], "none seated");
    assert_eq!(s.work_queue_get("job").unwrap().unwrap().target_agent, "bee");
}

#[test]
fn assign_next_refuses_while_a_gate_on_the_way_is_waiting() {
    let (s, _d) = store();
    let b = board(&s);
    s.factory_stage_put_seat(&b.id, "backlog", "builder", "agent-a", NOW).unwrap();
    add(&s, "job", "build");
    let waiting = json!({ "gates": [{ "id": "ready", "after": "backlog", "who": "agent", "needs": "marks" }] });
    let err = assign_next(&s, &|_b| waiting.clone(), me(), &json!({ "stage": "backlog" }), &[cand("bee", "builder", "", "idle", 0)], NOW).unwrap_err();
    assert!(err.contains("ready") && err.contains("waiting"), "{err}");
    assert_eq!(s.work_queue_get("job").unwrap().unwrap().state, work_state::OPEN);
}

/// Make the default board a factory, with these stages when given (id, sources).
fn factory(s: &Store, stages: Option<&[(&str, &[&str])]>) -> Board {
    use crate::backend::storage::work_factory::FactoryRecord;
    let b = board(s);
    if let Some(stages) = stages {
        let rows: Vec<Value> = stages.iter().map(|(id, takes)| json!({ "id": id, "name": id, "colour": "muted", "takes": takes })).collect();
        let edit = BoardEdit { stages: Some(json!({ "version": 1, "stages": rows })), stages_rev: Some(b.stages_rev), ..BoardEdit::default() };
        s.work_board_edit(&b.id, &edit, NOW).unwrap();
    }
    s.factory_record_put(&FactoryRecord {
        board_id: b.id.clone(),
        template: "custom".into(),
        template_version: 1,
        record: json!({}),
        rev: 1,
        created_by: "tester".into(),
        created_at: 1,
        updated_at: 1,
    })
    .unwrap();
    board(s)
}

const UPGRADES: &[(&str, &[&str])] = &[
    ("watch", &["backlog"]),
    ("triage", &["research", "specd"]),
    ("build", &["progress"]),
    ("needs", &["needs"]),
    ("review", &["review"]),
    ("merged", &["merged"]),
    ("shipped", &["released"]),
];

fn advance_as(s: &Store, task: &str, cands: &[SeatCandidate]) -> Result<Started, String> {
    super::advance(s, &|b| super::super::kanban_counts::graph_for_board(b), me(), &json!({ "task": task }), &[], cands, NOW)
}

#[test]
fn a_line_with_a_triage_stage_takes_every_card_through_it() {
    let (s, _d) = store();
    factory(&s, Some(UPGRADES));
    add(&s, "up", "drone");
    let first = advance(&s, "up").unwrap();
    assert_eq!((first["from"].as_str(), first["to"].as_str(), first["holder"].as_str()), (Some("backlog"), Some("research"), Some("agent-a")));
    let row = s.work_queue_get("up").unwrap().unwrap();
    assert_eq!((row.state.as_str(), row.kind.as_str(), row.attempts), (work_state::CLAIMED, "research", 1));

    let second = advance(&s, "up").unwrap();
    assert_eq!((second["from"].as_str(), second["to"].as_str()), (Some("research"), Some("progress")));
    let row = s.work_queue_get("up").unwrap().unwrap();
    assert_eq!((row.state.as_str(), row.kind.as_str(), row.attempts, row.claimed_by.as_str()), (work_state::CLAIMED, "build", 1, "agent-a"));
}

#[test]
fn a_factory_without_a_triage_stage_hands_research_in() {
    let (s, _d) = store();
    factory(&s, None);
    add(&s, "idea", "spec");
    assert_eq!(advance(&s, "idea").unwrap()["to"], "research");
    assert_eq!(advance(&s, "idea").unwrap()["to"], "review");
    add(&s, "job", "build");
    assert_eq!(advance(&s, "job").unwrap()["to"], "progress");
}

#[test]
fn advance_leaves_a_card_for_the_seat_of_the_stage_it_goes_to() {
    let (s, _d) = store();
    let b = factory(&s, Some(UPGRADES));
    s.factory_stage_put_seat(&b.id, "triage", "cef", "agent-a", NOW).unwrap();
    add(&s, "up", "drone");

    let nobody = advance_as(&s, "up", &[cand("agent-a", "writer", "", "idle", 0)]).unwrap_err();
    assert!(nobody.contains("seat cef") && nobody.contains("none seated"), "{nobody}");
    let row = s.work_queue_get("up").unwrap().unwrap();
    assert_eq!((row.state.as_str(), row.kind.as_str(), row.claimed_by.as_str()), (work_state::OPEN, "drone", ""));

    let started = advance_as(&s, "up", &[cand("agent-a", "writer", "", "idle", 0), cand("owner", "", "cef", "idle", 0)]).unwrap();
    assert_eq!((started.answer["holder"].as_str(), started.answer["by"].as_str()), (Some("owner"), Some("agent-a")));
    let row = s.work_queue_get("up").unwrap().unwrap();
    assert_eq!((row.claimed_by.as_str(), row.kind.as_str()), ("owner", "research"));

    // The note that did not arrive takes the start back, kind and all.
    undo_start(&s, &started.undo.unwrap(), "agent-a", NOW + 1);
    let row = s.work_queue_get("up").unwrap().unwrap();
    assert_eq!((row.state.as_str(), row.kind.as_str(), row.claimed_by.as_str(), row.attempts), (work_state::OPEN, "drone", "", 0));

    let own = advance_as(&s, "up", &[cand("agent-a", "cef", "", "working", 1)]).unwrap();
    assert!(own.undo.is_none());
    assert_eq!(own.answer["holder"], "agent-a");
}

#[test]
fn a_held_card_stays_when_its_holder_lacks_the_next_seat() {
    let (s, _d) = store();
    let b = factory(&s, Some(UPGRADES));
    add(&s, "up", "research");
    advance(&s, "up").unwrap();
    s.factory_stage_put_seat(&b.id, "build", "builder", "agent-a", NOW).unwrap();
    let err = advance_as(&s, "up", &[cand("agent-a", "cef", "", "idle", 1)]).unwrap_err();
    assert!(err.contains("seat builder") && err.contains("Tasks reassign"), "{err}");
    assert_eq!(s.work_queue_get("up").unwrap().unwrap().kind, "research");
    let moved = advance_as(&s, "up", &[cand("agent-a", "builder", "", "idle", 1)]).unwrap();
    assert_eq!(moved.answer["to"], "progress");
}

#[test]
fn assign_next_from_the_first_stage_starts_the_card_in_triage() {
    let (s, _d) = store();
    let b = factory(&s, Some(UPGRADES));
    s.factory_stage_put_seat(&b.id, "watch", "cef", "agent-a", NOW).unwrap();
    add(&s, "up", "drone");
    let started = assign_next(&s, &|b| super::super::kanban_counts::graph_for_board(b), me(), &json!({ "stage": "watch" }), &[cand("owner", "cef", "", "idle", 0)], NOW).unwrap();
    assert_eq!((started.answer["to"].as_str(), started.answer["holder"].as_str()), (Some("research"), Some("owner")));
    assert_eq!(s.work_queue_get("up").unwrap().unwrap().kind, "research");
}

#[test]
fn advance_to_merged_names_the_finished_task_so_its_followers_are_told() {
    let (s, _d) = store();
    add(&s, "job", "build");
    let claimed = advance_as(&s, "job", &[]).unwrap();
    assert!(claimed.changed && claimed.unlocked.is_none());
    advance(&s, "job").unwrap();
    let accepted = advance_as(&s, "job", &[]).unwrap();
    assert_eq!(accepted.answer["to"], "merged");
    assert!(accepted.changed);
    assert_eq!(accepted.unlocked.as_deref(), Some("job"));
}

#[test]
fn a_stage_named_like_a_source_it_does_not_take_is_not_that_source() {
    let (s, _d) = store();
    let takes = [("backlog", "backlog"), ("progress", "research"), ("research", "progress"), ("specd", "specd"), ("needs", "needs"), ("review", "review"), ("merged", "merged"), ("released", "released")];
    let rows: Vec<Value> = takes.iter().map(|(id, source)| json!({ "id": id, "name": id, "colour": "muted", "takes": [source] })).collect();
    let edit = BoardEdit { stages: Some(json!({ "version": 1, "stages": rows })), stages_rev: Some(board(&s).stages_rev), ..BoardEdit::default() };
    s.work_board_edit(&board(&s).id, &edit, NOW).unwrap();
    let b = board(&s);
    assert_eq!(stage_id(&b, "progress"), "research");
    assert_eq!(stage_id(&b, "research"), "progress");
    wip(&s, me(), &json!({ "stage": "research", "limit": 0, "enforce": true }), NOW).unwrap();
    add(&s, "job", "build");
    let err = advance(&s, "job").unwrap_err();
    assert!(err.contains("stage research is at its limit"), "{err}");
}

/// A factory record on the default board whose plan gives these stages these settings.
fn plan_of(s: &Store, stages: Value) {
    let record = json!({ "stages": stages });
    s.factory_record_put(&FactoryRecord { board_id: board(s).id, template: "custom".into(), template_version: 1, record, rev: 1, created_by: "agent-a".into(), created_at: NOW, updated_at: NOW }).unwrap();
}

#[test]
fn a_limit_and_a_seat_in_the_factorys_plan_are_enforced() {
    let (s, _d) = store();
    plan_of(&s, json!([{ "id": "backlog", "seat": "builder" }, { "id": "progress", "wip": 2, "enforce": true }]));
    add(&s, "job", "build");
    let started = assign_next(&s, &|b| super::super::kanban_counts::graph_for_board(b), me(), &json!({ "stage": "backlog" }), &[cand("bee", "builder", "", "idle", 0)], NOW).unwrap();
    assert_eq!(started.answer["agent"], "bee", "the plan's seat is what assign_next matches");
    ["two", "three"].iter().for_each(|id| add(&s, id, "build"));
    advance(&s, "two").unwrap();
    let err = advance(&s, "three").unwrap_err();
    assert!(err.contains("stage progress is at its limit of 2"), "{err}");
    // A hold and a release keep it.
    hold_stage(&s, me(), &json!({ "stage": "progress", "reason": "freeze" }), NOW).unwrap();
    release_stage(&s, me(), &json!({ "stage": "progress" }), NOW).unwrap();
    let op = s.factory_stage_get(&board(&s).id, "progress").unwrap().unwrap();
    assert_eq!((op.wip, op.enforce), (Some(2), true));
    // Cleared stays cleared, whatever the plan says.
    wip(&s, me(), &json!({ "stage": "progress", "limit": null }), NOW).unwrap();
    advance(&s, "three").unwrap();
}

#[test]
fn a_wip_call_changes_only_what_it_names() {
    let (s, _d) = store();
    wip(&s, me(), &json!({ "stage": "progress", "limit": 4, "enforce": true }), NOW).unwrap();
    let aged = wip(&s, me(), &json!({ "stage": "progress", "age_limit_s": 3600 }), NOW).unwrap();
    assert_eq!((aged["limit"].as_i64(), aged["enforce"].as_bool()), (Some(4), Some(true)));
    let b = board(&s);
    let op = s.factory_stage_get(&b.id, "progress").unwrap().unwrap();
    assert_eq!((op.wip, op.age_limit_s, op.enforce), (Some(4), Some(3600), true));
    wip(&s, me(), &json!({ "stage": "progress", "age_limit_s": null }), NOW).unwrap();
    let op = s.factory_stage_get(&b.id, "progress").unwrap().unwrap();
    assert_eq!((op.wip, op.age_limit_s, op.enforce), (Some(4), None, true));
}

#[test]
fn an_advisory_limit_is_reported_once_the_stage_is_over_it() {
    let (s, _d) = store();
    let set = wip(&s, me(), &json!({ "stage": "progress", "limit": 1 }), NOW).unwrap();
    assert_eq!((set["count"].as_i64(), set["over"].as_bool()), (Some(0), Some(false)));
    add(&s, "one", "build");
    add(&s, "two", "build");
    assert!(advance(&s, "one").unwrap().get("over_limit").is_none());
    let over = advance(&s, "two").unwrap();
    assert_eq!(over["over_limit"], json!({ "stage": "progress", "limit": 1, "count": 2 }));
    let again = wip(&s, me(), &json!({ "stage": "progress", "limit": 1 }), NOW).unwrap();
    assert_eq!(again["over"], true);
}

#[test]
fn moves_and_limits_read_every_task_of_a_large_board() {
    let (s, _d) = store();
    let b = board(&s);
    s.factory_stage_put_seat(&b.id, "backlog", "builder", "agent-a", NOW).unwrap();
    add(&s, "oldest", "build");
    s.conn().lock().unwrap().execute("UPDATE db_work_queue SET created_at = 0 WHERE id = 'oldest'", []).unwrap();
    for n in 0..2001 {
        add(&s, &format!("t{n}"), "build");
    }
    s.conn().lock().unwrap().execute("UPDATE db_work_queue SET updated_at = 5 WHERE id <> 'oldest'", []).unwrap();
    let low = wip(&s, me(), &json!({ "stage": "backlog", "limit": 2001, "enforce": true }), NOW).unwrap_err();
    assert!(low.contains("below the 2002"), "{low}");
    let started = assign_next(&s, &|b| super::super::kanban_counts::graph_for_board(b), me(), &json!({ "stage": "backlog" }), &[cand("bee", "builder", "", "idle", 0)], NOW).unwrap();
    assert_eq!(started.answer["task"], s.work_board_get("oldest").unwrap().unwrap().card.task_ref);
}

#[test]
fn two_moves_at_once_cannot_both_take_the_last_place() {
    let (s, _d) = store();
    wip(&s, me(), &json!({ "stage": "progress", "limit": 1, "enforce": true }), NOW).unwrap();
    for round in 0..20 {
        let ids = [format!("a{round}"), format!("b{round}")];
        ids.iter().for_each(|id| add(&s, id, "build"));
        let moved = std::thread::scope(|scope| {
            let s = &s;
            let runs: Vec<_> = ids
                .iter()
                .map(|id| scope.spawn(move || run(s, "advance", me(), &json!({ "task": id }), &[], &[], NOW).is_ok()))
                .collect();
            runs.into_iter().filter_map(|r| r.join().ok()).filter(|ok| *ok).count()
        });
        assert_eq!(moved, 1, "round {round}");
        // Hand the winner in, so the stage is empty for the next round. The other task stays waiting.
        for id in &ids {
            if s.work_queue_get(id).unwrap().unwrap().state == work_state::CLAIMED {
                advance(&s, id).unwrap();
            }
        }
    }
}
