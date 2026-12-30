// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::work_queue::ClaimFilter;

fn store() -> (Store, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    (s, dir)
}

fn item(id: &str, created_at: i64) -> WorkItem {
    WorkItem {
        id: id.into(),
        title: format!("task {id}"),
        payload: "do it".into(),
        kind: String::new(),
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
        created_by: "tester".into(),
        created_by_uid: String::new(),
        created_at,
        updated_at: created_at,
        not_before: None,
        result: String::new(),
    }
}

fn for_agent(id: &str, created_at: i64, agent: &str, uid: &str) -> WorkItem {
    WorkItem { target_agent: agent.into(), target_agent_uid: uid.into(), ..item(id, created_at) }
}

fn claim(s: &Store, agent: &str, uid: &str) -> Option<WorkItem> {
    let f = ClaimFilter { kind: None, agent_id: agent.into(), agent_uid: uid.into(), groups: vec![] };
    s.work_queue_claim(&f, 5000, 60_000).unwrap()
}

#[test]
fn a_delta_includes_a_dependent_when_its_predecessor_changes() {
    let (s, _d) = store();
    for id in ["a", "b"] {
        s.work_queue_enqueue(&item(id, 1000)).unwrap();
        s.work_card_create(id, &NewCard { filed_by: "tester".into(), ..Default::default() }, 1000).unwrap();
    }
    s.work_deps_set("b", &["a".to_string()]).unwrap();
    {
        let conn = s.conn().lock().unwrap();
        for (id, at) in [("a", 900i64), ("b", 800i64)] {
            conn.execute("UPDATE db_work_queue SET updated_at = ?2 WHERE id = ?1", params![id, at]).unwrap();
            conn.execute("UPDATE db_work_cards SET updated_at = ?2 WHERE work_id = ?1", params![id, at]).unwrap();
        }
    }
    let (before, _, total) = s.work_board_list_since_in(None, 0, 1000, 10, 1500).unwrap();
    assert!(before.is_empty(), "nothing changed since 1000");
    assert_eq!(total, 2, "the delta carries the live window's count from the same snapshot");
    {
        let conn = s.conn().lock().unwrap();
        conn.execute("UPDATE db_work_queue SET updated_at = 2000 WHERE id = 'a'", []).unwrap();
        conn.execute("UPDATE db_work_cards SET updated_at = 2000 WHERE work_id = 'a'", []).unwrap();
    }
    let (after, _, _) = s.work_board_list_since_in(None, 0, 1000, 10, 2000).unwrap();
    let ids: Vec<&str> = after.iter().map(|t| t.item.id.as_str()).collect();
    assert!(ids.contains(&"a"), "predecessor changed: {ids:?}");
    assert!(ids.contains(&"b"), "dependent follows its predecessor: {ids:?}");
}

#[test]
fn a_delta_leaves_an_unchanged_claimed_task_out_and_the_count_uses_the_same_window() {
    let (s, _d) = store();
    s.work_queue_enqueue(&for_agent("c", 1000, "Loap-3", "uid-l")).unwrap();
    s.work_card_create("c", &NewCard::default(), 1000).unwrap();
    assert_eq!(claim(&s, "Loap-3", "uid-l").unwrap().id, "c");
    s.work_queue_enqueue(&item("other", 1000)).unwrap();
    s.work_card_create("other", &NewCard::default(), 1000).unwrap();
    {
        let conn = s.conn().lock().unwrap();
        for (id, at) in [("c", 900i64), ("other", 900i64)] {
            conn.execute("UPDATE db_work_queue SET updated_at = ?2 WHERE id = ?1", params![id, at]).unwrap();
            conn.execute("UPDATE db_work_cards SET updated_at = ?2 WHERE work_id = ?1", params![id, at]).unwrap();
        }
    }
    let (delta, _stamp, capped) = s.work_board_list_since_in(None, 0, 1000, 1, 1500).unwrap();
    assert!(delta.is_empty(), "a claimed row whose row did not change is not resent: {:?}", delta.iter().map(|t| &t.item.id).collect::<Vec<_>>());
    assert_eq!(capped, 2, "the limit is on finished tasks, as the list's is: both unfinished ones count");
    let (delta, _stamp, total) = s.work_board_list_since_in(None, 0, 1000, 10, 1500).unwrap();
    assert!(delta.is_empty(), "still no changed rows at a wider limit");
    assert_eq!(total, 2, "the live window's count includes the unchanged claimed task");
    assert_eq!(s.work_board_need_rows(0, 1, 1500).unwrap().len(), 2, "no unfinished task drops out of the Needs-you read");
    let rows = s.work_board_need_rows(0, 10, 1500).unwrap();
    assert_eq!(rows.len(), 2);
    let claimed = rows.iter().find(|r| r.state == work_state::CLAIMED).expect("claimed row");
    assert_eq!((claimed.claimed_by.as_str(), claimed.claimed_by_uid.as_str()), ("Loap-3", "uid-l"));
}

#[test]
fn a_delta_resends_a_claimed_task_when_only_its_done_points_or_their_marks_change() {
    use crate::backend::storage::work_done_rules::PointKind;
    use crate::backend::storage::work_factory_gates::{mark_state, NewMark};

    let (s, _d) = store();
    s.work_queue_enqueue(&for_agent("c", 1000, "Loap-3", "uid-l")).unwrap();
    s.work_card_create("c", &NewCard::default(), 1000).unwrap();
    assert_eq!(claim(&s, "Loap-3", "uid-l").unwrap().id, "c");
    let age = || {
        let conn = s.conn().lock().unwrap();
        conn.execute("UPDATE db_work_queue SET updated_at = 900", []).unwrap();
        conn.execute("UPDATE db_work_cards SET updated_at = 900", []).unwrap();
    };
    let sent = || s.work_board_list_since_in(None, 0, 1000, 10, 1500).unwrap().0.len();
    age();
    assert_eq!(sent(), 0);
    s.work_done_set("c", &[(PointKind::Evidence, "the build runs".to_string())], false).unwrap();
    assert_eq!(sent(), 1, "new points change the card");
    age();
    let mark = NewMark {
        board: "main".to_string(),
        gate: "done-1".to_string(),
        work_id: "c".to_string(),
        state: mark_state::PASSED.to_string(),
        by: "Loap-3".to_string(),
        ..Default::default()
    };
    s.factory_gate_mark(&mark, 2000).unwrap();
    assert_eq!(sent(), 1, "a verdict on a point changes the card");
    age();
    s.factory_gate_reset_task("c", 3000).unwrap();
    assert_eq!(sent(), 1, "undoing the verdict changes the card");
}

#[test]
fn a_delta_still_answers_when_another_connection_commits_during_its_read() {
    let (s, d) = store();
    s.work_queue_enqueue(&item("x", 1000)).unwrap();
    s.work_card_create("x", &NewCard::default(), 1000).unwrap();
    // Ended with no closure record yet, so filling its tokens writes one.
    s.conn().lock().unwrap().execute("UPDATE db_work_queue SET state = ?1 WHERE id = 'x'", params![work_state::CANCELLED]).unwrap();
    let other = rusqlite::Connection::open(d.path().join("identity-store.db")).unwrap();
    DURING_LIST_READ.set(Some(Box::new(move || {
        other.execute("UPDATE db_work_cards SET updated_at = updated_at + 1", []).unwrap();
    })));
    let (rows, _, _) = s.work_board_list_since_in(None, 0, 0, 10, 1500).unwrap();
    assert!(DURING_LIST_READ.take().is_none(), "the other connection committed during the read");
    assert_eq!(rows[0].card.tokens.as_ref().and_then(|t| t.closed_as.as_deref()), Some(work_state::CANCELLED));
}

#[test]
fn a_matching_read_filters_before_it_cuts() {
    let (s, _d) = store();
    for (id, at) in [("old", 1000), ("new-1", 5000), ("new-2", 6000), ("new-3", 7000)] {
        s.work_queue_enqueue(&item(id, at)).unwrap();
    }
    let ids = |wanted: TaskMatch<'_>, limit: usize| -> Vec<String> {
        s.work_board_match(&wanted, 0, limit, 8000).unwrap().into_iter().map(|t| t.item.id).collect()
    };
    let idle = TaskMatch { updated_at_most: Some(2000), ..Default::default() };
    assert_eq!(ids(idle, 1), ["old"], "newer tasks do not use up the limit");
    assert_eq!(ids(TaskMatch::default(), 2), ["new-3", "new-2"]);
    assert!(ids(TaskMatch { state: "claimed", ..Default::default() }, 10).is_empty());
    assert_eq!(claim(&s, "masty", "uid-m").unwrap().id, "old");
    assert_eq!(ids(TaskMatch { claimed_by: "masty", state: "claimed", ..Default::default() }, 1), ["old"]);
}

