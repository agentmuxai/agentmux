// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::super::builtin;
use super::*;

fn software() -> Plan {
    builtin::get("software").expect("the software template is built in")
}

fn reasons(p: &Plan) -> String {
    validate(p).join(" | ")
}

#[test]
fn every_built_in_template_parses_and_validates() {
    let ids = builtin::ids();
    assert_eq!(ids.len(), 7);
    assert_eq!(builtin::all().len(), ids.len(), "a template document that does not parse is missing from all()");
    for id in ids {
        let plan = builtin::get(id).unwrap_or_else(|| panic!("template {id} does not parse"));
        assert_eq!(plan.id, id, "the id inside the document is its file's id");
        let why = validate(&plan);
        assert!(why.is_empty(), "template {id} is refused: {why:?}");
        // The stage set is a set the Kanban itself accepts, for any board.
        assert!(stages::validate(&plan.stage_set()).is_empty(), "template {id} stage set");
    }
}

#[test]
fn the_legacy_porting_template_is_a_preview_and_the_rest_are_not() {
    assert!(builtin::get("legacy-porting").unwrap().preview);
    for id in ["software", "research", "docs", "support", "personal", "blank"] {
        assert!(!builtin::get(id).unwrap().preview, "{id}");
    }
    assert!(builtin::get("nope").is_none());
}

#[test]
fn the_software_template_keeps_the_standard_flow_and_gates() {
    let p = software();
    assert_eq!(p.stages.len(), 8);
    let graph = p.graph_json();
    assert_eq!(graph["nodes"].as_array().unwrap().len(), 8);
    assert_eq!(graph["edges"].as_array().unwrap().len(), 6);
    let gates: Vec<&str> = graph["gates"].as_array().unwrap().iter().map(|g| g["id"].as_str().unwrap()).collect();
    for want in ["spec-approval", "checks", "review", "merge-queue", "look-check", "operator-word"] {
        assert!(gates.contains(&want), "software has the gate {want}");
    }
    let checks = graph["gates"].as_array().unwrap().iter().find(|g| g["id"] == "checks").unwrap();
    assert_eq!(checks["who"], "computed");
    assert_eq!(checks["tracked"], true);
    assert_eq!(checks["resets_on"], "new_head");
}

#[test]
fn the_blank_template_has_no_gates_and_no_staffing() {
    let p = builtin::get("blank").unwrap();
    assert!(p.gates.is_empty() && p.workers.is_empty());
    assert_eq!(p.stages.len(), 4);
}

#[test]
fn the_record_keeps_stages_graph_and_staffing() {
    let rec = software().record_json();
    assert_eq!(rec["name"], "Software");
    assert_eq!(rec["stages"].as_array().unwrap().len(), 8);
    assert!(rec["graph"]["gates"].is_array());
    assert_eq!(rec["staffing"].as_array().unwrap().len(), 4);
    assert_eq!(rec["created_agents"], json!([]));
}

#[test]
fn a_plan_that_breaks_a_rule_is_refused_with_every_reason() {
    let mut p = software();
    p.schema_version = "9".into();
    p.name = "  ".into();
    p.stages[0].takes.clear();
    p.workers.push(PlanWorker { seat: "Bad Seat".into(), ..Default::default() });
    p.stages[1].seat = Some("ghost".into());
    p.gates.push(PlanGate { id: "checks".into(), after: "nowhere".into(), who: "robot".into(), ..Default::default() });
    let why = reasons(&p);
    for part in [
        "schemaVersion",
        "needs a name",
        "must show at least one source",
        "no stage shows backlog",
        "seat \"Bad Seat\"",
        "\"ghost\" is not one of the plan's workers",
        "used by another gate",
        "\"nowhere\" is not a source",
        "who \"robot\"",
    ] {
        assert!(why.contains(part), "missing \"{part}\" in: {why}");
    }
}

#[test]
fn the_stage_rules_are_the_kanbans_own() {
    let mut p = software();
    p.stages.truncate(1);
    assert!(reasons(&p).contains("at least 2 stages"));
    let mut p = software();
    p.stages[2].takes.push("backlog".into());
    assert!(reasons(&p).contains("backlog is shown by 2 stages"));
    let mut p = software();
    p.stages[0].colour = "pink".into();
    assert!(reasons(&p).contains("colour \"pink\""));
}

