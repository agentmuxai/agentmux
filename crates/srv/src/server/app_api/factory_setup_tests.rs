// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Setting up a factory: every built-in template makes a board with its stage set, graph and seats, a broken plan
// is refused with reasons and writes nothing, and the ledger records who did it.

use serde_json::json;

use super::{create, ledger, template, templates, CreateRequest};
use crate::backend::factory::builtin;
use crate::backend::storage::work_board_stages as stages;
use crate::server::app_api::kanban::Actor;
use crate::server::tests::test_state;
use agentmux_common::time::now_ms;

fn by_template(id: &str, name: &str) -> CreateRequest {
    CreateRequest { template: Some(id.into()), name: Some(name.into()), ..Default::default() }
}

fn boards(state: &crate::server::AppState) -> usize {
    state.work_store.work_boards_list(true, now_ms()).unwrap().len()
}

#[tokio::test]
async fn the_template_list_has_every_built_in_with_its_stages_and_staffing() {
    let list = templates();
    let all = list["templates"].as_array().unwrap();
    let ids: Vec<&str> = all.iter().map(|t| t["id"].as_str().unwrap()).collect();
    for id in builtin::ids() {
        assert!(ids.contains(&id), "{id} is listed");
    }
    let software = all.iter().find(|t| t["id"] == "software").unwrap();
    assert_eq!(software["source"], "builtin");
    assert_eq!(software["stages"].as_array().unwrap().len(), 8);
    assert_eq!(software["staffing"].as_array().unwrap().len(), 4);
    let legacy = all.iter().find(|t| t["id"] == "legacy-porting").unwrap();
    assert_eq!(legacy["preview"], true);
}

#[tokio::test]
async fn one_template_comes_back_whole_and_an_unknown_one_is_refused_by_name() {
    let one = template("research").unwrap();
    assert_eq!(one["template"]["id"], "research");
    let err = template("nope").unwrap_err().text();
    assert!(err.contains("no template \"nope\"") && err.contains("software"), "{err}");
}

#[tokio::test]
async fn every_built_in_template_creates_a_board_with_its_stages_graph_and_seats() {
    let state = test_state();
    let tess = Actor::agent("tess");
    for id in builtin::ids() {
        let plan = builtin::get(id).unwrap();
        let out = create(&state, &tess, by_template(id, &format!("Factory {id}"))).unwrap_or_else(|e| panic!("{id}: {}", e.text()));
        assert_eq!(out["ok"], true);
        let slug = out["board"]["slug"].as_str().unwrap();
        let board = state.work_store.work_board_resolve(Some(slug), now_ms()).unwrap();

        // The board's own stage set is the template's.
        let set = stages::parse_stored(&board.stages).unwrap();
        assert_eq!(set.stages.len(), plan.stages.len(), "{id} stages");
        assert!(stages::validate(&set).is_empty());

        // The record carries the graph, with the gates.
        let rec = state.work_store.factory_record_get(&board.id).unwrap().unwrap();
        assert_eq!(rec.template, id);
        assert_eq!(rec.created_by, "tess");
        assert_eq!(rec.record["graph"]["gates"].as_array().unwrap().len(), plan.gates.len(), "{id} gates");

        // Seats: suggested, never created, and none for a preview template.
        let staffing = out["staffing"].as_array().unwrap();
        let want = if plan.preview { 0 } else { plan.workers.len() };
        assert_eq!(staffing.len(), want, "{id} staffing");
        assert_eq!(out["steps"].as_array().unwrap().len(), 5);
    }
}

#[tokio::test]
async fn a_broken_plan_is_refused_with_its_reasons_and_writes_nothing() {
    let state = test_state();
    let before = boards(&state);
    let mut plan = serde_json::to_value(builtin::get("software").unwrap()).unwrap();
    plan["stages"][0]["takes"] = json!([]);
    plan["gates"][0]["after"] = json!("nowhere");
    let req = CreateRequest { plan: Some(plan), name: Some("Broken".into()), ..Default::default() };
    let err = create(&state, &Actor::agent("tess"), req).unwrap_err();
    assert!(err.message.contains("nothing was written"));
    assert!(err.reasons.iter().any(|r| r.contains("no stage shows backlog")), "{:?}", err.reasons);
    assert!(err.reasons.iter().any(|r| r.contains("\"nowhere\" is not a source")), "{:?}", err.reasons);
    assert_eq!(boards(&state), before, "no board was made");
    assert!(state.work_store.factory_records_list().unwrap().is_empty());
}

