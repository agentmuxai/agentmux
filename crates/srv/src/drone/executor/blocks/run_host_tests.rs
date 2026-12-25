// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use serde_json::{json, Value};

use super::*;
use crate::drone::types::{DroneTrigger, NodePosition};

fn node(data: Value) -> FlowNode {
    FlowNode { id: "r1".to_string(), position: NodePosition::default(), data, node_type: None }
}

/// The step's program: a small file of the test's own, which is only looked at, never run. (This test binary has a
/// full path too, but a debug build of it can be larger than a file that is hashed.)
fn program(dir: &Path) -> String {
    let path = dir.join("program");
    std::fs::write(&path, "a program").unwrap();
    path.display().to_string()
}

fn step(dir: &Path, args: &[&str]) -> Value {
    let mut command = vec![program(dir)];
    command.extend(args.iter().map(|a| a.to_string()));
    json!({ "kind": "run", "where": "host", "command": command, "cwd": dir.display().to_string() })
}

#[test]
fn a_host_step_takes_none_of_a_container_steps_settings() {
    let dir = tempfile::tempdir().unwrap();
    for key in NOT_ON_HOST {
        let mut data = step(dir.path(), &[]);
        data[key] = json!({ "A": "b" });
        assert!(parse(&node(data)).unwrap_err().contains(key), "{key}");
    }
}

#[test]
fn a_host_command_is_written_in_full_with_its_program_and_folder() {
    let dir = tempfile::tempdir().unwrap();
    assert!(parse(&node(step(dir.path(), &["--list"]))).is_ok());
    for (at, value) in [("command", json!([program(dir.path()), "{{a.tag}}"])), ("command", json!(["ls"])), ("command", json!([])), ("command", json!("ls -l"))] {
        let mut data = step(dir.path(), &[]);
        data[at] = value.clone();
        assert!(parse(&node(data)).is_err(), "{value}");
    }
    for cwd in [Value::Null, json!(""), json!("relative/folder"), json!("{{a.dir}}")] {
        let mut data = step(dir.path(), &[]);
        data["cwd"] = cwd.clone();
        assert!(parse(&node(data)).is_err(), "{cwd}");
    }
}

#[test]
fn a_batch_file_is_not_a_program() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["build.bat", "build.CMD"] {
        let mut data = step(dir.path(), &[]);
        data["command"] = json!([dir.path().join(name).display().to_string()]);
        assert!(parse(&node(data)).unwrap_err().contains("batch file"), "{name}");
    }
}

#[test]
fn the_digest_follows_the_files_the_command_names() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("verify.txt");
    std::fs::write(&script, "one").unwrap();
    let spec = parse(&node(step(dir.path(), &["verify.txt", "--quiet"]))).unwrap();
    let first = files_digest(&spec).unwrap();
    assert_eq!(files_digest(&spec).unwrap(), first);
    std::fs::write(&script, "two").unwrap();
    assert_ne!(files_digest(&spec).unwrap(), first, "a changed script is another command");
    std::fs::remove_file(&script).unwrap();
    assert_ne!(files_digest(&spec).unwrap(), first, "so is one that is gone");
}

#[test]
fn a_file_that_differs_from_the_one_on_record_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let (changes, goes) = (dir.path().join("verify.txt"), dir.path().join("list.txt"));
    std::fs::write(&changes, "one").unwrap();
    std::fs::write(&goes, "one").unwrap();
    let spec = parse(&node(step(dir.path(), &["verify.txt", "list.txt"]))).unwrap();
    let before = record_of(&file_parts(&spec).unwrap());
    assert!(changed_since(&before, &spec, &file_parts(&spec).unwrap()).is_empty());
    std::fs::write(&changes, "two").unwrap();
    assert_eq!(changed_since(&before, &spec, &file_parts(&spec).unwrap()), vec![changes.display().to_string()]);
    std::fs::remove_file(&goes).unwrap();
    assert_eq!(changed_since(&before, &spec, &file_parts(&spec).unwrap()), vec![changes.display().to_string(), goes.display().to_string()]);
}