#[test]
fn an_idle_read_with_more_matches_than_its_limit_keeps_the_longest_untouched() {
    let (s, _d) = store();
    for n in 0..250i64 {
        s.work_queue_enqueue(&item(&format!("t{n:03}"), 1000 + n)).unwrap();
    }
    let ids = |wanted: TaskMatch<'_>| -> Vec<String> {
        s.work_board_match(&wanted, 0, 200, 8000).unwrap().into_iter().map(|t| t.item.id).collect()
    };
    let idle = ids(TaskMatch { updated_at_most: Some(2000), ..Default::default() });
    assert_eq!((idle.len(), idle[0].as_str(), idle[199].as_str()), (200, "t000", "t199"));
    // Without an idle filter the order stays newest first.
    let newest = ids(TaskMatch::default());
    assert_eq!((newest[0].as_str(), newest[199].as_str()), ("t249", "t050"));
}

#[test]
fn an_idle_read_pages_from_the_last_task_seen() {
    let (s, _d) = store();
    // Three of them changed in the same millisecond.
    for (id, at) in [("a", 1000), ("b", 1100), ("c", 1100), ("d", 1100), ("e", 1200)] {
        s.work_queue_enqueue(&item(id, at)).unwrap();
    }
    let page = |after: Option<(i64, &str)>| -> Vec<String> {
        let wanted = TaskMatch { updated_at_most: Some(2000), after, ..Default::default() };
        s.work_board_match(&wanted, 0, 2, 8000).unwrap().into_iter().map(|t| t.item.id).collect()
    };
    assert_eq!(page(None), ["a", "b"]);
    assert_eq!(page(Some((1100, "b"))), ["c", "d"]);
    assert_eq!(page(Some((1100, "d"))), ["e"]);
}

#[test]
fn cards_get_increasing_numbers_and_older_tasks_get_one_when_listed() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("a", 1000)).unwrap();
    let n = s.work_card_create("a", &NewCard { filed_by: "Loap-3".into(), ..Default::default() }, 1000).unwrap();
    // An older build's task: no card yet.
    s.work_queue_enqueue(&item("b", 1100)).unwrap();
    let all = s.work_board_list(0, 100, 2000).unwrap();
    assert_eq!(all.len(), 2);
    let b = all.iter().find(|t| t.item.id == "b").unwrap();
    assert!(b.card.num > n, "the older task is numbered after the first: {} vs {n}", b.card.num);
    assert_eq!(s.work_board_get(&format!("#{}", b.card.num)).unwrap().unwrap().item.id, "b");
    assert_eq!(s.work_board_get("a").unwrap().unwrap().card.filed_by, "Loap-3");
    assert_eq!(s.work_card_ensure("a", 3000).unwrap(), n, "ensure keeps the number");
}

#[test]
fn an_agent_takes_its_own_tasks_before_anyones_even_older_or_higher_priority_ones() {
    let (s, _d) = store();
    s.work_queue_enqueue(&WorkItem { priority: 5, ..item("anyone", 1000) }).unwrap();
    s.work_queue_enqueue(&for_agent("mine", 2000, "Loap-3", "uid-l")).unwrap();
    s.work_queue_enqueue(&for_agent("theirs", 500, "Naki", "uid-n")).unwrap();
    assert_eq!(claim(&s, "Loap-3", "uid-l").unwrap().id, "mine");
    assert_eq!(claim(&s, "Loap-3", "uid-l").unwrap().id, "anyone");
    assert!(claim(&s, "Loap-3", "uid-l").is_none(), "another agent's task is never taken");
}

#[test]
fn the_operators_order_in_the_backlog_decides_between_an_agents_own_tasks() {
    let (s, _d) = store();
    for (id, at) in [("first", 1000), ("second", 2000)] {
        s.work_queue_enqueue(&for_agent(id, at, "Loap-3", "uid-l")).unwrap();
        s.work_card_create(id, &NewCard::default(), at).unwrap();
    }
    // Dragged above "first".
    s.work_card_edit("second", Some(500.0), None, None, None, 3000).unwrap();
    let waiting = s.work_board_waiting_for("Loap-3", "uid-l", 10, 5000).unwrap();
    assert_eq!(waiting.iter().map(|t| t.item.id.as_str()).collect::<Vec<_>>(), ["second", "first"]);
    assert_eq!(claim(&s, "Loap-3", "uid-l").unwrap().id, "second");
}

#[test]
fn a_held_task_waits_until_released_and_nobody_claims_it_meanwhile() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("h", 1000)).unwrap();
    assert_eq!(s.work_hold("h", 2000).unwrap().unwrap().to, work_state::HELD);
    assert!(claim(&s, "Loap-3", "").is_none());
    assert!(s.work_hold("h", 2100).unwrap().is_none(), "already held");
    s.work_unhold("h", 2200).unwrap().unwrap();
    assert_eq!(claim(&s, "Loap-3", "").unwrap().id, "h");
}

#[test]
fn ask_answer_submit_and_accept_follow_the_holder_and_its_fence() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("t", 1000)).unwrap();
    let c = claim(&s, "Loap-3", "uid-l").unwrap();
    assert!(s.work_ask("t", "Naki", "uid-n", c.attempts, 6000).unwrap().is_none(), "not the holder");
    assert!(s.work_ask("t", "Loap-3", "uid-l", c.attempts + 1, 6000).unwrap().is_none(), "stale fence");
    assert!(s.work_ask("t", "Loap-3", "uid-l", c.attempts, 6000).unwrap().is_some());
    let t = s.work_queue_get("t").unwrap().unwrap();
    assert_eq!((t.state.as_str(), t.claim_expires), (work_state::BLOCKED, None), "lease paused");
    // A blocked task is never reaped, however long the operator takes.
    s.work_queue_reap(i64::MAX / 2).unwrap();
    assert_eq!(s.work_queue_get("t").unwrap().unwrap().state, work_state::BLOCKED);

    s.work_answered("t", 7000, 60_000).unwrap().unwrap();
    let t = s.work_queue_get("t").unwrap().unwrap();
    assert_eq!((t.state.as_str(), t.claim_expires), (work_state::CLAIMED, Some(67_000)));

    assert!(s.work_submit("t", "Loap-3", "uid-l", c.attempts, "PR #1", 8000).unwrap().is_some());
    let t = s.work_queue_get("t").unwrap().unwrap();
    assert_eq!((t.state.as_str(), t.claimed_by.as_str(), t.result.as_str()), (work_state::REVIEW, "Loap-3", "PR #1"));
    assert!(s.work_accept("t", 9000).unwrap().is_some());
    assert_eq!(s.work_queue_get("t").unwrap().unwrap().state, work_state::DONE);
}

#[test]
fn a_send_back_returns_the_task_to_its_holder_under_the_same_attempt() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("t", 1000)).unwrap();
    let c = claim(&s, "Loap-3", "uid-l").unwrap();
    s.work_submit("t", "Loap-3", "uid-l", c.attempts, "done", 6000).unwrap().unwrap();
    s.work_send_back("t", 7000, 60_000).unwrap().unwrap();
    // The holder's attempt number still works.
    assert!(s.work_queue_complete("t", "Loap-3", "uid-l", c.attempts, "fixed", 8000).unwrap().is_some());
}

#[test]
fn a_send_back_with_the_holder_gone_waits_for_that_agent() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("t", 1000)).unwrap();
    let c = claim(&s, "Loap-3", "uid-l").unwrap();
    s.work_submit("t", "Loap-3", "uid-l", c.attempts, "done", 6000).unwrap().unwrap();
    s.work_send_back_waiting("t", 7000).unwrap().unwrap();
    let t = s.work_queue_get("t").unwrap().unwrap();
    assert_eq!((t.state.as_str(), t.target_agent.as_str(), t.target_agent_uid.as_str()), (work_state::OPEN, "Loap-3", "uid-l"));
    assert_eq!(claim(&s, "Loap-3", "uid-l").unwrap().id, "t", "claimable again despite its attempts");
}

