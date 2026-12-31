// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Changing, retiring, undoing and exporting a factory: a patch is one change set, undo puts the stage set back and
// archives the board it created, an undo is refused when a created agent has been used, and an exported plan makes
// the same factory again.

use serde_json::{json, Value};

use super::{change, export, retire, undo, BoardRequest, ChangeRequest, UndoRequest};
use crate::backend::storage::work_board_stages as stages;
use crate::backend::storage::work_queue::{work_state, WorkItem};
use crate::server::app_api::factory_setup::{create, ledger, CreateRequest};
use crate::server::app_api::kanban::Actor;
use crate::server::tests::test_state;
use crate::server::AppState;
use agentmux_common::time::now_ms;

fn make(state: &AppState, who: &Actor, template: &str, name: &str) -> (String, String) {
    let req = CreateRequest { template: Some(template.into()), name: Some(name.into()), staff: Some("none".into()), ..Default::default() };
    let out = create(state, who, req).unwrap_or_else(|e| panic!("{}", e.text()));
    (out["board"]["slug"].as_str().unwrap().to_string(), out["change_set"].as_str().unwrap().to_string())
}

fn patch(board: &str, p: Value) -> ChangeRequest {
    ChangeRequest { board: board.into(), patch: p, stages_rev: None }
}

fn undo_req(board: &str, id: &str) -> UndoRequest {
    UndoRequest { board: board.into(), change_set: id.into() }
}

fn board(state: &AppState, slug: &str) -> crate::backend::storage::work_boards::Board {
    state.work_store.work_board_resolve(Some(slug), now_ms()).unwrap()
}

#[tokio::test]
async fn a_patch_is_one_change_set_that_moves_the_stage_set_and_the_record() {
    let state = test_state();
    let tess = Actor::agent("tess");
    let (slug, _) = make(&state, &tess, "software", "Ship it");
    let before = board(&state, &slug);

    let out = change(&state, &tess, patch(&slug, json!({ "limits": { "progress": { "wip": 2, "enforce": true } } }))).unwrap();
    assert_eq!(out["ok"], true);
    assert_eq!(out["rev"], 2);
    // A limit changes the record and leaves the stage set alone (so no stage revision is spent).
    assert_eq!(board(&state, &slug).stages_rev, before.stages_rev);
    let rec = state.work_store.factory_record_get(&before.id).unwrap().unwrap();
    let progress = rec.record["stages"].as_array().unwrap().iter().find(|s| s["id"] == "progress").unwrap().clone();
    assert_eq!((progress["wip"].clone(), progress["enforce"].clone()), (json!(2), json!(true)));

    // A new stage set goes through the board's own stage rules and revision.
    let stages_patch = json!({ "stages": [
        { "id": "todo", "name": "To do", "colour": "muted", "takes": ["backlog", "research", "specd"] },
        { "id": "needs", "name": "Needs a person", "colour": "attention", "takes": ["needs"] },
        { "id": "doing", "name": "Doing", "colour": "active", "takes": ["progress", "review"] },
        { "id": "done", "name": "Done", "colour": "done", "takes": ["merged", "released"] }
    ] });
    let mut bad = stages_patch.clone();
    bad["stages"][0]["takes"] = json!(["backlog"]);
    let err = change(&state, &tess, patch(&slug, bad)).unwrap_err();
    assert!(err.message.contains("nothing was written") && err.reasons.iter().any(|r| r.contains("no stage shows research")), "{err:?}");

    let out = change(&state, &tess, patch(&slug, stages_patch)).unwrap_or_else(|e| panic!("{}", e.text()));
    assert_eq!(out["rev"], 3);
    let after = board(&state, &slug);
    assert_eq!(after.stages_rev, before.stages_rev + 1);
    assert_eq!(stages::parse_stored(&after.stages).unwrap().stages.len(), 4);
}

