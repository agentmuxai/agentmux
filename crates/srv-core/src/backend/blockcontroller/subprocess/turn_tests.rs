// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What one host turn does, pinned before `spawn_turn` is split into phases: the stdin it is given, the
//! session it captures, the status it passes through, the exit code it records, what a failed spawn leaves
//! behind, and the message queued behind it. A stub shell script stands in for the CLI.

#![cfg(unix)]

use super::*;
use crate::backend::blockcontroller::STATUS_DONE;

fn controller(block: &str) -> SubprocessController {
    SubprocessController::new("tab-1".into(), block.into(), None, None, None, None, None, Arc::from("test-boot"))
}

fn config(script: &std::path::Path, message: &str) -> SubprocessSpawnConfig {
    SubprocessSpawnConfig {
        cli_command: "/bin/sh".into(),
        cli_args: vec![script.to_string_lossy().into_owned()],
        message: message.into(),
        resume_flag: "--resume".into(),
        resume_strategy: "flag".into(),
        session_id_field: "session_id".into(),
        ..Default::default()
    }
}

/// A stub CLI: logs its argv and the line it read on stdin to `log`, answers with an init event carrying
/// `sid`, and exits with `code`.
fn stub(dir: &std::path::Path, sid: &str, code: i32) -> std::path::PathBuf {
    let script = dir.join("stub.sh");
    let log = dir.join("log");
    std::fs::write(
        &script,
        format!(
            "read line\necho \"args=$*\" >> '{log}'\necho \"heard=$line\" >> '{log}'\n\
             echo '{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"{sid}\"}}'\nexit {code}\n",
            log = log.display()
        ),
    )
    .unwrap();
    script
}