#[test]
fn starting_a_task_on_an_agent_claims_it_for_that_agent() {
    let (s, _d) = store();
    s.work_queue_enqueue(&for_agent("t", 1000, "Loap-3", "uid-l")).unwrap();
    s.work_hold("t", 1500).unwrap().unwrap();
    let started = s.work_start_for("t", "Naki", "uid-n", 2000, 60_000).unwrap().unwrap();
    assert_eq!((started.claimed_by.as_str(), started.target_agent.as_str()), ("Naki", "Naki"));
    assert_eq!(started.state, work_state::CLAIMED);
    assert!(s.work_start_for("t", "Loap-3", "uid-l", 2100, 60_000).unwrap().is_none(), "already started");
    assert!(s.work_queue_heartbeat("t", "Naki", "uid-n", started.attempts, 3000, 60_000).unwrap().is_some());
}

#[test]
fn assigning_moves_a_waiting_task_and_only_a_waiting_one() {
    let (s, _d) = store();
    s.work_queue_enqueue(&for_agent("t", 1000, "Loap-3", "uid-l")).unwrap();
    assert!(s.work_assign("t", "", "", 2000).unwrap(), "to anyone");
    assert_eq!(claim(&s, "Naki", "uid-n").unwrap().id, "t");
    assert!(!s.work_assign("t", "Loap-3", "uid-l", 3000).unwrap(), "claimed: not movable");
}

#[test]
fn cancel_reaches_the_new_states_and_retry_reopens_a_failed_task() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("h", 1000)).unwrap();
    s.work_hold("h", 1100).unwrap().unwrap();
    assert!(s.work_queue_cancel("h", "not needed", 1200).unwrap());

    s.work_queue_enqueue(&WorkItem { max_attempts: 1, ..item("f", 1000) }).unwrap();
    let c = claim(&s, "Loap-3", "").unwrap();
    s.work_queue_release("f", "Loap-3", "", c.attempts, "can't", 2000).unwrap().unwrap();
    assert_eq!(s.work_queue_get("f").unwrap().unwrap().state, work_state::FAILED);
    s.work_retry("f", 3000).unwrap().unwrap();
    assert_eq!(claim(&s, "Loap-3", "").unwrap().id, "f");
}

#[test]
fn a_live_holders_lease_is_extended_but_never_shortened_or_moved_to_a_newer_claim() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("t", 1000)).unwrap();
    let c = claim(&s, "Loap-3", "").unwrap(); // expires 65_000
    assert!(!s.work_extend_lease("t", c.attempts, 1000, 1000).unwrap(), "would shorten it");
    assert!(s.work_extend_lease("t", c.attempts, 100_000, 60_000).unwrap());
    assert_eq!(s.work_queue_get("t").unwrap().unwrap().claim_expires, Some(160_000));
    assert!(!s.work_extend_lease("t", c.attempts + 1, 100_000, 120_000).unwrap(), "another attempt's");
}

#[test]
fn card_updates_history_and_reminders_round_trip() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("t", 1000)).unwrap();
    s.work_card_create("t", &NewCard::default(), 1000).unwrap();
    let checklist = vec![ChecklistItem { text: "write it".into(), status: "in_progress".into() }];
    s.work_card_update(
        "t",
        &CardUpdate { note: Some("half way".into()), checklist: Some(checklist.clone()), ..Default::default() },
        2000,
    )
    .unwrap();
    s.work_card_update("t", &CardUpdate { pr_url: Some("https://x/pull/1".into()), ..Default::default() }, 2100).unwrap();
    let card = s.work_board_get("t").unwrap().unwrap().card;
    assert_eq!((card.note.as_str(), card.checklist, card.pr_url.as_str()), ("half way", checklist, "https://x/pull/1"));

    for (at, kind) in [(1000, "created"), (2000, "updated"), (3000, "released")] {
        s.work_event_add(&WorkEvent { work_id: "t".into(), at, actor: "Loap-3".into(), kind: kind.into(), ..Default::default() })
            .unwrap();
    }
    let kinds: Vec<String> = s.work_events("t", 2).unwrap().into_iter().map(|e| e.kind).collect();
    assert_eq!(kinds, ["updated", "released"], "the newest two, oldest first");
    assert!(s.work_recently_released_by("t", "Loap-3", 4000, 3600_000).unwrap());
    assert!(!s.work_recently_released_by("t", "Naki", 4000, 3600_000).unwrap());

    s.work_cards_mark_reminded(&["t".into()], 5000).unwrap();
    assert_eq!(s.work_board_get("t").unwrap().unwrap().card.last_reminded_at, Some(5000));
    assert!(s.work_board_stamp().unwrap() >= 2100);
}

#[test]
fn the_board_shows_unfinished_tasks_and_recently_finished_ones() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("old", 1000)).unwrap();
    s.work_queue_cancel("old", "", 1000).unwrap();
    s.work_queue_enqueue(&item("new", 1000)).unwrap();
    s.work_queue_cancel("new", "", 9000).unwrap();
    s.work_queue_enqueue(&item("open", 500)).unwrap();
    let ids: Vec<String> = s.work_board_list(5000, 100, 10_000).unwrap().into_iter().map(|t| t.item.id).collect();
    assert_eq!(ids, ["new", "open"]);
}

#[test]
fn the_list_limit_is_on_finished_tasks_and_no_unfinished_one_drops_off() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("waiting", 100)).unwrap();
    for i in 0..3 {
        let id = format!("done{i}");
        s.work_queue_enqueue(&item(&id, 1000)).unwrap();
        s.work_queue_cancel(&id, "", 9000 + i).unwrap();
    }
    let ids: Vec<String> = s.work_board_list(5000, 2, 10_000).unwrap().into_iter().map(|t| t.item.id).collect();
    assert_eq!(ids, ["done2", "done1", "waiting"]);
    assert_eq!(s.work_board_count_in(None, 5000, 2).unwrap(), 3);
    let mut need: Vec<String> = s.work_board_need_rows(5000, 2, 10_000).unwrap().into_iter().map(|r| r.id).collect();
    need.sort();
    assert_eq!(need, ["done1", "done2", "waiting"]);
}

#[test]
fn a_change_to_an_unfinished_card_is_in_the_delta_however_many_changed() {
    let (s, _d) = store();
    for (id, at) in [("old", 100i64), ("new", 2000)] {
        s.work_queue_enqueue(&item(id, at)).unwrap();
        s.work_card_create(id, &NewCard { filed_by: "tester".into(), ..Default::default() }, at).unwrap();
    }
    s.conn().lock().unwrap().execute("UPDATE db_work_cards SET updated_at = 3000 WHERE work_id = 'old'", []).unwrap();
    let (delta, _, _) = s.work_board_list_since_in(None, 0, 1500, 1, 4000).unwrap();
    let ids: Vec<&str> = delta.iter().map(|t| t.item.id.as_str()).collect();
    assert_eq!(ids, ["new", "old"], "the card-only change to the older task is not cut by the limit");
}

#[test]
fn history_of_long_finished_tasks_is_pruned() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("t", 1000)).unwrap();
    s.work_queue_cancel("t", "", 1000).unwrap();
    s.work_event_add(&WorkEvent { work_id: "t".into(), at: 1000, kind: "cancelled".into(), ..Default::default() }).unwrap();
    assert_eq!(s.work_events_prune(1000 + EVENTS_RETENTION_MS - 1).unwrap(), 0);
    assert_eq!(s.work_events_prune(1000 + EVENTS_RETENTION_MS + 1).unwrap(), 1);
}

#[test]
fn an_empty_card_made_first_is_filled_when_the_card_is_created() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("t", 1000)).unwrap();
    // A claim or a list got there first.
    let n = s.work_card_ensure("t", 1000).unwrap();
    let card = NewCard { review_required: true, requested_by_kind: requested::OPERATOR.into(), filed_by: "Loap-3".into(), ..Default::default() };
    assert_eq!(s.work_card_create("t", &card, 1100).unwrap(), n, "same number");
    let c = s.work_board_get("t").unwrap().unwrap().card;
    assert!(c.review_required);
    assert_eq!((c.requested_by_kind.as_str(), c.filed_by.as_str()), (requested::OPERATOR, "Loap-3"));
}

#[test]
fn a_task_filed_on_hold_is_never_claimable() {
    let (s, _d) = store();
    s.work_queue_enqueue(&WorkItem { state: work_state::HELD.into(), ..item("h", 1000) }).unwrap();
    assert_eq!(s.work_queue_get("h").unwrap().unwrap().state, work_state::HELD);
    assert!(claim(&s, "Loap-3", "").is_none());
}

#[test]
fn a_task_not_yet_due_is_not_offered_as_next() {
    let (s, _d) = store();
    s.work_queue_enqueue(&WorkItem { not_before: Some(9000), ..for_agent("later", 1000, "Loap-3", "uid-l") }).unwrap();
    s.work_card_ensure("later", 1000).unwrap();
    assert!(s.work_board_waiting_for("Loap-3", "uid-l", 10, 5000).unwrap().is_empty());
    assert_eq!(s.work_board_waiting_for("Loap-3", "uid-l", 10, 9000).unwrap().len(), 1);
}

