// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::work_board::NewCard;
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

/// File a task on `board` (an id; empty is the default) and return its number there.
fn file(s: &Store, id: &str, board: &str) -> i64 {
    s.work_queue_enqueue(&item(id, 1000)).unwrap();
    s.work_card_create(id, &NewCard { board: board.into(), filed_by: "tester".into(), ..Default::default() }, 1000).unwrap()
}

fn edit(name: &str) -> BoardEdit {
    BoardEdit { name: Some(name.into()), ..Default::default() }
}

fn claim(s: &Store, agent: &str) -> Option<WorkItem> {
    let f = ClaimFilter { kind: None, agent_id: agent.into(), agent_uid: String::new(), groups: vec![] };
    s.work_queue_claim(&f, 5000, 60_000).unwrap()
}

#[test]
fn board_sizes_count_open_and_all_tasks_and_change_nothing() {
    let (s, _d) = store();
    assert_eq!(s.work_boards_sizes().unwrap(), BoardSizes { boards: vec![BoardSize { is_default: true, archived: false, open: 0, total: 0 }], unboarded: 0 });
    file(&s, "a", "");
    file(&s, "b", "");
    s.work_queue_cancel("b", "no longer needed", 2000).unwrap();
    let sizes = s.work_boards_sizes().unwrap();
    assert_eq!(sizes.boards, vec![BoardSize { is_default: true, archived: false, open: 1, total: 2 }]);
    // A task filed without a card is counted apart, and reading does not give it one.
    s.work_queue_enqueue(&item("c", 1000)).unwrap();
    assert_eq!(s.work_boards_sizes().unwrap().unboarded, 1);
    assert_eq!(s.work_boards_sizes().unwrap().unboarded, 1);
    // So is a card an older build wrote with no board, and it stays so after reading.
    s.work_queue_enqueue(&item("d", 1000)).unwrap();
    s.conn().lock().unwrap().execute("INSERT INTO db_work_cards (num, work_id, updated_at) VALUES (900, 'd', 1)", []).unwrap();
    assert_eq!(s.work_boards_sizes().unwrap().unboarded, 2);
    assert_eq!(s.work_boards_sizes().unwrap().boards[0].total, 2, "the board's own total does not take it");
}

#[test]
fn a_fresh_store_has_main_as_the_default_board() {
    let (s, _d) = store();
    let boards = s.work_boards_list(true, 1).unwrap();
    assert_eq!(boards.len(), 1);
    assert_eq!((boards[0].slug.as_str(), boards[0].name.as_str()), ("main", "Main"));
    assert!(boards[0].is_default && !boards[0].archived);
}

#[test]
fn renaming_a_board_bumps_its_tasks_for_the_incremental_list() {
    let (s, _d) = store();
    let work = s.work_board_create(&edit("Work"), "t", 1).unwrap();
    file(&s, "w1", &work.id);
    {
        let conn = s.conn().lock().unwrap();
        conn.execute("UPDATE db_work_queue SET updated_at = 1000 WHERE id = 'w1'", []).unwrap();
        conn.execute("UPDATE db_work_cards SET updated_at = 1000 WHERE work_id = 'w1'", []).unwrap();
    }
    let (before, _, _) = s.work_board_list_since_in(Some(&work.id), 0, 1001, 10, 1500).unwrap();
    assert!(before.is_empty(), "unchanged task is not in the delta");
    s.work_board_edit("work", &BoardEdit { slug: Some("job".into()), ..Default::default() }, 2000).unwrap();
    let (after, _, _) = s.work_board_list_since_in(Some(&work.id), 0, 1001, 10, 2000).unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].card.board, "job");
}

#[test]
fn making_another_board_the_default_puts_both_boards_tasks_in_the_incremental_list() {
    let (s, _d) = store();
    let work = s.work_board_create(&edit("Work"), "t", 1).unwrap();
    let other = s.work_board_create(&edit("Other"), "t", 1).unwrap();
    file(&s, "m1", "");
    file(&s, "w1", &work.id);
    file(&s, "o1", &other.id);
    {
        let conn = s.conn().lock().unwrap();
        conn.execute("UPDATE db_work_queue SET updated_at = 1000", []).unwrap();
        conn.execute("UPDATE db_work_cards SET updated_at = 1000", []).unwrap();
    }
    s.work_board_set_default("work", 2000).unwrap();
    let (after, _, _) = s.work_board_list_since_in(None, 0, 1001, 10, 2000).unwrap();
    let mut refs: Vec<(&str, &str)> = after.iter().map(|t| (t.item.id.as_str(), t.card.task_ref.as_str())).collect();
    refs.sort_unstable();
    assert_eq!(refs, [("m1", "main#1"), ("w1", "#1")], "both boards' numbers are written differently now; no other card changed");
}