#[tokio::test]
async fn a_call_must_name_a_template_or_a_plan_and_not_both_and_staff_create_waits() {
    let state = test_state();
    let tess = Actor::agent("tess");
    assert!(create(&state, &tess, CreateRequest::default()).unwrap_err().message.contains("template id"));
    let both = CreateRequest { template: Some("blank".into()), plan: Some(json!({})), ..Default::default() };
    assert!(create(&state, &tess, both).unwrap_err().message.contains("not both"));
    let unknown = by_template("nope", "X");
    assert!(create(&state, &tess, unknown).unwrap_err().message.contains("no template"));
    let staffed = CreateRequest { staff: Some("create".into()), ..by_template("software", "X") };
    assert!(create(&state, &tess, staffed).unwrap_err().message.contains("not offered"));
    assert_eq!(state.work_store.factory_records_list().unwrap().len(), 0);
}

#[tokio::test]
async fn staff_none_suggests_no_seats_and_the_operator_is_recorded_as_the_operator() {
    let state = test_state();
    let req = CreateRequest { staff: Some("none".into()), ..by_template("software", "Mine") };
    let out = create(&state, &Actor::operator(), req).unwrap();
    assert!(out["staffing"].as_array().unwrap().is_empty());
    let slug = out["board"]["slug"].as_str().unwrap().to_string();
    let led = ledger(&state, &Actor::operator(), &slug).unwrap();
    let first = &led["changes"][0];
    assert_eq!(first["actor"], "operator");
    assert_eq!(first["actor_kind"], "operator");
    assert_eq!(first["kind"], "create");
    assert_eq!(first["undoable"], true);
    assert_eq!(led["factory"]["template"], "software");
}

#[tokio::test]
async fn a_board_that_sees_only_some_agents_keeps_the_ledger_from_the_others() {
    let state = test_state();
    let req = CreateRequest { agents: Some(vec!["tess".into()]), ..by_template("blank", "Private") };
    let out = create(&state, &Actor::agent("tess"), req).unwrap();
    let slug = out["board"]["slug"].as_str().unwrap().to_string();
    assert!(ledger(&state, &Actor::agent("tess"), &slug).is_ok());
    let err = ledger(&state, &Actor::agent("other"), &slug).unwrap_err().text();
    assert!(err.contains("no board named"), "{err}");
}

#[tokio::test]
async fn a_taken_slug_is_refused_before_a_second_record_is_written() {
    let state = test_state();
    let tess = Actor::agent("tess");
    let first = CreateRequest { slug: Some("ops".into()), ..by_template("blank", "Ops") };
    create(&state, &tess, first).unwrap();
    let again = CreateRequest { slug: Some("ops".into()), ..by_template("blank", "Ops two") };
    assert!(create(&state, &tess, again).is_err());
    assert_eq!(state.work_store.factory_records_list().unwrap().len(), 1);
}

#[tokio::test]
async fn a_count_of_one_is_written_in_the_singular() {
    let state = test_state();
    let out = create(&state, &Actor::operator(), by_template("personal", "Just mine")).unwrap();
    let slug = out["board"]["slug"].as_str().unwrap().to_string();
    let summary = ledger(&state, &Actor::operator(), &slug).unwrap()["changes"][0]["summary"].as_str().unwrap().to_string();
    assert!(summary.ends_with("4 stages, 1 gate, 1 seat suggested"), "{summary}");
    let said: Vec<&str> = out["steps"].as_array().unwrap().iter().filter_map(|s| s["detail"].as_str()).collect();
    assert!(said.contains(&"wrote the factory record (1 gate)") && said.contains(&"1 seat suggested, none created"), "{said:?}");
}
