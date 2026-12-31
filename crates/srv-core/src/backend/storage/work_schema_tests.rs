// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Upgrade tests for the Kanban's schema: a file from each end of the released range, with rows,
//! carried to the current shape; and the forward-compatibility refusal.

use super::*;
use crate::backend::storage::migrations::run_identity_store_schema;
use crate::backend::storage::store::Store;
use crate::migrations::table_exists;
use rusqlite::Connection;
use std::path::{Path, PathBuf};

/// A file that a released build left: the identity store's own schema, then the Kanban tables as
/// that release made them.
fn released(upto: i64) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("identity-store.db");
    let conn = Connection::open(&path).unwrap();
    run_identity_store_schema(&conn).unwrap();
    apply_through(&conn, upto).unwrap();
    (dir, path)
}

fn open(path: &Path) -> Connection {
    Connection::open(path).unwrap()
}

fn columns(conn: &Connection, table: &str) -> Vec<String> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})")).unwrap();
    let rows = stmt.query_map([], |r| r.get::<_, String>(1)).unwrap();
    rows.map(Result::unwrap).collect()
}

fn stored_version(conn: &Connection) -> i64 {
    conn.query_row("SELECT version FROM db_kanban_schema WHERE id = 1", [], |r| r.get(0)).unwrap()
}

/// A queue row: the work queue is the identity store's own schema, so it is written in its
/// released shape whatever the Kanban's is.
fn queue(conn: &Connection, id: &str, state: &str, at: i64) {
    conn.execute(
        "INSERT INTO db_work_queue (id, title, payload, state, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
        rusqlite::params![id, format!("task {id}"), format!("do {id}"), state, at],
    )
    .unwrap();
}