#[test]
fn an_undelivered_start_is_undone_without_using_an_attempt() {
    let (s, _d) = store();
    s.work_queue_enqueue(&WorkItem { max_attempts: 1, ..for_agent("t", 1000, "Loap-3", "uid-l") }).unwrap();
    s.work_hold("t", 1100).unwrap().unwrap();
    let started = s.work_start_for("t", "Naki", "uid-n", 2000, 60_000).unwrap().unwrap();
    assert!(s.work_unstart("t", "Naki", started.attempts, work_state::HELD, "Loap-3", "uid-l", 2100).unwrap());
    let t = s.work_queue_get("t").unwrap().unwrap();
    assert_eq!((t.state.as_str(), t.attempts, t.target_agent.as_str()), (work_state::HELD, 0, "Loap-3"));
    s.work_unhold("t", 2200).unwrap().unwrap();
    assert_eq!(claim(&s, "Loap-3", "uid-l").unwrap().id, "t", "still claimable: no attempt was burnt");
}

// SPEC_KANBAN_AGENTS_HOLD_AND_UNHOLD_2026_10_22.md §3.2: the holder pauses its task.
#[test]
fn a_holder_pauses_its_task_on_hold_and_gets_its_attempt_back() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("t", 1000)).unwrap();
    let c = claim(&s, "Loap-3", "uid-l").unwrap();
    assert!(s.work_hold_own("t", "Naki", "uid-n", c.attempts, 2000).unwrap().is_none(), "not the holder");
    assert!(s.work_hold_own("t", "Loap-3", "uid-l", c.attempts + 1, 2000).unwrap().is_none(), "stale fence");
    assert!(s.work_hold_own("t", "Loap-3", "uid-l", c.attempts, 2000).unwrap().is_some());
    let t = s.work_queue_get("t").unwrap().unwrap();
    assert_eq!(
        (t.state.as_str(), t.attempts, t.max_attempts, t.claimed_by.as_str(), t.claim_expires),
        (work_state::HELD, 1, 4, "", None),
        "paused, not failed: the attempt doesn't count, and the fence keeps counting"
    );
    assert_eq!((t.target_agent.as_str(), t.target_agent_uid.as_str()), ("Loap-3", "uid-l"), "taken from anyone, it comes back to its holder");
    assert!(claim(&s, "Naki", "uid-n").is_none(), "held: nobody takes it");

    // Reclaimed, the task has a new fence: a late call from the paused claim
    // can't touch the new one.
    let (again, _) = s
        .work_claim_one("t", &ClaimFilter { kind: None, agent_id: "Loap-3".into(), agent_uid: "uid-l".into(), groups: vec![] }, 5000, 60_000)
        .unwrap()
        .unwrap();
    assert_eq!(again.attempts, c.attempts + 1);
    assert!(s.work_submit("t", "Loap-3", "uid-l", c.attempts, "stale", 6000).unwrap().is_none(), "the paused claim's fence is spent");
    assert!(s.work_ask("t", "Loap-3", "uid-l", again.attempts, 6000).unwrap().is_some());
}

#[test]
fn a_paused_group_task_comes_back_to_its_holder_not_the_group() {
    let (s, _d) = store();
    s.work_queue_enqueue(&WorkItem { target_group: "g1".into(), ..item("t", 1000) }).unwrap();
    let f = ClaimFilter { kind: None, agent_id: "Loap-3".into(), agent_uid: "uid-l".into(), groups: vec!["g1".into()] };
    let c = s.work_queue_claim(&f, 5000, 60_000).unwrap().unwrap();
    s.work_hold_own("t", "Loap-3", "uid-l", c.attempts, 6000).unwrap().unwrap();
    s.work_unhold("t", 6100).unwrap().unwrap();
    let t = s.work_queue_get("t").unwrap().unwrap();
    assert_eq!((t.target_agent.as_str(), t.target_agent_uid.as_str(), t.target_group.as_str()), ("Loap-3", "uid-l", ""));
    let other = ClaimFilter { kind: None, agent_id: "Naki".into(), agent_uid: "uid-n".into(), groups: vec!["g1".into()] };
    assert!(s.work_queue_claim(&other, 7000, 60_000).unwrap().is_none(), "another member can't take the paused work");
}

#[test]
fn a_blocked_task_cant_be_paused_and_a_task_for_someone_keeps_its_target() {
    let (s, _d) = store();
    s.work_queue_enqueue(&for_agent("t", 1000, "Loap-3", "uid-l")).unwrap();
    let c = claim(&s, "Loap-3", "uid-l").unwrap();
    s.work_ask("t", "Loap-3", "uid-l", c.attempts, 1500).unwrap().unwrap();
    assert!(s.work_hold_own("t", "Loap-3", "uid-l", c.attempts, 2000).unwrap().is_none(), "its question is the pause");
    s.work_answered("t", 2500, 60_000).unwrap().unwrap();
    s.work_hold_own("t", "Loap-3", "uid-l", c.attempts, 3000).unwrap().unwrap();
    let t = s.work_queue_get("t").unwrap().unwrap();
    assert_eq!((t.target_agent.as_str(), t.target_agent_uid.as_str()), ("Loap-3", "uid-l"));
}

// §3.3: claiming one named task.
fn named(s: &Store, id: &str, agent: &str, uid: &str) -> Option<(WorkItem, String)> {
    let f = ClaimFilter { kind: None, agent_id: agent.into(), agent_uid: uid.into(), groups: vec![] };
    s.work_claim_one(id, &f, 5000, 60_000).unwrap()
}

#[test]
fn a_named_claim_takes_that_task_even_on_hold_and_no_other() {
    let (s, _d) = store();
    s.work_queue_enqueue(&for_agent("first", 1000, "Loap-3", "uid-l")).unwrap();
    s.work_queue_enqueue(&WorkItem { state: work_state::HELD.into(), ..for_agent("later", 2000, "Loap-3", "uid-l") }).unwrap();
    let (t, from) = named(&s, "later", "Loap-3", "uid-l").unwrap();
    assert_eq!((t.id.as_str(), t.state.as_str(), t.attempts, from.as_str()), ("later", work_state::CLAIMED, 1, work_state::HELD));
    assert_eq!(s.work_queue_get("first").unwrap().unwrap().state, work_state::OPEN, "the other task is untouched");
    assert!(named(&s, "later", "Loap-3", "uid-l").is_none(), "already claimed");
    let (t, from) = named(&s, "first", "Loap-3", "uid-l").unwrap();
    assert_eq!((t.id.as_str(), from.as_str()), ("first", work_state::OPEN));
}

#[test]
fn a_named_claim_keeps_the_queues_rules() {
    let (s, _d) = store();
    s.work_queue_enqueue(&for_agent("theirs", 1000, "Naki", "uid-n")).unwrap();
    assert!(named(&s, "theirs", "Loap-3", "uid-l").is_none(), "another agent's task");
    assert!(named(&s, "theirs", "Naki", "uid-other").is_none(), "a UID-addressed task needs that UID");

    s.work_queue_enqueue(&item("first", 1000)).unwrap();
    s.work_queue_enqueue(&item("second", 1100)).unwrap();
    s.work_deps_set("second", &["first".to_string()]).unwrap();
    assert!(named(&s, "second", "Loap-3", "uid-l").is_none(), "it starts after an unfinished task");

    s.work_queue_enqueue(&WorkItem { kind: "repro".into(), ..item("repro", 1250) }).unwrap();
    let review = ClaimFilter { kind: Some("review".into()), agent_id: "Loap-3".into(), agent_uid: "uid-l".into(), groups: vec![] };
    assert!(s.work_claim_one("repro", &review, 5000, 60_000).unwrap().is_none(), "a kind asked for filters a named claim too");
    s.work_queue_enqueue(&WorkItem { not_before: Some(9_999_999), ..item("later", 1300) }).unwrap();
    assert!(named(&s, "later", "Loap-3", "uid-l").is_none(), "not before its time");
    assert!(named(&s, "missing", "Loap-3", "uid-l").is_none());
}

