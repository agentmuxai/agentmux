// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a stop records: whether its agent is wanted running, when something else happens while it is at work, and that the
//! background work it ended has ended.

use std::time::Duration;

use serde_json::{json, Value};

use super::agent_teardown::{stop, stop_by_agentmux};
use crate::backend::blockcontroller::{self, BlockControllerRuntimeStatus, BlockInputUnion};
use crate::backend::mps::{MuxEvent, EVENT_AGENT_TURN};
use crate::backend::obj::{Block, MetaMapType};
use crate::server::app_api::agent_attach::{desired_of, set_desired, set_stopped_by_agentmux, stopped_on_purpose, stopped_this_run, DESIRED_RUNNING, DESIRED_STOPPED};
use crate::server::tests::test_state;
use crate::server::AppState;

type Meanwhile = Box<dyn Fn() -> Result<(), String> + Send + Sync>;

/// The blocks whose turn a stop said to end.
pub(super) fn turns_ended() -> std::sync::MutexGuard<'static, std::collections::HashSet<String>> {
    static ENDED: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> = std::sync::LazyLock::new(Default::default);
    ENDED.lock().unwrap()
}

/// A controller whose stop is what `meanwhile` does.
struct Stopping {
    block_id: String,
    meanwhile: Meanwhile,
}