#[test]
fn the_oldest_released_shape_upgrades_with_its_rows_and_the_api_reads_them() {
    // 0.59.36 was the first release with any Kanban table: cards and their history, nothing else.
    let (_dir, path) = released(1);
    {
        let conn = open(&path);
        queue(&conn, "a", "open", 1000);
        queue(&conn, "b", "claimed", 1001);
        queue(&conn, "c", "done", 1002);
        conn.execute_batch(
            r#"INSERT INTO db_work_cards
                 (num, work_id, repo, branch, pr_url, rank, review_required, checklist, question, note,
                  requested_by, requested_by_kind, request_text, filed_by, last_reminded_at, updated_at)
               VALUES
                 (167, 'a', 'acme/app', 'alice/fix', 'https://github.com/acme/app/pull/12', 1.5, 1,
                  '[{"text":"check it","status":"pending"}]', 'why?', 'a note',
                  'the operator', 'human', 'do it', 'alice', 1234, 2000),
                 (168, 'c', 'acme/app', 'alice/other', '', NULL, 0, '[]', '', '',
                  'the operator', 'human', 'done it', 'alice', NULL, 2001);
               INSERT INTO db_work_events (work_id, at, actor, actor_kind, kind, from_state, to_state, body)
               VALUES ('a', 10, 'alice', 'agent', 'created', '', 'open', 'made'),
                      ('b', 11, 'bob', 'agent', 'claimed', 'open', 'claimed', 'took'),
                      ('a', 12, 'alice', 'agent', 'asked', 'claimed', 'blocked', 'q?');"#,
        )
        .unwrap();
        assert!(!table_exists(&conn, "db_boards").unwrap(), "0.59.36 had no boards");
        assert!(!table_exists(&conn, "db_work_spend").unwrap(), "0.59.36 had no token ledger");
        assert!(!columns(&conn, "db_work_cards").contains(&"board_id".to_string()));
    }

    let s = Store::open_identity_store(&path).unwrap();

    // The cards and their history are the same rows, read through the API.
    let a = s.work_board_get("#167").unwrap().expect("card a is still #167");
    assert_eq!(a.item.id, "a");
    assert_eq!((a.card.repo.as_str(), a.card.branch.as_str()), ("acme/app", "alice/fix"));
    assert_eq!(a.card.pr_url, "https://github.com/acme/app/pull/12");
    assert_eq!(a.card.rank, Some(1.5));
    assert!(a.card.review_required);
    assert_eq!(a.card.question, "why?");
    assert_eq!(a.card.note, "a note");
    assert_eq!(a.card.request_text, "do it");
    assert_eq!((a.card.filed_by.as_str(), a.card.last_reminded_at), ("alice", Some(1234)));
    assert_eq!((a.card.board.as_str(), a.card.task_ref.as_str()), ("main", "#167"));
    let c = s.work_board_get("#168").unwrap().expect("card c is still #168");
    assert_eq!((c.item.id.as_str(), c.card.num), ("c", 168));

    let events = s.work_events("a", 10).unwrap();
    assert_eq!(events.len(), 2, "a's history survived: created and asked");
    assert!(events.iter().any(|e| e.kind == "created" && e.body == "made"));
    assert_eq!(s.work_events("b", 10).unwrap()[0].kind, "claimed");

    // The oldest shape had no boards: the upgrade seeds Main, and the cards keep their numbers.
    let boards = s.work_boards_list(true, 1).unwrap();
    assert_eq!(boards.len(), 1);
    assert_eq!((boards[0].slug.as_str(), boards[0].is_default), ("main", true));
    assert_eq!(s.work_board_default().unwrap().slug, "main");

    let conn = open(&path);
    assert_eq!(stored_version(&conn), KANBAN_LOCK_VERSION);
    let (board_id, board_num): (String, i64) = conn
        .query_row("SELECT board_id, board_num FROM db_work_cards WHERE work_id = 'a'", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!((board_id.as_str(), board_num), ("main", 167));
    // Everything a later release added is here now.
    for table in [
        "db_work_deps",
        "db_work_prs",
        "db_work_docs",
        "db_work_media",
        "db_work_ui",
        "db_boards",
        "db_board_events",
        "db_work_card_prs",
        "db_work_pr_unmatched",
        "db_work_spend",
        "db_work_spend_calls",
        "db_work_rounds",
        "db_work_weight",
        "db_work_waste",
        "db_work_closed",
        "db_work_steps",
        "db_factory_gate_marks",
        "db_factory_gate_history",
        "db_factory_watches",
        "db_factory_records",
        "db_factory_changes",
        "db_factory_stage_ops",
        "db_factory_quote_uses",
    ] {
        assert!(table_exists(&conn, table).unwrap(), "{table} is missing after the upgrade");
    }
}

#[test]
fn a_middle_released_shape_keeps_every_row_and_field_it_had() {
    // 0.60.22: boards and per-board numbers exist; stages, PR links, media and the ledger do not.
    let (_dir, path) = released(6);
    {
        let conn = open(&path);
        queue(&conn, "a", "open", 1000);
        queue(&conn, "b", "open", 1001);
        queue(&conn, "c", "done", 1002);
        conn.execute_batch(
            r#"INSERT INTO db_boards
                 (id, slug, name, tier, readable, agents, is_default, archived, next_num, aliases,
                  pending_delete_at, created_by, created_at, updated_at)
               VALUES
                 ('main', 'main', 'Main', 'local', 1, '', 1, 0, 3, '[{"slug":"old-main","until":9999}]',
                  NULL, 'the operator', 1, 2),
                 ('work', 'work', 'Work', 'local', 0, '["alice","bob"]', 0, 0, 2, '',
                  NULL, 'the operator', 3, 4);
               INSERT INTO db_work_cards
                 (num, work_id, repo, branch, pr_url, rank, review_required, checklist, question, note,
                  requested_by, requested_by_kind, request_text, filed_by, last_reminded_at, updated_at,
                  board_id, board_num)
               VALUES
                 (167, 'a', 'acme/app', 'alice/fix', '', 2.5, 1, '[]', '', 'note a',
                  'the operator', 'human', 'do a', 'alice', NULL, 10, 'main', 167),
                 (168, 'b', 'acme/app', 'alice/feature', '', NULL, 0, '[]', 'why?', '',
                  'the operator', 'human', 'do b', 'bob', 5, 11, 'work', 1),
                 (169, 'c', '', '', '', NULL, 0, '[]', '', '',
                  'the operator', 'human', 'do c', 'bob', NULL, 12, 'main', 168);
               INSERT INTO db_board_events (board_id, at, actor, actor_kind, kind, body, detail)
               VALUES ('main', 20, 'alice', 'agent', 'stages', 'set the stages', '{"from":"","to":"x"}'),
                      ('work', 21, 'bob', 'agent', 'created', 'made the board', '');
               INSERT INTO db_work_deps (work_id, after_id) VALUES ('c', 'a');
               INSERT INTO db_work_prs (work_id, merged_at, released_in, released_at, updated_at)
               VALUES ('a', 500, 'v0.60.22', 600, 700);
               INSERT INTO db_work_docs (work_id, path, updated_at)
               VALUES ('a', 'docs/specs/SPEC_X.md', 800);
               INSERT INTO db_work_media
                 (work_id, sha256, name, kind, mime, size, caption, attached_by, attached_by_uid, attempt, at, removed_at, removed_by)
               VALUES ('a', 'abc123', 'shot.png', 'image', 'image/png', 4096, 'the shot', 'alice', 'uid-alice', 2, 900, NULL, ''),
                      ('b', 'def456', 'gone.webm', 'recording', 'video/webm', 8192, '', 'bob', 'uid-bob', 1, 901, 950, 'bob');
               INSERT INTO db_work_ui (work_id, ui_change, no_media_reason, reason_attempt, updated_at)
               VALUES ('a', 1, '', 0, 902),
                      ('b', 0, 'no screenshot', 1, 903);"#,
        )
        .unwrap();
        assert!(!columns(&conn, "db_boards").contains(&"stages".to_string()), "0.60.22 had no stages");
        assert!(!table_exists(&conn, "db_work_card_prs").unwrap());
    }

    let s = Store::open_identity_store(&path).unwrap();
    assert_eq!(s.work_boards_list(true, 1).unwrap().len(), 2, "no board was added or lost");

    let conn = open(&path);
    assert_eq!(stored_version(&conn), KANBAN_LOCK_VERSION);

    // Every row and every field it had is still there, unchanged.
    let boards = |sql: &str| -> Vec<String> {
        let mut stmt = conn.prepare(sql).unwrap();
        let rows = stmt.query_map([], |r| r.get::<_, String>(0)).unwrap();
        rows.map(Result::unwrap).collect()
    };
    assert_eq!(
        boards("SELECT id || '|' || slug || '|' || name || '|' || tier || '|' || readable || '|' || agents || '|' || is_default || '|' || archived || '|' || next_num || '|' || aliases || '|' || created_by || '|' || created_at || '|' || updated_at FROM db_boards ORDER BY id"),
        [
            "main|main|Main|local|1||1|0|3|[{\"slug\":\"old-main\",\"until\":9999}]|the operator|1|2",
            "work|work|Work|local|0|[\"alice\",\"bob\"]|0|0|2||the operator|3|4",
        ]
    );
    assert_eq!(
        boards("SELECT work_id || '|' || board_id || '|' || board_num || '|' || repo || '|' || branch || '|' || COALESCE(rank, '') || '|' || review_required || '|' || question || '|' || note || '|' || requested_by_kind || '|' || request_text || '|' || filed_by || '|' || COALESCE(last_reminded_at, '') || '|' || updated_at FROM db_work_cards ORDER BY num"),
        [
            "a|main|167|acme/app|alice/fix|2.5|1||note a|human|do a|alice||10",
            "b|work|1|acme/app|alice/feature||0|why?||human|do b|bob|5|11",
            "c|main|168||||0|||human|do c|bob||12",
        ]
    );
    assert_eq!(
        boards("SELECT board_id || '|' || at || '|' || actor || '|' || kind || '|' || body || '|' || detail FROM db_board_events ORDER BY id"),
        [
            "main|20|alice|stages|set the stages|{\"from\":\"\",\"to\":\"x\"}",
            "work|21|bob|created|made the board|",
        ]
    );
    assert_eq!(boards("SELECT work_id || '>' || after_id FROM db_work_deps"), ["c>a"]);
    assert_eq!(
        boards("SELECT work_id || '|' || merged_at || '|' || released_in || '|' || released_at || '|' || updated_at FROM db_work_prs"),
        ["a|500|v0.60.22|600|700"]
    );
    assert_eq!(boards("SELECT work_id || '|' || path || '|' || updated_at FROM db_work_docs"), ["a|docs/specs/SPEC_X.md|800"]);
    assert_eq!(
        boards("SELECT work_id || '|' || sha256 || '|' || name || '|' || kind || '|' || mime || '|' || size || '|' || caption || '|' || attached_by || '|' || attached_by_uid || '|' || attempt || '|' || at || '|' || COALESCE(removed_at, '') || '|' || removed_by FROM db_work_media ORDER BY id"),
        [
            "a|abc123|shot.png|image|image/png|4096|the shot|alice|uid-alice|2|900||",
            "b|def456|gone.webm|recording|video/webm|8192||bob|uid-bob|1|901|950|bob",
        ]
    );
    assert_eq!(
        boards("SELECT work_id || '|' || ui_change || '|' || no_media_reason || '|' || reason_attempt || '|' || updated_at FROM db_work_ui ORDER BY work_id"),
        ["a|1||0|902", "b|0|no screenshot|1|903"]
    );

    // The stage columns a later release added read as the default set.
    assert_eq!(
        boards("SELECT COALESCE(stages, '<null>') || '|' || stages_rev FROM db_boards ORDER BY id"),
        ["|0", "|0"]
    );
    // And the tables a later release added are here, empty.
    for table in [
        "db_work_card_prs",
        "db_work_pr_unmatched",
        "db_work_spend",
        "db_work_spend_calls",
        "db_work_closed",
        "db_work_steps",
        "db_factory_gate_marks",
        "db_factory_gate_history",
        "db_factory_watches",
        "db_factory_records",
        "db_factory_changes",
        "db_factory_stage_ops",
        "db_factory_quote_uses",
    ] {
        assert!(table_exists(&conn, table).unwrap(), "{table} is missing after the upgrade");
    }
}

#[test]
fn a_reopen_changes_nothing_and_a_lost_table_is_made_again() {
    let (_dir, path) = released(1);
    {
        let conn = open(&path);
        queue(&conn, "a", "open", 1000);
        conn.execute_batch("INSERT INTO db_work_cards (num, work_id, updated_at) VALUES (7, 'a', 1);").unwrap();
    }
    let s = Store::open_identity_store(&path).unwrap();
    assert_eq!(s.work_board_get("#7").unwrap().unwrap().item.id, "a");
    drop(s);

    // A second open re-asserts every step and finds the file already current: same rows, no new
    // board, nothing renumbered.
    let s = Store::open_identity_store(&path).unwrap();
    assert_eq!(s.work_board_get("#7").unwrap().unwrap().card.num, 7);
    let conn = open(&path);
    assert_eq!(stored_version(&conn), KANBAN_LOCK_VERSION);
    assert_eq!(conn.query_row("SELECT COUNT(*) FROM db_boards", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    drop(conn);

    // The stores' own schema re-creates a table a file lost; so does this one, and the seed that
    // follows it puts the cards back on Main without changing their numbers.
    {
        let conn = open(&path);
        conn.execute_batch("DROP TABLE db_boards;").unwrap();
    }
    let s = Store::open_identity_store(&path).unwrap();
    assert_eq!(s.work_board_get("#7").unwrap().unwrap().card.task_ref, "#7");
    assert_eq!(s.work_boards_list(true, 1).unwrap()[0].slug, "main");
}

#[test]
fn every_current_table_and_column_is_there_after_an_upgrade_from_nothing() {
    let conn = Connection::open_in_memory().unwrap();
    run_identity_store_schema(&conn).unwrap();
    apply(&conn).unwrap();

    let expected: &[(&str, &[&str])] = &[
        ("db_work_cards", &["num", "work_id", "repo", "branch", "pr_url", "rank", "review_required", "checklist", "question", "note", "requested_by", "requested_by_kind", "request_text", "filed_by", "last_reminded_at", "updated_at", "board_id", "board_num"]),
        ("db_work_events", &["id", "work_id", "at", "actor", "actor_kind", "kind", "from_state", "to_state", "body"]),
        ("db_work_deps", &["work_id", "after_id"]),
        ("db_work_prs", &["work_id", "merged_at", "released_in", "released_at", "updated_at"]),
        ("db_work_docs", &["work_id", "path", "updated_at"]),
        ("db_work_media", &["id", "work_id", "sha256", "name", "kind", "mime", "size", "caption", "attached_by", "attached_by_uid", "attempt", "at", "removed_at", "removed_by"]),
        ("db_work_ui", &["work_id", "ui_change", "no_media_reason", "reason_attempt", "updated_at"]),
        ("db_boards", &["id", "slug", "name", "tier", "readable", "agents", "is_default", "archived", "next_num", "aliases", "pending_delete_at", "created_by", "created_at", "updated_at", "stages", "stages_rev"]),
        ("db_board_events", &["id", "board_id", "at", "actor", "actor_kind", "kind", "body", "detail"]),
        ("db_work_card_prs", &["work_id", "repo", "number", "state", "head", "reviews", "checks", "opened_at", "merged_at", "updated_at", "source", "unlinked", "linked_at", "repo_id", "checks_head", "checks_at", "flow_merge", "flow_at", "named_heads", "linked_by"]),
        ("db_work_pr_unmatched", &["repo", "number", "state", "agent_id", "task_ref", "why", "head", "updated_at", "first_seen", "last_seen"]),
        ("db_work_spend", &["work_id", "stage", "agent", "host", "provider", "model", "cause", "basis", "calls", "uncached_input", "cache_read", "cache_write_5m", "cache_write_1h", "output", "reasoning", "first_at", "last_at"]),
        ("db_work_spend_calls", &["zone", "id", "at", "key", "counted"]),
        ("db_work_rounds", &["work_id", "kind", "key", "at"]),
        ("db_work_weight", &["work_id", "tool", "calls", "total", "largest"]),
        ("db_work_waste", &["work_id", "name", "n"]),
        ("db_work_closed", &["work_id", "how", "at"]),
        ("db_work_steps", &["work_id", "at", "step", "waiting", "ended", "who", "rebuilt"]),
        ("db_factory_gate_marks", &["board", "gate", "work_id", "state", "by_agent", "at", "note", "evidence", "head_key", "quote_person", "quote_text", "quote_at"]),
        ("db_factory_gate_history", &["id", "board", "gate", "work_id", "event", "by_agent", "at", "note", "evidence", "attested"]),
        ("db_factory_watches", &["board", "agent", "agent_uid", "on_events", "minutes", "wake", "created_at"]),
        ("db_factory_records", &["board_id", "template", "template_version", "record", "rev", "created_by", "created_at", "updated_at"]),
        ("db_factory_changes", &["id", "board_id", "at", "actor", "actor_kind", "kind", "summary", "patch", "previous", "undone_by"]),
        ("db_factory_stage_ops", &["board", "stage", "held_reason", "wip", "age_limit_s", "enforce", "seat", "by_agent", "at"]),
        ("db_factory_quote_uses", &["quote_person", "quote_at", "quote_text", "board", "gate", "work_id", "at", "head_key", "spent"]),
        ("db_kanban_schema", &["id", "version"]),
    ];
    for (table, want) in expected {
        assert!(table_exists(&conn, table).unwrap(), "{table} is missing");
        assert_eq!(columns(&conn, table), *want, "{table}'s columns");
    }

    let mut stmt = conn.prepare("SELECT name FROM sqlite_master WHERE type = 'index' AND name LIKE 'idx_%'").unwrap();
    let indexes: Vec<String> = stmt.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    for index in [
        "idx_ids_work_events_work",
        "idx_ids_work_events_actor",
        "idx_ids_work_events_kind",
        "idx_ids_work_cards_board_num",
        "idx_ids_work_cards_board",
        "idx_ids_work_deps_after",
        "idx_ids_work_media_work",
        "idx_ids_work_media_sha",
        "idx_ids_board_events_board",
        "idx_work_card_prs_pr",
        "idx_ids_work_spend_calls_at",
        "idx_factory_gate_marks_work",
        "idx_factory_gate_history_gate",
    ] {
        assert!(indexes.iter().any(|i| i == index), "{index} is missing");
    }
    assert_eq!(stored_version(&conn), KANBAN_LOCK_VERSION);

    // Running it again on the current shape changes nothing and fails nothing.
    apply(&conn).unwrap();
    assert_eq!(stored_version(&conn), KANBAN_LOCK_VERSION);
}

#[test]
fn the_steps_are_ordered_and_end_at_the_build_s_version() {
    let versions: Vec<i64> = STEPS.iter().map(|s| s.version).collect();
    assert_eq!(versions, (1..=KANBAN_SCHEMA_VERSION).collect::<Vec<_>>(), "one step per version, in order");
    let releases: Vec<&str> = STEPS.iter().map(|s| s.release).collect();
    assert!(releases.iter().all(|r| !r.is_empty()));
    // Releases are written in release order: the first step's is the oldest, and no two steps
    // claim a release out of turn.
    let parsed: Vec<Vec<u32>> = releases
        .iter()
        .map(|r| r.split('.').map(|p| p.parse().expect("x.y.z")).collect())
        .collect();
    assert!(parsed.windows(2).all(|w| w[0] <= w[1]), "steps follow release order: {releases:?}");
}

#[test]
fn a_file_stamped_newer_is_refused_before_anything_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("identity-store.db");
    {
        let conn = open(&path);
        conn.execute_batch(
            "CREATE TABLE db_kanban_schema (id INTEGER PRIMARY KEY CHECK (id = 1), version INTEGER NOT NULL);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO db_kanban_schema (id, version) VALUES (1, ?1)",
            rusqlite::params![KANBAN_SCHEMA_VERSION + 1],
        )
        .unwrap();
    }

    let err = match Store::open_identity_store(&path) {
        Err(e) => e,
        Ok(_) => panic!("a newer Kanban shape must be refused"),
    };
    match err {
        StoreError::SchemaTooNew { db, found, expected } => {
            assert!(db.contains("kanban"), "{db}");
            assert_eq!((found, expected), (KANBAN_SCHEMA_VERSION + 1, KANBAN_SCHEMA_VERSION));
        }
        other => panic!("expected SchemaTooNew, got {other:?}"),
    }

    // Refused before any write: the identity store's own tables were never created, and the
    // Kanban version is exactly what the newer build left.
    let conn = open(&path);
    assert!(!table_exists(&conn, "db_work_queue").unwrap(), "the identity schema must not run on the refused path");
    assert!(!table_exists(&conn, "db_work_cards").unwrap());
    assert_eq!(stored_version(&conn), KANBAN_SCHEMA_VERSION + 1);
}

#[test]
fn check_before_open_accepts_a_file_at_or_below_the_build_s_shape() {
    let conn = Connection::open_in_memory().unwrap();
    run_identity_store_schema(&conn).unwrap();
    apply_through(&conn, 5).unwrap();
    check_before_open(&conn).expect("an older shape is opened, not refused");
    apply(&conn).unwrap();
    assert_eq!(stored_version(&conn), KANBAN_LOCK_VERSION);
    check_before_open(&conn).expect("the current shape is opened");
}

/// The newest shape 0.60.93 to 0.60.96 know: they refuse a file stamped above it.
const KNOWN_BY_0_60_96: i64 = 17;

/// Every table and index, as the file declares it.
fn declared(conn: &Connection) -> Vec<String> {
    let mut stmt = conn.prepare("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY name").unwrap();
    let rows = stmt.query_map([], |r| r.get::<_, String>(0)).unwrap();
    rows.map(Result::unwrap).collect()
}

/// The stamp 0.60.97 writes on each open.
fn stamp_as_0_60_97(conn: &Connection) {
    conn.execute(
        "INSERT INTO db_kanban_schema (id, version) VALUES (1, 18)
         ON CONFLICT(id) DO UPDATE SET version = MAX(version, excluded.version)",
        [],
    )
    .unwrap();
}

#[test]
fn a_version_gone_back_to_after_this_build_prepared_the_data_still_opens_it() {
    // The automatic rollback: this build prepares the older version's data, then does not answer.
    let (_dir, path) = released(KNOWN_BY_0_60_96);
    Store::open_identity_store(&path).unwrap();
    let conn = open(&path);
    let cols = columns(&conn, "db_work_card_prs");
    assert!(cols.contains(&"named_heads".to_string()) && cols.contains(&"linked_by".to_string()), "the new shape is there");
    assert!(stored_version(&conn) <= KNOWN_BY_0_60_96);
}

#[test]
fn a_file_0_60_97_stamped_is_lowered_however_often_the_two_take_turns() {
    let (_dir, path) = released(18);
    Store::open_identity_store(&path).unwrap();
    let shape = declared(&open(&path));
    for _ in 0..3 {
        let conn = open(&path);
        assert_eq!(stored_version(&conn), KANBAN_LOCK_VERSION);
        stamp_as_0_60_97(&conn);
        assert_eq!(stored_version(&conn), 18);
        drop(conn);
        Store::open_identity_store(&path).unwrap();
        assert_eq!(declared(&open(&path)), shape, "taking turns changes no table");
    }
}

#[test]
fn a_stamp_newer_than_this_build_knows_is_never_lowered_and_stops_the_write() {
    let (_dir, path) = released(KANBAN_SCHEMA_VERSION);
    let conn = open(&path);
    conn.execute("UPDATE db_kanban_schema SET version = ?1", [KANBAN_SCHEMA_VERSION + 1]).unwrap();
    // As if a newer build had stamped it between this build's check and its transaction.
    let refused = run(&conn, KANBAN_SCHEMA_VERSION, KANBAN_LOCK_VERSION);
    assert!(matches!(refused, Err(StoreError::SchemaTooNew { .. })), "{refused:?}");
    assert_eq!(stored_version(&conn), KANBAN_SCHEMA_VERSION + 1);
}

#[test]
fn the_writes_of_0_60_96_work_on_the_new_shape_and_name_no_commit() {
    let (_dir, path) = released(KNOWN_BY_0_60_96);
    Store::open_identity_store(&path).unwrap();
    let conn = open(&path);
    // Its two inserts into the table that gained a column, as it writes them.
    conn.execute_batch(
        "INSERT INTO db_work_card_prs (work_id, repo, number, source, linked_at, repo_id)
         VALUES ('a', 'acme/app', 12, 'holder', 5, NULL);
         INSERT OR IGNORE INTO db_work_card_prs (work_id, repo, number, state, merged_at, updated_at, source, linked_at)
         VALUES ('b', 'acme/app', 13, 'open', NULL, 0, 'holder', 5);",
    )
    .unwrap();
    let mut stmt = conn.prepare("SELECT named_heads, linked_by FROM db_work_card_prs ORDER BY work_id").unwrap();
    let named: Vec<(String, String)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
    assert_eq!(named, [("[]".into(), "".into()), ("[]".into(), "".into())]);
}

#[test]
fn a_step_above_the_lock_only_adds() {
    for step in STEPS.iter().filter(|s| s.version > KANBAN_LOCK_VERSION) {
        for action in step.actions {
            match action {
                Action::Sql(sql) => {
                    for statement in sql.split(';').map(str::trim).filter(|s| !s.is_empty()) {
                        let adds = statement.starts_with("CREATE TABLE IF NOT EXISTS")
                            || statement.starts_with("CREATE INDEX IF NOT EXISTS");
                        assert!(adds && !statement.contains("REFERENCES"), "step {} is not only an addition: {statement}", step.version);
                    }
                }
                Action::Columns(added) => {
                    for column in added.iter() {
                        let takes_old_inserts = !column.contains("NOT NULL") || column.contains("DEFAULT");
                        assert!(column.contains(" ADD COLUMN ") && takes_old_inserts, "step {}: {column}", step.version);
                    }
                }
            }
        }
    }
}

/// Source with each run of white space, and each string continuation, made one space: SQL is often split over lines.
fn one_line(source: &str) -> String {
    source.replace("\\\r\n", " ").replace("\\\n", " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The first statement in `source` that would break once `table` gains a column.
fn breaks_on_a_new_column(source: &str, table: &str) -> Option<String> {
    for lead in ["REPLACE INTO ", "SELECT * FROM ", "INTO "] {
        let written = format!("{lead}{table}");
        for (at, _) in source.match_indices(&written) {
            let rest = &source[at + written.len()..];
            if rest.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
                continue;
            }
            // `INTO table (…)` names its columns; `INTO table VALUES` and `INTO table SELECT` don't.
            if lead != "INTO " || rest.trim_start().starts_with("VALUES") || rest.trim_start().starts_with("SELECT") {
                return Some(written);
            }
        }
    }
    None
}

#[test]
fn a_statement_that_would_break_on_a_new_column_is_found() {
    for bad in ["INSERT OR REPLACE INTO db_x (a) VALUES (1)", "SELECT *\n  FROM db_x", "INSERT INTO db_x\n VALUES (1)", "INSERT INTO db_x \\\n SELECT a FROM y"] {
        assert!(breaks_on_a_new_column(&one_line(bad), "db_x").is_some(), "{bad}");
    }
    for fine in ["INSERT INTO db_x (a) VALUES (1)", "SELECT a FROM db_x", "SELECT * FROM db_x_history"] {
        assert_eq!(breaks_on_a_new_column(&one_line(fine), "db_x"), None, "{fine}");
    }
}

/// This build is the older one for the next step: none of the server's code may rewrite a whole row of a Kanban table,
/// read one by position, or insert into one without naming its columns.
#[test]
fn no_code_depends_on_the_columns_a_kanban_table_has_today() {
    let tables: Vec<&str> = STEPS
        .iter()
        .flat_map(|s| s.actions)
        .filter_map(|a| match a {
            Action::Sql(sql) => Some(*sql),
            Action::Columns(_) => None,
        })
        .flat_map(|sql| sql.split("CREATE TABLE IF NOT EXISTS ").skip(1))
        .map(|rest| rest.split(|c: char| c == '(' || c.is_whitespace()).next().expect("a table name"))
        .collect();
    assert!(tables.contains(&"db_work_card_prs"), "{tables:?}");
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("the crates folder");
    let mut folders = vec![crates.join("srv-core/src"), crates.join("srv/src")];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let name = path.to_string_lossy().into_owned();
            if path.is_dir() {
                folders.push(path);
            } else if name.ends_with(".rs") && !name.ends_with("_tests.rs") {
                let source = one_line(&std::fs::read_to_string(&path).unwrap());
                for table in &tables {
                    assert_eq!(breaks_on_a_new_column(&source, table), None, "{name}");
                }
            }
        }
    }
}