#[test]
fn taking_a_task_back_reopens_it_without_counting_the_attempt_and_fences_the_old_holder() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("t", 1000)).unwrap();
    s.work_card_create("t", &NewCard::default(), 1000).unwrap();
    let c = claim(&s, "Loap-3", "uid-l").unwrap();
    s.work_card_set_question("t", "which branch?", 1500).unwrap();

    // Not a held task: nothing happens.
    s.work_queue_enqueue(&item("w", 1000)).unwrap();
    assert!(s.work_take_back("w", None, "x", 2000).unwrap().is_none());

    let back = s.work_take_back("t", Some(("Naki-2", "uid-n")), "taken back from Loap-3", 2000).unwrap().unwrap();
    assert_eq!((back.state.as_str(), back.claimed_by.as_str(), back.claimed_by_uid.as_str()), (work_state::OPEN, "", ""));
    assert_eq!((back.target_agent.as_str(), back.target_agent_uid.as_str(), back.target_group.as_str()), ("Naki-2", "uid-n", ""));
    assert_eq!((back.attempts, back.max_attempts), (c.attempts, c.max_attempts + 1), "the attempt isn't spent");
    assert_eq!(back.claim_expires, None);
    assert_eq!(back.result, "taken back from Loap-3");
    assert_eq!(s.work_board_get("t").unwrap().unwrap().card.question, "", "its question goes with the claim");
    // The old holder's late calls find nothing to act on.
    assert!(s.work_queue_heartbeat("t", "Loap-3", "uid-l", c.attempts, 3000, 1000).unwrap().is_none());
    assert!(s.work_take_back("t", None, "again", 3000).unwrap().is_none(), "already waiting");
    // The next claim is a new attempt.
    assert_eq!(claim(&s, "Naki-2", "uid-n").unwrap().attempts, c.attempts + 1);

    // Without a retarget, who it is for stays.
    s.work_queue_enqueue(&for_agent("f", 1000, "Loap-3", "uid-l")).unwrap();
    let held = claim(&s, "Loap-3", "uid-l").unwrap();
    assert_eq!(held.id, "f");
    let kept = s.work_take_back("f", None, "r", 4000).unwrap().unwrap();
    assert_eq!((kept.target_agent.as_str(), kept.state.as_str()), ("Loap-3", work_state::OPEN));
}

#[test]
fn a_blocked_task_can_be_completed_or_released_by_its_holder() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("c", 1000)).unwrap();
    s.work_card_create("c", &NewCard::default(), 1000).unwrap();
    let cc = claim(&s, "Loap-3", "uid-l").unwrap();
    assert!(s.work_ask("c", "Loap-3", "uid-l", cc.attempts, 1500).unwrap().is_some());
    assert_eq!(s.work_queue_get("c").unwrap().unwrap().state, work_state::BLOCKED);
    assert!(s.work_queue_complete("c", "Loap-3", "uid-l", cc.attempts, "done", 2000).unwrap().is_some());
    assert_eq!(s.work_queue_get("c").unwrap().unwrap().state, work_state::DONE);

    s.work_queue_enqueue(&item("r", 1000)).unwrap();
    s.work_card_create("r", &NewCard::default(), 1000).unwrap();
    let cr = claim(&s, "Loap-3", "uid-l").unwrap();
    assert_eq!(cr.id, "r");
    s.work_ask("r", "Loap-3", "uid-l", cr.attempts, 1500).unwrap().unwrap();
    s.work_card_set_question("r", "which branch?", 1600).unwrap();
    assert!(s.work_queue_release("r", "Loap-3", "uid-l", cr.attempts, "back", 2000).unwrap().is_some());
    assert_eq!(s.work_queue_get("r").unwrap().unwrap().state, work_state::OPEN);
    assert_eq!(s.work_board_get("r").unwrap().unwrap().card.question, "", "release clears the open question");

    // And a hand-back from blocked clears it too, giving the attempt back.
    let cr2 = claim(&s, "Loap-3", "uid-l").unwrap();
    assert_eq!((cr2.id.as_str(), cr2.attempts), ("r", cr.attempts + 1));
    s.work_ask("r", "Loap-3", "uid-l", cr2.attempts, 2500).unwrap().unwrap();
    s.work_card_set_question("r", "which branch?", 2600).unwrap();
    assert!(s.work_queue_hand_back("r", "Loap-3", "uid-l", cr2.attempts, "outside my seat", 3000).unwrap().is_some());
    assert_eq!(s.work_queue_get("r").unwrap().unwrap().state, work_state::OPEN);
    assert_eq!(s.work_board_get("r").unwrap().unwrap().card.question, "", "hand-back clears the open question");
}

#[test]
fn a_blocked_task_can_be_taken_back_too() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("t", 1000)).unwrap();
    s.work_card_create("t", &NewCard::default(), 1000).unwrap();
    let c = claim(&s, "Loap-3", "").unwrap();
    s.work_ask("t", "Loap-3", "", c.attempts, 1500).unwrap().unwrap();
    assert_eq!(s.work_queue_get("t").unwrap().unwrap().state, work_state::BLOCKED);
    assert!(s.work_take_back("t", None, "r", 2000).unwrap().is_some());
}

#[test]
fn a_task_number_waits_on_an_agent_when_it_is_targeted_or_held_and_not_finished() {
    let (s, _d) = store();
    s.work_queue_enqueue(&for_agent("a", 1000, "loap", "uid-l")).unwrap();
    let a = s.work_card_create("a", &NewCard::default(), 1000).unwrap();
    s.work_queue_enqueue(&for_agent("b", 1000, "other", "uid-o")).unwrap();
    let b = s.work_card_create("b", &NewCard::default(), 1000).unwrap();
    s.work_queue_enqueue(&item("c", 1000)).unwrap();
    let c = s.work_card_create("c", &NewCard::default(), 1000).unwrap();

    assert!(s.work_numbers_waiting_on(&[a], "uid-l", "loap").unwrap(), "targeted at it, by uid");
    assert!(s.work_numbers_waiting_on(&[999, a], "uid-l", "loap").unwrap(), "any of the numbers");
    assert!(!s.work_numbers_waiting_on(&[b], "uid-l", "loap").unwrap(), "another agent's");
    assert!(!s.work_numbers_waiting_on(&[c], "uid-l", "loap").unwrap(), "for anyone: not handed to it");
    assert!(!s.work_numbers_waiting_on(&[], "uid-l", "loap").unwrap());
    assert!(!s.work_numbers_waiting_on(&[999], "uid-l", "loap").unwrap(), "no such task");

    // By name when the task carries no uid.
    s.work_queue_enqueue(&for_agent("d", 1000, "loap", "")).unwrap();
    let d = s.work_card_create("d", &NewCard::default(), 1000).unwrap();
    assert!(s.work_numbers_waiting_on(&[d], "uid-l", "loap").unwrap());
    assert!(!s.work_numbers_waiting_on(&[d], "uid-x", "someone").unwrap());

    // Claimed by it: still its. Finished: no longer.
    let claimed = claim(&s, "other", "uid-o").unwrap();
    let claimed_num = s.work_board_get(&claimed.id).unwrap().unwrap().card.num;
    assert!(s.work_numbers_waiting_on(&[claimed_num], "uid-o", "other").unwrap());
    s.work_queue_cancel(&claimed.id, "no longer needed", 6000).unwrap();
    assert!(!s.work_numbers_waiting_on(&[claimed_num], "uid-o", "other").unwrap(), "cancelled");
}

#[test]
fn a_task_filed_for_an_agent_shortly_before_counts_for_its_filer_only() {
    let (s, _d) = store();
    let filed = WorkItem { created_by: "agenty".into(), created_by_uid: "uid-y".into(), ..for_agent("a", 10_000, "loap", "uid-l") };
    s.work_queue_enqueue(&filed).unwrap();
    s.work_card_create("a", &NewCard::default(), 10_000).unwrap();

    assert!(s.work_filed_for_since("uid-y", "agenty", "uid-l", "loap", 9_000).unwrap());
    assert!(!s.work_filed_for_since("uid-y", "agenty", "uid-l", "loap", 11_000).unwrap(), "filed before the window");
    assert!(!s.work_filed_for_since("uid-z", "someone", "uid-l", "loap", 0).unwrap(), "another sender");
    assert!(!s.work_filed_for_since("uid-y", "agenty", "uid-o", "other", 0).unwrap(), "for another agent");

    // A task filed before uids existed is matched by the filer's name.
    let old = WorkItem { created_by: "agentx".into(), created_by_uid: String::new(), ..for_agent("b", 10_000, "", "uid-o") };
    s.work_queue_enqueue(&old).unwrap();
    assert!(s.work_filed_for_since("", "agentx", "uid-o", "other", 0).unwrap());
    assert!(!s.work_filed_for_since("", "", "uid-o", "other", 0).unwrap(), "an unnamed sender matches nothing");
}