#[test]
fn a_character_that_cannot_be_seen_is_not_written_into_a_command() {
    let dir = tempfile::tempdir().unwrap();
    // A direction mark, a zero-width space, a line break.
    for hidden in ["\u{200F}", "\u{200B}", "\n"] {
        let data = step(dir.path(), &[&format!("--to{hidden}=x")]);
        assert!(parse(&node(data)).unwrap_err().contains("can't be seen"), "{hidden:?}");
        let mut data = step(dir.path(), &[]);
        data["cwd"] = json!(format!("{}{hidden}x", dir.path().display()));
        assert!(parse(&node(data)).unwrap_err().contains("can't be seen"), "cwd {hidden:?}");
    }
}

#[test]
fn the_digest_follows_the_working_folder() {
    let dir = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let spec = parse(&node(step(dir.path(), &["--list"]))).unwrap();
    let elsewhere = HostSpec { cwd: other.path().display().to_string(), ..spec.clone() };
    assert_ne!(files_digest(&spec).unwrap(), files_digest(&elsewhere).unwrap());
}

#[cfg(unix)]
#[test]
fn a_program_too_large_to_be_checked_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let spec = parse(&node(step(dir.path(), &[]))).unwrap();
    // Sparse, and its size is looked at before any of it is read.
    std::fs::OpenOptions::new().write(true).open(&spec.command[0]).unwrap().set_len(MAX_HASHED_BYTES + 1).unwrap();
    assert!(files_digest(&spec).unwrap_err().contains("too large"));
}

#[test]
fn a_program_that_is_not_there_has_no_digest() {
    let dir = tempfile::tempdir().unwrap();
    let mut data = step(dir.path(), &[]);
    data["command"] = json!([dir.path().join("nothing-here").display().to_string()]);
    assert!(files_digest(&parse(&node(data)).unwrap()).unwrap_err().contains("no program"));
}

#[test]
fn any_trigger_but_a_schedule_or_a_persons_start_is_outside() {
    let drone = |kind: &str, enabled: bool| -> DroneDefinition {
        let trigger: DroneTrigger = serde_json::from_value(json!({ "id": "t", "kind": kind, "enabled": enabled })).unwrap();
        serde_json::from_value(json!({ "id": "d", "name": "d", "created_at": 0, "updated_at": 0, "triggers": [trigger] })).unwrap()
    };
    for kind in ["cron", "every", "once", "manual"] {
        assert!(!started_from_outside(&drone(kind, true)), "{kind}");
    }
    assert!(started_from_outside(&drone("event", true)));
    assert!(started_from_outside(&drone("something-new", true)));
    assert!(!started_from_outside(&drone("event", false)), "a trigger that is off starts nothing");
}

#[cfg(unix)]
#[tokio::test]
async fn the_command_is_not_given_agentmuxs_environment() {
    let dir = tempfile::tempdir().unwrap();
    let spec = HostSpec { command: vec!["/usr/bin/env".into()], cwd: dir.path().display().to_string(), ok_exit_codes: vec![0], timeout_seconds: 30 };
    let out = spawn(&spec).await.unwrap();
    assert_eq!(out.exit_code, 0);
    assert!(!out.stdout.contains("CARGO_"), "{}", out.stdout);
    for line in out.stdout.lines() {
        let name = line.split('=').next().unwrap_or_default();
        assert!(KEPT_ENV.contains(&name), "{name}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_command_that_runs_too_long_is_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let spec = HostSpec { command: vec!["/bin/sleep".into(), "30".into()], cwd: dir.path().display().to_string(), ok_exit_codes: vec![0], timeout_seconds: 1 };
    assert!(spawn(&spec).await.unwrap_err().contains("longer than 1 seconds"));
}