#[test]
fn a_board_list_names_an_agent_in_any_letter_case() {
    let (s, _d) = store();
    // What a board saved earlier holds is the agent's route name; a claim sends its slug.
    let team = s.work_board_create(&BoardEdit { agents: Some(vec!["Opaz".into()]), ..edit("Team") }, "t", 1).unwrap();
    assert!(team.visible_to("opaz", ""));
    assert!(!team.visible_to("opaz-2", ""), "another agent's slug is still another agent");
    file(&s, "t1", &team.id);
    assert_eq!(claim(&s, "opaz").map(|t| t.id).as_deref(), Some("t1"));
}

#[test]
fn a_board_keeps_its_latest_history_lines_and_loses_them_with_the_board() {
    let (s, _d) = store();
    let line = |n: i64| BoardEvent {
        at: n,
        actor: "agentx".into(),
        actor_kind: "agent".into(),
        kind: "stages".into(),
        body: format!("line {n}"),
        detail: String::new(),
    };
    for n in 1..=(BOARD_EVENTS_KEPT + 5) {
        s.work_board_event_add("main", &line(n)).unwrap();
    }
    let kept = s.work_board_events("main", 100).unwrap();
    assert_eq!(kept.len() as i64, BOARD_EVENTS_KEPT);
    assert_eq!(kept[0].body, format!("line {}", BOARD_EVENTS_KEPT + 5));
    assert_eq!(s.work_board_events("main", 3).unwrap().len(), 3);

    let team = s.work_board_create(&edit("Team"), "tester", 10).unwrap();
    s.work_board_event_add(&team.id, &line(1)).unwrap();
    assert_eq!(s.work_board_events(&team.id, 5).unwrap().len(), 1);
    s.work_board_archive(&team.id, true, 11).unwrap();
    s.work_board_delete(&team.id, 12).unwrap();
    assert!(s.work_board_events(&team.id, 5).unwrap().is_empty());
    assert_eq!(s.work_board_events("main", 100).unwrap().len() as i64, BOARD_EVENTS_KEPT);
}

#[test]
fn today_s_cards_keep_their_numbers_when_the_schema_first_runs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("identity-store.db");
    // A store from before boards: cards numbered 1..=3 (with a gap), and no db_boards table.
    {
        let s = Store::open_identity_store(&path).unwrap();
        for id in ["a", "b", "c"] {
            s.work_queue_enqueue(&item(id, 1000)).unwrap();
        }
        let conn = s.conn().lock().unwrap();
        conn.execute_batch(
            "DROP TABLE db_boards;
             DELETE FROM db_work_cards;
             INSERT INTO db_work_cards (num, work_id, updated_at) VALUES (167, 'a', 1), (168, 'b', 1), (200, 'c', 1);",
        )
        .unwrap();
    }
    let s = Store::open_identity_store(&path).unwrap();
    assert_eq!(s.work_board_get("b").unwrap().map(|t| t.card.num), Some(168), "a number is not changed");
    assert_eq!(s.work_board_get("#168").unwrap().unwrap().item.id, "b");
    assert_eq!(s.work_board_get("main#200").unwrap().unwrap().item.id, "c");
    assert_eq!(file(&s, "d", ""), 201, "the next number follows the highest");
}

#[test]
fn numbers_are_counted_per_board() {
    let (s, _d) = store();
    let work = s.work_board_create(&edit("Work"), "tester", 10).unwrap();
    assert_eq!(work.slug, "work");
    assert_eq!(file(&s, "m1", ""), 1);
    assert_eq!(file(&s, "w1", &work.id), 1);
    assert_eq!(file(&s, "w2", &work.id), 2);
    assert_eq!(file(&s, "m2", ""), 2);
    // A bare number is the default board's; another board's task needs its slug.
    assert_eq!(s.work_board_get("#2").unwrap().unwrap().item.id, "m2");
    assert_eq!(s.work_board_get("work#2").unwrap().unwrap().item.id, "w2");
    assert_eq!(s.work_board_get("WORK#1").unwrap().unwrap().item.id, "w1");
    assert!(s.work_board_get("nope#1").unwrap().is_none());
    let w2 = s.work_board_get("w2").unwrap().unwrap();
    assert_eq!((w2.card.board.as_str(), w2.card.task_ref.as_str()), ("work", "work#2"));
    assert_eq!(s.work_board_get("m2").unwrap().unwrap().card.task_ref, "#2");
}

