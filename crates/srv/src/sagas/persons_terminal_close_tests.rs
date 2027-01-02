// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Closing a terminal the person opened, through the whole teardown: what releasing the pane leaves running
//! (`process_tracker::keep`) is still running when the close is over.

use std::os::windows::process::CommandExt as _;
use std::time::{Duration, Instant};

use crate::sagas::agent_teardown::{run, Policy};
use crate::server::agent_resources::kill_tree_if_same_process;
use crate::server::tests::test_state;

#[tokio::test]
async fn the_close_does_not_end_what_releasing_the_persons_terminal_left_running() {
    let dir = tempfile::TempDir::new().unwrap();
    // `wscript` is built for windows and, running this, shows none: no desktop is needed.
    let script = dir.path().join("stay.vbs");
    std::fs::write(&script, "WScript.Sleep 60000").unwrap();
    let state = test_state();
    let block = "persons-terminal-closed";
    // The first ping gives the time to put the shell in the job before it starts anything.
    let line = format!("/C ping -n 2 127.0.0.1 >nul & start \"\" wscript.exe //B \"{}\" & ping -n 60 127.0.0.62 >nul", script.display());
    let mut shell = std::process::Command::new("cmd").raw_arg(line).spawn().expect("spawn cmd");
    state.process_tracker.assign_kind(block, shell.id(), false).expect("assign the shell");
    state.process_tracker.mark_persons_terminal(block);
    let find = |name: &str| state.process_tracker.list_block(block).into_iter().find(|p| p.command.to_ascii_lowercase().ends_with(name));
    let deadline = Instant::now() + Duration::from_secs(20);
    let (window, console) = loop {
        // The second ping is the one that goes on: the first has gone once wscript runs.
        if let (Some(w), Some(c)) = (find("wscript.exe"), find("ping.exe")) {
            break (w.pid, c.pid);
        }
        assert!(Instant::now() < deadline, "the shell's programs did not start");
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let window = agentmux_procstats::key_of(window).expect("wscript runs");
    let console = agentmux_procstats::key_of(console).expect("ping runs");

    let report = run(&state, block, Policy::close()).await;

    let left = (agentmux_procstats::is_running(window), agentmux_procstats::is_running(console));
    if left.0 {
        kill_tree_if_same_process(window.pid, 0);
    }
    let _ = shell.wait();
    assert!(report.before.processes.iter().any(|p| p.pid == window.pid), "it was in what the close set out to end");
    assert_eq!(left, (true, false), "the program with windows runs on, the console one has ended");
    assert!(!report.survivors.iter().any(|p| p.pid == window.pid), "what was left on purpose is no survivor");
}
