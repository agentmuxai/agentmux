// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const CLI: u32 = 10;

fn process(pid: u32, parent: u32, exe: &str) -> TrackedProcess {
    TrackedProcess { pid, command: exe.into(), rss_bytes: 0, started_at_ms: 0, parent_pid: Some(parent), exe: exe.into() }
}

fn task(label: &str, pid: Option<i64>) -> BackgroundTaskEntry {
    BackgroundTaskEntry { id: label.into(), label: label.into(), pid, ..Default::default() }
}

/// A call through the Bash tool: a shell, the wrapper and the program, from process `pid` on.
fn call(pid: u32, parent: u32, program: &str) -> Vec<TrackedProcess> {
    vec![process(pid, parent, "bash"), process(pid + 1, pid, "agentmux-bashwrap"), process(pid + 2, pid + 1, program)]
}

fn sorted(members: &[TrackedProcess], tasks: &[BackgroundTaskEntry], cli_runs: bool) -> LeftRunning {
    sort(Seen {
        members,
        cli: if cli_runs { HashSet::from([CLI]) } else { HashSet::new() },
        adopted: HashSet::new(),
        task_pids: tasks.iter().filter_map(|t| t.pid).map(|p| p as u32).filter(|p| members.iter().any(|m| m.pid == *p)).collect(),
        tasks,
        shells: Vec::new(),
        confidence: TrackingConfidence::High,
    })
}

#[test]
fn the_call_an_agent_waits_for_is_none_of_its_programs() {
    let members = [call(20, CLI, "cargo"), call(30, CLI, "node"), vec![process(40, 39, "vite")]].concat();
    let left = sorted(&members, &[task("dev server", Some(31))], true);
    assert_eq!(left.calls, ["dev server"]);
    assert_eq!(left.others, ["vite"], "its starter is gone; cargo is what the turn waits for");
}

/// On macOS and Linux the shell that starts a call becomes the wrapper, which is then right under the agent's CLI.
#[test]
fn a_call_whose_shell_became_the_wrapper_is_counted_once() {
    let call = |pid| vec![process(pid, CLI, "agentmux-bashwrap"), process(pid + 1, pid, "bash"), process(pid + 2, pid + 1, "sleep")];
    let started = |members| crate::backend::process_tracker::agent_started(members, &HashSet::from([CLI]));
    let members = started([vec![process(CLI, 1, "claude")], call(20), call(30)].concat());
    for (task, what) in [(task("dev server", Some(20)), "with its process id"), (task("dev server", None), "without one")] {
        let left = sorted(&members, &[task], true);
        assert_eq!((left.calls, left.others), (vec!["dev server".to_string()], vec![]), "{what}; the other is what the turn waits for");
    }
}

#[test]
fn a_task_without_a_process_id_is_one_of_the_calls_that_run() {
    let moved = [task("long build", None)];
    assert_eq!(sorted(&call(20, CLI, "cargo"), &moved, true).calls, ["long build"]);
    // The agent is stopped: the call is its own, and it is counted once.
    let left = sorted(&call(20, CLI, "cargo"), &moved, false);
    assert_eq!((left.calls, left.others), (vec!["long build".to_string()], vec![]));
    // With nothing left that runs it has ended, whatever is recorded.
    assert!(sorted(&[], &moved, false).is_empty());
    assert!(sorted(&[], &[task("over", Some(21))], false).is_empty());
}

#[test]
fn a_call_of_a_stopped_agent_that_no_list_has_is_another_program() {
    let left = sorted(&[call(20, CLI, "cargo"), call(30, CLI, "node")].concat(), &[task("dev server", Some(31))], false);
    assert_eq!((left.calls, left.others), (vec!["dev server".to_string()], vec!["bash".to_string()]));
}

#[test]
fn a_session_srv_started_is_counted_once() {
    let members = [process(50, 1, "bash"), process(51, 50, "node"), process(60, 1, "bash")];
    let seen = |shells: Vec<String>| Seen {
        members: &members,
        cli: HashSet::new(),
        adopted: HashSet::from([50, 60]),
        tasks: &[],
        task_pids: HashSet::new(),
        shells,
        confidence: TrackingConfidence::High,
    };
    let both = sort(seen(vec!["npm run dev".into(), "tail -f log".into()]));
    assert_eq!((both.shells.len(), both.others.len()), (2, 0));
    assert_eq!(sort(seen(vec!["npm run dev".into()])).others, ["bash"], "one that no list has");
}

#[test]
fn without_a_tracker_the_lists_are_all_there_is() {
    let tasks = [task("dev server", None)];
    let seen = Seen { members: &[], cli: HashSet::new(), adopted: HashSet::new(), tasks: &tasks, task_pids: HashSet::new(), shells: vec!["top".into()], confidence: TrackingConfidence::None };
    assert_eq!(sort(seen).names(), ["dev server", "top"]);
}

/// `/proc/<pid>/stat` of a container: its first process and what that keeps it up with, a turn with its CLI and a call,
/// what an earlier turn left, a process that has ended, and the look itself.
const STATS: &str = "\
1 (tini) S 0 1 1 0 -1
7 (sleep) S 1 7 1 0 -1
40 (sh) S 0 40 40 0 -1
41 (claude) S 40 40 40 0 -1
42 (cargo) R 41 40 40 0 -1
60 (agentmux-bashwr) S 1 60 60 0 -1
61 (node (dev)) S 60 60 60 0 -1
70 (vite) S 1 70 70 0 -1
71 (esbuild) S 70 70 70 0 -1
80 (old) Z 1 80 80 0 -1
90 (cat) R 89 89 89 0 -1
";

#[test]
fn a_containers_programs_are_what_no_session_in_it_holds() {
    let none = HashSet::new();
    assert_eq!(left_in_container(STATS, &none, 0), ["node (dev)", "vite"]);
    assert_eq!(left_in_container(STATS, &HashSet::from([60]), 0), ["vite"], "a background call has its own row");
    assert_eq!(left_in_container(STATS, &none, 1), ["vite"], "also one that hasn't said its process id");
    for idle in ["1 (sleep) S 0 1 1 0 -1\nnonsense\n", "1 (tini) S 0 1 1 0 -1\n7 (sleep) S 1 7 1 0 -1\n90 (cat) R 0 90 90 0 -1\n"] {
        assert!(left_in_container(idle, &none, 0).is_empty(), "{idle}");
    }
    // A program of the agent's with the same name is one.
    assert_eq!(left_in_container("1 (tini) S 0 1 1 0 -1\n7 (sleep) S 1 7 1 0 -1\n95 (sleep) S 1 90 90 0 -1\n", &none, 0), ["sleep"]);
}