impl blockcontroller::Controller for Stopping {
    fn start(&self, _: MetaMapType, _: Option<Value>, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn stop(&self, _: bool, _: &str) -> Result<(), String> {
        (self.meanwhile)()
    }
    fn end_turn_for_stop(&self) {
        turns_ended().insert(self.block_id.clone());
    }
    fn get_runtime_status(&self) -> BlockControllerRuntimeStatus {
        BlockControllerRuntimeStatus { blockid: self.block_id.clone(), ..Default::default() }
    }
    fn send_input(&self, _: BlockInputUnion, _: Option<u64>) -> Result<(), String> {
        Ok(())
    }
    fn controller_type(&self) -> &str {
        "stopping-test"
    }
    fn block_id(&self) -> &str {
        &self.block_id
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// A controller on `id` that records whether a stop said to end its turn ([`turns_ended`]).
pub(super) fn watch_turn_end(id: &str) {
    blockcontroller::register_controller(id, std::sync::Arc::new(Stopping { block_id: id.to_string(), meanwhile: Box::new(|| Ok(())) }));
}

fn new_block(state: &AppState) -> String {
    let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    state.mstore.insert(&mut block).unwrap();
    block.oid
}

fn block_of(state: &AppState, id: &str) -> Block {
    state.mstore.get::<Block>(id).unwrap().unwrap()
}

fn desired(state: &AppState, id: &str) -> Option<String> {
    desired_of(&block_of(state, id))
}

/// Stop the agent on `id`, asked for or by AgentMux itself, with `meanwhile` as what happens while its CLI is stopped.
async fn stop_with(state: &AppState, id: &str, by_agentmux: bool, meanwhile: Meanwhile) -> Result<(), String> {
    blockcontroller::register_controller(id, std::sync::Arc::new(Stopping { block_id: id.to_string(), meanwhile }));
    let stopped = if by_agentmux { stop_by_agentmux(state, id, "idle").await } else { stop(state, id, true, Some(false)).await };
    // Taken out, not deleted: a delete stops it once more.
    blockcontroller::take_controller(id);
    stopped.map(|_| ())
}

fn turn_begins(state: &AppState, block_id: &str, turn_id: u64, started_at_ms: u64) {
    state.broker.publish(MuxEvent {
        event: EVENT_AGENT_TURN.to_string(),
        scopes: vec![format!("block:{block_id}")],
        sender: String::new(),
        persist: 0,
        data: Some(json!({ "block_id": block_id, "turn_id": turn_id, "started_at_ms": started_at_ms, "active": true })),
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_that_a_message_starts_during_its_stop_is_wanted_running() {
    let state = test_state();
    crate::server::agent_wanted_running::install(state.broker.clone(), state.mstore.clone(), state.event_bus.clone());
    for by_agentmux in [false, true] {
        let id = new_block(&state);
        set_desired(&state, &id, DESIRED_RUNNING);
        let (st, block) = (state.clone(), id.clone());
        let message: Meanwhile = Box::new(move || {
            std::thread::sleep(Duration::from_millis(5));
            turn_begins(&st, &block, 1, agentmux_common::time::now_ms_u64());
            // The listener has it before the stop goes on.
            std::thread::sleep(Duration::from_millis(200));
            Ok(())
        });
        stop_with(&state, &id, by_agentmux, message).await.unwrap();

        let until = std::time::Instant::now() + Duration::from_secs(2);
        while desired(&state, &id).as_deref() != Some(DESIRED_RUNNING) && std::time::Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(desired(&state, &id).as_deref(), Some(DESIRED_RUNNING), "by_agentmux {by_agentmux}");
        assert!(!stopped_this_run(&id), "a restart would not resume it");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_during_a_stop_is_kept_and_the_turn_the_stop_ends_is_not_one() {
    let state = test_state();
    crate::server::agent_wanted_running::install(state.broker.clone(), state.mstore.clone(), state.event_bus.clone());
    for by_agentmux in [false, true] {
        let id = new_block(&state);
        let (st, block) = (state.clone(), id.clone());
        let start: Meanwhile = Box::new(move || {
            set_desired(&st, &block, DESIRED_RUNNING);
            Ok(())
        });
        stop_with(&state, &id, by_agentmux, start).await.unwrap();
        assert_eq!(desired(&state, &id).as_deref(), Some(DESIRED_RUNNING), "by_agentmux {by_agentmux}");

        let (st, block) = (state.clone(), id.clone());
        let old_turn: Meanwhile = Box::new(move || {
            turn_begins(&st, &block, 1, agentmux_common::time::now_ms_u64() - 1000);
            std::thread::sleep(Duration::from_millis(200));
            Ok(())
        });
        stop_with(&state, &id, by_agentmux, old_turn).await.unwrap();
        assert_eq!(desired(&state, &id).as_deref(), Some(DESIRED_STOPPED), "by_agentmux {by_agentmux}");
        assert_eq!(stopped_on_purpose(&block_of(&state, &id)), !by_agentmux);
        assert!(stopped_this_run(&id));
    }
}

#[tokio::test]
async fn a_stop_that_fails_leaves_the_agent_wanted_as_it_was() {
    let state = test_state();
    for by_agentmux in [false, true] {
        let fails = || -> Meanwhile { Box::new(|| Err("no such process".to_string())) };

        let id = new_block(&state);
        stop_with(&state, &id, by_agentmux, fails()).await.unwrap_err();
        assert_eq!((desired(&state, &id), stopped_this_run(&id)), (None, false), "nothing was recorded");

        set_desired(&state, &id, DESIRED_RUNNING);
        stop_with(&state, &id, by_agentmux, fails()).await.unwrap_err();
        assert_eq!((desired(&state, &id).as_deref(), stopped_this_run(&id)), (Some(DESIRED_RUNNING), false));

        set_stopped_by_agentmux(&state, &id, "to make room");
        stop_with(&state, &id, by_agentmux, fails()).await.unwrap_err();
        let block = block_of(&state, &id);
        assert_eq!((desired_of(&block).as_deref(), stopped_this_run(&id)), (Some(DESIRED_STOPPED), true));
        assert_eq!(block.meta.get("agent:stopped_by_agentmux"), Some(&json!("to make room")));

        // Started while the stop was failing: not put back to stopped.
        let (st, started) = (state.clone(), id.clone());
        let start_then_fail: Meanwhile = Box::new(move || {
            set_desired(&st, &started, DESIRED_RUNNING);
            Err("no such process".to_string())
        });
        stop_with(&state, &id, by_agentmux, start_then_fail).await.unwrap_err();
        assert_eq!((desired(&state, &id).as_deref(), stopped_this_run(&id)), (Some(DESIRED_RUNNING), false));
    }
}

/// The message of the turn in flight ends with a stop somebody asked for; one AgentMux makes leaves it to be tried again.
#[tokio::test]
async fn only_a_stop_somebody_asked_for_ends_the_turns_message() {
    let state = test_state();
    for by_agentmux in [false, true] {
        let id = new_block(&state);
        stop_with(&state, &id, by_agentmux, Box::new(|| Ok(()))).await.unwrap();
        assert_eq!(turns_ended().contains(&id), !by_agentmux, "by_agentmux {by_agentmux}");
    }
}

/// The pane lists a background call from its row. The CLI, which says when one ended, is gone after a stop.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_background_calls_a_stop_ends_are_recorded_as_ended() {
    use crate::backend::storage::background_tasks::BackgroundTaskStatus;
    let state = test_state();
    let id = new_block(&state);
    let mut program = if cfg!(windows) { std::process::Command::new("ping") } else { std::process::Command::new("sleep") };
    #[cfg(windows)]
    program.args(["-n", "60", "127.0.0.1"]);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        program.arg("60").process_group(0);
    }
    let mut program = program.stdout(std::process::Stdio::null()).spawn().unwrap();
    let pid = program.id();
    // An ended process stays in the table until its parent has asked how it ended.
    let ended = std::thread::spawn(move || program.wait());
    let now = agentmux_common::time::now_ms();
    state.mstore.background_task_observe("call", &id, "a server", now, now).unwrap();
    state.mstore.background_task_set_pid("call", i64::from(pid)).unwrap();
    let recorded = || state.mstore.background_task_get("call").unwrap().unwrap().status;

    for also_background in [false, true] {
        blockcontroller::register_controller(&id, std::sync::Arc::new(Stopping { block_id: id.clone(), meanwhile: Box::new(|| Ok(())) }));
        let stopped = stop(&state, &id, true, Some(also_background)).await;
        blockcontroller::take_controller(&id);
        stopped.unwrap();
        let wanted = if also_background { BackgroundTaskStatus::Stopped } else { BackgroundTaskStatus::Running };
        assert_eq!(recorded(), wanted, "also_background {also_background}");
    }
    assert!(!ended.join().unwrap().unwrap().success(), "the program was ended");
}

/// A call without a pid can't be looked up: it was moved to the background, or the stop came as it began.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_background_call_nobody_knows_the_pid_of_ends_with_the_stop_and_one_made_after_it_does_not() {
    use crate::backend::background_task_sweep::ended_with_its_cli;
    use crate::backend::storage::background_tasks::BackgroundTaskStatus;
    let state = test_state();
    for (also_background, in_container) in [(false, false), (true, true), (true, false)] {
        let id = new_block(&state);
        if in_container {
            let mut block = block_of(&state, &id);
            block.meta.insert("agentMode".into(), json!("container"));
            block.meta.insert("agentId".into(), json!("an-agent"));
            state.mstore.update(&mut block).unwrap();
        }
        let (call, later) = (format!("call-{id}"), format!("later-{id}"));
        let before = agentmux_common::time::now_ms();
        state.mstore.background_task_observe(&call, &id, "a build", before, before).unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        blockcontroller::register_controller(&id, std::sync::Arc::new(Stopping { block_id: id.clone(), meanwhile: Box::new(|| Ok(())) }));
        // The agent is started again while its stop still clears up, and makes a call.
        let ends = also_background && !in_container;
        let (st, again, new_call) = (state.clone(), id.clone(), later.clone());
        let (stopped, has_stopped) = tokio::sync::oneshot::channel::<()>();
        let made = tokio::spawn(async move {
            // Once the stop has said that the agent's work ended with it, or is over where it doesn't say so.
            if ends {
                let until = std::time::Instant::now() + Duration::from_secs(10);
                while !ended_with_its_cli(&again, before) {
                    assert!(std::time::Instant::now() < until, "the stop never said that the agent's work ended with it");
                    tokio::time::sleep(std::time::Duration::from_millis(1)).await;
                }
            } else {
                has_stopped.await.unwrap();
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            let now = agentmux_common::time::now_ms();
            st.mstore.background_task_observe(&new_call, &again, "a new build", now, now).unwrap();
            now
        });
        stop(&state, &id, true, Some(also_background)).await.unwrap();
        blockcontroller::take_controller(&id);
        let _ = stopped.send(());
        let made_at = made.await.unwrap();
        let status = |call: &str| state.mstore.background_task_get(call).unwrap().unwrap().status;
        let wanted = if ends { BackgroundTaskStatus::Stopped } else { BackgroundTaskStatus::Running };
        let case = format!("also_background {also_background}, in_container {in_container}");
        assert_eq!(status(&call), wanted, "{case}");
        assert_eq!(status(&later), BackgroundTaskStatus::Running, "{case}");
        // What the stopped CLI had said and is read only now.
        assert_eq!((ended_with_its_cli(&id, before), ended_with_its_cli(&id, made_at)), (ends, false), "{case}");
    }
}