fn event(s: &Store, work_id: &str, at: i64, actor: &str, kind: &str) {
    s.work_event_add(&WorkEvent { work_id: work_id.into(), at, actor: actor.into(), kind: kind.into(), ..Default::default() }).unwrap();
}

#[test]
fn the_task_an_agent_held_at_a_time_is_the_one_it_claimed_and_nothing_had_ended() {
    let (s, _d) = store();
    for id in ["a", "b"] {
        s.work_queue_enqueue(&item(id, 1000)).unwrap();
        s.work_card_create(id, &NewCard::default(), 1000).unwrap();
    }
    event(&s, "a", 2000, "loap", "claimed");
    event(&s, "a", 5000, "loap", "completed");
    event(&s, "b", 6000, "Loap", "claimed");
    assert_eq!(s.work_held_at("loap", 1999).unwrap(), None, "before it claimed anything");
    assert_eq!(s.work_held_at("loap", 2000).unwrap().as_deref(), Some("a"));
    assert_eq!(s.work_held_at("loap", 4999).unwrap().as_deref(), Some("a"));
    assert_eq!(s.work_held_at("loap", 5500).unwrap(), None, "a was completed and b not yet claimed");
    assert_eq!(s.work_held_at("LOAP", 7000).unwrap().as_deref(), Some("b"), "names match without regard to case");
    assert_eq!(s.work_held_at("naki", 7000).unwrap(), None, "another agent's");
    event(&s, "b", 8000, "agentmux", "expired");
    assert_eq!(s.work_held_at("loap", 9000).unwrap(), None, "a lease that expired is not held");
    assert_eq!(s.work_held_at("loap", 7000).unwrap().as_deref(), Some("b"), "but it was, at 7000");
}

fn event_with(s: &Store, work_id: &str, at: i64, actor: &str, kind: &str, body: &str) {
    s.work_event_add(&WorkEvent { work_id: work_id.into(), at, actor: actor.into(), kind: kind.into(), body: body.into(), ..Default::default() }).unwrap();
}

#[test]
fn a_task_the_board_started_or_tracked_for_an_agent_is_that_agents_and_taking_it_back_ends_it() {
    let (s, _d) = store();
    for id in ["a", "b", "c", "d"] {
        s.work_queue_enqueue(&item(id, 1000)).unwrap();
        s.work_card_create(id, &NewCard::default(), 1000).unwrap();
    }
    // The operator started `a` on loap, and began tracking loap's work as `b`: the agent is in the line's text.
    event_with(&s, "a", 2000, "operator", "started", "on loap");
    assert_eq!(s.work_held_at("loap", 2500).unwrap().as_deref(), Some("a"));
    assert_eq!(s.work_held_at("naki", 2500).unwrap(), None, "the operator is not the holder");
    event_with(&s, "a", 3000, "operator", "taken_back", "no longer needed");
    assert_eq!(s.work_held_at("loap", 3500).unwrap(), None, "taken back from the agent");
    event_with(&s, "b", 4000, "operator", "tracked", "loap's work");
    assert_eq!(s.work_held_at("loap", 4500).unwrap().as_deref(), Some("b"));
    event_with(&s, "b", 5000, "operator", "reassigned", "now for naki");
    assert_eq!(s.work_held_at("loap", 5500).unwrap(), None, "given to another agent");
    assert_eq!(s.work_held_at("loap", 4500).unwrap().as_deref(), Some("b"), "but it was loap's before");
    // A lookalike name is not the agent.
    event_with(&s, "c", 6000, "operator", "started", "on loap-3");
    assert_eq!(s.work_held_at("loap", 6500).unwrap(), None);
}

#[test]
fn a_filer_has_filed_since_a_time_only_when_a_task_of_theirs_was_enqueued_then() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("a", 1000)).unwrap();
    s.work_card_create("a", &NewCard { filed_by: "Korp".into(), ..Default::default() }, 1000).unwrap();
    assert!(s.work_card_filed_since("Korp", 0).unwrap());
    assert!(s.work_card_filed_since("Korp", 1000).unwrap(), "a task enqueued at the turn's start counts");
    assert!(!s.work_card_filed_since("Korp", 1001).unwrap(), "one from before the turn does not");
    assert!(!s.work_card_filed_since("Naki-2", 0).unwrap(), "another filer's tasks do not");
}

#[test]
fn a_task_whose_claims_ran_out_after_a_pull_request_merged_is_held_with_the_reason_not_failed() {
    use crate::backend::storage::work_queue::LEASE_EXPIRED_MERGED;
    let (s, _d) = store();
    for id in ["shipped", "dead"] {
        s.work_queue_enqueue(&WorkItem { max_attempts: 1, ..item(id, 1000) }).unwrap();
    }
    assert!(claim(&s, "holder-1", "").is_some());
    assert!(claim(&s, "holder-2", "").is_some());
    s.work_pr_merged("shipped", 2000, 2000).unwrap();
    let (reopened, failed) = s.work_queue_reap(1_000_000).unwrap();
    assert_eq!((reopened, failed), (0, 1), "only the one with no merged pull request is failed");
    let shipped = s.work_queue_get("shipped").unwrap().unwrap();
    assert_eq!((shipped.state.as_str(), shipped.claimed_by.as_str(), shipped.result.as_str()), (work_state::HELD, "", LEASE_EXPIRED_MERGED));
    let dead = s.work_queue_get("dead").unwrap().unwrap();
    assert_eq!(dead.state, work_state::FAILED);
    // Held, it is not handed to the next claim; once the hold is lifted it can be claimed again, once.
    assert!(claim(&s, "holder-3", "").is_none());
    s.work_unhold("shipped", 3000).unwrap().unwrap();
    let again = claim(&s, "holder-3", "").unwrap();
    assert_eq!(again.id, "shipped");
    assert_eq!(again.attempts, shipped.attempts + 1, "the attempt number only goes up: it fences the claim's own calls");
}

#[test]
fn a_task_whose_claims_ran_out_with_work_on_it_but_no_recorded_merge_is_held_not_failed() {
    use crate::backend::storage::work_queue::LEASE_EXPIRED_STARTED;
    let (s, _d) = store();
    let work = [
        ("linked", CardUpdate { pr_url: Some("https://github.com/o/r/pull/7".into()), ..Default::default() }),
        ("noted", CardUpdate { note: Some("half done".into()), ..Default::default() }),
        ("untouched", CardUpdate::default()),
    ];
    for (id, update) in &work {
        s.work_queue_enqueue(&WorkItem { max_attempts: 1, ..item(id, 1000) }).unwrap();
        s.work_card_create(id, &NewCard::default(), 1000).unwrap();
        s.work_card_update(id, update, 1500).unwrap();
    }
    for holder in ["holder-1", "holder-2", "holder-3"] {
        assert!(claim(&s, holder, "").is_some());
    }
    assert_eq!(s.work_queue_reap(1_000_000).unwrap(), (0, 1), "only the untouched one is failed");
    let held = s.work_queue_get("noted").unwrap().unwrap();
    assert_eq!((held.state.as_str(), held.result.as_str()), (work_state::HELD, LEASE_EXPIRED_STARTED));
    // A pull request still open is not abandoned work: the task is in Review with its holder (below).
    assert_eq!(s.work_queue_get("linked").unwrap().unwrap().state, work_state::REVIEW);
    assert_eq!(s.work_queue_get("untouched").unwrap().unwrap().state, work_state::FAILED);
}

fn claimed_with_pr(s: &Store, id: &str, pr: &str) {
    s.work_queue_enqueue(&item(id, 1000)).unwrap();
    s.work_card_create(id, &NewCard::default(), 1000).unwrap();
    s.work_card_update(id, &CardUpdate { pr_url: Some(pr.into()), ..Default::default() }, 1500).unwrap();
}

#[test]
fn a_task_whose_holder_stopped_with_its_pull_request_open_goes_to_review_with_the_holder() {
    let (s, _d) = store();
    claimed_with_pr(&s, "open-pr", "https://github.com/o/r/pull/7");
    s.work_queue_enqueue(&item("plain", 1100)).unwrap();
    let first = claim(&s, "mirin", "uid-m").unwrap();
    assert_eq!(first.id, "open-pr");
    assert_eq!(claim(&s, "korp", "uid-k").unwrap().id, "plain");
    // Both leases run out (the claim above took 60 s from 5000); attempts are left.
    assert_eq!(s.work_queue_reap(1_000_000).unwrap(), (1, 0), "the one with no pull request reopens; the other does not");
    let kept = s.work_queue_get("open-pr").unwrap().unwrap();
    assert_eq!((kept.state.as_str(), kept.claimed_by.as_str(), kept.claimed_by_uid.as_str(), kept.claim_expires), (work_state::REVIEW, "mirin", "uid-m", None));
    assert_eq!(s.work_queue_get("plain").unwrap().unwrap().state, work_state::OPEN);
    // No claim hands it to another agent as new work.
    assert_eq!(claim(&s, "other", "uid-o").unwrap().id, "plain", "only the reopened task is claimable");
    assert!(claim(&s, "other", "uid-o").is_none());
    // A reap again leaves it where it is (the other task, claimed since, is the one that reopens).
    s.work_queue_reap(2_000_000).unwrap();
    assert_eq!(s.work_queue_get("open-pr").unwrap().unwrap().state, work_state::REVIEW);
}