#[tokio::test]
async fn a_change_and_its_undo_set_what_is_enforced_and_leave_what_they_do_not_name() {
    let state = test_state();
    let tess = Actor::agent("tess");
    let (slug, _) = make(&state, &tess, "software", "Ship it");
    let id = board(&state, &slug).id;
    let enforced = || state.work_store.factory_stage_get(&id, "progress").unwrap().map(|o| o.rules()).unwrap_or_default();
    let before = enforced();
    // Set outside the plan, as a `wip` call does.
    state.work_store.factory_stage_put_seat(&id, "progress", "night-shift", "tess", now_ms()).unwrap();

    let changed = change(&state, &tess, patch(&slug, json!({ "limits": { "progress": { "wip": 2, "enforce": true } } }))).unwrap();
    let now_has = enforced();
    assert_eq!((now_has.wip, now_has.enforce, now_has.seat.as_str()), (Some(2), true, "night-shift"));

    undo(&state, &tess, undo_req(&slug, changed["change_set"].as_str().unwrap())).unwrap_or_else(|e| panic!("{}", e.text()));
    let back = enforced();
    assert_eq!((back.wip, back.enforce, back.seat.as_str()), (before.wip, before.enforce, "night-shift"));
}

#[tokio::test]
async fn an_undo_is_refused_when_a_limit_it_would_put_back_was_edited_since() {
    let state = test_state();
    let tess = Actor::agent("tess");
    let (slug, _) = make(&state, &tess, "software", "Ship it");
    let id = board(&state, &slug).id;
    let enforced = || state.work_store.factory_stage_get(&id, "progress").unwrap().map(|o| o.rules()).unwrap_or_default();
    let changed = change(&state, &tess, patch(&slug, json!({ "limits": { "progress": { "wip": 4, "enforce": true } } }))).unwrap();
    // As a later `wip` call does.
    let mut later = enforced();
    later.wip = Some(9);
    state.work_store.factory_stage_set_rules(&id, "progress", &later, "tess", now_ms()).unwrap();

    let refused = undo(&state, &tess, undo_req(&slug, changed["change_set"].as_str().unwrap())).err().expect("refused");
    assert!(refused.text().contains("wip"), "{}", refused.text());
    assert_eq!(enforced(), later);
}

#[tokio::test]
async fn a_change_with_a_stale_stage_revision_is_refused() {
    let state = test_state();
    let tess = Actor::agent("tess");
    let (slug, _) = make(&state, &tess, "blank", "Plain");
    let stale = ChangeRequest { board: slug.clone(), patch: json!({ "name": "Other" }), stages_rev: Some(board(&state, &slug).stages_rev + 5) };
    assert!(change(&state, &tess, stale).unwrap_err().message.contains("changed since you read them"));
    assert_eq!(board(&state, &slug).name, "Plain");
}

