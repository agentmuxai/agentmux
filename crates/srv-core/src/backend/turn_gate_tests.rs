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
    assert_eq!(check(GateMode::Enforce, "gate-test-unmarked", "POST", "/api/v1/agent/delete", b""), Verdict::Allow);
}

#[test]
fn a_marked_agent_is_refused_a_gated_call_and_not_a_free_one() {
    proven_not("gate-test-marked");
    match check(GateMode::Enforce, "gate-test-marked", "POST", "/api/v1/agent/delete", b"") {
        Verdict::Refuse { row, mark, enforced } => {
            assert_eq!(row, "Agents.delete");
            assert_eq!(mark.trust, "network-claimed");
            assert!(enforced);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(check(GateMode::Enforce, "gate-test-marked", "POST", "/agentmux/reactive/inject", b""), Verdict::Allow);
    assert_eq!(check(GateMode::Enforce, "gate-test-marked", "GET", "/api/v1/agent/memory/read", b""), Verdict::Allow);
}

#[test]
fn in_shadow_the_refusal_is_a_count_and_off_does_nothing() {
    proven_not("gate-test-shadow");
    assert!(matches!(check(GateMode::Shadow, "gate-test-shadow", "POST", "/api/v1/agent/delete", b""), Verdict::Refuse { enforced: false, .. }));
    assert_eq!(check(GateMode::Off, "gate-test-shadow", "POST", "/api/v1/agent/delete", b""), Verdict::Allow);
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
fn a_confirm_of_the_root_ends_the_marks_carried_from_it_that_nothing_else_holds() {
    proven_not("gate-test-own-root");
    mark_carried("gate-test-own-carried", "someone", "network-claimed", "msg-2", 2, &["gate-test-own-root".to_string()]);
    // A second carried mark, which a message from another root holds too.
    proven_not("gate-test-own-second");
    mark_carried("gate-test-own-held", "someone", "network-claimed", "msg-4", 4, &["gate-test-own-root".to_string()]);
    mark_carried("gate-test-own-held", "another", "network-claimed", "msg-5", 5, &["gate-test-own-second".to_string()]);
    assert!(confirm_message("gate-test-own-root", "msg-1"));
    assert!(mark_of("gate-test-own-root").is_none());
    assert!(mark_of("gate-test-own-carried").is_none(), "carried from it, and nothing else holds it");
    assert!(mark_of("gate-test-own-held").is_some(), "another message holds it");
    assert_eq!(roots_of("gate-test-own-held"), ["gate-test-own-second"], "held by the other root alone");
    assert!(!confirm_message("gate-test-own-root", "msg-1"), "nothing to lift the second time");
    // The person's Clear still lifts the whole line.
    proven_not("gate-test-line-root");
    mark_carried("gate-test-line-carried", "someone", "network-claimed", "msg-3", 3, &["gate-test-line-root".to_string()]);
    assert!(clear("gate-test-line-root"));
    assert!(mark_of("gate-test-line-carried").is_none());
    assert!(clear("gate-test-own-second"));
    assert!(mark_of("gate-test-own-held").is_none());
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
    first.set("b1", Mark { from: "x".into(), trust: "self-declared".into(), msg_id: "m".into(), at_ms: 5, roots: Vec::new(), since_ms: 0, ended: Vec::new(), earlier: Vec::new() }).unwrap().write();
    first.set("b2", Mark { from: "y".into(), trust: "unverified".into(), msg_id: "n".into(), at_ms: 6, roots: Vec::new(), since_ms: 0, ended: Vec::new(), earlier: Vec::new() }).unwrap().write();
    first.clear("b2").2.unwrap().write();
    let mut second = Marks::default();
    second.open(file);
    assert_eq!(second.held.len(), 1);
    assert_eq!(second.held["b1"].from, "x");
}

#[test]
fn a_call_the_hook_could_not_read_is_refused_under_enforce_and_counted_in_shadow() {
    let before = refusals_counted("Harness", "unreadable");
    assert!(!unreadable_harness(GateMode::Off));
    assert_eq!(refusals_counted("Harness", "unreadable"), before, "off counts nothing");
    assert!(!unreadable_harness(GateMode::Shadow));
    assert!(unreadable_harness(GateMode::Enforce));
    assert_eq!(refusals_counted("Harness", "unreadable"), before + 2);
}

#[test]
fn a_mark_is_still_there_after_an_upgrade() {
    let root = tempfile::tempdir().unwrap();
    let versions = root.path().join("channels/stable/versions");
    let old_data = versions.join("0.59.26").join("data");
    std::fs::create_dir_all(old_data.join("db")).unwrap();
    rusqlite::Connection::open(old_data.join("db").join("objects.db")).unwrap().execute_batch("CREATE TABLE t (v TEXT)").unwrap();
    let mut before = Marks::default();
    before.open(old_data.join("turn_gate_marks.json"));
    before.set("b1", Mark { from: "x".into(), trust: "self-declared".into(), msg_id: "m".into(), at_ms: 5, roots: Vec::new(), since_ms: 0, ended: Vec::new(), earlier: Vec::new() }).unwrap().write();

    let new_data = versions.join("0.59.27").join("data");
    assert!(crate::migrations::carry_forward::from_previous_version(&new_data.join("db"), "0.59.27").is_some());

    let mut after = Marks::default();
    after.open(new_data.join("turn_gate_marks.json"));
    assert_eq!(after.held.get("b1").map(|mark| mark.from.as_str()), Some("x"));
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
fn a_route_that_serves_several_actions_is_told_by_its_body() {
    let call = |path: &str, body: &str| classify_call("POST", path, body.as_bytes());
    assert_eq!(call("/agentmux/work/act", r#"{"action":"reassign","id":"1"}"#), Row::Gated("Tasks.reassign"));
    assert_eq!(call("/agentmux/work/act", r#"{"action":"release"}"#), Row::Gated("Tasks.take_back"));
    assert_eq!(call("/agentmux/work/act", r#"{"action":"update"}"#), Row::Free, "an action that is the agent's own");
    assert_eq!(call("/agentmux/work/act", "not json"), Row::Free);
    assert_eq!(call("/agentmux/work/boards", r#"{"action":"delete"}"#), Row::Gated("Tasks.board_delete"));
    assert_eq!(call("/api/v1/google/gmail", r#"{"action":"trash_thread"}"#), Row::Gated("Gmail.trash_thread"));
    assert_eq!(call("/api/v1/google/gmail", r#"{"action":"search_threads"}"#), Row::Free, "a read");
    assert_eq!(call("/api/v1/agent/skill", r#"{"action":"bind"}"#), Row::Gated("Skills.bind"));
    assert_eq!(call("/api/v1/agent/skill", r#"{"action":"list"}"#), Row::Free);
    assert_eq!(call("/api/v1/agent/move-in", r#"{"action":"undo"}"#), Row::Gated("MoveIn.undo"));
    assert_eq!(call("/api/v1/agent/supervisor", r#"{"action":"status"}"#), Row::Free);
    assert_eq!(call("/api/v1/agent/supervisor", r#"{"action":"set_mode"}"#), Row::Gated("Supervisor.set_mode"));
}

#[test]
fn a_grant_with_the_level_off_is_an_ungrant_and_any_other_is_a_grant() {
    let call = |body: &str| classify_call("POST", "/api/v1/google/grant", body.as_bytes());
    assert_eq!(call(r#"{"level":"off"}"#), Row::Gated("Google.ungrant"));
    assert_eq!(call(r#"{"level":"read"}"#), Row::Gated("Google.grant"));
    assert_eq!(call(r#"{}"#), Row::Gated("Google.grant"));
    assert_eq!(call("garbage"), Row::Gated("Google.grant"), "a body that cannot be read is not a way past");
}

#[test]
fn a_remote_operation_is_gated_unless_it_only_reads() {
    let call = |body: &str| classify_call("POST", "/api/v1/agent/remote/op", body.as_bytes());
    assert_eq!(call(r#"{"op":"app.version"}"#), Row::Free);
    assert_eq!(call(r#"{"op":"agents.stop"}"#), Row::Gated("Remote.op"));
    assert_eq!(call(r#"{"op":"something.new"}"#), Row::Gated("Remote.op"), "an operation nobody listed is not a read");
    assert_eq!(call(r#"{}"#), Row::Gated("Remote.op"));
    assert_eq!(call("garbage"), Row::Gated("Remote.op"));
}

#[test]
fn a_marked_agents_body_row_is_refused_and_an_unmarked_one_is_not() {
    proven_not("gate-test-body");
    let act = br#"{"action":"cancel","id":"7"}"#;
    assert!(matches!(check(GateMode::Enforce, "gate-test-body", "POST", "/agentmux/work/act", act), Verdict::Refuse { row: "Tasks.cancel", .. }));
    assert_eq!(check(GateMode::Enforce, "gate-test-body", "POST", "/agentmux/work/act", br#"{"action":"update"}"#), Verdict::Allow);
    assert_eq!(check(GateMode::Enforce, "gate-test-unmarked-body", "POST", "/agentmux/work/act", act), Verdict::Allow);
    assert!(needs_body("POST", "/agentmux/work/act") && needs_body("POST", "/api/v1/agent/remote/op"));
    assert!(!needs_body("POST", "/api/v1/agent/delete"));
}

#[test]
fn the_agents_own_tools_that_do_what_a_gated_call_does_are_rows_and_the_rest_are_free() {
    for tool in ["Bash", "PowerShell", "Write", "Edit", "MultiEdit", "NotebookEdit", "WebFetch", "WebSearch"] {
        assert!(harness_row(tool).is_some(), "{tool}");
    }
    for free in ["Read", "Grep", "Glob", "TodoWrite", "Task", "mcp__agentmux__Message"] {
        assert_eq!(harness_row(free), None, "{free}");
    }
    let matcher = harness_matcher();
    assert!(matcher.starts_with("^(") && matcher.ends_with(")$") && matcher.contains("Write|Edit"), "{matcher}");
}

#[test]
fn a_marked_agents_harness_call_is_refused_on_enforce_counted_on_shadow_and_ignored_when_off() {
    proven_not("gate-test-harness");
    assert!(check_harness(GateMode::Enforce, "gate-test-harness", "Bash", "d1", "Bash command=ls", 10));
    assert!(!check_harness(GateMode::Shadow, "gate-test-harness", "Bash", "d1", "Bash command=ls", 10));
    assert!(!check_harness(GateMode::Off, "gate-test-harness", "Bash", "d1", "Bash command=ls", 10));
    assert!(!check_harness(GateMode::Enforce, "gate-test-harness", "Read", "d2", "Read", 10), "a free tool");
    assert!(!check_harness(GateMode::Enforce, "gate-test-harness-unmarked", "Bash", "d1", "Bash command=ls", 10), "an agent no message marked");
}

#[test]
fn a_refused_harness_call_waits_on_the_panel_and_an_allow_lets_that_call_through_once() {
    use crate::backend::turn_gate_panel as panel;
    proven_not("gate-test-harness-allow");
    let block = "gate-test-harness-allow";
    assert!(check_harness(GateMode::Enforce, block, "Write", "digest-1", "Write file_path=/a", 10));
    let calls = panel::view(block).calls;
    assert_eq!((calls.len(), calls[0].row.as_str(), calls[0].summary.as_str()), (1, "Harness.write", "Write file_path=/a"));
    assert_eq!(panel::answer(block, panel::Answer::Allow, &calls[0].id, 20), "answered");
    assert!(!check_harness(GateMode::Enforce, block, "Write", "digest-1", "Write file_path=/a", 30), "the call the person allowed");
    assert!(!check_harness(GateMode::Enforce, block, "Write", "digest-1", "Write file_path=/a", 31), "the same question again at once is the same call");
    assert!(check_harness(GateMode::Enforce, block, "Write", "digest-1", "Write file_path=/a", 30 + 5_000), "once");
    assert!(check_harness(GateMode::Enforce, block, "Write", "digest-2", "Write file_path=/b", 32), "another call");
    assert!(mark_of(block).is_some(), "an allow does not lift the mark");
}

#[test]
fn only_claude_code_has_its_own_tools_covered_and_only_while_the_gate_is_on() {
    assert_eq!(scope_of(GateMode::Shadow, "codex"), Some("muxapi_only"));
    assert_eq!(scope_of(GateMode::Enforce, "gemini"), Some("muxapi_only"));
    assert_eq!(scope_of(GateMode::Enforce, "claude"), None);
    assert_eq!(scope_of(GateMode::Shadow, "Claude"), None);
    assert_eq!(scope_of(GateMode::Off, "codex"), None, "the gate is off");
}

#[test]
fn an_allow_of_an_own_tool_covers_the_same_question_asked_twice_and_not_another_call() {
    use crate::backend::turn_gate_panel as panel;
    let block = "gate-test-twice";
    mark(block, "a-sender", "network-claimed", "m-twice", agentmux_common::time::now_ms_u64());
    assert!(check_harness(GateMode::Enforce, block, "Bash", "d-1", "Bash command=ls", 10));
    let id = panel::view(block).calls[0].id.clone();
    assert_eq!(panel::answer(block, panel::Answer::Allow, &id, 20), "answered");
    assert!(!check_harness(GateMode::Enforce, block, "Bash", "d-1", "Bash command=ls", 30), "the hook the settings and the command line both name");
    assert!(!check_harness(GateMode::Enforce, block, "Bash", "d-1", "Bash command=ls", 31), "and a third question in the same moment");
    assert!(check_harness(GateMode::Enforce, block, "Bash", "d-2", "Bash command=pwd", 32), "another call is not covered");
}

/// The blocks of `marks` that hold a mark, in order.
fn held_in(marks: &Marks) -> Vec<&str> {
    let mut blocks: Vec<&str> = marks.held.keys().map(String::as_str).collect();
    blocks.sort_unstable();
    blocks
}

fn marked_at(marks: &mut Marks, block: &str, msg: &str, at_ms: u64, root: &str) {
    marks.set(block, Mark { from: "someone".into(), trust: "network-claimed".into(), msg_id: msg.into(), at_ms, roots: Some(root).filter(|r| !r.is_empty()).map(str::to_string).into_iter().collect(), since_ms: 0, ended: Vec::new(), earlier: Vec::new() });
}

// On a `Marks` of their own: ending the shared marks by time would end other tests' too.
#[test]
fn a_mark_ends_a_day_after_the_last_message_that_holds_it() {
    let mut marks = Marks::default();
    marked_at(&mut marks, "one", "m-1", 1_000, "");
    assert!(marks.expire(1_000 + EXPIRE_MS - 1).0.ended.is_empty());
    marks.hold("one", Holder { from: "another".into(), trust: "unverified".into(), msg_id: "m-2".into(), roots: Vec::new(), since_ms: 0, ended: Vec::new() }, 5_000);
    assert!(marks.expire(1_000 + EXPIRE_MS).0.ended.is_empty(), "a later message starts its day again");
    assert_eq!(marks.expire(5_000 + EXPIRE_MS).0.ended, vec!["one".to_string()]);
    assert!(held_in(&marks).is_empty());
}

#[test]
fn a_carried_mark_ends_with_its_root_and_a_later_mark_stays() {
    let mut marks = Marks::default();
    marked_at(&mut marks, "root", "m-1", 1_000, "");
    marked_at(&mut marks, "carried", "m-2", 9_000, "root");
    marked_at(&mut marks, "fresh", "m-3", 9_000, "");
    assert_eq!(marks.expire(1_000 + EXPIRE_MS).0.ended.len(), 2);
    assert_eq!(held_in(&marks), vec!["fresh"]);
}

#[test]
fn an_old_mark_read_back_after_a_restart_still_ends() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("marks.json");
    let mut before = Marks::default();
    before.open(file.clone());
    before.set("one", Mark { from: "someone".into(), trust: "network-claimed".into(), msg_id: "m-1".into(), at_ms: 1_000, roots: Vec::new(), since_ms: 0, ended: Vec::new(), earlier: Vec::new() }).unwrap().write();
    let mut after = Marks::default();
    after.open(file);
    assert_eq!(held_in(&after), vec!["one"], "a restart alone lifts nothing");
    assert_eq!(after.expire(1_000 + EXPIRE_MS).0.ended, vec!["one".to_string()]);
}

#[test]
fn a_carried_mark_another_message_holds_outlives_its_root() {
    let mut marks = Marks::default();
    marked_at(&mut marks, "root", "m-1", 1_000, "");
    marked_at(&mut marks, "carried", "m-2", 2_000, "root");
    marks.hold("carried", Holder { from: "another".into(), trust: "host-verified".into(), msg_id: "m-3".into(), roots: Vec::new(), since_ms: 0, ended: Vec::new() }, 9_000);
    assert_eq!(marks.expire(1_000 + EXPIRE_MS).0.ended, vec!["root".to_string()]);
    assert_eq!(held_in(&marks), vec!["carried"]);
    assert!(marks.held["carried"].roots.is_empty(), "it stands on its own now");
    assert_eq!(marks.held["carried"].msg_id, "m-3", "and names the message that still holds it");
    assert_eq!(marks.expire(9_000 + EXPIRE_MS).0.ended, vec!["carried".to_string()]);
}

#[test]
fn a_message_another_root_still_holds_says_which_root_ended_and_when() {
    let mut marks = Marks::default();
    marked_at(&mut marks, "a", "m-a", 1_000, "");
    marked_at(&mut marks, "b", "m-b", 5_000, "");
    let both = vec!["a".to_string(), "b".to_string()];
    marks.set("c", Mark { from: "b".into(), trust: "network-claimed".into(), msg_id: "m-c".into(), at_ms: 6_000, roots: both, since_ms: 6_000, ended: Vec::new(), earlier: Vec::new() });
    marks.expire(1_000 + EXPIRE_MS);
    assert_eq!(marks.held["c"].roots, vec!["b".to_string()]);
    assert_eq!(marks.held["c"].ended, vec![Ended { root: "a".into(), at_ms: 1_000 + EXPIRE_MS }]);
    assert_eq!(marks.held["c"].since_ms, 6_000);
}

#[test]
fn a_root_that_ends_again_is_kept_once_with_its_latest_end() {
    let mut marks = Marks::default();
    let carried = |roots: &[&str]| roots.iter().map(|r| r.to_string()).collect::<Vec<_>>();
    marks.set("c", Mark { from: "x".into(), trust: "network-claimed".into(), msg_id: "m-c".into(), at_ms: 1, roots: carried(&["a", "b"]), since_ms: 1, ended: Vec::new(), earlier: Vec::new() });
    marks.end_root("a", 100, &mut Touched::default());
    marks.hold("c", Holder { from: "x".into(), trust: "network-claimed".into(), msg_id: "m-c".into(), roots: carried(&["a"]), since_ms: 150, ended: Vec::new() }, 150);
    assert_eq!(marks.held["c"].roots, carried(&["a", "b"]), "carried again");
    marks.end_root("a", 200, &mut Touched::default());
    assert_eq!(marks.held["c"].ended, vec![Ended { root: "a".into(), at_ms: 200 }]);
}

#[test]
fn a_carried_message_whose_root_pane_is_gone_keeps_its_age_and_says_so() {
    let mut marks = Marks::default();
    marked_at(&mut marks, "gone", "m-a", 1_000, "");
    marks.set("c", Mark { from: "x".into(), trust: "network-claimed".into(), msg_id: "m-c".into(), at_ms: 2_000, roots: vec!["gone".into()], since_ms: 2_000, ended: Vec::new(), earlier: Vec::new() });
    marks.drop_blocks(&["gone".to_string()], 90_000);
    let mark = &marks.held["c"];
    assert!(mark.roots.is_empty());
    assert_eq!(mark.ended, vec![Ended { root: "gone".into(), at_ms: 90_000 }]);
    assert_eq!((mark.at_ms, mark.since_ms), (90_000, 2_000), "its day starts again; its age does not");
}

#[test]
fn a_later_message_from_the_same_root_does_not_make_an_old_mark_look_new() {
    let mut marks = Marks::default();
    marked_at(&mut marks, "root", "m-1", 1_000, "");
    let carried = |msg: &str, at_ms: u64| Mark { from: "x".into(), trust: "network-claimed".into(), msg_id: msg.into(), at_ms, roots: vec!["root".into()], since_ms: at_ms, ended: Vec::new(), earlier: Vec::new() };
    marks.set("c", carried("m-2", 2_000));
    marks.set("c", carried("m-3", 900_000));
    let held = marks.held["c"].messages();
    assert_eq!(held.len(), 1);
    assert_eq!((held[0].msg_id.as_str(), held[0].since_ms), ("m-3", 2_000));
}

#[test]
fn a_mark_written_before_it_had_an_arrival_time_takes_the_one_it_has() {
    let mark: Mark = serde_json::from_str(r#"{"from":"x","trust":"unverified","msg_id":"m-2","at_ms":5,"earlier":[{"from":"y","trust":"unverified","msg_id":"m-1"}]}"#).unwrap();
    assert_eq!(mark.since_ms, 5);
    assert_eq!(mark.earlier[0].since_ms, 0, "not recorded");
}

// Under `enforce` nothing ends by age, so this can run on the shared marks: a mark from long ago stands, also after the mode
// was `shadow`.
#[test]
fn under_enforce_an_old_mark_stands_and_off_ends_none_by_age_either() {
    mark("gate-test-enforce", "someone", "network-claimed", "msg-old", 1);
    let now = agentmux_common::time::now_ms_u64();
    for mode in [GateMode::Enforce, GateMode::Off] {
        assert_eq!(expire_marks(mode, now, |_| false), 0, "{mode:?}");
        assert!(mark_of("gate-test-enforce").is_some(), "{mode:?}");
    }
    assert!(clear("gate-test-enforce"));
}

#[test]
fn the_mark_of_a_block_that_is_gone_is_removed_and_what_it_carried_stands() {
    let mut marks = Marks::default();
    marked_at(&mut marks, "gone", "m-1", 1_000, "");
    marked_at(&mut marks, "carried", "m-2", 2_000, "gone");
    assert_eq!(marks.drop_blocks(&["gone".to_string(), "never-marked".to_string()], 3_000).0, vec!["gone".to_string()]);
    assert_eq!(held_in(&marks), vec!["carried"]);
    assert!(marks.held["carried"].roots.is_empty());
}

/// A message of work carried to `block` from `roots`, as `mark_carried` takes it.
fn carried(marks: &mut Marks, block: &str, msg: &str, roots: &[String]) {
    let roots = roots.iter().filter(|r| *r != block).cloned().collect();
    let holder = Holder { from: format!("sender-of-{msg}"), trust: "network-claimed".into(), msg_id: msg.into(), roots, since_ms: 0, ended: Vec::new() };
    if marks.held.contains_key(block) {
        marks.hold(block, holder, 2_000);
    } else {
        let Holder { from, trust, msg_id, roots, since_ms, ended } = holder;
        marks.set(block, Mark { from, trust, msg_id, at_ms: 2_000, roots, since_ms, ended, earlier: Vec::new() });
    }
}

fn passed_on(marks: &Marks, block: &str) -> Vec<String> {
    marks.held[block].roots_passed_on(block)
}

#[test]
fn a_mark_held_from_two_roots_outlives_either_and_so_does_what_it_passed_on() {
    let mut marks = Marks::default();
    marked_at(&mut marks, "a", "m-a", 1_000, "");
    marked_at(&mut marks, "d", "m-d", 1_000, "");
    let roots = passed_on(&marks, "a");
    carried(&mut marks, "b", "m-ab", &roots);
    let from_d = passed_on(&marks, "d");
    carried(&mut marks, "b", "m-db", &from_d);
    let from_b = passed_on(&marks, "b");
    assert_eq!(from_b, ["a", "d"]);
    carried(&mut marks, "c", "m-bc", &from_b);

    assert!(marks.confirm("a", "m-a").0);
    assert_eq!(held_in(&marks), vec!["b", "c", "d"]);
    assert_eq!((marks.held["b"].msg_id.as_str(), passed_on(&marks, "b")), ("m-db", vec!["d".to_string()]), "it names who still holds it");
    assert_eq!(passed_on(&marks, "c"), ["d"]);

    assert!(marks.confirm("d", "m-d").0);
    assert!(held_in(&marks).is_empty());
}

#[test]
fn two_messages_from_one_root_end_with_it() {
    let mut marks = Marks::default();
    marked_at(&mut marks, "a", "m-a", 1_000, "");
    let from_a = passed_on(&marks, "a");
    carried(&mut marks, "b", "m-1", &from_a);
    carried(&mut marks, "b", "m-2", &from_a);
    assert!(marks.confirm("a", "m-a").0);
    assert!(held_in(&marks).is_empty());
}

#[test]
fn two_carried_agents_that_keep_writing_to_each_other_end_with_their_root() {
    let mut marks = Marks::default();
    marked_at(&mut marks, "d", "m-d", 1_000, "");
    let roots = passed_on(&marks, "d");
    carried(&mut marks, "a", "m-1", &roots);
    let roots = passed_on(&marks, "d");
    carried(&mut marks, "b", "m-2", &roots);
    for n in 0..MAX_EARLIER + 5 {
        let (from, to) = if n % 2 == 0 { ("a", "b") } else { ("b", "a") };
        let roots = passed_on(&marks, from);
        carried(&mut marks, to, &format!("m-x{n}"), &roots);
    }
    assert!(marks.confirm("d", "m-d").0);
    assert!(held_in(&marks).is_empty());
}

#[test]
fn a_confirm_of_an_agents_own_message_ends_it_as_a_root_while_others_still_hold_its_mark() {
    let mut marks = Marks::default();
    marked_at(&mut marks, "a", "m-a", 1_000, "");
    marked_at(&mut marks, "d", "m-d", 1_000, "");
    let roots = passed_on(&marks, "d");
    carried(&mut marks, "a", "m-da", &roots);
    let roots = passed_on(&marks, "a");
    carried(&mut marks, "b", "m-ab", &roots);

    assert!(!marks.confirm("a", "m-a").0, "d's message still holds it");
    assert_eq!(passed_on(&marks, "a"), ["d"]);
    assert_eq!(passed_on(&marks, "b"), ["d"]);
    assert!(!marks.confirm("a", "m-da").0, "a carried message is not confirmed here");
    assert!(marks.confirm("d", "m-d").0);
    assert!(held_in(&marks).is_empty());
}

#[test]
fn a_releasing_person_leaves_what_another_root_holds() {
    let mut marks = Marks::default();
    marked_at(&mut marks, "a", "m-a", 1_000, "");
    marked_at(&mut marks, "d", "m-d", 1_000, "");
    let roots = passed_on(&marks, "a");
    carried(&mut marks, "b", "m-ab", &roots);
    let from_d = passed_on(&marks, "d");
    carried(&mut marks, "b", "m-db", &from_d);
    assert!(marks.clear("a").0);
    assert_eq!(held_in(&marks), vec!["b", "d"]);
    assert_eq!(passed_on(&marks, "b"), ["d"]);
}

#[test]
fn a_message_carried_from_a_gone_root_and_a_standing_one_stays_after_the_standing_one_is_answered() {
    let mut marks = Marks::default();
    marked_at(&mut marks, "a", "m-a", 1_000, "");
    marked_at(&mut marks, "d", "m-d", 1_000, "");
    let roots = passed_on(&marks, "a");
    carried(&mut marks, "b", "m-ab", &roots);
    let roots = passed_on(&marks, "d");
    carried(&mut marks, "b", "m-db", &roots);
    let roots = passed_on(&marks, "b");
    carried(&mut marks, "c", "m-bc", &roots);
    marks.drop_blocks(&["a".to_string()], 3_000);
    assert!(marks.confirm("d", "m-d").0);
    assert_eq!(held_in(&marks), vec!["b", "c"]);
    assert!(marks.held["c"].is_root(), "nobody can answer for a, so it stands as c's own");
}

#[test]
fn what_becomes_its_own_when_a_root_is_gone_has_a_day_from_then() {
    let mut marks = Marks::default();
    marked_at(&mut marks, "gone", "m-1", 1_000, "");
    marked_at(&mut marks, "carried", "m-2", 2_000, "gone");
    marks.drop_blocks(&["gone".to_string()], 1_000 + EXPIRE_MS);
    assert!(marks.expire(1_000 + EXPIRE_MS).0.ended.is_empty());
    assert_eq!(marks.expire(1_000 + 2 * EXPIRE_MS).0.ended, vec!["carried".to_string()]);
}

#[test]
fn two_agents_with_messages_of_their_own_that_keep_sending_each_other_work_still_end() {
    let mut marks = Marks::default();
    marked_at(&mut marks, "a", "m-a", 1_000, "");
    marked_at(&mut marks, "d", "m-d", 1_000, "");
    for n in 0..8 {
        let (from, to) = if n % 2 == 0 { ("a", "d") } else { ("d", "a") };
        let roots = passed_on(&marks, from);
        carried(&mut marks, to, &format!("m-x{n}"), &roots);
    }
    assert!(marks.expire(1_000 + EXPIRE_MS - 1).0.ended.is_empty());
    marks.expire(1_000 + EXPIRE_MS);
    assert!(held_in(&marks).is_empty());
}

#[test]
fn what_was_carried_stands_as_long_as_its_root_does() {
    let mut marks = Marks::default();
    marked_at(&mut marks, "root", "m-1", 1_000, "");
    marked_at(&mut marks, "carried", "m-2", 1_000, "root");
    marks.hold("root", Holder { from: "another".into(), trust: "unverified".into(), msg_id: "m-3".into(), roots: Vec::new(), since_ms: 0, ended: Vec::new() }, 9_000);
    assert!(marks.expire(1_000 + EXPIRE_MS).0.ended.is_empty());
    assert_eq!(held_in(&marks), vec!["carried", "root"]);
}

#[test]
fn what_was_carried_from_an_agent_that_is_no_root_ends() {
    let mut marks = Marks::default();
    marked_at(&mut marks, "carried", "m-2", 2_000, "nobody");
    assert_eq!(marks.expire(2_000).0.ended, vec!["carried".to_string()]);
}

#[test]
fn a_mark_stored_with_one_root_reads_with_that_root() {
    let text = r#"{"from":"x","trust":"unverified","msg_id":"m-2","at_ms":5,"root":"a","earlier":[{"from":"y","trust":"unverified","msg_id":"m-1"}]}"#;
    let mark: Mark = serde_json::from_str(text).unwrap();
    assert_eq!(mark.roots, ["a"]);
    assert_eq!(mark.earlier[0].roots, ["a"]);
    assert!(!mark.is_root());
}