#[test]
fn a_quit_holder_s_claims_follow_the_rules_of_a_run_out_lease() {
    use crate::backend::work_claims::release_claims;
    let (s, _d) = store();
    let mstore = Store::open_in_memory().unwrap();
    claimed_with_pr(&s, "open-pr", "https://github.com/o/r/pull/7");
    s.work_queue_enqueue(&WorkItem { max_attempts: 1, ..item("noted", 1100) }).unwrap();
    s.work_card_create("noted", &NewCard::default(), 1100).unwrap();
    s.work_card_update("noted", &CardUpdate { note: Some("half done".into()), ..Default::default() }, 1500).unwrap();
    s.work_queue_enqueue(&item("theirs", 1200)).unwrap();
    for (agent, uid, id) in [("mirin", "uid-m", "open-pr"), ("mirin", "uid-m", "noted"), ("korp", "uid-k", "theirs")] {
        assert_eq!(claim(&s, agent, uid).unwrap().id, id);
    }

    assert_eq!(release_claims(&s, &mstore, "mirin", Some("uid-m"), "quit", 1_000_000), 2);

    let kept = s.work_queue_get("open-pr").unwrap().unwrap();
    assert_eq!((kept.state.as_str(), kept.claimed_by.as_str()), (work_state::REVIEW, "mirin"));
    let held = s.work_queue_get("noted").unwrap().unwrap();
    assert_eq!((held.state.as_str(), held.result.as_str()), (work_state::HELD, "quit"));
    let history = s.work_events("noted", 10).unwrap();
    assert!(history.iter().any(|e| e.kind == "released" && e.actor == "agentmux" && e.body == "quit"), "{history:?}");
    // Another agent's claim stays, though its lease has run out too.
    assert_eq!(s.work_queue_get("theirs").unwrap().unwrap().state, work_state::CLAIMED);
}

#[test]
fn a_hold_comes_back_with_a_send_back_and_ends_on_a_hand_back_or_a_pause() {
    let (s, _d) = store();
    let line = |id: &str, at: i64, kind: &str, from: &str, to: &str| {
        let ev = WorkEvent { work_id: id.into(), at, actor: "mirin".into(), kind: kind.into(), from_state: from.into(), to_state: to.into(), ..Default::default() };
        s.work_event_add(&ev).unwrap();
    };
    for id in ["sent", "given", "paused"] {
        line(id, 1000, "claimed", "open", "claimed");
    }
    line("sent", 2000, "submitted", "claimed", "review");
    line("sent", 3000, "sent_back", "review", "claimed");
    line("given", 3000, "handed_back", "claimed", "open");
    line("paused", 3000, "held", "claimed", "held");

    assert_eq!(s.work_holds_at("mirin", 3500).unwrap(), vec!["sent".to_string()]);
    // While it waited in Review it was not held.
    assert!(!s.work_holds_at("mirin", 2500).unwrap().contains(&"sent".to_string()));
}

#[test]
fn a_lease_expired_task_can_be_completed_by_its_last_holder() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("w", 1_000)).unwrap();
    let c = s.work_queue_claim(&claim_filter("a1", ""), 1_000, 1_000).unwrap().unwrap();
    assert_eq!(s.work_queue_reap(2_000).unwrap(), (1, 0));

    assert!(s.work_queue_complete("w", "a2", "", c.attempts, "not yours", 3_000).unwrap().is_none());
    assert!(s.work_queue_complete("w", "a1", "", c.attempts, "done", 3_000).unwrap().is_some());
    assert_eq!(s.work_queue_get("w").unwrap().unwrap().state, work_state::DONE);
}

#[test]
fn a_lease_expired_failed_task_can_be_reclaimed_by_its_last_holder() {
    let (s, _d) = store();
    let mut once = item("w", 1_000);
    once.max_attempts = 1;
    s.work_queue_enqueue(&once).unwrap();
    let c = s.work_queue_claim(&claim_filter("a1", ""), 1_000, 1_000).unwrap().unwrap();
    assert_eq!(s.work_queue_reap(2_000).unwrap(), (0, 1), "the only attempt expired");

    assert!(s.work_claim_one("w", &claim_filter("a2", ""), 3_000, 60_000).unwrap().is_none(), "someone else cannot reclaim it");
    let (again, from) = s
        .work_claim_one("w", &claim_filter("a1", ""), 3_000, 60_000)
        .unwrap()
        .expect("the last holder re-claims");
    assert_eq!((from.as_str(), again.state.as_str()), (work_state::FAILED, work_state::CLAIMED));
    assert_eq!(again.attempts, c.attempts + 1, "a new attempt fences the expired claim");
    assert_eq!(again.max_attempts, c.attempts + 1, "the claim got the attempt it needed");
    assert!(s.work_queue_complete("w", "a1", "", again.attempts, "done", 4_000).unwrap().is_some());
}

#[test]
fn a_new_claim_after_expiry_ends_the_last_holders_right_to_finish() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("w", 1_000)).unwrap();
    let first = s.work_queue_claim(&claim_filter("a1", ""), 1_000, 1_000).unwrap().unwrap();
    assert_eq!(s.work_queue_reap(2_000).unwrap(), (1, 0));
    let second = s.work_queue_claim(&claim_filter("a2", ""), 3_000, 60_000).unwrap().unwrap();

    assert!(s.work_queue_complete("w", "a1", "", first.attempts, "stale", 4_000).unwrap().is_none());
    assert!(s.work_queue_complete("w", "a2", "", second.attempts, "done", 4_000).unwrap().is_some());
}

#[test]
fn a_lease_expired_reclaim_still_waits_for_an_unfinished_dependency() {
    let (s, _d) = store();
    for id in ["pre", "dep"] {
        s.work_queue_enqueue(&item(id, 1_000)).unwrap();
        s.work_card_create(id, &NewCard::default(), 1_000).unwrap();
    }
    let (first, _) = s.work_claim_one("dep", &claim_filter("mirin", "uid-m"), 1_000, 1_000).unwrap().unwrap();
    assert_eq!(first.id, "dep");
    assert_eq!(s.work_queue_reap(2_000).unwrap(), (1, 0));
    s.work_deps_set("dep", &["pre".to_string()]).unwrap();

    assert!(
        s.work_claim_one("dep", &claim_filter("mirin", "uid-m"), 3_000, 60_000).unwrap().is_none(),
        "an unfinished prerequisite still gates the expired reclaim"
    );
    s.work_queue_cancel("pre", "done", 3_500).unwrap();
    let again = s.work_claim_one("dep", &claim_filter("mirin", "uid-m"), 4_000, 60_000).unwrap().expect("re-claims once it can run");
    assert_eq!(again.0.attempts, first.attempts + 1);
}

#[test]
fn a_lease_expired_task_submitted_by_its_last_holder_keeps_that_holder_for_review() {
    let (s, _d) = store();
    let mut once = item("w", 1_000);
    once.max_attempts = 1;
    s.work_queue_enqueue(&once).unwrap();
    let first = s.work_queue_claim(&claim_filter("mirin", "uid-m"), 1_000, 1_000).unwrap().unwrap();
    s.work_queue_reap(2_000).unwrap();
    assert_eq!(s.work_queue_get("w").unwrap().unwrap().state, work_state::FAILED);

    assert!(s.work_submit("w", "mirin", "uid-m", first.attempts, "PR #1", 3_000).unwrap().is_some());
    let review = s.work_queue_get("w").unwrap().unwrap();
    assert_eq!(
        (review.state.as_str(), review.claimed_by.as_str(), review.claimed_by_uid.as_str()),
        (work_state::REVIEW, "mirin", "uid-m"),
        "a review task keeps the submitting holder for a send-back"
    );
    assert!(s.work_send_back("w", 4_000, 60_000).unwrap().is_some());
    assert_eq!(s.work_queue_get("w").unwrap().unwrap().claimed_by, "mirin");
}