#[test]
fn a_new_default_board_takes_the_bare_numbers() {
    let (s, _d) = store();
    let work = s.work_board_create(&edit("Work"), "tester", 10).unwrap();
    file(&s, "m1", "");
    file(&s, "w1", &work.id);
    s.work_board_set_default("work", 20).unwrap();
    assert_eq!(s.work_board_get("#1").unwrap().unwrap().item.id, "w1");
    assert_eq!(s.work_board_get("main#1").unwrap().unwrap().item.id, "m1");
    assert_eq!(s.work_board_get("m1").unwrap().unwrap().card.task_ref, "main#1", "the old default prints its slug");
    assert_eq!(file(&s, "w2", ""), 2, "a filing that names no board goes to the new default");
}

#[test]
fn slugs_are_made_from_names_and_kept_unique() {
    let (s, _d) = store();
    assert_eq!(s.work_board_create(&edit("Client X!"), "t", 1).unwrap().slug, "client-x");
    assert_eq!(s.work_board_create(&edit("client x"), "t", 1).unwrap().slug, "client-x-2");
    assert_eq!(s.work_board_create(&edit("Main"), "t", 1).unwrap().slug, "main-2");
    assert!(matches!(
        s.work_board_create(&BoardEdit { name: Some("A".into()), slug: Some("client-x".into()), ..Default::default() }, "t", 1),
        Err(BoardError::Refused(_))
    ));
    assert!(matches!(s.work_board_create(&BoardEdit { name: Some("A".into()), slug: Some("all".into()), ..Default::default() }, "t", 1), Err(BoardError::Refused(_))));
    assert!(matches!(s.work_board_create(&edit("  "), "t", 1), Err(BoardError::Refused(_))));
    assert!(matches!(s.work_board_create(&BoardEdit { tier: Some("lan".into()), ..edit("Shared") }, "t", 1), Err(BoardError::Refused(_))));
}

#[test]
fn a_changed_slug_keeps_working_as_an_alias_for_ninety_days() {
    let (s, _d) = store();
    // The real clock: a lookup by ref checks an alias against it.
    let t0 = now_ms_clock();
    let b = s.work_board_create(&edit("Work"), "t", t0).unwrap();
    file(&s, "w1", &b.id);
    let renamed = s.work_board_edit("work", &BoardEdit { slug: Some("job".into()), name: Some("The job".into()), ..Default::default() }, t0 + 1000).unwrap();
    assert_eq!((renamed.slug.as_str(), renamed.name.as_str()), ("job", "The job"));
    assert_eq!(s.work_board_get("job#1").unwrap().unwrap().item.id, "w1");
    assert_eq!(s.work_board_get("work#1").unwrap().unwrap().item.id, "w1", "the old slug still works");
    assert!(s.work_board_resolve(Some("The job"), t0 + 1000).is_ok(), "and so does the display name");
    // The old slug is not free for another board while its alias lives, and is after.
    assert!(s.work_board_create(&BoardEdit { slug: Some("work".into()), ..edit("Other") }, "t", t0 + 3000).is_err());
    assert!(s.work_board_create(&BoardEdit { slug: Some("work".into()), ..edit("Other") }, "t", t0 + 1000 + ALIAS_MS + 1).is_ok());
    // Main's slug is what bare refs rest on.
    assert!(s.work_board_edit("main", &BoardEdit { slug: Some("home".into()), ..Default::default() }, 5).is_err());
    assert_eq!(s.work_board_edit("main", &edit("Everything"), 5).unwrap().slug, "main");
}

#[test]
fn a_claim_takes_the_default_board_first_and_skips_archived_and_unlisted_boards() {
    let (s, _d) = store();
    let work = s.work_board_create(&edit("Work"), "t", 1).unwrap();
    let team = s.work_board_create(&BoardEdit { agents: Some(vec!["agentx".into()]), ..edit("Team") }, "t", 1).unwrap();
    file(&s, "w", &work.id);
    file(&s, "t", &team.id);
    file(&s, "m", "");
    assert_eq!(claim(&s, "naki-2").unwrap().id, "m", "the default board goes first on a tie");
    assert_eq!(claim(&s, "naki-2").unwrap().id, "w");
    assert!(claim(&s, "naki-2").is_none(), "the Team board's list leaves naki-2 out");
    assert_eq!(claim(&s, "agentx").unwrap().id, "t");
    // Archived: read-only.
    file(&s, "w2", &work.id);
    s.work_board_archive("work", true, 10).unwrap();
    assert!(claim(&s, "naki-2").is_none());
    s.work_board_archive("work", false, 11).unwrap();
    assert_eq!(claim(&s, "naki-2").unwrap().id, "w2");
}

