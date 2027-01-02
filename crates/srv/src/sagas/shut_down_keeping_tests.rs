// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Shut down with the person's answer to "stop its background tasks too?", with real programs: a stand-in for the agent's
//! CLI leaves one running and waits for another.

use std::io::Write as _;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::park_agents_tests::{in_tab, seed_agent_block, seed_block, seed_workspace, set_always_available};
use super::self_quit::{preview, run_shutdown, QuitOrigin, QuitSummary};
use crate::backend::blockcontroller::{self, health::TurnActivityTracker, BlockControllerRuntimeStatus, BlockInputUnion};
use crate::backend::obj::{Block, MetaMapType};
use crate::backend::process_tracker::{TrackedProcess, TrackerHandle, TrackingConfidence};
use crate::server::agent_resources::{kill_tree_if_same_process, start_times};
use crate::server::left_running::unlisted;
use crate::server::tests::test_state;
use crate::server::AppState;

/// An agent's CLI in a pane. A stop ends it with what it waits for, as `agentmux-bashwrap` does with a real one's.
struct Cli {
    block_id: String,
    turns: Arc<TurnActivityTracker>,
    child: Mutex<Child>,
}

impl blockcontroller::Controller for Cli {
    fn start(&self, _: MetaMapType, _: Option<Value>, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn stop(&self, _: bool, _: &str) -> Result<(), String> {
        let mut child = self.child.lock().unwrap();
        if child.try_wait().unwrap().is_none() {
            kill_tree_if_same_process(child.id(), 0);
            child.wait().unwrap();
        }
        Ok(())
    }
    fn get_runtime_status(&self) -> BlockControllerRuntimeStatus {
        let spawn_ts_ms = self.turns.spawned_at_ms();
        let shellprocstatus = if spawn_ts_ms.is_some() { blockcontroller::STATUS_RUNNING } else { "" }.to_string();
        BlockControllerRuntimeStatus { blockid: self.block_id.clone(), shellprocstatus, spawn_ts_ms, ..Default::default() }
    }
    fn send_input(&self, _: BlockInputUnion, _: Option<u64>) -> Result<(), String> {
        Ok(())
    }
    fn controller_type(&self) -> &str {
        "shut-down-test"
    }
    fn turn_tracker(&self) -> Option<Arc<TurnActivityTracker>> {
        Some(self.turns.clone())
    }
    fn block_id(&self) -> &str {
        &self.block_id
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// The agent of a test, taken down with whatever it runs when the test is over, also when it fails.
struct Agent {
    state: AppState,
    block_id: String,
    program: Option<u32>,
    /// What else it runs: it waits for that.
    waits_for: Vec<u32>,
}

impl Drop for Agent {
    fn drop(&mut self) {
        if let Some(ctrl) = blockcontroller::take_controller(&self.block_id) {
            let _ = ctrl.stop(true, blockcontroller::STATUS_DONE);
        }
        if let Some(pid) = self.program {
            kill_tree_if_same_process(pid, 0);
        }
        self.state.process_tracker.remove(&self.block_id);
    }
}

impl Agent {
    /// Runs a CLI in `block_id`. With `leaves_a_program` it has left one running, whose starter is gone, and waits for
    /// another; without, it waits for its input.
    async fn start(state: &AppState, block_id: &str, leaves_a_program: bool) -> Agent {
        #[cfg(windows)]
        let mut cmd = {
            use std::os::windows::process::CommandExt as _;
            let mut cmd = Command::new("cmd");
            cmd.raw_arg(if leaves_a_program {
                "/C (cmd /C start /b ping -n 90 127.0.0.71 > nul) & ping -n 90 127.0.0.72 > nul"
            } else {
                "/C set /p x="
            });
            cmd
        };
        #[cfg(unix)]
        let mut cmd = {
            let mut cmd = Command::new("bash");
            // In a process group of its own, as a background call's program is. It starts nothing before it is told to: what
            // a real CLI starts is the agent's from its first moment, and this one is made the agent's after its start.
            cmd.args(["-c", if leaves_a_program { "read go; (set -m; sleep 4781 &); sleep 4782; true" } else { "read x; true" }]);
            cmd
        };
        let mut child = cmd.env("AGENTMUX_BLOCKID", block_id).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        state.process_tracker.assign_kind(block_id, child.id(), true).unwrap();
        if leaves_a_program && cfg!(unix) {
            child.stdin.take().unwrap().write_all(b"go\n").unwrap();
        }
        let turns = Arc::new(TurnActivityTracker::new(block_id.into()));
        blockcontroller::register_controller(block_id, Arc::new(Cli { block_id: block_id.into(), turns, child: Mutex::new(child) }));
        let mut agent = Agent { state: state.clone(), block_id: block_id.into(), program: None, waits_for: Vec::new() };
        if leaves_a_program {
            let until = Instant::now() + Duration::from_secs(15);
            while preview(state, block_id).await.programs.len() != 1 || agent.waits_for.is_empty() {
                assert!(Instant::now() < until, "the CLI has left no program: {:?}", preview(state, block_id).await);
                tokio::time::sleep(Duration::from_millis(100)).await;
                agent.program = agent.left().first().copied();
                let listed = state.process_tracker.list_block_now(block_id).into_iter().map(|p| p.pid);
                agent.waits_for = listed.filter(|pid| Some(*pid) != agent.program).collect();
            }
        }
        agent
    }

    /// The program whose starter is gone.
    fn left(&self) -> Vec<u32> {
        let listed = self.state.process_tracker.list_block_now(&self.block_id);
        let there = |parent: u32| listed.iter().any(|p| p.pid == parent) || self.state.process_tracker.roots(&self.block_id).1.contains(&parent);
        listed.iter().filter(|p| !p.parent_pid.is_some_and(there)).map(|p| p.pid).collect()
    }

    /// Whether its program runs, asked again for a moment when it should not.
    fn program_runs(&self, expected: bool) -> bool {
        Self::any_runs(&[self.program.unwrap()], expected)
    }

    fn any_runs(pids: &[u32], expected: bool) -> bool {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            let runs = !start_times(pids).is_empty();
            if runs == expected || Instant::now() >= until {
                return runs;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    async fn shut_down(&self, stop_background: Option<bool>) -> QuitSummary {
        run_shutdown(&self.state, &self.block_id, QuitOrigin::UserMenu, stop_background).await.expect("shut down")
    }
}

fn block_of(state: &AppState, block_id: &str) -> Option<Block> {
    state.mstore.get::<Block>(block_id).unwrap()
}

/// What Fleet lists of the agent, which is stopped, when it is asked once.
fn fleet_lists(state: &AppState, block: &String) -> Vec<String> {
    let mut rows = unlisted(state, std::slice::from_ref(block));
    assert!(rows.len() == 1 && rows[0].stopped, "{rows:?}");
    rows.remove(0).programs
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shut_down_without_the_box_ends_the_agent_and_its_program_goes_on_where_fleet_lists_it() {
    // The person's choice counts, not the setting for closed panes.
    for always_available in [true, false] {
        let state = test_state();
        set_always_available(&state, always_available);
        let (_ws, tabs) = seed_workspace(&state, 1).await;
        let block = seed_agent_block(&state, &tabs[0], "ag-keeps").await;
        let agent = Agent::start(&state, &block, true).await;

        let summary = agent.shut_down(Some(false)).await;

        assert_eq!((summary.status, summary.kept_programs.len()), ("quit", 1), "{summary:?}");
        assert!(agent.program_runs(true), "the person kept it");
        assert_eq!(in_tab(&state, &block).await.as_deref(), Some(""), "the agent's block stays, without a pane");
        let first_list = fleet_lists(&state, &block);
        assert!(!Agent::any_runs(&agent.waits_for, false), "what the agent waited for went on; Fleet lists {first_list:?}");
        assert_eq!(first_list, summary.kept_programs, "the first list after the shutdown");

        // Fleet's Stop.
        super::agent_teardown::stop(&state, &block, true, Some(true)).await.unwrap();
        assert!(!agent.program_runs(false), "it went on after Fleet's Stop");
        assert!(fleet_lists(&state, &block).is_empty(), "the first list after the stop");
        assert_eq!(in_tab(&state, &block).await.as_deref(), Some(""), "the agent is still there");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shut_down_with_the_box_ends_its_programs_and_leaves_no_row() {
    let state = test_state();
    set_always_available(&state, true);
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let block = seed_agent_block(&state, &tabs[0], "ag-ends").await;
    let agent = Agent::start(&state, &block, true).await;
    let now = agentmux_common::time::now_ms();
    state.mstore.background_task_observe("task-ends", &block, "a dev server", now, now).unwrap();
    crate::backend::background_task_pid::file_pid(&state.mstore, None, &block, "task-ends", agent.program.unwrap() as i64, now);

    let asked = preview(&state, &block).await;
    assert_eq!(asked.programs, ["a dev server"], "one program, by what the agent called it");
    let summary = agent.shut_down(Some(true)).await;

    assert!(summary.kept_programs.is_empty(), "{summary:?}");
    assert!(!agent.program_runs(false), "it went on");
    assert!(block_of(&state, &block).is_none(), "nothing of it is left to list");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_that_left_nothing_running_is_shut_down_as_before() {
    let state = test_state();
    set_always_available(&state, true);
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let block = seed_agent_block(&state, &tabs[0], "ag-idle").await;
    let agent = Agent::start(&state, &block, false).await;
    // A task that is recorded as running and has ended is not there to be kept.
    let now = agentmux_common::time::now_ms();
    state.mstore.background_task_observe("task-over", &block, "over", now, now).unwrap();
    if state.process_tracker.confidence_of(&block) != crate::backend::process_tracker::TrackingConfidence::None {
        assert!(preview(&state, &block).await.programs.is_empty(), "nothing to ask about");
        assert!(agent.shut_down(Some(false)).await.kept_programs.is_empty());
        assert!(block_of(&state, &block).is_none());
    }
}

/// The CLI tells an agent it resumes that its background command has stopped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_started_again_is_told_once_what_still_runs() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let next_message = |block: &str| {
        crate::server::startup_refresh::before_message(&state, block);
        let (message, notes) = crate::backend::reactive::held_notes::attach(block, "hello");
        notes.delivered();
        message
    };
    let block = seed_agent_block(&state, &tabs[0], "ag-again").await;
    let agent = Agent::start(&state, &block, true).await;
    let now = agentmux_common::time::now_ms();
    state.mstore.background_task_observe("task-again", &block, "a dev server", now, now).unwrap();
    crate::backend::background_task_pid::file_pid(&state.mstore, None, &block, "task-again", agent.program.unwrap() as i64, now);
    // A message started the process before the shutdown; the one after it runs before its first message.
    next_message(&block);
    agent.shut_down(Some(false)).await;
    let _again = Agent::start(&state, &block, false).await;
    blockcontroller::get_controller(&block).unwrap().turn_tracker().unwrap().note_spawned();

    let first = next_message(&block);
    assert!(first.starts_with("hello\n\n[AgentMux] Still running") && first.contains("\"a dev server\""), "{first}");
    assert_eq!(next_message(&block), "hello", "once is enough");

    let idle = seed_agent_block(&state, &tabs[0], "ag-nothing").await;
    let _nothing = Agent::start(&state, &idle, false).await;
    assert_eq!(next_message(&idle), "hello", "nothing runs");
}

/// Without an answer nothing is kept: the question named no program, or it was never asked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn programs_the_person_was_not_asked_about_are_not_kept() {
    let state = test_state();
    set_always_available(&state, true);
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let block = seed_agent_block(&state, &tabs[0], "ag-unasked").await;
    let agent = Agent::start(&state, &block, true).await;
    assert!(agent.shut_down(None).await.kept_programs.is_empty());
    assert!(block_of(&state, &block).is_none());
}

/// A block that can't stay without its pane can't keep programs either: nothing would list them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pane_that_cannot_be_put_away_keeps_no_program() {
    let state = test_state();
    set_always_available(&state, true);
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let block = seed_block(&state, &tabs[0], serde_json::json!({ "view": "agent", "agentId": "deleted" })).await;
    let agent = Agent::start(&state, &block, true).await;
    assert!(agent.shut_down(Some(false)).await.kept_programs.is_empty());
    assert!(block_of(&state, &block).is_none());
}

/// Says that one program runs, or none, and counts how it is asked.
struct Counted {
    program: Option<&'static str>,
    shared: AtomicUsize,
    own: AtomicUsize,
}

impl Counted {
    fn new(program: Option<&'static str>) -> Arc<Self> {
        Arc::new(Self { program, shared: AtomicUsize::new(0), own: AtomicUsize::new(0) })
    }

    fn running(&self) -> Vec<TrackedProcess> {
        let named = |name: &str| TrackedProcess {
            pid: 4_000_000_000,
            command: name.into(),
            rss_bytes: 0,
            started_at_ms: 0,
            parent_pid: Some(1),
            exe: name.into(),
        };
        self.program.map(named).into_iter().collect()
    }
}

impl TrackerHandle for Counted {
    fn assign_process(&self, _pid: u32) -> Result<(), String> {
        Ok(())
    }
    fn list_members(&self) -> Vec<TrackedProcess> {
        self.shared.fetch_add(1, SeqCst);
        self.running()
    }
    fn list_members_since(&self, _asked: Instant) -> Vec<TrackedProcess> {
        self.own.fetch_add(1, SeqCst);
        self.running()
    }
    fn kill_tree(&self) {}
    fn kill_pid(&self, _pid: u32) -> bool {
        false
    }
    fn confidence(&self) -> TrackingConfidence {
        TrackingConfidence::High
    }
}

/// Fleet asks again at every start and end of a program. A read made for one agent is, on macOS and Linux, a look at every
/// process of the computer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fleets_list_of_many_agents_needs_no_read_of_its_own_for_any_of_them() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let (busy, idle) = (Counted::new(Some("vite")), Counted::new(None));
    let mut blocks = Vec::new();
    for n in 0..6 {
        let meta = serde_json::json!({ "view": "agent", "agentId": format!("ag-{n}"), "agent:desired": "stopped" });
        let block = seed_block(&state, &tabs[0], meta).await;
        state.process_tracker.track_agent_with(&block, if n < 4 { busy.clone() } else { idle.clone() });
        blocks.push(block);
    }

    let rows = unlisted(&state, &blocks);

    let programs: Vec<usize> = rows.iter().map(|row| row.programs.len()).collect();
    assert_eq!(programs, [1, 1, 1, 1, 0, 0]);
    assert_eq!((busy.own.load(SeqCst), idle.own.load(SeqCst)), (0, 0), "a read of its own for an agent in the list");
    assert_eq!((busy.shared.load(SeqCst), idle.shared.load(SeqCst)), (4, 2), "one look at each");

    // The question before a shutdown does look at that moment.
    assert_eq!(preview(&state, &blocks[0]).await.programs, ["vite"]);
    assert_eq!(busy.own.load(SeqCst), 1);
}
