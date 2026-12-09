// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::server::remote_ops::op::RemoteOpResult;

fn peer(name: &str, os: &str, port: u16) -> LanInstance {
    serde_json::from_value(json!({
        "instance_id": format!("i-{name}"), "hostname": name, "version": "0.60.66", "os": os,
        "address": format!("{name}.example"), "port": port, "agents": [], "first_seen": 1, "last_seen": 1, "other_ttl_secs": 120,
    }))
    .unwrap()
}

fn run_on(host: &str, label: &str) -> RunOn {
    RunOn { host: host.to_string(), label: label.to_string() }
}

#[test]
fn a_target_is_found_by_name_or_by_the_first_peer_of_an_operating_system() {
    let peers = vec![peer("starpower", "macos", 7380), peer("gamerlove", "windows", 29700), peer("charlie", "linux", 29700), peer("bookee", "linux", 29701)];
    assert_eq!(target_of(&peers, &run_on("charlie", "")).unwrap().hostname, "charlie");
    // By label: the first by name, so the same machine every time.
    assert_eq!(target_of(&peers, &run_on("", "os:linux")).unwrap().hostname, "bookee");
    assert_eq!(target_of(&peers, &run_on("", "os:Windows")).unwrap().hostname, "gamerlove");
    assert!(target_of(&peers, &run_on("nobody", "")).unwrap_err().contains("no machine"));
    assert!(target_of(&peers, &run_on("", "os:plan9")).unwrap_err().contains("no LAN peer runs plan9"));
    assert!(target_of(&peers, &run_on("", "tag:nightly")).unwrap_err().contains("os:<name>"));
}

#[test]
fn a_run_that_has_ended_closes_the_row_and_one_that_goes_on_does_not() {
    assert_eq!(closing("charlie", &json!({ "status": "running", "ended_at": 0 })), None);
    assert_eq!(closing("charlie", &json!({ "status": "done", "ended_at": 9 })), Some((true, "the run on charlie ended done".to_string())));
    let failed = closing("charlie", &json!({ "status": "error", "ended_at": 9 })).unwrap();
    assert!(!failed.0 && failed.1.contains("ended error"), "{failed:?}");
}

fn answer(status: OpStatus, result: Value, refused: Option<&str>) -> RemoteOpResult {
    RemoteOpResult { status, result, audit_id: String::new(), refused_reason: refused.map(str::to_string) }
}

#[test]
fn the_answer_to_a_start_is_a_run_id_or_a_reason_for_the_row() {
    assert_eq!(started("charlie", &answer(OpStatus::Done, json!({ "run_id": "r-9" }), None)).unwrap(), "r-9");
    let asked = started("charlie", &answer(OpStatus::Done, json!({ "asked": true, "request_id": "q" }), None)).unwrap_err();
    assert!(asked.contains("asked its owner first") && asked.contains("give this job's agent"), "{asked}");
    let none = started("charlie", &answer(OpStatus::Done, json!({}), None)).unwrap_err();
    assert!(none.contains("no run id"), "{none}");
    let refused = started("charlie", &answer(OpStatus::Refused, json!({}), Some("needs_certificate"))).unwrap_err();
    assert!(refused.contains("needs_certificate"), "{refused}");
    // A drone that is not there is a target that is missing, as a machine that is not.
    let missing = started("charlie", &answer(OpStatus::Failed, json!({ "message": "NOT_FOUND: no drone named \"x\"" }), None)).unwrap_err();
    assert!(missing.starts_with(reason::TARGET_MISSING), "{missing}");
}