#[test]
fn a_claim_can_be_limited_to_one_board() {
    let (s, _d) = store();
    let work = s.work_board_create(&edit("Work"), "t", 1).unwrap();
    file(&s, "m", "");
    file(&s, "w", &work.id);
    let f = ClaimFilter { kind: None, agent_id: "naki-2".into(), agent_uid: String::new(), groups: vec!["g".into()] };
    let got = s.work_queue_claim_in(&f, Some(&work.id), 5000, 60_000, None).unwrap().unwrap();
    assert_eq!(got.id, "w");
}

#[test]
fn the_default_board_cannot_be_archived_or_deleted_and_only_archived_boards_go() {
    let (s, _d) = store();
    assert!(s.work_board_archive("main", true, 1).is_err());
    assert!(s.work_board_delete("main", 1).is_err());
    let b = s.work_board_create(&edit("Scratch"), "t", 1).unwrap();
    assert!(s.work_board_delete("scratch", 2).is_err(), "not archived");
    s.work_board_archive("scratch", true, 3).unwrap();
    assert!(s.work_board_set_default("scratch", 4).is_err(), "an archived board can't be the default");
    // Empty: gone now.
    assert_eq!(s.work_board_delete("scratch", 5).unwrap(), Deletion::Deleted);
    assert_eq!(s.work_boards_list(true, 6).unwrap().len(), 1);
    // With tasks: a countdown with a veto.
    let b2 = s.work_board_create(&edit("Old"), "t", 10).unwrap();
    file(&s, "o1", &b2.id);
    s.work_board_archive("old", true, 11).unwrap();
    let Deletion::Pending { at, tasks, in_progress } = s.work_board_delete("old", 20).unwrap() else { panic!("a board with a task waits") };
    assert_eq!((tasks, in_progress.len()), (1, 0));
    // Reading the boards, as opening the Kanban does, never finishes a delete.
    assert!(s.work_boards_list(true, at + 1).unwrap().iter().any(|b| b.slug == "old"));
    assert_eq!(at, 20 + DELETE_COUNTDOWN_MS);
    assert!(s.work_boards_finish_deletes(at - 1).unwrap().is_empty());
    s.work_board_cancel_delete("old", at - 1).unwrap();
    assert!(s.work_boards_finish_deletes(at + 1).unwrap().is_empty(), "the veto stands");
    s.work_board_delete("old", 100).unwrap();
    assert_eq!(s.work_boards_finish_deletes(100 + DELETE_COUNTDOWN_MS).unwrap(), vec!["old".to_string()]);
    assert!(s.work_board_get("o1").unwrap().is_none(), "its tasks go with it");
    assert!(s.work_queue_get("o1").unwrap().is_none());
    let _ = b;
}

#[test]
fn a_task_moves_with_a_new_number_and_a_trail_on_both_sides() {
    let (s, _d) = store();
    let work = s.work_board_create(&edit("Work"), "t", 1).unwrap();
    file(&s, "m1", "");
    file(&s, "m2", "");
    file(&s, "w1", &work.id);
    let moved = s.work_task_move("#2", "work", "mover", false, 50).unwrap();
    assert_eq!((moved.from_ref.as_str(), moved.to_ref.as_str(), moved.num), ("#2", "work#2", 2));
    let new = s.work_board_get("work#2").unwrap().unwrap();
    assert_eq!(new.item.title, "task m2");
    assert_eq!(new.item.state, "open");
    let old = s.work_board_get("m2").unwrap().unwrap();
    assert_eq!(old.item.state, "done");
    assert_eq!(old.item.result, "Moved to work#2");
    let trail = |id: &str| s.work_events(id, 10).unwrap().into_iter().filter(|e| e.kind == "moved").map(|e| e.body).collect::<Vec<_>>();
    assert_eq!(trail(&new.item.id), vec!["moved from #2 by mover".to_string()]);
    assert_eq!(trail("m2"), vec!["moved to work#2 by mover".to_string()]);
    assert!(s.work_task_move("work#2", "work", "x", false, 51).is_err(), "already there");
    assert!(s.work_task_move("m2", "main", "x", false, 51).is_err(), "a finished task does not move");
}