#[test]
fn a_computed_gate_must_be_one_the_kanban_counts() {
    let mut p = software();
    p.gates.push(PlanGate { id: "vibes".into(), after: "review".into(), who: "computed".into(), needs: "computed".into(), resets_on: "none".into(), ..Default::default() });
    assert!(reasons(&p).contains("is not a gate the Kanban computes"));

    let mut p = software();
    p.gates.push(PlanGate { id: "mark-me".into(), after: "review".into(), who: "computed".into(), needs: "marks".into(), resets_on: "none".into(), ..Default::default() });
    assert!(reasons(&p).contains("attested by an \"agent\" or a \"person\""));
}

#[test]
fn limits_edges_and_counts_are_checked() {
    let mut p = software();
    p.stages[3].wip = Some(0);
    p.stages[3].age_limit_s = Some(5);
    p.edges.push(PlanEdge { from: "backlog".into(), to: "moon".into(), kind: "teleport".into() });
    let why = reasons(&p);
    assert!(why.contains("work-in-progress limit is at least 1"), "{why}");
    assert!(why.contains("age limit is at least 60 seconds"), "{why}");
    assert!(why.contains("\"moon\" is not a source"), "{why}");
    assert!(why.contains("kind \"teleport\""), "{why}");

    let mut p = software();
    for i in 0..13 {
        p.gates.push(PlanGate { id: format!("g{i}"), after: "review".into(), ..Default::default() });
    }
    assert!(reasons(&p).contains("at most 12 gates"));
}

#[test]
fn a_gate_without_fields_takes_the_defaults() {
    let g = Plan::gate_filled(&PlanGate { id: " look ".into(), after: "merged".into(), ..Default::default() });
    assert_eq!((g.label.as_str(), g.who.as_str(), g.needs.as_str(), g.resets_on.as_str()), ("look", "agent", "marks", "none"));
}

#[test]
fn an_inline_plan_reads_from_json_and_ignores_keys_it_does_not_know() {
    let text = r#"{"schemaVersion":"0.1","name":"Mine","future":{"x":1},
        "stages":[{"id":"todo","name":"To do","colour":"muted","takes":["backlog","research","specd"]},
                  {"id":"needs","name":"Needs a person","colour":"attention","takes":["needs"]},
                  {"id":"done","name":"Done","colour":"done","takes":["progress","review","merged","released"]}]}"#;
    let plan = builtin::parse(text).unwrap();
    assert_eq!(plan.version, 1);
    assert!(validate(&plan).is_empty(), "{:?}", validate(&plan));
}

fn record_of(p: &Plan) -> FactoryRecord {
    FactoryRecord {
        board_id: "b".into(),
        template: if p.id.is_empty() { "custom".into() } else { p.id.clone() },
        template_version: p.version,
        record: p.record_json(),
        rev: 1,
        created_by: "tess".into(),
        created_at: 1,
        updated_at: 1,
    }
}

#[test]
fn a_plan_read_back_from_its_board_is_the_same_plan() {
    for id in builtin::ids() {
        let plan = builtin::get(id).unwrap();
        let back = Plan::from_board(&plan.name, &plan.stage_set(), &record_of(&plan));
        assert_eq!(back.stages, plan.stages, "{id} stages");
        assert_eq!(back.workers, plan.workers, "{id} workers");
        assert_eq!(back.gates.len(), plan.gates.len(), "{id} gates");
        assert!(validate(&back).is_empty(), "{id}: {:?}", validate(&back));
        // And it round-trips again: the record of the read-back plan reads back the same.
        let again = Plan::from_board(&back.name, &back.stage_set(), &record_of(&back));
        assert_eq!(again.stages, back.stages);
        assert_eq!(again.gates, back.gates);
    }
}

#[test]
fn a_patch_replaces_parts_and_sets_limits() {
    let p = software();
    let next = p.patched(&json!({ "name": "Renamed", "limits": { "progress": { "wip": 3, "seat": "builder" }, "review": { "age_limit_s": 7200 } } })).unwrap();
    assert_eq!(next.name, "Renamed");
    let progress = next.stages.iter().find(|s| s.id == "progress").unwrap();
    assert_eq!((progress.wip, progress.seat.as_deref()), (Some(3), Some("builder")));
    assert_eq!(next.stages.iter().find(|s| s.id == "review").unwrap().age_limit_s, Some(7200));
    assert!(validate(&next).is_empty());

    let cleared = next.patched(&json!({ "limits": { "progress": { "wip": null } } })).unwrap();
    assert_eq!(cleared.stages.iter().find(|s| s.id == "progress").unwrap().wip, None);

    let dropped = p.patched(&json!({ "gates": [] })).unwrap();
    assert!(dropped.gates.is_empty());
}

