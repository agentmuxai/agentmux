// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::message_origin::MessageOrigin;

fn proven_not(block: &str) {
    mark(block, "someone", "network-claimed", "msg-1", 1);
}

#[test]
fn the_setting_names_the_mode_and_anything_else_is_shadow() {
    let value = |s: &str| Some(serde_json::json!(s));
    assert_eq!(GateMode::from_setting(value("off").as_ref()), GateMode::Off);
    assert_eq!(GateMode::from_setting(value("Enforce").as_ref()), GateMode::Enforce);
    assert_eq!(GateMode::from_setting(value("shadow").as_ref()), GateMode::Shadow);
    for odd in [value("on"), value(""), Some(serde_json::json!(true)), Some(serde_json::json!(7)), None] {
        assert_eq!(GateMode::from_setting(odd.as_ref()), GateMode::Shadow, "{odd:?}");
    }
}

#[test]
fn a_route_is_matched_by_method_and_by_segments() {
    assert_eq!(classify("POST", "/api/v1/agent/delete"), Row::Gated("Agents.delete"));
    assert_eq!(classify("GET", "/api/v1/agent/delete"), Row::Free, "another method");
    assert_eq!(classify("DELETE", "/agentmux/cron/abc"), Row::Gated("Schedule.delete"));
    assert_eq!(classify("POST", "/agentmux/cron/abc/run"), Row::Gated("Schedule.run_now"));
    assert_eq!(classify("POST", "/agentmux/jobs"), Row::Gated("Schedule.create"));
    assert_eq!(classify("PATCH", "/agentmux/jobs/abc"), Row::Gated("Schedule.update"));
    assert_eq!(classify("DELETE", "/agentmux/jobs/abc"), Row::Gated("Schedule.delete"));
    assert_eq!(classify("POST", "/agentmux/jobs/abc/run"), Row::Gated("Schedule.run_now"));
    assert_eq!(classify("GET", "/agentmux/jobs"), Row::Free, "listing jobs is a read");
    assert_eq!(classify("POST", "/agentmux/jobs/runs/r9/report"), Row::Free, "a run's report is the job's own");
    assert_eq!(classify("DELETE", "/agentmux/cron/"), Row::Free, "an empty segment is not an id");
    assert_eq!(classify("DELETE", "/agentmux/cron/abc/run"), Row::Free);
    assert_eq!(classify("POST", "/api/v1/agent/delete/extra"), Row::Free);
    assert_eq!(classify("POST", "/agentmux/reactive/inject"), Row::Free, "replying to a sender is free");
}

#[test]
fn every_row_is_a_route_that_classifies_as_itself_and_no_row_repeats() {
    for (method, pattern, label) in ROWS {
        let path = pattern.replace(":id", "an-id");
        assert_eq!(classify(method, &path), Row::Gated(label), "{method} {pattern}");
    }
    for (i, (m, p, _)) in ROWS.iter().enumerate() {
        assert!(!ROWS[..i].iter().any(|(m2, p2, _)| m2 == m && p2 == p), "{m} {p} is listed twice");
    }
}

#[test]
fn an_agent_that_is_not_marked_is_never_refused() {
    assert_eq!(check(GateMode::Enforce, "gate-test-unmarked", "POST", "/api/v1/agent/delete"), Verdict::Allow);
}

#[test]
fn a_marked_agent_is_refused_a_gated_call_and_not_a_free_one() {
    proven_not("gate-test-marked");
    match check(GateMode::Enforce, "gate-test-marked", "POST", "/api/v1/agent/delete") {
        Verdict::Refuse { row, mark, enforced } => {
            assert_eq!(row, "Agents.delete");
            assert_eq!(mark.trust, "network-claimed");
            assert!(enforced);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(check(GateMode::Enforce, "gate-test-marked", "POST", "/agentmux/reactive/inject"), Verdict::Allow);
    assert_eq!(check(GateMode::Enforce, "gate-test-marked", "GET", "/api/v1/agent/memory/read"), Verdict::Allow);
}

#[test]
fn in_shadow_the_refusal_is_a_count_and_off_does_nothing() {
    proven_not("gate-test-shadow");
    assert!(matches!(check(GateMode::Shadow, "gate-test-shadow", "POST", "/api/v1/agent/delete"), Verdict::Refuse { enforced: false, .. }));
    assert_eq!(check(GateMode::Off, "gate-test-shadow", "POST", "/api/v1/agent/delete"), Verdict::Allow);
}

#[test]
fn only_the_persons_own_input_in_the_pane_lifts_the_mark() {
    proven_not("gate-test-lift");
    // None of these is the person typing in the agent's pane.
    for not_the_person in [MessageOrigin::from_sender("agentx"), MessageOrigin::system(), MessageOrigin::chat_user("conv-1")] {
        person_spoke("gate-test-lift", &not_the_person);
        assert!(mark_of("gate-test-lift").is_some(), "{not_the_person:?}");
    }
    person_spoke("gate-test-lift", &MessageOrigin::user());
    assert!(mark_of("gate-test-lift").is_none());
    // The person's Swarm broadcast is theirs too.
    proven_not("gate-test-lift-broadcast");
    person_spoke("gate-test-lift-broadcast", &MessageOrigin::broadcast());
    assert!(mark_of("gate-test-lift-broadcast").is_none());
}

#[test]
fn clearing_an_agent_that_is_not_marked_is_not_an_error() {
    assert!(!clear("gate-test-never-marked"));
}

#[test]
fn the_marks_survive_a_restart_through_their_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("turn_gate_marks.json");
    let mut first = Marks::default();
    first.open(file.clone());
    first.set("b1", Mark { from: "x".into(), trust: "self-declared".into(), msg_id: "m".into(), at_ms: 5 }).unwrap().write();
    first.set("b2", Mark { from: "y".into(), trust: "unverified".into(), msg_id: "n".into(), at_ms: 6 }).unwrap().write();
    first.clear("b2").1.unwrap().write();
    let mut second = Marks::default();
    second.open(file);
    assert_eq!(second.held.len(), 1);
    assert_eq!(second.held["b1"].from, "x");
}

#[test]
fn a_file_that_cannot_be_read_leaves_no_marks_and_no_failure() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("turn_gate_marks.json");
    std::fs::write(&file, "not json").unwrap();
    let mut marks = Marks::default();
    marks.open(file);
    assert!(marks.held.is_empty());
}

#[test]
fn a_mark_nobody_lifted_is_dropped_after_a_month() {
    let mut marks = Marks::default();
    let at = |at_ms| Mark { from: "x".into(), trust: "self-declared".into(), msg_id: "m".into(), at_ms };
    marks.set("old", at(1));
    marks.set("recent", at(KEEP_MS));
    marks.set("new", at(KEEP_MS + 5));
    assert!(!marks.held.contains_key("old"));
    assert!(marks.held.contains_key("recent") && marks.held.contains_key("new"));
}