#[test]
fn a_moved_task_takes_its_history_pull_requests_and_tokens_with_it() {
    let (s, _d) = store();
    s.work_board_create(&edit("Work"), "t", 1).unwrap();
    file(&s, "a", "");
    let recorded = [
        ("db_work_prs", "INSERT INTO db_work_prs (work_id, merged_at) VALUES ('a', 1200)"),
        ("db_work_card_prs", "INSERT INTO db_work_card_prs (work_id, repo, number) VALUES ('a', 'o/r', 7)"),
        (
            "db_work_spend",
            "INSERT INTO db_work_spend (work_id, stage, agent, host, provider, model, cause, basis, first_at, last_at)
             VALUES ('a', 's', 'n', 'h', 'p', 'm', 'c', 'b', 1, 1)",
        ),
        ("db_work_rounds", "INSERT INTO db_work_rounds (work_id, kind, key, at) VALUES ('a', 'k', '1', 1)"),
        ("db_work_weight", "INSERT INTO db_work_weight (work_id, tool) VALUES ('a', 'Bash')"),
        ("db_work_waste", "INSERT INTO db_work_waste (work_id, name, n) VALUES ('a', 'w', 1)"),
        ("db_work_closed", "INSERT INTO db_work_closed (work_id, how, at) VALUES ('a', 'failed', 1)"),
        ("db_work_steps", "INSERT INTO db_work_steps (work_id, at, step) VALUES ('a', 1, 'backlog')"),
    ];
    {
        let conn = s.conn().lock().unwrap();
        conn.execute(
            "INSERT INTO db_work_events (work_id, at, actor, actor_kind, kind, body) VALUES ('a', 1100, 'n', 'agent', 'handed_back', 'not mine')",
            [],
        )
        .unwrap();
        for (_, insert) in &recorded {
            conn.execute(insert, []).unwrap();
        }
    }
    let moved = s.work_task_move("#1", "work", "mover", false, 50).unwrap();
    for (table, _) in &recorded {
        let on: String = s.conn().lock().unwrap().query_row(&format!("SELECT work_id FROM {table}"), [], |r| r.get(0)).unwrap();
        assert_eq!(on, moved.id, "{table}");
    }
    let kinds = |id: &str| s.work_events(id, 10).unwrap().into_iter().map(|e| e.kind).collect::<Vec<_>>();
    assert!(kinds(&moved.id).contains(&"handed_back".to_string()), "{:?}", kinds(&moved.id));
    assert_eq!(kinds("a"), ["moved"], "the closed card keeps only where it went");
}

#[test]
fn a_moved_task_keeps_the_job_incident_it_was_filed_for() {
    let (s, _d) = store();
    s.work_board_create(&edit("Work"), "t", 1).unwrap();
    file(&s, "a", "");
    let incident = crate::backend::storage::job_incidents::JobIncident {
        id: "i".into(),
        job_id: "j".into(),
        first_run_id: "r".into(),
        last_run_id: "r".into(),
        failures: 1,
        ..Default::default()
    };
    assert!(s.job_incident_open(&incident).unwrap());
    s.job_incident_set_task("i", "a", 1).unwrap();
    let moved = s.work_task_move("#1", "work", "mover", false, 50).unwrap();
    let kept = s.job_incident_open_for("j").unwrap().unwrap();
    assert_eq!((kept.work_id, kept.task_num), (moved.id, None), "#1 is not its number on the other board");
}

#[test]
fn a_claimed_task_or_one_with_dependencies_does_not_move_until_asked() {
    let (s, _d) = store();
    let work = s.work_board_create(&edit("Work"), "t", 1).unwrap();
    file(&s, "a", "");
    file(&s, "b", "");
    assert_eq!(claim(&s, "naki-2").unwrap().id, "a");
    let why = s.work_task_move("#1", "work", "x", false, 9).unwrap_err().to_string();
    assert!(why.contains("release it or finish it"), "{why}");
    // b starts after a: either one has an edge.
    s.work_queue_enqueue_after(&item("c", 1000), &["b".to_string()]).unwrap();
    s.work_card_create("c", &NewCard::default(), 1000).unwrap();
    let why = s.work_task_move("#2", "work", "x", false, 9).unwrap_err().to_string();
    assert!(why.contains("dependencies") && why.contains("#3"), "{why}");
    let moved = s.work_task_move("#2", "work", "x", true, 9).unwrap();
    assert_eq!(moved.dropped_deps, vec!["#3".to_string()]);
    let _ = work;
}

