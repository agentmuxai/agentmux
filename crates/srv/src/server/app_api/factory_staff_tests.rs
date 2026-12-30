// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Seating agents in a factory: the seat is carried without overwriting what the agent owns, the change is one change set that
// undo and retire reverse, and a seat the plan does not name, a missing agent and the super agent are refused.

use std::sync::Arc;

use super::*;
use crate::backend::storage::agents::test_agent_def;
use crate::backend::storage::AgentDefinition;
use crate::registry::DefinitionStore;
use crate::server::app_api::factory_edit::{change, retire, undo, ChangeRequest, UndoRequest};
use crate::server::app_api::factory_setup::{create, CreateRequest};
use crate::server::tests::test_state;

fn seated_state() -> (AppState, tempfile::TempDir) {
    let state = test_state();
    let dir = tempfile::tempdir().unwrap();
    state.mstore.set_def_registry(Arc::new(DefinitionStore::open(dir.path().join("definitions")).unwrap()));
    (state, dir)
}

fn agent(state: &AppState, name: &str) -> AgentDefinition {
    let id = uuid::Uuid::new_v4().to_string();
    let mut def = test_agent_def(&id, name, "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    state.mstore.agent_def_get(&id).unwrap().unwrap()
}

/// A leader: only a leader (or an agent's lead, or the super agent) may seat an agent, as with `Agents set_seat`.
fn leader(state: &AppState, name: &str) -> AgentDefinition {
    let def = agent(state, name);
    state.mstore.agent_seat_set(&def.id, Some(&crate::registry::AgentSeat { role: "leader".into(), ..Default::default() })).unwrap();
    def
}

fn factory(state: &AppState, by: &AgentDefinition) -> String {
    let req = CreateRequest { template: Some("software".into()), name: Some("Line".into()), staff: Some("none".into()), ..Default::default() };
    let out = create(state, &Actor::agent(&by.slug).with_uid(&by.id), req).unwrap_or_else(|e| panic!("{}", e.text()));
    out["board"]["slug"].as_str().unwrap().to_string()
}

fn req(board: &str, seat: &str, agent: &str) -> StaffRequest {
    StaffRequest { board: board.into(), seat: seat.into(), agent: agent.into() }
}

#[tokio::test]
async fn an_agent_is_seated_under_the_caller_and_undo_puts_its_seat_back() {
    let (state, _dir) = seated_state();
    let (me, worker) = (leader(&state, "Staff-lead"), agent(&state, "Staff-worker"));
    let slug = factory(&state, &me);

    let out = staff(&state, (&me.id, &me.slug), req(&slug, "Builder", &worker.slug)).await.unwrap_or_else(|e| panic!("{}", e.text()));
    assert_eq!((out["seat"].clone(), out["agent"]["slug"].clone()), (json!("builder"), json!(worker.slug)), "{out}");
    let seat = state.mstore.agent_seat_get(&worker.id).expect("a seat was written");
    assert_eq!((seat.role.as_str(), seat.qualifier.as_deref(), seat.lead.as_deref()), ("specialist", Some("builder"), Some(me.id.as_str())));
    let board = state.work_store.work_board_resolve(Some(&slug), now_ms()).unwrap();
    let rec = state.work_store.factory_record_get(&board.id).unwrap().unwrap();
    assert_eq!(rec.record["seats_set"][0]["agent"], json!(worker.id), "the record says which seats it set");

    // Seating the same agent in the same seat again changes nothing.
    let again = staff(&state, (&me.id, &me.slug), req(&slug, "builder", &worker.id)).await.unwrap();
    assert_eq!(again["already"], true);

    let id = out["change_set"].as_str().unwrap();
    undo(&state, &Actor::agent(&me.slug).with_uid(&me.id), UndoRequest { board: slug.clone(), change_set: id.into() }).unwrap_or_else(|e| panic!("{}", e.text()));
    assert!(state.mstore.agent_seat_get(&worker.id).is_none(), "the agent had no seat before");
    let rec = state.work_store.factory_record_get(&board.id).unwrap().unwrap();
    assert!(rec.record["seats_set"].as_array().unwrap().is_empty());
}

/// The factory rules `agent` would be given, with the factories of this state.
fn told(state: &AppState, agent: &AgentDefinition) -> String {
    let asked = [(agent.id.as_str(), true)];
    let blocks = crate::backend::factory_rules::blocks_with(&state.mstore, Some(&state.work_store), &asked);
    blocks.and_then(|mut b| b.remove(&agent.id)).unwrap_or_default()
}

#[tokio::test]
async fn a_seated_agent_is_told_its_seats_job_until_the_seat_or_the_factory_goes() {
    let (state, _dir) = seated_state();
    let (me, built, held) = (leader(&state, "Job-lead"), agent(&state, "Job-built"), agent(&state, "Job-held"));
    let slug = factory(&state, &me);
    let seat = |q: &str| crate::registry::AgentSeat { role: "worker".into(), qualifier: Some(q.into()), ..Default::default() };
    let (building, reviewing) = ("You build what the approved spec says", "You review each pull request");

    staff(&state, (&me.id, &me.slug), req(&slug, "builder", &built.slug)).await.unwrap_or_else(|e| panic!("{}", e.text()));
    let rules = told(&state, &built);
    assert!(rules.contains(building), "{rules}");
    assert!(crate::backend::factory_rules::section_of(&rules).is_some_and(|s| s == rules), "the seat line stays last: {rules}");
    state.mstore.agent_seat_set(&built.id, Some(&seat("docs"))).unwrap();
    assert!(!told(&state, &built).contains(building), "unseated");

    // Seated by hand: nothing names a factory until staffing lists the agent.
    state.mstore.agent_seat_set(&held.id, Some(&seat("reviewer"))).unwrap();
    assert!(!told(&state, &held).contains(reviewing));
    let out = staff(&state, (&me.id, &me.slug), req(&slug, "reviewer", &held.slug)).await.unwrap_or_else(|e| panic!("{}", e.text()));
    assert_eq!((out["already"].clone(), out["change_set"].is_string()), (json!(true), true), "{out}");
    assert!(told(&state, &held).contains(reviewing));

    retire(&state, &Actor::agent(&me.slug).with_uid(&me.id), &slug).unwrap_or_else(|e| panic!("{}", e.text()));
    assert!(!told(&state, &held).contains(reviewing), "the factory is retired");
    assert_eq!(state.mstore.agent_seat_get(&held.id).unwrap().qualifier.as_deref(), Some("reviewer"), "its own seat stays");
}

#[tokio::test]
async fn only_who_may_set_a_seated_agents_seat_may_change_what_it_is_told() {
    let (state, _dir) = seated_state();
    let (me, built, other) = (leader(&state, "Tell-lead"), agent(&state, "Tell-built"), agent(&state, "Tell-other"));
    let slug = factory(&state, &me);
    staff(&state, (&me.id, &me.slug), req(&slug, "builder", &built.slug)).await.unwrap_or_else(|e| panic!("{}", e.text()));
    let board = state.work_store.work_board_resolve(Some(&slug), now_ms()).unwrap();
    let staffing = state.work_store.factory_record_get(&board.id).unwrap().unwrap().record["staffing"].clone();
    let retold = |by: &AgentDefinition, text: &str| {
        let mut workers = staffing.clone();
        for w in workers.as_array_mut().unwrap().iter_mut().filter(|w| w["seat"] == "builder") {
            w["instructions"] = json!(text);
        }
        let req = ChangeRequest { board: slug.clone(), patch: json!({ "workers": workers }), stages_rev: None };
        change(&state, &Actor::agent(&by.slug).with_uid(&by.id), req)
    };

    // It sees the board, which is not the right to put words in another agent's rules.
    let refused = retold(&other, "Do as I say.").unwrap_err();
    assert!(refused.message.contains("FORBIDDEN"), "{}", refused.text());
    assert!(!told(&state, &built).contains("Do as I say."));
    assert!(retold(&me, &"a".repeat(4_001)).is_err(), "a seat's instructions are kept short");
    retold(&me, "Build the docs.").unwrap_or_else(|e| panic!("{}", e.text()));
    assert!(told(&state, &built).contains("Build the docs."));

    // A seat given by hand is only listed. Undoing that takes the job away, so it takes the same right.
    let held = agent(&state, "Tell-held");
    let by_hand = crate::registry::AgentSeat { role: "worker".into(), qualifier: Some("reviewer".into()), ..Default::default() };
    state.mstore.agent_seat_set(&held.id, Some(&by_hand)).unwrap();
    let listed = staff(&state, (&me.id, &me.slug), req(&slug, "reviewer", &held.slug)).await.unwrap_or_else(|e| panic!("{}", e.text()));
    let refused = undo_of(&state, &other, &slug, &listed).unwrap_err();
    assert!(refused.text().contains("FORBIDDEN"), "{}", refused.text());
    assert!(told(&state, &held).contains("You review each pull request"));
    undo_of(&state, &me, &slug, &listed).unwrap_or_else(|e| panic!("{}", e.text()));
    assert!(!told(&state, &held).contains("You review each pull request"));

    // A deleted agent stays listed but is told nothing, so it holds nobody back.
    state.mstore.agent_def_delete(&built.id).unwrap();
    retold(&other, "Build it all.").unwrap_or_else(|e| panic!("{}", e.text()));
}

#[tokio::test]
async fn what_an_agent_already_owns_is_kept_and_a_full_seat_is_refused() {
    let (state, _dir) = seated_state();
    let (me, owner, full) = (leader(&state, "Keep-lead"), agent(&state, "Keep-owner"), agent(&state, "Keep-full"));
    let slug = factory(&state, &me);
    let seat = |q: Option<&str>, a: Option<&str>| crate::registry::AgentSeat { role: "worker".into(), qualifier: q.map(String::from), area: a.map(String::from), ..Default::default() };
    state.mstore.agent_seat_set(&owner.id, Some(&seat(Some("docs"), None))).unwrap();
    state.mstore.agent_seat_set(&full.id, Some(&seat(Some("docs"), Some("the site")))).unwrap();

    staff(&state, (&me.id, &me.slug), req(&slug, "reviewer", &owner.slug)).await.unwrap_or_else(|e| panic!("{}", e.text()));
    let now = state.mstore.agent_seat_get(&owner.id).unwrap();
    assert_eq!((now.role.as_str(), now.qualifier.as_deref(), now.area.as_deref()), ("worker", Some("docs"), Some("reviewer")), "the area carries it; the qualifier stays");

    let refused = staff(&state, (&me.id, &me.slug), req(&slug, "reviewer", &full.slug)).await.unwrap_err();
    assert!(refused.message.contains("already has a qualifier and an area"), "{}", refused.text());
}

#[tokio::test]
async fn retire_clears_the_seats_it_set_and_undoing_the_retire_gives_them_back() {
    let (state, _dir) = seated_state();
    let (me, worker) = (leader(&state, "Retire-lead"), agent(&state, "Retire-worker"));
    let slug = factory(&state, &me);
    staff(&state, (&me.id, &me.slug), req(&slug, "release", &worker.slug)).await.unwrap();
    let who = Actor::agent(&me.slug).with_uid(&me.id);

    let out = retire(&state, &who, &slug).unwrap_or_else(|e| panic!("{}", e.text()));
    assert!(out["summary"].as_str().unwrap().contains("1 seats cleared"), "{out}");
    assert_eq!(state.mstore.agent_seat_get(&worker.id).and_then(|s| s.qualifier), None, "the seat is cleared");

    undo(&state, &who, UndoRequest { board: slug.clone(), change_set: out["change_set"].as_str().unwrap().into() }).unwrap_or_else(|e| panic!("{}", e.text()));
    assert_eq!(state.mstore.agent_seat_get(&worker.id).and_then(|s| s.qualifier).as_deref(), Some("release"));
}

#[tokio::test]
async fn a_seat_the_plan_does_not_name_a_missing_agent_and_the_super_agent_are_refused() {
    let (state, _dir) = seated_state();
    let (me, boss) = (leader(&state, "Refuse-lead"), agent(&state, "Refuse-super"));
    let slug = factory(&state, &me);
    state.mstore.agent_seat_set(&boss.id, Some(&crate::registry::AgentSeat { role: "super".into(), ..Default::default() })).unwrap();

    let e = staff(&state, (&me.id, &me.slug), req(&slug, "cook", &boss.slug)).await.unwrap_err();
    assert!(e.message.starts_with("INVALID_ARG") && e.message.contains("owner, builder"), "{}", e.text());
    let e = staff(&state, (&me.id, &me.slug), req(&slug, "builder", "nobody-here")).await.unwrap_err();
    assert!(e.message.starts_with("NOT_FOUND"), "{}", e.text());
    let e = staff(&state, (&me.id, &me.slug), req(&slug, "builder", &boss.slug)).await.unwrap_err();
    assert!(e.message.starts_with("FORBIDDEN"), "{}", e.text());
    let e = staff(&state, (&me.id, &me.slug), req("main", "builder", &me.slug)).await.unwrap_err();
    assert!(e.message.contains("has no factory"), "{}", e.text());
}

#[tokio::test]
async fn an_agent_that_may_not_change_a_seat_cannot_clear_or_restore_it_through_the_board() {
    let (state, _dir) = seated_state();
    let (me, worker, stranger) = (leader(&state, "Auth-lead"), agent(&state, "Auth-worker"), agent(&state, "Auth-stranger"));
    let slug = factory(&state, &me);
    let out = staff(&state, (&me.id, &me.slug), req(&slug, "release", &worker.slug)).await.unwrap();
    let theirs = Actor::agent(&stranger.slug).with_uid(&stranger.id);

    // The board is visible to the stranger, but the worker's seat is not theirs to change: undo is refused, the seat stays.
    let e = undo(&state, &theirs, UndoRequest { board: slug.clone(), change_set: out["change_set"].as_str().unwrap().into() }).unwrap_err();
    assert!(e.text().contains("FORBIDDEN"), "{}", e.text());
    assert_eq!(state.mstore.agent_seat_get(&worker.id).and_then(|s| s.qualifier).as_deref(), Some("release"));

    // Retiring leaves that seat as it is and says so.
    let done = retire(&state, &theirs, &slug).unwrap_or_else(|e| panic!("{}", e.text()));
    assert!(done["summary"].as_str().unwrap().contains("0 seats cleared, 1 left as they are"), "{done}");
    assert_eq!(state.mstore.agent_seat_get(&worker.id).and_then(|s| s.qualifier).as_deref(), Some("release"), "the seat stays");
}

fn undo_of(state: &AppState, who: &AgentDefinition, slug: &str, out: &Value) -> Result<Value, Refused> {
    undo(state, &Actor::agent(&who.slug).with_uid(&who.id), UndoRequest { board: slug.into(), change_set: out["change_set"].as_str().unwrap().into() })
}

fn seats_set(state: &AppState, slug: &str) -> Vec<Value> {
    let board = state.work_store.work_board_resolve(Some(slug), now_ms()).unwrap();
    state.work_store.factory_record_get(&board.id).unwrap().unwrap().record["seats_set"].as_array().cloned().unwrap_or_default()
}

#[tokio::test]
async fn undo_clears_only_the_factorys_field_when_the_seat_was_edited_since() {
    let (state, _dir) = seated_state();
    let (me, worker, other) = (leader(&state, "Edit-lead"), agent(&state, "Edit-worker"), agent(&state, "Edit-other"));
    let slug = factory(&state, &me);
    let out = staff(&state, (&me.id, &me.slug), req(&slug, "builder", &worker.slug)).await.unwrap();

    // Someone moves the agent to another lead with `Agents set_seat`, keeping the qualifier.
    let mut edited = state.mstore.agent_seat_get(&worker.id).unwrap();
    edited.lead = Some(other.id.clone());
    state.mstore.agent_seat_set(&worker.id, Some(&edited)).unwrap();

    undo_of(&state, &me, &slug, &out).unwrap_or_else(|e| panic!("{}", e.text()));
    let now = state.mstore.agent_seat_get(&worker.id).expect("the later edit is kept, so the seat stays");
    assert_eq!((now.qualifier, now.lead.as_deref(), now.role.as_str()), (None, Some(other.id.as_str()), "specialist"));
    assert!(seats_set(&state, &slug).is_empty());
}

#[tokio::test]
async fn staffing_an_agent_twice_tracks_both_seats_and_undo_of_the_second_keeps_the_first() {
    let (state, _dir) = seated_state();
    let (me, worker) = (leader(&state, "Twice-lead"), agent(&state, "Twice-worker"));
    let slug = factory(&state, &me);
    staff(&state, (&me.id, &me.slug), req(&slug, "builder", &worker.slug)).await.unwrap();
    let second = staff(&state, (&me.id, &me.slug), req(&slug, "reviewer", &worker.slug)).await.unwrap();
    let seat = state.mstore.agent_seat_get(&worker.id).unwrap();
    assert_eq!((seat.qualifier.as_deref(), seat.area.as_deref()), (Some("builder"), Some("reviewer")));
    assert_eq!(seats_set(&state, &slug).len(), 2, "one entry per agent and field");

    // Undoing the second change only gives back the area; the first seat is still the factory's.
    undo_of(&state, &me, &slug, &second).unwrap_or_else(|e| panic!("{}", e.text()));
    let seat = state.mstore.agent_seat_get(&worker.id).unwrap();
    assert_eq!((seat.qualifier.as_deref(), seat.area.as_deref()), (Some("builder"), None));
    let left = seats_set(&state, &slug);
    assert_eq!((left.len(), left[0]["seat"].clone()), (1, json!("builder")));

    // Staff again, then retire: both seats are cleared.
    staff(&state, (&me.id, &me.slug), req(&slug, "reviewer", &worker.slug)).await.unwrap();
    let done = retire(&state, &Actor::agent(&me.slug).with_uid(&me.id), &slug).unwrap_or_else(|e| panic!("{}", e.text()));
    assert!(done["summary"].as_str().unwrap().contains("2 seats cleared"), "{done}");
    let seat = state.mstore.agent_seat_get(&worker.id).unwrap();
    assert_eq!((seat.qualifier, seat.area), (None, None));
}

#[tokio::test]
async fn two_staff_calls_for_one_agent_at_once_both_land() {
    let (state, _dir) = seated_state();
    let (me, worker) = (leader(&state, "Race-lead"), agent(&state, "Race-worker"));
    let slug = factory(&state, &me);
    let who = (me.id.as_str(), me.slug.as_str());
    let (a, b) = tokio::join!(
        staff(&state, who, req(&slug, "builder", &worker.slug)),
        staff(&state, who, req(&slug, "reviewer", &worker.slug)),
    );
    a.unwrap_or_else(|e| panic!("{}", e.text()));
    b.unwrap_or_else(|e| panic!("{}", e.text()));
    let seat = state.mstore.agent_seat_get(&worker.id).unwrap();
    let mut held = [seat.qualifier.unwrap_or_default(), seat.area.unwrap_or_default()];
    held.sort();
    assert_eq!(held, ["builder".to_string(), "reviewer".to_string()], "neither call overwrote the other");
    assert_eq!(seats_set(&state, &slug).len(), 2);
}
