// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use serde_json::json;

fn store() -> (Store, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    (s, dir)
}

fn record(board: &str, rev: i64) -> FactoryRecord {
    FactoryRecord {
        board_id: board.into(),
        template: "research".into(),
        template_version: 1,
        record: json!({ "stages": [{ "id": "questions", "seat": "researcher" }] }),
        rev,
        created_by: "tess".into(),
        created_at: 100,
        updated_at: 100 + rev,
    }
}

fn change(id: &str, board: &str, at: i64, kind: &str) -> FactoryChange {
    FactoryChange {
        id: id.into(),
        board_id: board.into(),
        at,
        actor: "tess".into(),
        actor_kind: "agent".into(),
        kind: kind.into(),
        summary: format!("{kind} {id}"),
        patch: json!({ "kind": kind }),
        previous: json!({ "stages": null }),
        undone_by: None,
    }
}

#[test]
fn a_board_without_a_record_is_an_ordinary_board() {
    let (s, _dir) = store();
    assert_eq!(s.factory_record_get("nope").unwrap(), None);
    assert!(s.factory_records_list().unwrap().is_empty());
}

#[test]
fn a_record_is_written_read_replaced_and_dropped() {
    let (s, _dir) = store();
    s.factory_record_put(&record("b1", 1)).unwrap();
    assert_eq!(s.factory_record_get("b1").unwrap(), Some(record("b1", 1)));

    // A second write replaces the document and the revision, and keeps who made it and when.
    let mut next = record("b1", 2);
    next.created_by = "someone else".into();
    next.created_at = 999;
    s.factory_record_put(&next).unwrap();
    let got = s.factory_record_get("b1").unwrap().unwrap();
    assert_eq!(got.rev, 2);
    assert_eq!(got.updated_at, 102);
    assert_eq!(got.created_by, "tess");
    assert_eq!(got.created_at, 100);

    s.factory_record_put(&record("b2", 1)).unwrap();
    assert_eq!(s.factory_records_list().unwrap().len(), 2);
    s.factory_record_delete("b1").unwrap();
    assert_eq!(s.factory_record_get("b1").unwrap(), None);
    assert!(s.factory_record_get("b2").unwrap().is_some());
}

#[test]
fn the_ledger_is_newest_first_per_board_and_keeps_what_an_undo_needs() {
    let (s, _dir) = store();
    s.factory_change_add(&change("c1", "b1", 10, "create")).unwrap();
    s.factory_change_add(&change("c2", "b1", 20, "change")).unwrap();
    s.factory_change_add(&change("c3", "b2", 15, "create")).unwrap();
    let ids: Vec<String> = s.factory_changes("b1", 50).unwrap().into_iter().map(|c| c.id).collect();
    assert_eq!(ids, vec!["c2", "c1"]);
    assert_eq!(s.factory_changes("b1", 1).unwrap().len(), 1);

    let one = s.factory_change_get("b1", "c1").unwrap().unwrap();
    assert_eq!(one.previous, json!({ "stages": null }));
    assert_eq!(one.undone_by, None);
    // A change of another board is not found under this one.
    assert_eq!(s.factory_change_get("b1", "c3").unwrap(), None);

    s.factory_change_mark_undone("b1", "c1", "c9").unwrap();
    assert_eq!(s.factory_change_get("b1", "c1").unwrap().unwrap().undone_by.as_deref(), Some("c9"));
}