#[test]
fn a_moved_task_loses_a_target_the_board_does_not_list() {
    let (s, _d) = store();
    let team = s.work_board_create(&BoardEdit { agents: Some(vec!["agentx".into()]), ..edit("Team") }, "t", 1).unwrap();
    s.work_queue_enqueue(&WorkItem { target_agent: "naki-2".into(), ..item("a", 1000) }).unwrap();
    s.work_card_create("a", &NewCard::default(), 1000).unwrap();
    let moved = s.work_task_move("#1", "team", "x", false, 9).unwrap();
    assert!(moved.target_cleared);
    assert_eq!(s.work_queue_get(&moved.id).unwrap().unwrap().target_agent, "");
    let _ = team;
}

#[test]
fn an_archived_board_takes_no_moves() {
    let (s, _d) = store();
    s.work_board_create(&edit("Old"), "t", 1).unwrap();
    s.work_board_archive("old", true, 2).unwrap();
    file(&s, "a", "");
    assert!(s.work_task_move("#1", "old", "x", false, 9).is_err());
}

#[test]
fn refs_parse() {
    assert_eq!(parse_ref("#168"), Some((None, 168)));
    assert_eq!(parse_ref("168"), Some((None, 168)));
    assert_eq!(parse_ref("work#12"), Some((Some("work".into()), 12)));
    assert_eq!(parse_ref(" Client-X#3 "), Some((Some("client-x".into()), 3)));
    assert_eq!(parse_ref("work#"), None);
    assert_eq!(parse_ref("a b#1"), None);
    assert_eq!(parse_ref("3f2a9c10-aaaa-bbbb-cccc-000000000000"), None);
}

#[test]
fn a_dependency_is_shown_by_its_number_on_its_board() {
    let (s, _d) = store();
    let work = s.work_board_create(&edit("Work"), "t", 1).unwrap();
    // Cards on Main first, so the store's own keys and the boards' numbers no longer agree.
    file(&s, "m1", "");
    file(&s, "m2", "");
    file(&s, "w1", &work.id);
    s.work_queue_enqueue_after(&item("w2", 1000), &["w1".to_string()]).unwrap();
    s.work_card_create("w2", &NewCard { board: work.id.clone(), ..Default::default() }, 1000).unwrap();
    let w2 = s.work_board_get("work#2").unwrap().unwrap();
    let after = &w2.card.after[0];
    assert_eq!((after.num, after.board.as_str(), after.task_ref.as_str(), after.label().as_str()), (1, "work", "work#1", "work#1"));
    let w1 = s.work_board_get("work#1").unwrap().unwrap();
    assert_eq!(w1.card.followers[0].task_ref, "work#2");
    // On the default board a dependency is a bare number.
    s.work_queue_enqueue_after(&item("m3", 1000), &["m1".to_string()]).unwrap();
    s.work_card_create("m3", &NewCard::default(), 1000).unwrap();
    assert_eq!(s.work_board_get("#3").unwrap().unwrap().card.after[0].label(), "#1");
}

#[test]
fn a_dependency_cannot_be_set_across_boards() {
    let (s, _d) = store();
    let work = s.work_board_create(&edit("Work"), "t", 1).unwrap();
    file(&s, "m1", "");
    file(&s, "w1", &work.id);
    file(&s, "w2", &work.id);
    let why = s.work_deps_set("w1", &["m1".to_string()]).unwrap().expect("refused");
    assert!(why.contains("own board"), "{why}");
    assert_eq!(s.work_deps_of("w1").unwrap().len(), 0, "nothing was written");
    assert_eq!(s.work_deps_set("w1", &["w2".to_string()]).unwrap(), None, "the same board is fine");
}

#[test]
fn deleting_main_does_not_bring_it_back_as_a_second_default() {
    let (s, d) = store();
    let work = s.work_board_create(&edit("Work"), "t", 1).unwrap();
    s.work_board_set_default("work", 2).unwrap();
    s.work_board_archive("main", true, 3).unwrap();
    s.work_board_delete("main", 4).unwrap();
    drop(s);
    let s = Store::open_identity_store(&d.path().join("identity-store.db")).unwrap();
    let boards = s.work_boards_list(true, 5).unwrap();
    assert_eq!(boards.iter().map(|b| b.slug.as_str()).collect::<Vec<_>>(), ["work"]);
    assert!(boards[0].is_default);
    assert_eq!(s.work_board_default().unwrap().id, work.id);
}