#[tokio::test]
async fn undo_puts_the_previous_stage_set_back_and_a_later_change_goes_with_it() {
    let state = test_state();
    let tess = Actor::agent("tess");
    let (slug, _) = make(&state, &tess, "blank", "Plain");
    let id = board(&state, &slug).id;
    let two = change(&state, &tess, patch(&slug, json!({ "name": "Renamed", "limits": { "doing": { "wip": 4 } } }))).unwrap();
    let two_id = two["change_set"].as_str().unwrap().to_string();
    assert_eq!(board(&state, &slug).name, "Renamed");

    // Undoing the change alone restores its name and limits and leaves the factory standing.
    let out = undo(&state, &tess, undo_req(&slug, &two_id)).unwrap();
    assert_eq!(out["restored"].as_array().unwrap().len(), 1);
    assert_eq!(board(&state, &slug).name, "Plain");
    let rec = state.work_store.factory_record_get(&id).unwrap().unwrap();
    let doing = rec.record["stages"].as_array().unwrap().iter().find(|s| s["id"] == "doing").unwrap().clone();
    assert!(doing["wip"].is_null());
    assert!(!board(&state, &slug).archived);

    // It can't be undone twice, and an undo can't be undone.
    assert!(undo(&state, &tess, undo_req(&slug, &two_id)).unwrap_err().message.contains("already undone"));
    let undo_id = out["change_set"].as_str().unwrap();
    assert!(undo(&state, &tess, undo_req(&slug, undo_id)).unwrap_err().message.contains("can't be undone"));

    // The ledger shows both, newest first, with the undone one marked.
    let led = ledger(&state, &tess, &slug).unwrap();
    let kinds: Vec<&str> = led["changes"].as_array().unwrap().iter().map(|c| c["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, vec!["undo", "change", "create"]);
    assert_eq!(led["changes"][1]["undone"], true);
    assert_eq!(led["changes"][2]["undoable"], true);
}

#[tokio::test]
async fn undoing_the_creation_restores_the_default_stages_and_archives_the_board() {
    let state = test_state();
    let tess = Actor::agent("tess");
    let (slug, created) = make(&state, &tess, "research", "Reports");
    let id = board(&state, &slug).id;
    assert_eq!(stages::parse_stored(&board(&state, &slug).stages).unwrap().stages.len(), 8);

    // A change after the creation is undone with it.
    change(&state, &tess, patch(&slug, json!({ "limits": { "writing": { "wip": 1 } } }))).unwrap();
    let out = undo(&state, &tess, undo_req(&slug, &created)).unwrap();
    assert_eq!(out["restored"].as_array().unwrap().len(), 2);
    assert_eq!(out["archived"], true);

    let after = board(&state, &slug);
    assert!(after.archived, "the board it created is archived");
    assert!(after.stages.trim().is_empty() || stages::parse_stored(&after.stages).unwrap().stages.len() == 8, "the stage set is back to the default eight");
    assert!(state.work_store.factory_record_get(&id).unwrap().is_none(), "the board is an ordinary board again");
    // The ledger stays.
    assert_eq!(state.work_store.factory_changes(&id, 10).unwrap().len(), 3);
}

#[tokio::test]
async fn an_undo_that_would_remove_a_used_agent_is_refused_with_the_safe_part() {
    let state = test_state();
    let tess = Actor::agent("tess");
    let (slug, created) = make(&state, &tess, "blank", "Plain");
    let id = board(&state, &slug).id;
    let later = change(&state, &tess, patch(&slug, json!({ "name": "Later" }))).unwrap()["change_set"].as_str().unwrap().to_string();

    // The factory created an agent, and a task has been aimed at it since.
    let mut rec = state.work_store.factory_record_get(&id).unwrap().unwrap();
    rec.record["created_agents"] = json!([{ "id": "scribe-1", "uid": "" }]);
    state.work_store.factory_record_put(&rec).unwrap();
    let item = WorkItem {
        id: "task-for-scribe".into(),
        title: "t".into(),
        payload: "do it".into(),
        kind: String::new(),
        target_agent: "scribe-1".into(),
        target_group: String::new(),
        priority: 0,
        state: work_state::OPEN.into(),
        claimed_by: String::new(),
        target_agent_uid: String::new(),
        claimed_by_uid: String::new(),
        claim_expires: None,
        attempts: 0,
        max_attempts: 3,
        created_by: "tess".into(),
        created_by_uid: String::new(),
        created_at: now_ms(),
        updated_at: now_ms(),
        not_before: None,
        result: String::new(),
    };
    state.work_store.work_queue_enqueue(&item).unwrap();

    assert_eq!(super::used_agents(&state, &rec), vec!["scribe-1".to_string()]);
    let err = undo(&state, &tess, undo_req(&slug, &created)).unwrap_err();
    assert!(err.message.contains("has been used"), "{err:?}");
    assert!(err.reasons.iter().any(|r| r.contains("scribe-1")), "{:?}", err.reasons);
    assert!(err.reasons.iter().any(|r| r.contains(&later)), "the safe part is named: {:?}", err.reasons);
    assert!(!board(&state, &slug).archived, "nothing was undone");

    // The safe part goes through: undoing only what came after the creation.
    undo(&state, &tess, undo_req(&slug, &later)).unwrap();
    assert_eq!(board(&state, &slug).name, "Plain");
}

#[tokio::test]
async fn retire_archives_the_board_and_undo_brings_it_back() {
    let state = test_state();
    let tess = Actor::agent("tess");
    let (slug, _) = make(&state, &tess, "support", "Help desk");
    let out = retire(&state, &tess, &slug).unwrap();
    assert!(board(&state, &slug).archived);
    assert!(retire(&state, &tess, &slug).unwrap_err().message.contains("already retired"));
    assert!(change(&state, &tess, patch(&slug, json!({ "name": "X" }))).unwrap_err().message.contains("retired"));

    undo(&state, &tess, undo_req(&slug, out["change_set"].as_str().unwrap())).unwrap();
    assert!(!board(&state, &slug).archived);
}

#[tokio::test]
async fn an_exported_plan_shows_the_seat_and_limit_in_force() {
    let state = test_state();
    let tess = Actor::agent("tess");
    let (slug, _) = make(&state, &tess, "software", "Live");
    let id = board(&state, &slug).id;
    // As `Factory wip` writes them: the stage's own row, not the record.
    state.work_store.factory_stage_wip(&id, "progress", Some(3), None, true, "tess", now_ms()).unwrap();
    state.work_store.factory_stage_put_seat(&id, "progress", "reviewer", "tess", now_ms()).unwrap();
    let exported = export(&state, &tess, &slug).unwrap();
    let progress = exported["plan"]["stages"].as_array().unwrap().iter().find(|s| s["id"] == "progress").unwrap().clone();
    assert_eq!((progress["wip"].clone(), progress["seat"].clone()), (json!(3), json!("reviewer")));
}

#[tokio::test]
async fn an_export_with_a_limit_no_plan_allows_still_makes_a_factory() {
    let state = test_state();
    let tess = Actor::agent("tess");
    let (slug, _) = make(&state, &tess, "software", "Over");
    let id = board(&state, &slug).id;
    // A seat no worker of the plan has and a limit of 0, both of which `Factory wip` accepts.
    state.work_store.factory_stage_wip(&id, "progress", Some(0), None, false, "tess", now_ms()).unwrap();
    state.work_store.factory_stage_put_seat(&id, "progress", "night-shift", "tess", now_ms()).unwrap();
    let exported = export(&state, &tess, &slug).unwrap();
    let live = exported["live"].as_array().unwrap().iter().find(|s| s["id"] == "progress").unwrap().clone();
    assert_eq!((live["wip"].clone(), live["seat"].clone()), (json!(0), json!("night-shift")));

    let req = CreateRequest { plan: Some(exported["plan"].clone()), name: Some("Copy".into()), staff: Some("none".into()), ..Default::default() };
    create(&state, &tess, req).unwrap_or_else(|e| panic!("{}", e.text()));
}

#[tokio::test]
async fn history_does_not_list_a_check_that_stayed_the_same() {
    let state = test_state();
    let tess = Actor::agent("tess");
    let (slug, _) = make(&state, &tess, "software", "Checks");
    let id = board(&state, &slug).id;
    // Label, who and the rest left out, as a hand-written patch does.
    let gates = json!([{ "id": "sign-off", "after": "review" }]);
    change(&state, &tess, patch(&slug, json!({ "gates": gates }))).unwrap_or_else(|e| panic!("{}", e.text()));
    let out = change(&state, &tess, patch(&slug, json!({ "name": "Renamed", "gates": gates }))).unwrap_or_else(|e| panic!("{}", e.text()));
    let line = state.work_store.factory_change_get(&id, out["change_set"].as_str().unwrap()).unwrap().unwrap();
    assert!(!line.summary.contains("check"), "{}", line.summary);
}

#[tokio::test]
async fn an_exported_plan_makes_the_same_factory_again() {
    let state = test_state();
    let tess = Actor::agent("tess");
    let (slug, _) = make(&state, &tess, "software", "Original");
    change(&state, &tess, patch(&slug, json!({ "limits": { "review": { "wip": 2 } } }))).unwrap();
    let exported = export(&state, &tess, &slug).unwrap();

    let req = CreateRequest { plan: Some(exported["plan"].clone()), name: Some("Copy".into()), staff: Some("none".into()), ..Default::default() };
    let out = create(&state, &tess, req).unwrap_or_else(|e| panic!("{}", e.text()));
    let copy_slug = out["board"]["slug"].as_str().unwrap().to_string();
    let again = export(&state, &tess, &copy_slug).unwrap();

    let (a, b) = (&exported["plan"], &again["plan"]);
    assert_eq!(a["stages"], b["stages"]);
    assert_eq!(a["gates"], b["gates"]);
    assert_eq!(a["workers"], b["workers"]);
    assert_eq!(a["edges"], b["edges"]);
    assert_eq!(stages::parse_stored(&board(&state, &slug).stages).unwrap(), stages::parse_stored(&board(&state, &copy_slug).stages).unwrap());
}

#[tokio::test]
async fn an_ordinary_board_has_no_factory_to_change_retire_undo_or_export() {
    let state = test_state();
    let tess = Actor::agent("tess");
    for err in [
        change(&state, &tess, patch("main", json!({ "name": "x" }))).unwrap_err(),
        retire(&state, &tess, "main").unwrap_err(),
        undo(&state, &tess, undo_req("main", "x")).unwrap_err(),
        export(&state, &tess, "main").unwrap_err(),
    ] {
        assert!(err.message.contains("has no factory"), "{err:?}");
    }
    let _ = BoardRequest::default();
}

#[tokio::test]
async fn an_agent_the_board_hides_from_it_cannot_change_the_factory() {
    let state = test_state();
    let owner = Actor::agent("tess");
    let req = CreateRequest { template: Some("blank".into()), agents: Some(vec!["tess".into()]), staff: Some("none".into()), ..Default::default() };
    let slug = create(&state, &owner, req).unwrap()["board"]["slug"].as_str().unwrap().to_string();
    let other = Actor::agent("other");
    assert!(change(&state, &other, patch(&slug, json!({ "name": "Mine" }))).unwrap_err().message.contains("no board named"));
    assert!(retire(&state, &other, &slug).is_err());
    assert!(export(&state, &other, &slug).is_err());
}

#[tokio::test]
async fn undoing_a_limits_only_change_leaves_a_stage_edit_made_after_it() {
    let state = test_state();
    let tess = Actor::agent("tess");
    let (slug, _) = make(&state, &tess, "blank", "Plain");
    let limits = change(&state, &tess, patch(&slug, json!({ "limits": { "doing": { "wip": 4 } } }))).unwrap()["change_set"].as_str().unwrap().to_string();

    // A stage is renamed afterwards, as the person does in the pane.
    let b = board(&state, &slug);
    let mut set = stages::parse_stored(&b.stages).unwrap();
    set.stages[0].name = "Edited".to_string();
    let edit = crate::backend::storage::work_boards::BoardEdit { stages: Some(serde_json::to_value(&set).unwrap()), stages_rev: Some(b.stages_rev), ..Default::default() };
    state.work_store.work_board_edit(&b.id, &edit, now_ms()).unwrap();

    undo(&state, &tess, undo_req(&slug, &limits)).unwrap_or_else(|e| panic!("{}", e.text()));
    let after = stages::parse_stored(&board(&state, &slug).stages).unwrap();
    assert_eq!(after.stages[0].name, "Edited", "the change set touched only the limits, so the stage edit stays");
    let rec = state.work_store.factory_record_get(&b.id).unwrap().unwrap();
    let doing = rec.record["stages"].as_array().unwrap().iter().find(|s| s["id"] == "doing").unwrap().clone();
    assert!(doing["wip"].is_null(), "the limit is back to what it was");
}

/** A patch that replaces the stage set wholesale (four stages covering every source). */
fn four_stage_patch() -> Value {
    json!({ "stages": [
        { "id": "todo", "name": "To do", "colour": "muted", "takes": ["backlog", "research", "specd"] },
        { "id": "needs", "name": "Needs a person", "colour": "attention", "takes": ["needs"] },
        { "id": "doing", "name": "Doing", "colour": "active", "takes": ["progress", "review"] },
        { "id": "done", "name": "Done", "colour": "done", "takes": ["merged", "released"] }
    ] })
}

/** Rename the board's first column through the board's own edit path, as the person does in the pane. */
fn rename_first_column(state: &AppState, slug: &str, name: &str) {
    let b = board(state, slug);
    let mut set = stages::parse_stored(&b.stages).unwrap();
    set.stages[0].name = name.to_string();
    let edit = crate::backend::storage::work_boards::BoardEdit { stages: Some(serde_json::to_value(&set).unwrap()), stages_rev: Some(b.stages_rev), ..Default::default() };
    state.work_store.work_board_edit(&b.id, &edit, now_ms()).unwrap();
}

#[tokio::test]
async fn undoing_a_stage_changing_change_refuses_when_the_columns_moved_since() {
    let state = test_state();
    let tess = Actor::agent("tess");
    let (slug, _) = make(&state, &tess, "blank", "Plain");
    let changed = change(&state, &tess, patch(&slug, four_stage_patch())).unwrap()["change_set"].as_str().unwrap().to_string();

    rename_first_column(&state, &slug, "Edited");

    let err = undo(&state, &tess, undo_req(&slug, &changed)).unwrap_err();
    assert!(err.message.contains("columns changed since"), "{err:?}");
    assert!(err.reasons.iter().any(|r| r.contains("todo") && r.contains("Edited")), "the difference is named: {:?}", err.reasons);
    // Nothing was overwritten: the person's edit is still on the board.
    let after = stages::parse_stored(&board(&state, &slug).stages).unwrap();
    assert_eq!(after.stages.len(), 4);
    assert_eq!(after.stages[0].name, "Edited");
}

#[tokio::test]
async fn undoing_a_stage_changing_change_still_works_while_the_columns_stand() {
    let state = test_state();
    let tess = Actor::agent("tess");
    let (slug, _) = make(&state, &tess, "blank", "Plain");
    let before_set = stages::parse_stored(&board(&state, &slug).stages).unwrap();
    let changed = change(&state, &tess, patch(&slug, four_stage_patch())).unwrap()["change_set"].as_str().unwrap().to_string();
    assert_eq!(stages::parse_stored(&board(&state, &slug).stages).unwrap().stages.len(), 4);

    undo(&state, &tess, undo_req(&slug, &changed)).unwrap_or_else(|e| panic!("{}", e.text()));
    assert_eq!(stages::parse_stored(&board(&state, &slug).stages).unwrap(), before_set, "the set the change replaced is back");
}

#[tokio::test]
async fn a_change_set_from_before_stages_were_kept_still_says_what_it_wrote() {
    let state = test_state();
    let tess = Actor::agent("tess");
    let (slug, _) = make(&state, &tess, "blank", "Plain");
    let b = board(&state, &slug);
    let changed = change(&state, &tess, patch(&slug, four_stage_patch())).unwrap()["change_set"].as_str().unwrap().to_string();
    let stored = state.work_store.factory_change_get(&b.id, &changed).unwrap().unwrap();
    let current = stages::parse_stored(&board(&state, &slug).stages).unwrap();

    // As recorded now, and as a change set recorded without stages_written would replay it.
    let prev_record = stored.previous["record"].clone();
    assert_eq!(super::written_stages(&stored, &prev_record).unwrap(), current);
    let mut legacy = stored.clone();
    legacy.previous.as_object_mut().unwrap().remove("stages_written");
    assert_eq!(super::written_stages(&legacy, &prev_record).unwrap(), current);
}