fn scratch(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("agentmux-turn-{tag}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn wait_done(ctrl: &SubprocessController) -> (String, i32) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let status = ctrl.get_status_snapshot();
        if status.shellprocstatus == STATUS_DONE && !ctrl.run_lock.load(Ordering::SeqCst) {
            return (status.shellprocstatus, status.shellprocexitcode);
        }
        assert!(std::time::Instant::now() < deadline, "the turn did not finish: {status:?}");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

fn log_lines(dir: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(dir.join("log")).unwrap_or_default().lines().map(str::to_string).collect()
}

#[tokio::test]
async fn a_turn_gives_the_cli_the_message_on_stdin_captures_its_session_and_ends_done() {
    let dir = scratch("happy");
    let ctrl = controller("turn-happy");
    ctrl.spawn_turn(config(&stub(&dir, "sid-one", 0), "hello there")).unwrap();
    // The turn is running as soon as spawn_turn returns, and holds the run lock.
    assert!(ctrl.run_lock.load(Ordering::SeqCst));
    assert!(ctrl.get_status_snapshot().turn_active);

    let (status, code) = wait_done(&ctrl).await;
    assert_eq!((status.as_str(), code), (STATUS_DONE, 0));
    assert_eq!(ctrl.session_id().as_deref(), Some("sid-one"), "the init event's session id is captured");
    assert_eq!(log_lines(&dir), vec!["args=".to_string(), "heard=hello there".to_string()], "no resume on a first turn; the message is on stdin");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn words_the_cli_never_echoed_stop_waiting_when_its_turn_ends() {
    use crate::backend::message_origin::{MessageOrigin, RecordOrigin};
    use crate::backend::transcript::origin_ledger;
    let dir = scratch("unechoed");
    let ctrl = controller("turn-unechoed");
    origin_ledger::expect("turn-unechoed", "never echoed", RecordOrigin::new(MessageOrigin::user()));
    ctrl.spawn_turn(config(&stub(&dir, "sid-u", 0), "hi")).unwrap();
    wait_done(&ctrl).await;
    assert!(origin_ledger::take("turn-unechoed", "never echoed").is_none());
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_nonzero_exit_is_recorded_and_the_turn_still_ends_done() {
    let dir = scratch("exit");
    let ctrl = controller("turn-exit");
    ctrl.spawn_turn(config(&stub(&dir, "sid-x", 3), "hi")).unwrap();
    let (status, code) = wait_done(&ctrl).await;
    assert_eq!((status.as_str(), code), (STATUS_DONE, 3));
    assert!(!ctrl.get_status_snapshot().turn_active, "a finished turn is not active");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_turn_with_a_known_session_resumes_it() {
    let dir = scratch("resume");
    let ctrl = controller("turn-resume");
    let mut cfg = config(&stub(&dir, "sid-two", 0), "again");
    cfg.session_id = Some("sid-prior".into());
    ctrl.spawn_turn(cfg).unwrap();
    wait_done(&ctrl).await;
    assert_eq!(log_lines(&dir)[0], "args=--resume sid-prior", "{:?}", log_lines(&dir));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_cli_that_cannot_start_leaves_the_pane_done_with_minus_one_and_the_lock_free() {
    let ctrl = controller("turn-nospawn");
    let mut cfg = config(std::path::Path::new("/nonexistent/script"), "hi");
    cfg.cli_command = "/nonexistent/agentmux-no-such-cli".into();
    let err = ctrl.spawn_turn(cfg).unwrap_err();
    assert!(err.starts_with("failed to spawn subprocess"), "{err}");
    let status = ctrl.get_status_snapshot();
    assert_eq!((status.shellprocstatus.as_str(), status.shellprocexitcode), (STATUS_DONE, -1));
    assert!(!status.turn_active);
    assert!(!ctrl.run_lock.load(Ordering::SeqCst), "the next message is not queued behind a turn that never ran");
}

#[tokio::test]
async fn a_message_sent_during_a_turn_runs_after_it_resuming_the_captured_session() {
    let dir = scratch("queue");
    let ctrl = Arc::new(controller("turn-queue"));
    SubprocessController::set_self_ref(&ctrl);
    let script = stub(&dir, "sid-q", 0);
    ctrl.spawn_turn(config(&script, "first")).unwrap();
    // Queued, not refused: the first turn still holds the lock.
    ctrl.spawn_turn(config(&script, "second")).unwrap();
    assert_eq!(ctrl.inner.lock().unwrap().pending_messages.len(), 1);

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while log_lines(&dir).len() < 4 {
        assert!(std::time::Instant::now() < deadline, "the queued message never ran: {:?}", log_lines(&dir));
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    wait_done(&ctrl).await;
    assert_eq!(
        log_lines(&dir),
        vec!["args=", "heard=first", "args=--resume sid-q", "heard=second"].into_iter().map(String::from).collect::<Vec<_>>()
    );
    assert!(ctrl.inner.lock().unwrap().pending_messages.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

/// A stub CLI that holds its turn open for a while, so a message sent now waits behind it.
fn slow_stub(dir: &std::path::Path) -> std::path::PathBuf {
    let script = dir.join("slow.sh");
    let log = dir.join("log");
    std::fs::write(
        &script,
        format!(
            "read line\necho \"heard=$line\" >> '{log}'\nsleep 2\n\
             echo '{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"sid-w\"}}'\n",
            log = log.display()
        ),
    )
    .unwrap();
    script
}

/// The same failure twice in a row is about the agent, not the message: the second and those behind it stay queued.
#[tokio::test]
async fn a_failure_of_the_whole_agent_does_not_empty_the_queue() {
    let ctrl = controller("turn-agent-wide");
    let queued = |message: &str| config(std::path::Path::new("unused"), message);
    ctrl.inner.lock().unwrap().pending_messages.extend([queued("second"), queued("third")]);
    let (mut tries, mut reported) = (0, 0);
    ctrl.start_queued(
        Some(queued("first")),
        |_| {
            tries += 1;
            Err(format!("session 's' is already owned by another AgentMux process (renewed {tries}ms ago)"))
        },
        |_| reported += 1,
    );
    let left: Vec<String> = ctrl.inner.lock().unwrap().pending_messages.iter().map(|c| c.message.clone()).collect();
    assert_eq!((tries, reported), (2, 1));
    assert_eq!(left, ["second", "third"]);
}

/// A queued message whose start fails is one counted try, not a copy dropped unread that the replay would take at once.
#[tokio::test]
async fn a_queued_message_that_cannot_start_is_a_failed_try() {
    use crate::backend::message_origin::{MessageOrigin, RecordOrigin};
    use crate::backend::reactive::queued_copy::{QueuedCopy, QueuedEnd};
    let ctrl = controller("turn-failed-try");
    let (copy, ticket) = QueuedCopy::new();
    copy.queued();
    let mut origin = MessageOrigin::from_sender("some-agent");
    origin.copy = copy;
    let first = SubprocessSpawnConfig { record: Some(RecordOrigin::new(origin)), ..config(std::path::Path::new("unused"), "first") };
    ctrl.start_queued(Some(first), |_| Err("no such program".to_string()), |_| {});
    assert_eq!(ticket.end(), Some(QueuedEnd::TryFailed));
}

/// The wait after a failed try ends when words are written, not when a turn that may yet fail begins.
#[test]
fn a_wait_after_a_failed_try_ends_when_words_are_written() {
    use crate::backend::reactive::start_wait;
    let (agent, block) = ("uid-words-written", "turn-words-written");
    let ctrl = controller(block);
    start_wait::begin(agent, block);
    let sink = ctrl.user_record_sink(false, None);
    assert!(start_wait::waiting(agent, block), "a turn began: it may fail");
    sink.write("hello");
    assert!(!start_wait::holds_back(agent, block));
}

/// A queued message that can't start is reported, and the one behind it still runs.
#[tokio::test]
async fn a_queued_message_that_cannot_start_does_not_strand_the_ones_behind_it() {
    let dir = scratch("strand");
    let ctrl = Arc::new(controller("turn-strand"));
    SubprocessController::set_self_ref(&ctrl);
    let script = slow_stub(&dir);
    ctrl.spawn_turn(config(&script, "first")).unwrap();
    let mut cannot = config(&script, "second");
    cannot.cli_command = "/nonexistent/agentmux-no-such-cli".into();
    ctrl.spawn_turn(cannot).unwrap();
    ctrl.spawn_turn(config(&script, "third")).unwrap();
    assert_eq!(ctrl.inner.lock().unwrap().pending_messages.len(), 2);

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while log_lines(&dir).len() < 2 {
        assert!(std::time::Instant::now() < deadline, "the message behind the failed one never ran: {:?}", log_lines(&dir));
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    wait_done(&ctrl).await;
    assert_eq!(log_lines(&dir), vec!["heard=first", "heard=third"].into_iter().map(String::from).collect::<Vec<_>>());
    assert!(ctrl.inner.lock().unwrap().pending_messages.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

/// The host path queues behind a running turn exactly as the container path does, so the person's ArrowUp takes a
/// message back from it the same way, and only theirs.
#[tokio::test]
async fn a_message_the_person_typed_behind_a_host_turn_can_be_taken_back_and_never_runs() {
    use crate::backend::message_origin::{MessageOrigin, RecordOrigin};
    let dir = scratch("withdraw");
    let ctrl = Arc::new(controller("turn-withdraw"));
    SubprocessController::set_self_ref(&ctrl);
    let script = slow_stub(&dir);
    ctrl.spawn_turn(config(&script, "first")).unwrap();
    let waiting = |text: &str, id: &str, origin: MessageOrigin| SubprocessSpawnConfig {
        message_id: Some(id.to_string()),
        record: Some(RecordOrigin::new(origin)),
        ..config(&script, text)
    };
    ctrl.spawn_turn(waiting("a jekt", "j-1", MessageOrigin::from_sender("some-agent"))).unwrap();
    ctrl.spawn_turn(waiting("typed", "m-1", MessageOrigin::user())).unwrap();
    assert_eq!(ctrl.inner.lock().unwrap().pending_messages.len(), 2);

    assert!(!ctrl.withdraw_queued("j-1"), "a jekt is not the person's to take back");
    assert!(ctrl.withdraw_queued("m-1"), "what the person typed is still waiting");
    assert_eq!(ctrl.inner.lock().unwrap().pending_messages.len(), 1);

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while log_lines(&dir).len() < 2 {
        assert!(std::time::Instant::now() < deadline, "the jekt never ran: {:?}", log_lines(&dir));
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    wait_done(&ctrl).await;
    assert_eq!(log_lines(&dir), vec!["heard=first", "heard=a jekt"].into_iter().map(String::from).collect::<Vec<_>>());
    let _ = std::fs::remove_dir_all(dir);
}

/// A stub CLI that answers as the session `sid` with a `result` whose running total is `total`, when it has one.
fn costing(dir: &std::path::Path, sid: &str, total: Option<f64>) -> std::path::PathBuf {
    let script = dir.join("cost.sh");
    let total = total.map(|t| format!(r#","total_cost_usd":{t}"#)).unwrap_or_default();
    std::fs::write(
        &script,
        format!(
            "read line\necho '{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"{sid}\"}}'\n\
             echo '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"session_id\":\"{sid}\",\"num_turns\":1{total}}}'\n"
        ),
    )
    .unwrap();
    script
}

#[tokio::test]
async fn each_host_turn_costs_the_rise_of_its_sessions_total() {
    let dir = scratch("cost");
    let ctrl = controller("turn-cost");
    let mut costs = Vec::new();
    for total in [Some(0.25), Some(0.75), None, Some(1.5)] {
        ctrl.spawn_turn(config(&costing(&dir, "sid-one", total), "go")).unwrap();
        wait_done(&ctrl).await;
        costs.push(ctrl.health_monitor.ledger().expect("a turn was recorded").cost_usd);
    }
    assert_eq!(costs, [0.25, 0.5, 0.0, 0.75]);
    let _ = std::fs::remove_dir_all(dir);
}

/// The pipe holds about 64 KB and the CLI may read it late: the rest was dropped, and the CLI ran the part it got.
#[tokio::test]
async fn a_prompt_larger_than_the_pipe_arrives_whole() {
    let dir = scratch("big");
    let script = dir.join("late.sh");
    std::fs::write(&script, format!("sleep 1\nwc -c > '{}'\n", dir.join("log").display())).unwrap();
    let ctrl = controller("turn-big");
    ctrl.spawn_turn(config(&script, &"x".repeat(300_000))).unwrap();
    assert_eq!(wait_done(&ctrl).await.1, 0);
    assert_eq!(log_lines(&dir).first().map(|l| l.trim()), Some("300001"), "the message and its newline");
    let _ = std::fs::remove_dir_all(dir);
}

/// A CLI that stops reading and still exits 0 answered a part of the message: the person has to see that.
#[tokio::test]
async fn a_prompt_the_cli_did_not_take_whole_is_a_failure_the_pane_shows() {
    let dir = scratch("cut");
    let script = dir.join("deaf.sh");
    std::fs::write(&script, "exec 0<&-\nsleep 1\nexit 0\n").unwrap();
    let state = crate::test_support::core_parts();
    // A failure is saved by the pane's object reference, which takes a UUID only.
    let pane = uuid::Uuid::new_v4().to_string();
    let mut block = crate::backend::obj::Block { oid: pane.clone(), ..Default::default() };
    state.mstore.insert(&mut block).unwrap();
    let ctrl = SubprocessController::new("tab-1".into(), pane.clone(), None, None, Some(state.mstore.clone()), None, None, Arc::from("test-boot"));
    ctrl.spawn_turn(config(&script, &"x".repeat(300_000))).unwrap();
    wait_done(&ctrl).await;
    let stored = state.mstore.must_get::<crate::backend::obj::Block>(&pane).unwrap();
    let failure = stored.meta.get(crate::backend::blockcontroller::core::META_LAST_FAILURE).expect("the pane shows a failure");
    assert_eq!(failure["title"], "The agent didn't get the whole message", "{failure}");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_routed_models_host_turn_costs_what_the_gateway_was_charged() {
    use crate::backend::model_gateway::{catalog, spend};
    use crate::backend::obj::{Block, MetaMapType};
    let dir = scratch("route-cost");
    let store = Arc::new(crate::backend::storage::store::Store::open_in_memory().unwrap());
    let oid = uuid::Uuid::new_v4().to_string();
    let agent = format!("routed-host-{}", uuid::Uuid::new_v4().simple());
    let mut meta = MetaMapType::new();
    let route = serde_json::json!({ "route": "openrouter", "model": "a-model" });
    meta.insert(crate::backend::model_gateway::launch::BLOCK_META_KEY.to_string(), route);
    meta.insert("agentId".to_string(), serde_json::json!(agent));
    let mut block = Block { oid: oid.clone(), parentoref: String::new(), version: 0, runtimeopts: None, stickers: None, meta, subblockids: None };
    store.insert(&mut block).unwrap();
    let ctrl = SubprocessController::new("tab-1".into(), oid, None, None, Some(store), None, None, Arc::from("test-boot"));
    let model = &catalog::ROUTES[0].models[0];
    for (total, charge) in [(5.0, 0.006), (12.0, 0.004), (14.0, 0.009)] {
        ctrl.spawn_turn(config(&costing(&dir, "sid-one", Some(total)), "go")).unwrap();
        // Nothing has read the turn's output yet: its requests reach the gateway before it says what it cost.
        spend::record(&agent, &agent, "openrouter", model, &Default::default(), Some(charge), agentmux_common::time::now_ms());
        wait_done(&ctrl).await;
        let cost = ctrl.health_monitor.ledger().expect("a turn was recorded").cost_usd;
        assert!((cost - charge).abs() < 1e-9, "charged {charge}, counted {cost}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// A Stop or an interrupt that was asked for is not the agent failing. A turn that fails by itself is.
#[tokio::test]
async fn an_interrupted_turn_leaves_the_agent_idle_and_a_failed_one_leaves_it_in_error() {
    use crate::backend::agent_state::{current_state, AgentState};
    use crate::backend::blockcontroller::{delete_controller, register_controller};
    let dir = scratch("stop-state");
    let slow = dir.join("slow.sh");
    std::fs::write(&slow, "read line\nsleep 30\n").unwrap();
    let store = crate::backend::storage::store::Store::open_in_memory().unwrap();
    let mut block = crate::backend::obj::Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    store.insert(&mut block).unwrap();
    let ctrl = Arc::new(controller(&block.oid));
    register_controller(&block.oid, ctrl.clone());

    ctrl.spawn_turn(config(&slow, "hi")).unwrap();
    ctrl.stop_subprocess(true).unwrap();
    wait_done(&ctrl).await;
    assert_eq!(current_state(&store, &block.oid), Some(AgentState::Idle), "the turn was interrupted on request");

    ctrl.spawn_turn(config(&stub(&dir, "sid-f", 3), "again")).unwrap();
    wait_done(&ctrl).await;
    assert_eq!(current_state(&store, &block.oid), Some(AgentState::Error), "the next turn failed by itself");

    delete_controller(&block.oid);
    let _ = std::fs::remove_dir_all(dir);
}