#[test]
fn a_card_an_older_build_adds_after_main_was_deleted_goes_on_the_default_board() {
    let (s, _d) = store();
    let work = s.work_board_create(&edit("Work"), "t", 1).unwrap();
    s.work_board_set_default("work", 2).unwrap();
    s.work_board_archive("main", true, 3).unwrap();
    s.work_board_delete("main", 4).unwrap();
    // A card with no board, as an older build writes it.
    s.work_queue_enqueue(&item("old", 1000)).unwrap();
    s.conn().lock().unwrap().execute("INSERT INTO db_work_cards (num, work_id, updated_at) VALUES (900, 'old', 1)", []).unwrap();
    let t = s.work_board_get("old").unwrap().expect("found, and numbered");
    assert_eq!((t.card.board.as_str(), t.card.num, t.card.task_ref.as_str()), ("work", 1, "#1"));
    assert_eq!(t.card.board_id, work.id);
}


#[test]
fn a_task_with_no_card_follows_the_default_boards_agent_list() {
    let (s, _d) = store();
    s.work_board_edit("main", &BoardEdit { agents: Some(vec!["agentx".into()]), ..Default::default() }, 2).unwrap();
    // Enqueued by an older build: no card yet.
    s.work_queue_enqueue(&item("old", 1000)).unwrap();
    assert!(claim(&s, "naki-2").is_none(), "Main's list leaves naki-2 out");
    let state: String = s.conn().lock().unwrap().query_row("SELECT state FROM db_work_queue WHERE id = 'old'", [], |r| r.get(0)).unwrap();
    assert_eq!(state, work_state::OPEN, "and nothing was handed out");
    assert_eq!(claim(&s, "agentx").unwrap().id, "old");
}

#[test]
fn waiting_tasks_leave_out_boards_the_agent_cannot_see_and_archived_ones() {
    let (s, _d) = store();
    let work = s.work_board_create(&edit("Work"), "t", 1).unwrap();
    let team = s.work_board_create(&BoardEdit { agents: Some(vec!["agentx".into()]), ..edit("Team") }, "t", 1).unwrap();
    for (id, board) in [("m", ""), ("w", work.id.as_str()), ("t", team.id.as_str())] {
        let mut it = item(id, 1000);
        it.target_agent = "naki-2".into();
        s.work_queue_enqueue(&it).unwrap();
        s.work_card_create(id, &NewCard { board: board.into(), filed_by: "tester".into(), ..Default::default() }, 1000).unwrap();
    }
    let ids = |s: &Store, who: &str| -> Vec<String> {
        let mut v: Vec<String> = s.work_board_waiting_for(who, "", 10, 5000).unwrap().into_iter().map(|t| t.item.id).collect();
        v.sort();
        v
    };
    assert_eq!(ids(&s, "naki-2"), ["m", "w"], "the Team list leaves naki-2 out");
    s.work_board_archive("work", true, 10).unwrap();
    assert_eq!(ids(&s, "naki-2"), ["m"], "an archived board's tasks can't be claimed, so no reminder names them");
}


fn merged_set() -> serde_json::Value {
    serde_json::json!({
        "version": 1,
        "stages": [
            { "id": "backlog", "name": "Backlog", "colour": "grey", "takes": ["backlog", "specd"] },
            { "id": "doing", "name": "  Doing ", "colour": "magenta", "takes": ["research", "progress"] },
            { "id": "needs", "name": "Needs you", "colour": "amber", "takes": ["needs"] },
            { "id": "review", "name": "Review", "colour": "yellow", "takes": ["review"] },
            { "id": "done", "name": "Done", "colour": "green", "takes": ["merged", "released"] }
        ]
    })
}

fn stages_edit(set: serde_json::Value) -> BoardEdit {
    BoardEdit { stages: Some(set), ..Default::default() }
}

#[test]
fn a_board_starts_with_the_default_stages() {
    let (s, _d) = store();
    let main = s.work_board_resolve(Some("main"), 1).unwrap();
    assert_eq!((main.stages.as_str(), main.stages_rev), ("", 0));
}

#[test]
fn a_stage_set_is_kept_cleaned_and_survives_a_reopen() {
    let (s, d) = store();
    let b = s.work_board_edit("main", &stages_edit(merged_set()), 5).unwrap();
    assert_eq!(b.stages_rev, 1);
    let set = crate::backend::storage::work_board_stages::parse_stored(&b.stages).unwrap();
    assert_eq!(set.stages.len(), 5);
    assert_eq!(set.stages[1].name, "Doing", "names are trimmed");
    assert_eq!(set.stages[1].colour, "active", "a hue name is kept as its role name");
    assert!(!b.stages.contains("magenta"), "{}", b.stages);
    drop(s);
    let s = Store::open_identity_store(&d.path().join("identity-store.db")).unwrap();
    let again = s.work_board_resolve(Some("main"), 6).unwrap();
    assert_eq!((again.stages, again.stages_rev), (b.stages, 1));
}