#[test]
fn a_lease_expired_review_task_can_be_completed_or_reclaimed_by_its_last_holder() {
    let (s, _d) = store();
    claimed_with_pr(&s, "open-pr", "https://github.com/o/r/pull/7");
    let first = claim(&s, "mirin", "uid-m").unwrap();
    s.work_queue_reap(1_000_000).unwrap();
    let kept = s.work_queue_get("open-pr").unwrap().unwrap();
    assert_eq!((kept.state.as_str(), kept.claimed_by.as_str()), (work_state::REVIEW, "mirin"));

    // Another agent cannot finish it; its last holder can, with the expired attempt number.
    assert!(s.work_queue_complete("open-pr", "other", "uid-o", first.attempts, "no", 2_000_000).unwrap().is_none());
    assert!(s.work_queue_complete("open-pr", "mirin", "uid-m", first.attempts, "merged", 2_000_000).unwrap().is_some());
    assert_eq!(s.work_queue_get("open-pr").unwrap().unwrap().state, work_state::DONE);
}

#[test]
fn a_lease_expired_review_task_can_be_reclaimed_by_its_last_holder() {
    let (s, _d) = store();
    claimed_with_pr(&s, "open-pr", "https://github.com/o/r/pull/8");
    let first = claim(&s, "mirin", "uid-m").unwrap();
    s.work_queue_reap(1_000_000).unwrap();
    assert_eq!(s.work_queue_get("open-pr").unwrap().unwrap().state, work_state::REVIEW);

    assert!(s.work_claim_expired("open-pr", &claim_filter("other", "uid-o"), 2_000_000, 60_000).unwrap().is_none());
    let (again, from) = s
        .work_claim_expired("open-pr", &claim_filter("mirin", "uid-m"), 2_000_000, 60_000)
        .unwrap()
        .expect("its last holder re-claims it");
    assert_eq!((from.as_str(), again.state.as_str()), (work_state::REVIEW, work_state::CLAIMED));
    assert_eq!(again.attempts, first.attempts + 1);
    assert!(s.work_queue_complete("open-pr", "mirin", "uid-m", first.attempts, "stale", 3_000_000).unwrap().is_none());
    assert!(s.work_queue_complete("open-pr", "mirin", "uid-m", again.attempts, "merged", 3_000_000).unwrap().is_some());
}

fn claim_filter(agent: &str, uid: &str) -> ClaimFilter {
    ClaimFilter { kind: None, agent_id: agent.into(), agent_uid: uid.into(), groups: vec![] }
}

#[test]
fn a_task_whose_pull_request_closed_unmerged_or_merged_is_not_sent_to_review_by_its_lease() {
    let (s, _d) = store();
    claimed_with_pr(&s, "closed-pr", "https://github.com/o/r/pull/8");
    claimed_with_pr(&s, "merged-pr", "https://github.com/o/r/pull/9");
    assert!(claim(&s, "a", "").is_some());
    assert!(claim(&s, "a", "").is_some());
    {
        let conn = s.conn().lock().unwrap();
        conn.execute("UPDATE db_work_card_prs SET state = 'closed' WHERE work_id = 'closed-pr'", []).unwrap();
        conn.execute("UPDATE db_work_card_prs SET state = 'merged', merged_at = 1900 WHERE work_id = 'merged-pr'", []).unwrap();
    }
    s.work_queue_reap(1_000_000).unwrap();
    assert_eq!(s.work_queue_get("closed-pr").unwrap().unwrap().state, work_state::OPEN);
    assert_eq!(s.work_queue_get("merged-pr").unwrap().unwrap().state, work_state::HELD);
}

#[test]
fn a_task_whose_pull_request_merged_is_not_handed_out_again_when_its_holder_stops() {
    let (s, _d) = store();
    claimed_with_pr(&s, "m", "https://github.com/o/r/pull/9");
    let c = claim(&s, "ada", "uid-a").unwrap();
    assert!(c.attempts < c.max_attempts, "claims are left");
    s.work_pr_merged("m", 2000, 2000).unwrap();
    assert!(s.work_queue_stopped("m", "ada", "uid-a", c.attempts, "agent quit", 6000).unwrap());
    assert_eq!(s.work_queue_get("m").unwrap().unwrap().state, work_state::HELD);
    assert!(claim(&s, "other", "uid-o").is_none());
}

#[test]
fn a_merge_the_task_was_sent_back_after_does_not_hold_it() {
    let (s, _d) = store();
    claimed_with_pr(&s, "m", "https://github.com/o/r/pull/9");
    assert!(claim(&s, "ada", "uid-a").is_some());
    s.work_pr_merged("m", 2000, 2000).unwrap();
    s.conn().lock().unwrap().execute("UPDATE db_work_card_prs SET state = 'merged', merged_at = 2000 WHERE work_id = 'm'", []).unwrap();
    event(&s, "m", 2500, "operator", "sent_back");
    s.work_queue_reap(1_000_000).unwrap();
    assert_eq!(s.work_queue_get("m").unwrap().unwrap().state, work_state::OPEN, "what is left was already said");
}

/// A task with claims left, held because its pull request merged while "ada" had it.
fn held_for_a_merge(s: &Store) {
    claimed_with_pr(s, "m", "https://github.com/o/r/pull/9");
    let c = claim(s, "ada", "uid-a").unwrap();
    s.work_pr_merged("m", 2000, 2000).unwrap();
    s.conn().lock().unwrap().execute("UPDATE db_work_card_prs SET state = 'merged', merged_at = 2000 WHERE work_id = 'm'", []).unwrap();
    assert!(s.work_queue_stopped("m", "ada", "uid-a", c.attempts, "agent quit", 2500).unwrap());
    assert_eq!(s.work_queue_get("m").unwrap().unwrap().state, work_state::HELD);
}

/// Its holder stops again: what is the task's state then?
fn after_the_holder_stops(s: &Store, agent: &str, uid: &str, attempt: i64) -> String {
    assert!(s.work_queue_stopped("m", agent, uid, attempt, "agent quit", 8000).unwrap());
    s.work_queue_get("m").unwrap().unwrap().state
}

#[test]
fn a_hold_somebody_lifted_after_the_merge_does_not_come_back_for_that_merge() {
    let (s, _d) = store();
    held_for_a_merge(&s);
    s.work_unhold("m", 3000).unwrap().unwrap();
    event(&s, "m", 3000, "operator", "unheld");
    let c = claim(&s, "bo", "uid-b").unwrap();
    assert!(c.attempts < c.max_attempts, "claims are left");
    assert_eq!(after_the_holder_stops(&s, "bo", "uid-b", c.attempts), work_state::OPEN);
}

#[test]
fn a_held_task_somebody_started_is_not_held_again_for_the_same_merge() {
    let (s, _d) = store();
    held_for_a_merge(&s);
    let c = s.work_start_for("m", "bo", "uid-b", 3000, 60_000).unwrap().unwrap();
    let started = WorkEvent { work_id: "m".into(), at: 3000, kind: "started".into(), from_state: work_state::HELD.into(), ..Default::default() };
    s.work_event_add(&started).unwrap();
    assert!(c.attempts < c.max_attempts, "claims are left");
    assert_eq!(after_the_holder_stops(&s, "bo", "uid-b", c.attempts), work_state::OPEN);
}

#[test]
fn a_held_task_claimed_by_name_is_still_held_for_its_merge() {
    let (s, _d) = store();
    held_for_a_merge(&s);
    s.work_unhold("m", 3000).unwrap().unwrap();
    let c = claim(&s, "ada", "uid-a").unwrap();
    let by_name = WorkEvent { work_id: "m".into(), at: 3000, kind: "unheld".into(), body: "claimed by name".into(), ..Default::default() };
    s.work_event_add(&by_name).unwrap();
    assert!(c.attempts < c.max_attempts, "claims are left");
    assert_eq!(after_the_holder_stops(&s, "ada", "uid-a", c.attempts), work_state::HELD);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lease_extended_on_a_runtime_worker_is_stored_when_the_call_returns() {
    let (s, dir) = store();
    s.work_queue_enqueue(&item("t", 1000)).unwrap();
    let c = claim(&s, "Loap-3", "").unwrap();
    let s = std::sync::Arc::new(s);
    let writer = s.clone();
    let extended = tokio::spawn(async move { writer.work_extend_lease("t", c.attempts, 100_000, 60_000).unwrap() });
    assert!(extended.await.unwrap());
    // Another connection sees only what is committed.
    let other = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    assert_eq!(other.work_queue_get("t").unwrap().unwrap().claim_expires, Some(160_000));
}