#[test]
fn a_patch_that_is_not_understood_is_refused_with_reasons() {
    let p = software();
    for (patch, part) in [
        (json!("rename it"), "is an object"),
        (json!({}), "changes nothing"),
        (json!({ "colour": "red" }), "\"colour\" is not something a patch changes"),
        (json!({ "stages": "no" }), "stages:"),
        (json!({ "limits": { "ghost": { "wip": 1 } } }), "there is no stage \"ghost\""),
        (json!({ "limits": { "progress": { "speed": 1 } } }), "\"speed\" is not"),
        (json!({ "limits": { "progress": { "wip": "3" } } }), "wip is a whole number"),
        (json!({ "limits": { "progress": { "enforce": "true" } } }), "enforce is true or false"),
    ] {
        let why = p.patched(&patch).unwrap_err().join(" | ");
        assert!(why.contains(part), "{patch}: {why}");
    }
}

#[test]
fn a_padded_stage_id_keeps_its_limits_in_the_record() {
    let mut p = software();
    p.stages[3].id = "progress ".into();
    p.stages[3].wip = Some(2);
    assert!(validate(&p).is_empty(), "{:?}", validate(&p));
    let rec = p.record_json();
    let progress = rec["stages"].as_array().unwrap().iter().find(|s| s["id"] == "progress").expect("the id is trimmed like the board's");
    assert_eq!(progress["wip"], 2);
}

#[test]
fn the_upgrades_plan_saved_in_the_docs_is_one_this_agentmux_accepts_and_carries_over() {
    let plan = builtin::parse(include_str!("../../../../../docs/cef-build/upgrades-factory-plan.json")).expect("the Upgrades plan parses");
    assert!(validate(&plan).is_empty(), "{:?}", validate(&plan));
    assert_eq!((plan.stages.len(), plan.gates.len(), plan.workers.len()), (7, 11, 9));
    // The twelfth gate stays free for a later line.
    assert!(plan.gates.len() < MAX_GATES);
    let build = plan.stages.iter().find(|s| s.id == "bump-and-build").expect("a bump and build stage");
    assert_eq!((build.wip, build.enforce), (Some(1), true));
    let seats: Vec<&str> = plan.workers.iter().map(|w| w.seat.as_str()).collect();
    for want in ["watcher", "cef-owner", "reviewer", "release", "build-windows", "build-macos", "build-linux", "smoke", "checker"] {
        assert!(seats.contains(&want), "the seat {want}");
    }
    // A later line is made from this board's export: the plan read back from a board is the same plan.
    let back = Plan::from_board(&plan.name, &plan.stage_set(), &record_of(&plan));
    assert_eq!((&back.stages, &back.workers, back.gates.len()), (&plan.stages, &plan.workers, plan.gates.len()));
    assert!(validate(&back).is_empty(), "{:?}", validate(&back));
}

#[test]
fn a_gate_may_name_a_drone_at_one_version_and_nothing_longer_than_that_as_an_agent() {
    let name = drone_name("7b1f", &"a".repeat(64));
    assert!(by_ok(&name) && by_ok("a-long-agent-name"));
    for bad in [format!("drone:7b1f@{}", "a".repeat(63)), "drone:7b1f".to_string(), format!("drone:@{}", "a".repeat(64)), "x".repeat(81), "tab\tbed".to_string()] {
        assert!(!by_ok(&bad), "{bad}");
    }
}

#[test]
fn a_gate_that_wants_evidence_before_the_work_starts_is_refused() {
    for after in ["backlog", "research", "specd"] {
        let mut p = software();
        let g = p.gates.iter_mut().find(|g| g.id == "look-check").unwrap();
        (g.after, g.resets_on) = (after.to_string(), "new_evidence".to_string());
        assert!(reasons(&p).contains("could never pass"), "{after}: {}", reasons(&p));
    }
    let mut p = software();
    let g = p.gates.iter_mut().find(|g| g.id == "look-check").unwrap();
    (g.after, g.resets_on) = ("progress".to_string(), "new_evidence".to_string());
    assert!(validate(&p).is_empty(), "{:?}", validate(&p));
}

#[test]
fn a_spec_approval_gate_is_refused_on_a_line_that_takes_research_straight_to_the_build() {
    let mut p = software();
    p.stages.retain(|s| s.id != "specd");
    p.stages.iter_mut().find(|s| s.id == "research").unwrap().takes.push("specd".to_string());
    assert!(reasons(&p).contains("leave spec-approval out"), "{}", reasons(&p));
}