#[test]
fn a_set_that_breaks_a_rule_is_refused_with_the_reasons_and_nothing_is_written() {
    let (s, _d) = store();
    let mut bad = merged_set();
    bad["stages"][4]["takes"] = serde_json::json!(["merged"]);
    let Err(BoardError::Refused(why)) = s.work_board_edit("main", &stages_edit(bad), 5) else { panic!("should be refused") };
    assert!(why.contains("no stage shows released"), "{why}");
    let main = s.work_board_resolve(Some("main"), 6).unwrap();
    assert_eq!((main.stages.as_str(), main.stages_rev), ("", 0));
    let Err(BoardError::Refused(why)) = s.work_board_edit("main", &stages_edit(serde_json::json!({ "stages": "x" })), 7) else { panic!("should be refused") };
    assert!(why.contains("not a stage set"), "{why}");
}

#[test]
fn a_stale_revision_is_refused_and_the_current_one_is_accepted() {
    let (s, _d) = store();
    s.work_board_edit("main", &stages_edit(merged_set()), 5).unwrap();
    let stale = BoardEdit { stages_rev: Some(0), ..stages_edit(merged_set()) };
    let Err(BoardError::Refused(why)) = s.work_board_edit("main", &stale, 6) else { panic!("should be refused") };
    assert!(why.contains("changed since you read them (now revision 1)"), "{why}");
    // The refusal says what the stages are now, and which revision to send, so a retry needs no separate read.
    assert!(why.contains(r#""id":"doing""#) && why.contains(r#""colour":"active""#), "{why}");
    assert!(why.contains("send it with stages_rev 1"), "{why}");
    let stale_default = BoardEdit { stages_rev: Some(5), ..stages_edit(merged_set()) };
    let (s2, _d2) = store();
    let Err(BoardError::Refused(why2)) = s2.work_board_edit("main", &stale_default, 6) else { panic!("should be refused") };
    assert!(why2.contains("now revision 0") && why2.contains(r#""id":"backlog""#), "a board with no set of its own says the default: {why2}");
    let current = BoardEdit { stages_rev: Some(1), ..stages_edit(merged_set()) };
    assert_eq!(s.work_board_edit("main", &current, 7).unwrap().stages_rev, 2);
}

#[test]
fn a_reset_clears_the_stages_and_counts_as_a_change() {
    let (s, _d) = store();
    s.work_board_edit("main", &stages_edit(merged_set()), 5).unwrap();
    let b = s.work_board_edit("main", &BoardEdit { stages_reset: true, ..Default::default() }, 6).unwrap();
    assert_eq!((b.stages.as_str(), b.stages_rev), ("", 2));
    let both = BoardEdit { stages_reset: true, ..stages_edit(merged_set()) };
    assert!(matches!(s.work_board_edit("main", &both, 7), Err(BoardError::Refused(_))));
}

#[test]
fn an_edit_that_names_no_stages_leaves_them_and_their_revision() {
    let (s, _d) = store();
    s.work_board_edit("main", &stages_edit(merged_set()), 5).unwrap();
    let b = s.work_board_edit("main", &edit("Everything"), 6).unwrap();
    assert_eq!((b.name.as_str(), b.stages_rev), ("Everything", 1));
    assert!(!b.stages.is_empty());
}

#[test]
fn an_archived_board_keeps_its_stages_and_refuses_to_change_them() {
    let (s, _d) = store();
    s.work_board_create(&edit("Old"), "t", 1).unwrap();
    s.work_board_edit("old", &stages_edit(merged_set()), 2).unwrap();
    s.work_board_archive("old", true, 3).unwrap();
    let Err(BoardError::Refused(why)) = s.work_board_edit("old", &stages_edit(merged_set()), 4) else { panic!("should be refused") };
    assert!(why.contains("archived"), "{why}");
    assert!(s.work_board_edit("old", &BoardEdit { stages_reset: true, ..Default::default() }, 5).is_err());
    assert!(!s.work_board_resolve(Some("old"), 6).unwrap().stages.is_empty());
}

#[test]
fn each_board_has_its_own_stages() {
    let (s, _d) = store();
    s.work_board_create(&edit("Client"), "t", 1).unwrap();
    s.work_board_edit("client", &stages_edit(merged_set()), 2).unwrap();
    assert!(s.work_board_resolve(Some("main"), 3).unwrap().stages.is_empty());
    assert!(!s.work_board_resolve(Some("client"), 3).unwrap().stages.is_empty());
}
