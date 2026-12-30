// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What one container turn does, pinned before `spawn_container_turn` is split into steps: the calls it makes
//! on the container and their order, the prompt it uploads, the status it passes through, the exit code it
//! records for each way a turn can end, the interrupt, the message queued behind it, and what it leaves
//! behind when the container cannot take it. A fake Docker daemon (`container_fake_docker.rs`) stands in for
//! the runtime, so the turn runs end to end on a machine with none.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::super::first_turn_hold;
use super::{SubprocessController, SubprocessSpawnConfig};
use crate::backend::blockcontroller::{Controller, STATUS_DONE, STATUS_RUNNING};
use crate::backend::mps::Broker;

use crate::backend::blockcontroller::subprocess::fake_docker as fake;
use fake::{FakeDocker, InspectReply, Kind, Turn};

const INIT: &str = r#"{"type":"system","subtype":"init","session_id":"sid-one"}"#;
const ANSWER: &str = r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"pong"}]}}"#;
const RESULT_OK: &str = r#"{"type":"result","subtype":"success","is_error":false,"result":"pong"}"#;

fn controller(block: &str, broker: Option<Arc<Broker>>) -> Arc<SubprocessController> {
    let ctrl = Arc::new(SubprocessController::new("tab-1".into(), block.into(), broker, None, None, None, None, Arc::from("test-boot")));
    ctrl.set_self_ref();
    ctrl
}

fn config(message: &str) -> SubprocessSpawnConfig {
    SubprocessSpawnConfig {
        message: message.into(),
        resume_flag: "--resume".into(),
        resume_strategy: "flag".into(),
        session_id_field: "session_id".into(),
        env_vars: [("FOO".to_string(), "bar".to_string())].into_iter().collect(),
        instance_id: "inst-1".into(),
        ..Default::default()
    }
}

fn cli() -> Vec<String> {
    vec!["claude".to_string(), "-p".to_string()]
}

fn unique(tag: &str) -> String {
    format!("agentmux-test-ct-{tag}-{}", uuid::Uuid::new_v4().simple())
}

/// Where the nth turn's prompt was put in the container, which is how its wrapper is named there.
fn prompt_path(fake: &FakeDocker, n: usize) -> String {
    format!("/tmp/{}", fake.uploads()[n].0)
}

/// The signals sent into the container so far, in order: `(signal, the prompt path of the turn it named)`.
fn signalled(fake: &FakeDocker) -> Vec<(String, String)> {
    fake.execs(Kind::Interrupt).into_iter().map(|e| (e.0[4].clone(), e.0[5].clone())).collect()
}

async fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn wait_done(ctrl: &SubprocessController) -> (String, i32) {
    wait_for("the turn to finish", || {
        ctrl.get_status_snapshot().shellprocstatus == STATUS_DONE && !ctrl.run_lock.load(Ordering::SeqCst)
    })
    .await;
    let status = ctrl.get_status_snapshot();
    (status.shellprocstatus, status.shellprocexitcode)
}

async fn run_one(fake: &FakeDocker, script: Turn, message: &str) -> (Arc<SubprocessController>, (String, i32)) {
    fake.script(vec![script]);
    let ctrl = controller(&unique("blk"), None);
    ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), config(message)).expect("the turn is accepted");
    let ended = wait_done(&ctrl).await;
    (ctrl, ended)
}

#[tokio::test]
async fn a_turn_uploads_the_prompt_runs_the_cli_from_it_captures_the_session_and_ends_done() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn::says(&[INIT, ANSWER, RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    let name = unique("c");
    ctrl.spawn_container_turn(fake.manager(), name, cli(), config("hello there")).unwrap();
    // The run lock is taken before the call returns; the status goes to running from the turn's own task.
    assert!(ctrl.run_lock.load(Ordering::SeqCst));

    assert_eq!(wait_done(&ctrl).await, (STATUS_DONE.to_string(), 0));
    assert_eq!(ctrl.session_id().as_deref(), Some("sid-one"), "the init event's session id is captured");
    assert!(!ctrl.get_status_snapshot().turn_active);

    // The memory counter is read first (nothing readable here, so it is not read again after the turn); the
    // uid probe and the upload come before the exec, and the exit code is inspected at the end.
    assert_eq!(fake.labels(), ["exec:oom", "exec:idprobe", "upload", "exec:turn", "inspect"]);

    let uploads = fake.uploads();
    assert_eq!(uploads.len(), 1);
    let (file, mode, uid, text) = &uploads[0];
    assert!(file.starts_with("agentmux-turn-"), "{file}");
    assert_eq!((*mode, *uid, text.as_str()), (0o600, 1000, "hello there"), "owned by the exec user, readable by it alone");

    let turns = fake.execs(Kind::Turn);
    let (cmd, env) = &turns[0];
    assert_eq!(&cmd[0..2], ["bash", "-c"]);
    assert_eq!(cmd[3], "agentmux-turn");
    assert_eq!(cmd[4], format!("/tmp/{file}"), "the CLI reads the uploaded file");
    assert_eq!(&cmd[5..], ["claude", "-p"], "no resume on a first turn");
    assert!(cmd.iter().all(|a| !a.contains("hello there")), "the message never reaches argv: {cmd:?}");
    assert!(env.iter().any(|e| e == "FOO=bar"), "the turn's own env travels as exec env: {env:?}");
}

#[tokio::test]
async fn the_next_turn_resumes_the_captured_session_and_reuses_the_probed_user() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn::says(&[INIT, RESULT_OK], 0), Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("one")).unwrap();
    wait_done(&ctrl).await;
    ctrl.spawn_container_turn(cm, name, cli(), config("two")).unwrap();
    wait_done(&ctrl).await;

    let turns = fake.execs(Kind::Turn);
    assert_eq!(turns.len(), 2);
    assert_eq!(&turns[0].0[5..], ["claude", "-p"]);
    assert_eq!(&turns[1].0[5..], ["claude", "-p", "--resume", "sid-one"]);
    assert_eq!(fake.execs(Kind::IdProbe).len(), 1, "the exec user is probed once per container");
    let texts: Vec<String> = fake.uploads().into_iter().map(|u| u.3).collect();
    assert_eq!(texts, ["one", "two"]);
}

#[tokio::test]
async fn the_exit_code_comes_from_inspecting_the_exec() {
    let fake = FakeDocker::start().await;
    let (_, ended) = run_one(&fake, Turn::says(&[INIT], 3), "hi").await;
    assert_eq!(ended, (STATUS_DONE.to_string(), 3));
}

#[tokio::test]
async fn an_exec_with_no_exit_code_or_still_running_counts_as_failed() {
    let fake = FakeDocker::start().await;
    let none = Turn { exit: None, ..Turn::says(&[INIT], 0) };
    assert_eq!(run_one(&fake, none, "hi").await.1, (STATUS_DONE.to_string(), 1));

    // Still running at the first ask, gone by the next: no code was there to read.
    let fake = FakeDocker::start().await;
    fake.state.lock().unwrap().inspect_script.push_back(InspectReply::Running);
    assert_eq!(run_one(&fake, Turn::says(&[INIT], 0), "hi").await.1, (STATUS_DONE.to_string(), 1));
    assert!(signalled(&fake).is_empty(), "a CLI that has gone is not signalled");
}

#[tokio::test]
async fn a_broken_output_stream_fails_the_turn() {
    let fake = FakeDocker::start().await;
    let cut = Turn { cut_mid_frame: true, ..Turn::says(&[INIT], 0) };
    let (ctrl, ended) = run_one(&fake, cut, "hi").await;
    assert_eq!(ended, (STATUS_DONE.to_string(), 1), "the exec's own code does not count for a cut stream");
    assert!(signalled(&fake).is_empty(), "a CLI that has gone is not signalled");
    assert_eq!(ctrl.session_id().as_deref(), Some("sid-one"), "what arrived before the break is kept");
}

/// A broken stream says nothing about the CLI, and the next turn resumes the same session: a CLI still running is ended
/// first, and the queued message waits until the daemon says it is gone.
#[tokio::test]
async fn a_message_queued_behind_a_broken_stream_waits_for_the_cli_to_be_gone() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { cut_mid_frame: true, still_running: true, ..Turn::says(&[INIT], 0) }, Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    ctrl.inner.lock().unwrap().pass.exit_waits = [Duration::from_millis(300), Duration::from_millis(300)];
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("start the build")).unwrap();

    wait_for("the KILL", || fake.execs(Kind::Interrupt).len() == 2).await;
    let path = prompt_path(&fake, 0);
    assert_eq!(signalled(&fake), [("-TERM".to_string(), path.clone()), ("-KILL".to_string(), path)]);
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(ctrl.turn_in_flight(), "the session is still held");
    ctrl.spawn_container_turn(cm, name, cli(), config("waits")).unwrap();
    assert_eq!(fake.execs(Kind::Turn).len(), 1, "no second process on the session");

    fake.state.lock().unwrap().inspect_script.push_back(InspectReply::Stopped);
    wait_for("the queued message to run", || fake.execs(Kind::Turn).len() == 2 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
}

#[tokio::test]
async fn a_json_line_split_across_frames_and_a_last_line_without_a_newline_are_both_read() {
    let fake = FakeDocker::start().await;
    let split = Turn {
        frames: vec![(1, br#"{"type":"system","subtype":"init","#.to_vec()), (1, br#""session_id":"sid-split"}"#.to_vec())],
        exit: Some(0),
        ..Default::default()
    };
    let (ctrl, ended) = run_one(&fake, split, "hi").await;
    assert_eq!(ended, (STATUS_DONE.to_string(), 0));
    assert_eq!(ctrl.session_id().as_deref(), Some("sid-split"), "the line is joined, and flushed at the end of the stream");
}

#[tokio::test]
async fn a_letter_cut_between_two_frames_is_read_whole() {
    let fake = FakeDocker::start().await;
    let line = r#"{"type":"system","subtype":"init","session_id":"sid-é"}"#.as_bytes();
    // The first frame ends on the first of the two bytes of "é".
    let cut = line.iter().position(|b| *b == 0xC3).expect("é is in the line") + 1;
    let split = Turn { frames: vec![(1, line[..cut].to_vec()), (1, [&line[cut..], b"\n"].concat())], exit: Some(0), ..Default::default() };
    let (ctrl, ended) = run_one(&fake, split, "hi").await;
    assert_eq!(ended, (STATUS_DONE.to_string(), 0));
    assert_eq!(ctrl.session_id().as_deref(), Some("sid-é"));
}

#[tokio::test]
async fn stderr_does_not_become_output_and_a_failing_exit_still_ends_the_turn_done() {
    let fake = FakeDocker::start().await;
    let noisy = Turn { frames: vec![(2, b"boom: something broke\n".to_vec()), (1, format!("{INIT}\n").into_bytes())], exit: Some(2), ..Default::default() };
    let (ctrl, ended) = run_one(&fake, noisy, "hi").await;
    assert_eq!(ended, (STATUS_DONE.to_string(), 2));
    assert_eq!(ctrl.session_id().as_deref(), Some("sid-one"));
}

#[tokio::test]
async fn a_refused_exec_fails_the_turn_and_removes_the_uploaded_prompt() {
    let fake = FakeDocker::start().await;
    let (_, ended) = run_one(&fake, Turn { refuse: true, ..Default::default() }, "secret words").await;
    assert_eq!(ended, (STATUS_DONE.to_string(), 1));
    assert_eq!(fake.labels(), ["exec:oom", "exec:idprobe", "upload", "exec:turn", "exec:removeprompt"], "no inspect, no second memory read");
    let path = format!("/tmp/{}", fake.uploads()[0].0);
    let cleanup = &fake.execs(Kind::RemovePrompt)[0].0;
    assert_eq!(cleanup.last(), Some(&path), "the orphaned prompt is deleted from out here");
}

#[tokio::test]
async fn a_container_whose_user_cannot_be_probed_fails_the_turn_before_uploading_anything() {
    let fake = FakeDocker::start().await;
    fake.state.lock().unwrap().id_probe_fails = true;
    let (_, ended) = run_one(&fake, Turn::says(&[INIT], 0), "hi").await;
    assert_eq!(ended, (STATUS_DONE.to_string(), 1));
    assert_eq!(fake.labels(), ["exec:oom", "exec:idprobe"]);
}

#[tokio::test]
async fn a_refused_prompt_upload_fails_the_turn_without_running_the_cli() {
    let fake = FakeDocker::start().await;
    fake.state.lock().unwrap().upload_fails = true;
    let (_, ended) = run_one(&fake, Turn::says(&[INIT], 0), "hi").await;
    assert_eq!(ended, (STATUS_DONE.to_string(), 1));
    assert_eq!(fake.labels(), ["exec:oom", "exec:idprobe", "upload"]);
}

/// The step that readies the container runs for each message, in the turn's own task.
fn startup_counting(ctrl: &SubprocessController, ran: &Arc<AtomicUsize>, pause_ms: u64) {
    let ran = ran.clone();
    ctrl.set_container_startup(Arc::new(move || {
        let ran = ran.clone();
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(pause_ms)).await;
            ran.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
    }));
}

#[tokio::test]
async fn a_message_sent_while_a_turn_runs_is_queued_and_runs_after_it_with_its_own_startup() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn::says(&[INIT, RESULT_OK], 0), Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    let ran = Arc::new(AtomicUsize::new(0));
    startup_counting(&ctrl, &ran, 200);
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("first")).unwrap();
    ctrl.spawn_container_turn(cm, name, cli(), config("second")).expect("a busy container queues the message");
    assert_eq!(ctrl.inner.lock().unwrap().pending_messages.len(), 1);

    wait_for("both turns", || fake.execs(Kind::Turn).len() == 2 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    assert_eq!(wait_done(&ctrl).await, (STATUS_DONE.to_string(), 0));
    let texts: Vec<String> = fake.uploads().into_iter().map(|u| u.3).collect();
    assert_eq!(texts, ["first", "second"], "in the order they were sent");
    assert_eq!(ran.load(Ordering::SeqCst), 2, "each message readies the container, so a failed start is retried by the next");
    assert!(ctrl.inner.lock().unwrap().pending_messages.is_empty());
    assert_eq!(&fake.execs(Kind::Turn)[1].0[5..], ["claude", "-p", "--resume", "sid-one"], "the queued turn resumes what the first captured");
}

fn queued_events(seen: &Mutex<Vec<(String, serde_json::Value)>>) -> Vec<(String, u64)> {
    let all = seen.lock().unwrap();
    all.iter()
        .filter(|(name, _)| name == crate::backend::mps::EVENT_AGENT_MESSAGE_QUEUED)
        .map(|(_, data)| (data["message_id"].as_str().unwrap_or_default().to_string(), data["ahead"].as_u64().unwrap_or(u64::MAX)))
        .collect()
}

/// A turn whose process outlives the CLI's result (a command the model sent to the background keeps it alive) holds
/// the container for everything behind it. The pane has to be told what each message waits for, and how many are
/// ahead of it, because the process ending is the only thing that frees it.
#[tokio::test]
async fn a_message_waiting_for_a_process_that_outlives_the_result_is_announced_with_how_many_are_ahead() {
    let fake = FakeDocker::start().await;
    let broker = Arc::new(Broker::new());
    let seen = watch(&broker);
    fake.script(vec![Turn { hold_open: true, ..Turn::says(&[INIT, RESULT_OK], 0) }]);
    let ctrl = controller(&unique("blk"), Some(broker));
    let (cm, name) = (fake.manager(), unique("c"));
    let with_id = |text: &str, id: &str| SubprocessSpawnConfig { message_id: Some(id.to_string()), ..config(text) };

    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), with_id("running", "m-run")).unwrap();
    wait_for("the CLI to be started", || ctrl.session_id().as_deref() == Some("sid-one")).await;
    assert!(queued_events(&seen).is_empty(), "the message that starts the turn waits for nothing");

    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), with_id("first behind", "m-1")).unwrap();
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), with_id("second behind", "m-2")).unwrap();
    ctrl.spawn_container_turn(cm, name, cli(), config("no id, so nothing to tell")).unwrap();
    assert_eq!(queued_events(&seen), [("m-1".to_string(), 0), ("m-2".to_string(), 1)], "each one says how many are ahead of it");
    assert_eq!(ctrl.inner.lock().unwrap().pending_messages.len(), 3);

    Controller::stop(ctrl.as_ref(), true, STATUS_DONE).expect("the stop is accepted");
    wait_done(&ctrl).await;
}

/// A held message takes its turn in the queue among live ones, and says it is written only when its prompt reaches the CLI.
#[tokio::test]
async fn a_held_message_queued_behind_a_turn_says_written_only_when_its_own_turn_starts() {
    use crate::backend::message_origin::{MessageOrigin, RecordOrigin};
    use crate::backend::reactive::queued_copy::{QueuedCopy, QueuedEnd};
    let fake = FakeDocker::start().await;
    fake.script((0..4).map(|_| Turn::says(&[INIT, RESULT_OK], 0)).collect());
    let ctrl = controller(&unique("blk"), None);
    let (cm, name) = (fake.manager(), unique("c"));
    let (copy, ticket) = QueuedCopy::new();
    let mut origin = MessageOrigin::system();
    origin.copy = copy;
    let held = SubprocessSpawnConfig { record: Some(RecordOrigin::new(origin)), ..config("held") };
    for turn in [config("running"), config("live one"), held, config("live two")] {
        ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), turn).unwrap();
    }
    assert!(ticket.is_queued());
    assert_eq!(ticket.end(), None, "queued, not written: its copy stays");
    wait_for("the held message's turn", || ticket.end() == Some(QueuedEnd::Written)).await;
    wait_for("the queue to empty", || ctrl.inner.lock().unwrap().pending_messages.is_empty()).await;
    wait_done(&ctrl).await;
}

#[tokio::test]
async fn a_message_whose_turn_the_person_stopped_before_its_cli_ran_is_never_run() {
    stopped_before_its_cli_ran(|ctrl| {
        ctrl.send_input(crate::backend::blockcontroller::BlockInputUnion::signal("SIGINT"), None).expect("the stop is accepted");
    })
    .await;
}

#[tokio::test]
async fn a_message_whose_agent_was_stopped_before_its_cli_ran_is_never_run() {
    stopped_before_its_cli_ran(|ctrl| {
        ctrl.end_turn_for_stop();
        ctrl.stop(false, crate::backend::blockcontroller::STATUS_DONE).expect("the stop is accepted");
    })
    .await;
}

/// `stop` ends a container turn that is still being prepared for another sender's message.
async fn stopped_before_its_cli_ran(stop: impl Fn(&SubprocessController)) {
    use crate::backend::message_origin::{MessageOrigin, RecordOrigin};
    use crate::backend::reactive::queued_copy::{QueuedCopy, QueuedEnd, Undelivered};
    let fake = FakeDocker::start().await;
    fake.script((0..2).map(|_| Turn::says(&[INIT, RESULT_OK], 0)).collect());
    let ctrl = controller(&unique("blk"), None);
    let ran = Arc::new(AtomicUsize::new(0));
    startup_counting(&ctrl, &ran, 30_000);
    let (cm, name) = (fake.manager(), unique("c"));
    let (copy, ticket) = QueuedCopy::new();
    let mut origin = MessageOrigin::system();
    origin.copy = copy;
    let kept = SubprocessSpawnConfig { record: Some(RecordOrigin::new(origin)), ..config("from an agent") };
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), kept).unwrap();
    wait_for("the turn to begin", || ctrl.inner.lock().unwrap().kill_tx.is_some()).await;

    stop(&ctrl);
    assert_eq!(ticket.end(), Some(QueuedEnd::Undelivered(Undelivered::Stopped)), "said before the kill");
    wait_done(&ctrl).await;

    startup_counting(&ctrl, &ran, 0);
    ctrl.spawn_container_turn(cm, name, cli(), config("after the stop")).unwrap();
    wait_for("the next turn", || fake.uploads().len() == 1).await;
    wait_done(&ctrl).await;
    let texts: Vec<String> = fake.uploads().into_iter().map(|u| u.3).collect();
    assert_eq!(texts, ["after the stop"]);
}

#[tokio::test]
async fn a_failed_turn_still_hands_the_container_to_the_message_queued_behind_it() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { refuse: true, ..Default::default() }, Turn::says(&[INIT, RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    let ran = Arc::new(AtomicUsize::new(0));
    startup_counting(&ctrl, &ran, 200);
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("first")).unwrap();
    ctrl.spawn_container_turn(cm, name, cli(), config("second")).unwrap();

    wait_for("the queued turn to run", || fake.execs(Kind::Turn).len() == 2 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    assert_eq!(wait_done(&ctrl).await, (STATUS_DONE.to_string(), 0), "the second turn's outcome is the last one");
    let texts: Vec<String> = fake.uploads().into_iter().map(|u| u.3).collect();
    assert_eq!(texts, ["first", "second"]);
    assert_eq!(ctrl.session_id().as_deref(), Some("sid-one"));
}

#[tokio::test]
async fn stopping_a_running_turn_interrupts_the_cli_and_removes_the_prompt() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { hold_open: true, ..Turn::says(&[INIT], 0) }]);
    let ctrl = controller(&unique("blk"), None);
    ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), config("long job")).unwrap();
    wait_for("the CLI to be started", || ctrl.session_id().as_deref() == Some("sid-one")).await;
    assert_eq!(ctrl.get_status_snapshot().shellprocstatus, STATUS_RUNNING);

    ctrl.stop_subprocess(false).expect("the stop is accepted");
    assert_eq!(wait_done(&ctrl).await, (STATUS_DONE.to_string(), -1), "an interrupted turn is not reported as idle");
    let interrupt = &fake.execs(Kind::Interrupt)[0].0;
    // The signal names this turn's own wrapper by its prompt path, never the CLI's name, which every turn and the
    // tool's own shell in the container share.
    let path = prompt_path(&fake, 0);
    assert_eq!(signalled(&fake), [("-TERM".to_string(), path.clone())]);
    assert_eq!(&interrupt[..3], ["sh", "-c", crate::backend::container::SIGNAL_TURN_SCRIPT]);
    assert!(!interrupt.join(" ").contains("claude"), "no name to match: {interrupt:?}");
    assert_eq!(fake.execs(Kind::RemovePrompt)[0].0.last(), Some(&path), "the killed wrapper cannot clean up, so this does");
    let labels = fake.labels();
    assert!(!labels.contains(&"inspect".to_string()), "{labels:?}");
    assert_eq!(labels.iter().filter(|l| *l == "exec:oom").count(), 1, "no memory read after an interrupt: {labels:?}");
}

#[tokio::test]
async fn a_forced_stop_kills_instead_of_terminating() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { hold_open: true, ..Turn::says(&[INIT], 0) }]);
    let ctrl = controller(&unique("blk"), None);
    ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), config("long job")).unwrap();
    wait_for("the CLI to be started", || ctrl.session_id().as_deref() == Some("sid-one")).await;
    ctrl.stop_subprocess(true).unwrap();
    assert_eq!(wait_done(&ctrl).await.1, -1);
    assert_eq!(signalled(&fake), [("-KILL".to_string(), prompt_path(&fake, 0))]);
}

#[tokio::test]
async fn a_provider_that_takes_its_prompt_as_an_argument_is_refused_before_anything_starts() {
    let fake = FakeDocker::start().await;
    let ctrl = controller(&unique("blk"), None);
    let cfg = SubprocessSpawnConfig { prompt_arg_flag: "-p".into(), ..config("hi") };
    let err = ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), cfg).unwrap_err();
    assert!(err.contains("takes its message on the command line"), "{err}");
    assert!(!ctrl.run_lock.load(Ordering::SeqCst));
    assert!(fake.labels().is_empty());
}

#[tokio::test]
async fn a_codex_compact_request_is_refused_in_a_container() {
    let fake = FakeDocker::start().await;
    let ctrl = controller(&unique("blk"), None);
    let cfg = SubprocessSpawnConfig { resume_strategy: "codex-exec".into(), ..config("/compact") };
    let err = ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), cfg).unwrap_err();
    assert!(err.contains("Compacting a Codex agent that runs in a container"), "{err}");
    assert!(!ctrl.run_lock.load(Ordering::SeqCst));
}

#[tokio::test]
async fn an_argv_that_cannot_be_built_releases_the_lock_and_starts_nothing() {
    let fake = FakeDocker::start().await;
    let ctrl = controller(&unique("blk"), None);
    // A known session with a resume strategy that needs a flag the provider does not have.
    let cfg = SubprocessSpawnConfig { resume_flag: String::new(), session_id: Some("sid-known".into()), ..config("hi") };
    let err = ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), cfg).unwrap_err();
    assert!(err.contains("requires a non-empty resume flag"), "{err}");
    assert!(!ctrl.run_lock.load(Ordering::SeqCst), "the lock taken for the turn is given back");
    assert!(fake.labels().is_empty());
}

/// Everything the broker was asked to publish, as `(event, data)`.
fn watch(broker: &Broker) -> Arc<Mutex<Vec<(String, serde_json::Value)>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    broker.add_observer(Arc::new(move |ev| {
        log.lock().unwrap().push((ev.event.clone(), ev.data.clone().unwrap_or_default()));
    }));
    seen
}

#[tokio::test]
async fn the_pane_is_told_the_turn_started_and_ended_and_gets_each_output_line() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn::says(&[INIT, ANSWER, RESULT_OK], 0)]);
    let broker = Arc::new(Broker::new());
    let seen = watch(&broker);
    let ctrl = controller(&unique("blk"), Some(broker));
    ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), config("hi")).unwrap();
    wait_done(&ctrl).await;

    let events = seen.lock().unwrap().clone();
    let statuses: Vec<(String, bool)> = events
        .iter()
        .filter(|(name, _)| name == "controllerstatus")
        .map(|(_, data)| (data["shellprocstatus"].as_str().unwrap_or_default().to_string(), data["turn_active"].as_bool().unwrap_or(false)))
        .collect();
    assert_eq!(statuses.first(), Some(&(STATUS_RUNNING.to_string(), true)), "{statuses:?}");
    assert_eq!(statuses.last(), Some(&(STATUS_DONE.to_string(), false)), "{statuses:?}");

    let appended: String = events
        .iter()
        .filter(|(name, data)| name == "blockfile" && data["fileop"] == "append")
        .filter_map(|(_, data)| data["data64"].as_str().map(str::to_string))
        .filter_map(|b64| base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64).ok())
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .collect();
    // Each line arrives as the agent wrote it, stored with the runtime that wrote it (a container's).
    let got: Vec<serde_json::Value> = appended.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    for line in [INIT, ANSWER, RESULT_OK] {
        let want: serde_json::Value = serde_json::from_str(line).unwrap();
        let stored = got
            .iter()
            .find(|v| {
                let mut bare = (*v).clone();
                bare.as_object_mut().unwrap().remove("amx");
                bare == want
            })
            .unwrap_or_else(|| panic!("the pane gets {line}: {appended}"));
        assert_eq!(stored["amx"]["writer"]["runtime"], "container", "{stored}");
    }
}

#[tokio::test]
async fn a_failed_exec_is_written_into_the_pane_as_an_error_result() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { refuse: true, ..Default::default() }]);
    let broker = Arc::new(Broker::new());
    let seen = watch(&broker);
    let ctrl = controller(&unique("blk"), Some(broker));
    ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), config("hi")).unwrap();
    assert_eq!(wait_done(&ctrl).await, (STATUS_DONE.to_string(), 1));

    let events = seen.lock().unwrap().clone();
    let appended: String = events
        .iter()
        .filter(|(name, data)| name == "blockfile" && data["fileop"] == "append")
        .filter_map(|(_, data)| data["data64"].as_str().map(str::to_string))
        .filter_map(|b64| base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64).ok())
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .collect();
    assert!(appended.contains("[AgentMux] container exec failed:"), "{appended}");
    assert!(appended.contains(r#""subtype":"error_during_execution""#), "{appended}");
}

fn failures(seen: &Mutex<Vec<(String, serde_json::Value)>>) -> Vec<serde_json::Value> {
    seen.lock().unwrap().iter().filter(|(name, _)| name == crate::backend::mps::EVENT_AGENT_FAILURE).map(|(_, data)| data.clone()).collect()
}

#[tokio::test]
async fn a_failing_exit_publishes_its_classified_failure_and_a_clean_one_publishes_none() {
    let fake = FakeDocker::start().await;
    let broker = Arc::new(Broker::new());
    let seen = watch(&broker);
    fake.script(vec![Turn { frames: vec![(2, b"HTTP 429 rate_limit\n".to_vec())], exit: Some(1), ..Default::default() }, Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), Some(broker));
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("one")).unwrap();
    wait_done(&ctrl).await;
    let first = failures(&seen);
    assert_eq!(first.len(), 1, "{first:?}");
    assert_eq!(first[0]["exitCode"], 1);
    assert!(first[0]["stderrTail"].as_str().unwrap_or_default().contains("429"), "{:?}", first[0]);

    ctrl.spawn_container_turn(cm, name, cli(), config("two")).unwrap();
    wait_done(&ctrl).await;
    assert_eq!(failures(&seen).len(), 1, "a clean turn after it publishes no failure");
}

#[tokio::test]
async fn an_error_the_provider_reports_in_band_is_a_failure_even_when_the_cli_exits_zero() {
    let fake = FakeDocker::start().await;
    let broker = Arc::new(Broker::new());
    let seen = watch(&broker);
    let in_band = r#"{"type":"assistant","isApiErrorMessage":true,"error":"authentication_failed","message":{"role":"assistant","content":[{"type":"text","text":"Invalid API key - authentication_failed 401"}]}}"#;
    fake.script(vec![Turn::says(&[INIT, in_band, RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), Some(broker));
    ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), config("hi")).unwrap();
    assert_eq!(wait_done(&ctrl).await, (STATUS_DONE.to_string(), 0), "the exit code is the CLI's own");
    assert_eq!(failures(&seen).len(), 1, "but the turn is not reported as a success");
}

#[tokio::test]
async fn a_process_killed_for_memory_in_the_container_is_named_in_the_failure() {
    let fake = FakeDocker::start().await;
    fake.state.lock().unwrap().oom_counts = [0u64, 1].into();
    fake.script(vec![Turn::says(&[INIT], 137)]);
    let broker = Arc::new(Broker::new());
    let seen = watch(&broker);
    let ctrl = controller(&unique("blk"), Some(broker));
    ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), config("hi")).unwrap();
    assert_eq!(wait_done(&ctrl).await, (STATUS_DONE.to_string(), 137));
    assert_eq!(fake.labels(), ["exec:oom", "exec:idprobe", "upload", "exec:turn", "inspect", "exec:oom"], "the counter is read again after the turn");
    let published = failures(&seen);
    assert_eq!(published.len(), 1, "{published:?}");
    assert_eq!(published[0]["title"], "Ran out of memory");
}

#[tokio::test]
async fn a_stop_holds_the_messages_queued_behind_the_turn_it_ends_and_the_next_turn_runs_them_after_itself() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { hold_open: true, ..Turn::says(&[INIT], 0) }, Turn::says(&[RESULT_OK], 0), Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("running")).unwrap();
    wait_for("the CLI to be started", || ctrl.session_id().as_deref() == Some("sid-one")).await;
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("queued behind")).unwrap();
    assert_eq!(ctrl.inner.lock().unwrap().pending_messages.len(), 1);

    Controller::stop(ctrl.as_ref(), true, STATUS_DONE).expect("the stop is accepted");
    wait_done(&ctrl).await;
    // A drain that wrongly ran the queued message would start its exec within moments of the turn ending.
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(fake.execs(Kind::Turn).len(), 1, "the queued message did not start a turn on a stopped agent");
    assert!(!ctrl.turn_in_flight(), "nothing is running");
    {
        let inner = ctrl.inner.lock().unwrap();
        assert!(inner.pending_messages.is_empty());
        assert_eq!(inner.held_after_stop.len(), 1, "it is kept, not dropped");
    }

    // A message that comes later starts the agent again (as it always has); the held one is not lost: it
    // runs right after that turn.
    ctrl.spawn_container_turn(cm, name, cli(), config("after the stop")).unwrap();
    wait_for("both turns", || fake.execs(Kind::Turn).len() == 3 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    let texts: Vec<String> = fake.uploads().into_iter().map(|u| u.3).collect();
    assert_eq!(texts, ["running", "after the stop", "queued behind"]);
    assert!(ctrl.inner.lock().unwrap().held_after_stop.is_empty());
}

#[tokio::test]
async fn an_interrupt_that_is_not_a_stop_still_runs_the_message_queued_behind_the_turn() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { hold_open: true, ..Turn::says(&[INIT], 0) }, Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("running")).unwrap();
    wait_for("the CLI to be started", || ctrl.session_id().as_deref() == Some("sid-one")).await;
    ctrl.spawn_container_turn(cm, name, cli(), config("queued behind")).unwrap();

    // Esc in the pane cancels the turn; the message already in line is still wanted.
    ctrl.stop_subprocess(true).unwrap();
    wait_for("the queued turn to run", || fake.execs(Kind::Turn).len() == 2 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    assert!(ctrl.inner.lock().unwrap().held_after_stop.is_empty());
}

/// The case an operator hit: the CLI answered (its result is out) but a command the model sent to the background
/// keeps the exec alive, and messages sent since wait behind it. The person's "Stop it and send now" interrupts the
/// process; every waiting message must then run, in the order sent, each exactly once.
#[tokio::test]
async fn an_exec_that_outlives_its_result_hands_the_container_to_each_waiting_message_in_order_once() {
    let fake = FakeDocker::start().await;
    let broker = Arc::new(Broker::new());
    let seen = watch(&broker);
    fake.script(vec![
        Turn { hold_open: true, ..Turn::says(&[INIT, RESULT_OK], 0) },
        Turn::says(&[RESULT_OK], 0),
        Turn::says(&[RESULT_OK], 0),
    ]);
    let ctrl = controller(&unique("blk"), Some(broker));
    let (cm, name) = (fake.manager(), unique("c"));
    let with_id = |text: &str, id: &str| SubprocessSpawnConfig { message_id: Some(id.to_string()), ..config(text) };
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), with_id("start the build", "m-0")).unwrap();
    wait_for("the CLI to be started", || ctrl.session_id().as_deref() == Some("sid-one")).await;
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), with_id("first waiting", "m-1")).unwrap();
    ctrl.spawn_container_turn(cm, name, cli(), with_id("second waiting", "m-2")).unwrap();
    assert!(ctrl.turn_in_flight(), "the exec is still alive, so the container is busy");
    assert_eq!(queued_events(&seen), [("m-1".to_string(), 0), ("m-2".to_string(), 1)], "the pane is told both wait, and how many are ahead");

    // The pane's stop sends SIGINT, which the controller turns into this interrupt.
    ctrl.stop_subprocess(true).unwrap();
    wait_for("both waiting messages to run", || fake.execs(Kind::Turn).len() == 3 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    let texts: Vec<String> = fake.uploads().into_iter().map(|u| u.3).collect();
    assert_eq!(texts, ["start the build", "first waiting", "second waiting"], "in the order sent, each delivered once");
    let inner = ctrl.inner.lock().unwrap();
    assert!(inner.pending_messages.is_empty() && inner.held_after_stop.is_empty(), "nothing is left to run twice");
}

/// What a leader's answer to a container agent runs into: the CLI answered, a command the model sent to the background
/// keeps the exec alive, and the message waits for as long as that command runs. After a short wait behind a pass that
/// is over, the exec is ended the way a stop ends it and the message runs, with a note that the command was ended.
#[tokio::test]
async fn a_message_waiting_behind_a_command_in_the_background_is_delivered_after_a_short_wait() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { hold_open: true, ..Turn::says(&[INIT, RESULT_OK], 0) }, Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    ctrl.inner.lock().unwrap().pass.grace = Duration::from_millis(100);
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("start the build")).unwrap();
    wait_for("the CLI to answer", || ctrl.session_id().as_deref() == Some("sid-one") && ctrl.inner.lock().unwrap().pass.over).await;
    ctrl.spawn_container_turn(cm, name, cli(), config("the answer you waited for")).unwrap();

    wait_for("the waiting message to run", || fake.execs(Kind::Turn).len() == 2 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    assert_eq!(signalled(&fake), [("-TERM".to_string(), prompt_path(&fake, 0))], "the ended turn's own CLI, like a stop, not killed");
    let texts: Vec<String> = fake.uploads().into_iter().map(|u| u.3).collect();
    assert_eq!(texts[0], "start the build");
    assert!(texts[1].starts_with("the answer you waited for"), "{texts:?}");
    assert!(texts[1].contains("AgentMux ended your turn so that this message could reach you"), "the agent is told its command was ended: {texts:?}");
    assert_eq!(wait_done(&ctrl).await, (STATUS_DONE.to_string(), 0));
    let inner = ctrl.inner.lock().unwrap();
    assert!(inner.pending_messages.is_empty() && inner.held_after_stop.is_empty());
}

/// What runs as a pane's notes are taken (the factory rules) asks its controller for its status, which takes the
/// controller's lock. Ending an exec takes notes for the waiting message, so that run must come before the lock: under it,
/// the agent would hang with the message still queued.
#[tokio::test]
async fn what_runs_as_notes_are_taken_for_a_waiting_message_finds_the_controller_unlocked() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { hold_open: true, ..Turn::says(&[INIT, RESULT_OK], 0) }, Turn::says(&[RESULT_OK], 0)]);
    let block = unique("blk");
    let ctrl = controller(&block, None);
    ctrl.inner.lock().unwrap().pass.grace = Duration::from_millis(100);
    // Whether the lock could be had, each time the run came for this pane.
    let had = Arc::new(Mutex::new(Vec::new()));
    let (seen, asked, mine) = (had.clone(), ctrl.clone(), block.clone());
    crate::backend::reactive::held_notes::set_before_take(move |pane| {
        if pane != mine {
            return;
        }
        // Tried, not waited for: a wait would hang the test where the caller holds it. Others hold it only briefly.
        let free = (0..200).any(|_| {
            let free = asked.inner.try_lock().is_ok();
            if !free {
                std::thread::sleep(Duration::from_millis(5));
            }
            free
        });
        seen.lock().unwrap().push(free);
    });
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("start the build")).unwrap();
    wait_for("the CLI to answer", || ctrl.inner.lock().unwrap().pass.over).await;
    ctrl.spawn_container_turn(cm, name, cli(), config("the answer you waited for")).unwrap();
    wait_for("the waiting message to run", || fake.execs(Kind::Turn).len() == 2 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    wait_done(&ctrl).await;

    let had = had.lock().unwrap();
    assert!(!had.is_empty() && had.iter().all(|free| *free), "{had:?}");
}

/// The first turn's answer was complete when its exec was ended for the waiting message: it is not reported as an
/// interrupted turn.
#[tokio::test]
async fn the_turn_ended_for_a_waiting_message_counts_as_completed_not_interrupted() {
    let fake = FakeDocker::start().await;
    let broker = Arc::new(Broker::new());
    let seen = watch(&broker);
    fake.script(vec![Turn { hold_open: true, ..Turn::says(&[INIT, RESULT_OK], 0) }, Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), Some(broker));
    ctrl.inner.lock().unwrap().pass.grace = Duration::from_millis(100);
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("start the build")).unwrap();
    wait_for("the CLI to answer", || ctrl.inner.lock().unwrap().pass.over).await;
    ctrl.spawn_container_turn(cm, name, cli(), config("second")).unwrap();
    wait_for("both turns to run", || fake.execs(Kind::Turn).len() == 2 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    wait_done(&ctrl).await;
    assert!(failures(&seen).is_empty(), "no failure is published for the ended exec: {:?}", failures(&seen));
}

/// A turn that is still working has not answered yet: a message waiting behind it is not a reason to end it.
#[tokio::test]
async fn a_turn_that_has_not_answered_yet_is_never_ended_for_a_waiting_message() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { hold_open: true, ..Turn::says(&[INIT], 0) }]);
    let ctrl = controller(&unique("blk"), None);
    ctrl.inner.lock().unwrap().pass.grace = Duration::from_millis(50);
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("a long job")).unwrap();
    wait_for("the CLI to be started", || ctrl.session_id().as_deref() == Some("sid-one")).await;
    ctrl.spawn_container_turn(cm, name, cli(), config("waits for the job")).unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(fake.execs(Kind::Interrupt).is_empty(), "the job is working, not waiting on the background");
    assert_eq!(ctrl.inner.lock().unwrap().pending_messages.len(), 1);
    Controller::stop(ctrl.as_ref(), true, STATUS_DONE).expect("the stop is accepted");
    wait_done(&ctrl).await;
}

const URGENT_MARKER: &str = "[JEKT:V=1 FROM=agenty TO=agent TIER=coord DELIVERY=host TRUST=host-verified REPLY=none MSGID=m-9 PRIORITY=urgent TS=1]";

fn urgent(text: &str) -> SubprocessSpawnConfig {
    config(&format!("{URGENT_MARKER}\n{text}\n[/JEKT]"))
}

/// A leader's urgent answer to a container agent that is waiting in a long command (the turn is working, so it has not
/// answered, and it writes nothing): after the silence limit the exec is ended and the message runs, whole, with its marker
/// first and a note after it.
#[tokio::test]
async fn an_urgent_message_behind_a_turn_that_has_gone_silent_is_delivered_with_its_marker() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { hold_open: true, ..Turn::says(&[INIT], 0) }, Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    {
        let mut inner = ctrl.inner.lock().unwrap();
        inner.pass.silence = Duration::from_millis(150);
        inner.pass.urgent_yield = true;
    }
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("watch the build")).unwrap();
    wait_for("the CLI to be started", || ctrl.session_id().as_deref() == Some("sid-one")).await;
    ctrl.spawn_container_turn(cm, name, cli(), urgent("the answer you waited for")).unwrap();

    wait_for("the urgent message to run", || fake.execs(Kind::Turn).len() == 2 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    assert_eq!(signalled(&fake), [("-TERM".to_string(), prompt_path(&fake, 0))], "the ended turn's own CLI, like a stop, not killed");
    let texts: Vec<String> = fake.uploads().into_iter().map(|u| u.3).collect();
    assert_eq!(texts.len(), 2, "delivered once: {texts:?}");
    assert!(texts[1].starts_with(&format!("{URGENT_MARKER}\nthe answer you waited for\n[/JEKT]")), "the marker comes first, unchanged: {texts:?}");
    assert!(texts[1].contains("an urgent message was waiting for you"), "the agent is told its turn was ended: {texts:?}");
    assert_eq!(wait_done(&ctrl).await, (STATUS_DONE.to_string(), 0), "an ended turn is not a failure");
    let inner = ctrl.inner.lock().unwrap();
    assert!(inner.pending_messages.is_empty() && inner.held_after_stop.is_empty());
}

/// Messages ahead of the urgent one keep their place: they run first, in the order sent, each once; the note goes with the
/// first of them and the urgent message keeps its marker as it is.
#[tokio::test]
async fn the_messages_waiting_with_an_urgent_one_run_in_the_order_sent_each_once() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { hold_open: true, ..Turn::says(&[INIT], 0) }, Turn::says(&[RESULT_OK], 0), Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    {
        let mut inner = ctrl.inner.lock().unwrap();
        inner.pass.silence = Duration::from_millis(150);
        inner.pass.urgent_yield = true;
    }
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("watch the build")).unwrap();
    wait_for("the CLI to be started", || ctrl.session_id().as_deref() == Some("sid-one")).await;
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("an ordinary message")).unwrap();
    ctrl.spawn_container_turn(cm, name, cli(), urgent("the urgent one")).unwrap();

    wait_for("both to run", || fake.execs(Kind::Turn).len() == 3 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    let texts: Vec<String> = fake.uploads().into_iter().map(|u| u.3).collect();
    assert_eq!(texts.len(), 3, "each delivered once: {texts:?}");
    assert!(texts[1].starts_with("an ordinary message"), "{texts:?}");
    assert!(texts[1].contains("an urgent message was waiting for you"), "the first to run carries the note: {texts:?}");
    assert_eq!(texts[2], format!("{URGENT_MARKER}\nthe urgent one\n[/JEKT]"), "the urgent message is delivered as it came: {texts:?}");
}

/// Ending a working turn stops the command it waits in, and nothing hands the result to the resumed turn: until that is
/// built, an urgent message waits for the turn like any other.
#[tokio::test]
async fn an_urgent_message_does_not_end_a_working_turn_while_that_path_is_off() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { hold_open: true, ..Turn::says(&[INIT], 0) }]);
    let ctrl = controller(&unique("blk"), None);
    ctrl.inner.lock().unwrap().pass.silence = Duration::from_millis(50);
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("watch the build")).unwrap();
    wait_for("the CLI to be started", || ctrl.session_id().as_deref() == Some("sid-one")).await;
    ctrl.spawn_container_turn(cm, name, cli(), urgent("the answer")).unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(fake.execs(Kind::Interrupt).is_empty(), "the turn is left to end by itself");
    assert_eq!(ctrl.inner.lock().unwrap().pending_messages.len(), 1);
    Controller::stop(ctrl.as_ref(), true, STATUS_DONE).expect("the stop is accepted");
    wait_done(&ctrl).await;
}

/// An urgent message that waits behind the queue a turn leaves, not behind the turn it was sent during: the first turn ends
/// by itself, the ordinary message starts a turn that then goes silent, and the urgent one is still delivered.
#[tokio::test]
async fn an_urgent_message_still_waiting_when_the_queue_drains_ends_the_next_silent_turn() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn::says(&[INIT, RESULT_OK], 0), Turn { hold_open: true, ..Turn::says(&[INIT], 0) }, Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    {
        let mut inner = ctrl.inner.lock().unwrap();
        inner.pass.silence = Duration::from_millis(150);
        inner.pass.urgent_yield = true;
    }
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("first")).unwrap();
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("a long job")).unwrap();
    ctrl.spawn_container_turn(cm, name, cli(), urgent("the urgent one")).unwrap();

    wait_for("the urgent message to run", || fake.execs(Kind::Turn).len() == 3 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    let texts: Vec<String> = fake.uploads().into_iter().map(|u| u.3).collect();
    assert_eq!(texts.len(), 3, "each delivered once: {texts:?}");
    assert!(texts[1].starts_with("a long job"), "{texts:?}");
    assert!(texts[2].starts_with(URGENT_MARKER), "{texts:?}");
    assert_eq!(fake.execs(Kind::Interrupt).len(), 1, "only the silent turn was ended");
}

/// Only a jekt whose marker (its first line) says urgent counts; the word in a body, or another priority, does not.
#[test]
fn only_a_marker_that_says_urgent_makes_a_message_urgent() {
    use super::super::yield_to_queue::is_urgent;
    assert!(is_urgent(&urgent("x")));
    assert!(!is_urgent(&config(&URGENT_MARKER.replace("PRIORITY=urgent", "PRIORITY=normal"))));
    assert!(!is_urgent(&config("hello\n[JEKT:V=1 FROM=a TO=b PRIORITY=urgent TS=1]")), "a marker that is not the first line");
    assert!(!is_urgent(&config("please treat this as PRIORITY=urgent")));
}

/// The next turn resumes the same session, so it starts only once the ended exec is gone. When it does not exit (not even on
/// a KILL, after the bounded wait), the session stays held: a message sent now queues behind it, and nothing runs on it.
#[tokio::test]
async fn nothing_runs_on_the_session_while_the_ended_exec_is_still_alive() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { hold_open: true, still_running: true, ..Turn::says(&[INIT, RESULT_OK], 0) }, Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    {
        let mut inner = ctrl.inner.lock().unwrap();
        inner.pass.grace = Duration::from_millis(50);
        inner.pass.exit_waits = [Duration::from_millis(300), Duration::from_millis(300)];
    }
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("start the build")).unwrap();
    wait_for("the CLI to answer", || ctrl.inner.lock().unwrap().pass.over).await;
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("waits")).unwrap();

    wait_for("the KILL", || fake.execs(Kind::Interrupt).len() == 2).await;
    let path = prompt_path(&fake, 0);
    assert_eq!(signalled(&fake), [("-TERM".to_string(), path.clone()), ("-KILL".to_string(), path)], "TERM first, then KILL, both at the same turn");
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(ctrl.turn_in_flight(), "the session is still held");
    ctrl.spawn_container_turn(cm, name, cli(), config("sent meanwhile")).unwrap();
    assert_eq!(fake.execs(Kind::Turn).len(), 1, "no second process on the session");
    assert_eq!(queued_messages(&ctrl).len(), 2, "both messages wait");
}

/// An AgentMux compaction at the front of the queue takes no note: the note stays for the first message that can carry it.
#[tokio::test]
async fn the_note_goes_with_the_first_message_that_is_not_a_compaction() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { hold_open: true, ..Turn::says(&[INIT, RESULT_OK], 0) }, Turn::says(&[RESULT_OK], 0), Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    ctrl.inner.lock().unwrap().pass.grace = Duration::from_millis(100);
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("start the build")).unwrap();
    wait_for("the CLI to answer", || ctrl.inner.lock().unwrap().pass.over).await;
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("a person's message")).unwrap();
    ctrl.spawn_container_turn(cm, name, cli(), compaction("/compact")).unwrap();

    wait_for("both to run", || fake.execs(Kind::Turn).len() == 3 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    let texts: Vec<String> = fake.uploads().into_iter().map(|u| u.3).collect();
    assert_eq!(texts[1], "/compact", "the compaction runs first and carries no note");
    assert!(texts[2].contains("AgentMux ended your turn so that this message could reach you"), "{texts:?}");
}

#[tokio::test]
async fn a_turn_in_flight_is_reported_while_it_runs_and_not_after_it_ends() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { hold_open: true, ..Turn::says(&[INIT], 0) }]);
    let ctrl = controller(&unique("blk"), None);
    assert!(!ctrl.turn_in_flight(), "idle");
    ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), config("long job")).unwrap();
    assert!(ctrl.turn_in_flight(), "a message sent now is queued behind it, so the sender is told it is queued");
    wait_for("the CLI to be started", || ctrl.session_id().as_deref() == Some("sid-one")).await;
    assert!(ctrl.turn_in_flight());
    ctrl.stop_subprocess(true).unwrap();
    wait_done(&ctrl).await;
    assert!(!ctrl.turn_in_flight());
}

const RETIRED_IMAGE: &str = "ghcr.io/agentmuxai/agent-claude:latest";

/// What a container agent's start does about its image: ask whether it has the AgentMux tools, before any turn.
fn startup_checking_image(ctrl: &SubprocessController, cm: crate::backend::container::ContainerManager, container: &str, image: &str) {
    let (container, image) = (container.to_string(), image.to_string());
    ctrl.set_container_startup(Arc::new(move || {
        let (cm, container, image) = (cm.clone(), container.clone(), image.clone());
        Box::pin(async move { cm.check_image_tools(&container, &image).await.map_err(|e| e.user_message().into()) })
    }));
}

// The worker that started on niche with an image that has no agentmux-bashwrap and no agentmux-mcp (#47725): it
// must not get as far as a turn.
#[tokio::test]
async fn an_agent_whose_image_lacks_the_agentmux_tools_is_refused_at_start_and_runs_no_turn() {
    let fake = FakeDocker::start().await;
    fake.state.lock().unwrap().missing_tools = vec!["agentmux-bashwrap".into(), "agentmux-mcp".into()];
    fake.script(vec![Turn::says(&[INIT, RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    let (cm, name) = (fake.manager(), unique("c"));
    startup_checking_image(&ctrl, cm.clone(), &name, RETIRED_IMAGE);

    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("hello worker")).expect("the message is accepted; the start is what fails");
    let (status, exit) = wait_done(&ctrl).await;
    assert_eq!(status, STATUS_DONE);
    assert_ne!(exit, 0, "the turn ended as a failure");

    assert!(fake.execs(Kind::Turn).is_empty(), "no CLI ran in a container that cannot talk: {:?}", fake.labels());
    assert!(fake.uploads().is_empty(), "the prompt was never uploaded");
    let probes = fake.execs(Kind::ImageCheck);
    assert_eq!(probes.len(), 1);
    assert_eq!(&probes[0].0[4..], ["agentmux-bashwrap", "agentmux-mcp"], "it asks for exactly the two tools");

    // What the pane and the sender are told: which image, and what to do.
    let Err(e) = cm.check_image_tools(&name, RETIRED_IMAGE).await else { panic!("the next start is refused too") };
    let msg = e.user_message();
    assert!(msg.contains(RETIRED_IMAGE) && msg.contains("agentmux-bashwrap or agentmux-mcp") && msg.contains("update_container"), "{msg}");
}

#[tokio::test]
async fn an_agent_whose_image_has_the_tools_runs_its_turns_and_is_asked_about_its_image_once() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn::says(&[INIT, RESULT_OK], 0), Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    let (cm, name) = (fake.manager(), unique("c"));
    startup_checking_image(&ctrl, cm.clone(), &name, "ghcr.io/agentmuxai/agent-base:developer");

    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("one")).unwrap();
    wait_done(&ctrl).await;
    ctrl.spawn_container_turn(cm, name, cli(), config("two")).unwrap();
    wait_done(&ctrl).await;

    let texts: Vec<String> = fake.uploads().into_iter().map(|u| u.3).collect();
    assert_eq!(texts, ["one", "two"]);
    assert_eq!(fake.execs(Kind::ImageCheck).len(), 1, "a container that passed is not asked again");
}

#[tokio::test]
async fn a_start_that_replaces_the_stopped_controller_does_not_lose_the_messages_it_held() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { hold_open: true, ..Turn::says(&[INIT], 0) }, Turn::says(&[RESULT_OK], 0), Turn::says(&[RESULT_OK], 0)]);
    let block = unique("blk");
    let old = controller(&block, None);
    let (cm, name) = (fake.manager(), unique("c"));
    old.spawn_container_turn(cm.clone(), name.clone(), cli(), config("running")).unwrap();
    wait_for("the CLI to be started", || old.session_id().as_deref() == Some("sid-one")).await;
    old.spawn_container_turn(cm.clone(), name.clone(), cli(), config("queued behind")).unwrap();

    // The user stops the agent (what holds the queue), then `Agents start` builds a new controller for the block
    // (resync_existing): the old one hands over what it holds.
    Controller::stop(old.as_ref(), true, STATUS_DONE).unwrap();
    wait_done(&old).await;
    old.hand_over_held_to_replacement();

    let fresh = controller(&block, None);
    assert_eq!(fresh.inner.lock().unwrap().held_after_stop.len(), 1, "the new controller holds it");
    fresh.spawn_container_turn(cm, name, cli(), config("after the start")).unwrap();
    wait_for("both turns", || fake.execs(Kind::Turn).len() == 3 && !fresh.run_lock.load(Ordering::SeqCst)).await;
    let texts: Vec<String> = fake.uploads().into_iter().map(|u| u.3).collect();
    assert_eq!(texts, ["running", "after the start", "queued behind"]);
    assert!(controller(&block, None).inner.lock().unwrap().held_after_stop.is_empty(), "handed over once, not kept for the next");
}

fn adapter_for(fake: &FakeDocker, container: &str) -> crate::backend::runtime_adapter::ContainerAdapter {
    use crate::backend::runtime_adapter::{ContainerAdapter, ContainerLaunch};
    ContainerAdapter::with_launch(ContainerLaunch {
        cm: fake.manager(),
        container_name: container.to_string(),
        container_command: "claude".into(),
        provider_id: "claude".into(),
        startup: Arc::new(|| Box::pin(async { Ok(()) })),
    })
}

/// The CLI arguments a real message carries: the adapter makes them into the command the message keeps.
fn with_cli_args(mut c: SubprocessSpawnConfig) -> SubprocessSpawnConfig {
    c.cli_args = vec!["-p".into(), "--output-format".into(), "stream-json".into()];
    c
}

/// A controller that is running a held-open turn with one message queued behind it, launched through its adapter.
async fn running_with_one_queued(fake: &FakeDocker, block: &str, adapter: &crate::backend::runtime_adapter::ContainerAdapter) -> Arc<SubprocessController> {
    use crate::backend::runtime_adapter::RuntimeAdapter;
    let old = controller(block, None);
    adapter.materialize(&old);
    adapter.launch(&old, with_cli_args(config("running"))).unwrap();
    wait_for("the CLI to be started", || old.session_id().as_deref() == Some("sid-one")).await;
    adapter.launch(&old, with_cli_args(config("queued behind"))).unwrap();
    assert_eq!(old.inner.lock().unwrap().pending_messages.len(), 1);
    let _ = fake;
    old
}

// A resync that replaces a controller for a reason that is not a user stop (a runtime-config or controller-type
// change) ends its turn but keeps the queue: the replacement runs it, with no further message needed.
#[tokio::test]
async fn a_replace_that_is_not_a_stop_hands_the_queue_to_the_replacement_which_runs_it() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { hold_open: true, ..Turn::says(&[INIT], 0) }, Turn::says(&[RESULT_OK], 0)]);
    let (block, name) = (unique("blk"), unique("c"));
    let adapter = adapter_for(&fake, &name);
    let old = running_with_one_queued(&fake, &block, &adapter).await;

    Controller::stop_for_replace(old.as_ref(), STATUS_DONE).unwrap();
    wait_done(&old).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(fake.execs(Kind::Turn).len(), 1, "the old controller, being replaced, does not run it itself");
    assert!(old.inner.lock().unwrap().held_after_stop.is_empty(), "a replace is not a stop: nothing is held");
    old.hand_over_held_to_replacement();

    let fresh = controller(&block, None);
    assert!(fresh.inner.lock().unwrap().held_after_stop.is_empty());
    assert_eq!(fresh.inner.lock().unwrap().pending_messages.len(), 1, "the queue arrives queued");
    assert_eq!(fresh.session_id().as_deref(), Some("sid-one"), "and continues the session");
    fresh.run_queue_left_by_replaced();
    wait_for("the queued turn", || fake.execs(Kind::Turn).len() == 2 && !fresh.run_lock.load(Ordering::SeqCst)).await;
    let texts: Vec<String> = fake.uploads().into_iter().map(|u| u.3).collect();
    assert_eq!(texts, ["running", "queued behind"]);
    for (cmd, _) in fake.execs(Kind::Turn) {
        assert!(cmd.iter().any(|a| a == "stream-json"), "the replacement's turn runs the CLI in the same mode: {cmd:?}");
    }
}

// With no way to launch the queued messages (nothing was ever launched through an adapter here), they are held
// for the next turn, as a stop's are: never dropped, never run unasked.
#[tokio::test]
async fn a_replacement_that_cannot_launch_the_queue_holds_it_for_the_next_turn() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { hold_open: true, ..Turn::says(&[INIT], 0) }]);
    let (block, name) = (unique("blk"), unique("c"));
    let old = controller(&block, None);
    old.spawn_container_turn(fake.manager(), name.clone(), cli(), config("running")).unwrap();
    wait_for("the CLI to be started", || old.session_id().as_deref() == Some("sid-one")).await;
    old.spawn_container_turn(fake.manager(), name, cli(), config("queued behind")).unwrap();

    Controller::stop_for_replace(old.as_ref(), STATUS_DONE).unwrap();
    wait_done(&old).await;
    old.hand_over_held_to_replacement();
    let fresh = controller(&block, None);
    fresh.run_queue_left_by_replaced();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let inner = fresh.inner.lock().unwrap();
    assert!(inner.pending_messages.is_empty());
    assert_eq!(inner.held_after_stop.len(), 1);
    assert_eq!(fake.execs(Kind::Turn).len(), 1);
}

// What a replaced controller left, for a replacement that never came (the block was deleted, or became a
// controller of another type), does not stay in memory for the life of srv.
#[tokio::test]
async fn what_a_replaced_controller_left_is_dropped_when_its_block_is_deleted_or_after_a_while() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { hold_open: true, ..Turn::says(&[INIT], 0) }, Turn { hold_open: true, ..Turn::says(&[INIT], 0) }]);
    for aged in [false, true] {
        let (block, name) = (unique("blk"), unique("c"));
        let adapter = adapter_for(&fake, &name);
        let old = running_with_one_queued(&fake, &block, &adapter).await;
        Controller::stop_for_replace(old.as_ref(), STATUS_DONE).unwrap();
        old.hand_over_held_to_replacement();
        assert_eq!(crate::backend::blockcontroller::subprocess::replace::left_for_replacement_count(&block), 1);
        if aged {
            crate::backend::blockcontroller::subprocess::replace::age_left_for_replacement(&block, Duration::from_secs(301));
            let fresh = controller(&block, None);
            assert!(fresh.inner.lock().unwrap().pending_messages.is_empty(), "an entry that old is not handed to anyone");
        } else {
            crate::backend::blockcontroller::delete_controller(&block);
        }
        assert_eq!(crate::backend::blockcontroller::subprocess::replace::left_for_replacement_count(&block), 0, "aged: {aged}");
    }
}

// While the replacement waits for the old turn to be gone, a message that arrives is queued behind the handed-over
// ones: it does not take the free run lock and run ahead of them.
#[tokio::test]
async fn a_message_that_arrives_while_the_replacement_waits_runs_after_the_handed_over_queue() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { hold_open: true, ..Turn::says(&[INIT], 0) }, Turn::says(&[RESULT_OK], 0), Turn::says(&[RESULT_OK], 0)]);
    let (block, name) = (unique("blk"), unique("c"));
    let adapter = adapter_for(&fake, &name);
    let old = running_with_one_queued(&fake, &block, &adapter).await;
    Controller::stop_for_replace(old.as_ref(), STATUS_DONE).unwrap();
    wait_done(&old).await;
    old.hand_over_held_to_replacement();
    // The killed turn is still winding down, as far as the replacement can tell.
    old.run_lock.store(true, Ordering::SeqCst);

    let fresh = controller(&block, None);
    fresh.run_queue_left_by_replaced();
    assert!(fresh.turn_in_flight(), "the lock is held while it waits");
    fresh.spawn_container_turn(fake.manager(), name, cli(), config("late")).unwrap();
    assert_eq!(fresh.inner.lock().unwrap().pending_messages.len(), 2, "the late message is queued behind the older one");
    assert_eq!(fake.execs(Kind::Turn).len(), 1, "nothing has run ahead of the queue");

    old.run_lock.store(false, Ordering::SeqCst);
    wait_for("all three turns", || fake.execs(Kind::Turn).len() == 3 && !fresh.run_lock.load(Ordering::SeqCst)).await;
    let texts: Vec<String> = fake.uploads().into_iter().map(|u| u.3).collect();
    assert_eq!(texts, ["running", "queued behind", "late"]);
}

/// A container turn on an API-key account (`container::key_route`): the exec is given the gateway's address and the agent's token
/// for it, never the key; where the gateway can't be reached from the container, the turn is refused
/// before any exec and its token is not handed out.
#[tokio::test]
async fn a_turn_on_an_api_key_runs_on_a_token_of_its_own_or_is_refused_with_the_way_out() {
    use crate::backend::model_gateway::{catalog::KEY_ROUTE_ID, token};
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn::says(&[INIT, RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    let gate_token = token::renew_for_account("kt-slug", "kt-def", KEY_ROUTE_ID, "kt-acct", None);
    let mut cfg = config("hello");
    cfg.env_vars.extend([
        ("AGENTMUX_LOCAL_URL".to_string(), "http://host.docker.internal:1".to_string()),
        ("ANTHROPIC_BASE_URL".to_string(), format!("http://127.0.0.1:1{}{KEY_ROUTE_ID}", crate::backend::model_gateway::PATH_PREFIX)),
        ("ANTHROPIC_AUTH_TOKEN".to_string(), gate_token.clone()),
        ("ANTHROPIC_API_KEY".to_string(), String::new()),
    ]);
    ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), cfg).unwrap();
    let ended = wait_done(&ctrl).await;

    // In a test there is no listener on the agents network and no forwarder container: no way for the container to reach the
    // gateway, on any platform.
    assert_eq!(ended, (STATUS_DONE.to_string(), 1));
    assert!(fake.execs(Kind::Turn).is_empty(), "nothing ran in the container");
    assert_eq!(token::grant_for(&gate_token), None, "and the token the spawn made for it ends: nothing holds it");
    token::revoke("kt-def", KEY_ROUTE_ID);
}

// ---- The turn-end context hint (SPEC_AGENT_SELF_COMPACTION §3.5): a container agent gets what a host agent gets,
// ---- in the one wording that works where it runs.

/// An assistant frame reporting a main-agent call that left `tokens` in context.
fn call_of(id: &str, tokens: u64) -> String {
    format!(
        r#"{{"type":"assistant","message":{{"id":"{id}","model":"claude-opus-5-5","usage":{{"input_tokens":2,"cache_creation_input_tokens":1000,"cache_read_input_tokens":{}}},"content":[{{"type":"text","text":"pong"}}]}}}}"#,
        tokens - 1002
    )
}

/// What the agent's next message carries from srv's held notes.
fn next_message(block: &str) -> String {
    let (message, held) = crate::backend::reactive::held_notes::attach(block, "next");
    held.delivered();
    message.to_string()
}

/// One more turn of `cli` on `ctrl`, scripted as `frames`, run to its end.
async fn another_turn(fake: &FakeDocker, ctrl: &Arc<SubprocessController>, cli: Vec<String>, frames: &[&str], code: i64) {
    fake.script(vec![Turn::says(frames, code)]);
    ctrl.spawn_container_turn(fake.manager(), unique("c"), cli, config("go")).expect("the turn is accepted");
    wait_done(ctrl).await;
}

#[tokio::test]
async fn a_container_claude_turn_that_ends_large_holds_the_compact_hint_once() {
    let fake = FakeDocker::start().await;
    let block = unique("blk");
    let ctrl = controller(&block, None);
    let big = call_of("m1", 500_000);
    another_turn(&fake, &ctrl, cli(), &[INIT, &big, RESULT_OK], 0).await;
    let message = next_message(&block);
    assert!(message.contains("[AgentMux] Your context is 500K") && message.contains("compact now"), "{message}");
    assert!(!message.contains("Agents fresh"), "a container can't start fresh: {message}");

    let again = call_of("m2", 510_000);
    another_turn(&fake, &ctrl, cli(), &[INIT, &again, RESULT_OK], 0).await;
    assert_eq!(next_message(&block), "next", "not again while the context stays high");

    let small = call_of("m3", 60_000);
    another_turn(&fake, &ctrl, cli(), &[INIT, &small, RESULT_OK], 0).await;
    let crossed = call_of("m4", 450_000);
    another_turn(&fake, &ctrl, cli(), &[INIT, &crossed, RESULT_OK], 0).await;
    assert!(next_message(&block).contains("compact now"), "again after it dropped and crossed");
    crate::backend::context_reading::forget(&block);
}

#[tokio::test]
async fn a_container_turn_that_finished_a_task_is_never_told_to_start_fresh() {
    let fake = FakeDocker::start().await;
    let block = unique("blk");
    let ctrl = controller(&block, None);
    let mid = call_of("m1", 200_000);
    crate::backend::context_reading::note_task_boundary(&block);
    another_turn(&fake, &ctrl, cli(), &[INIT, &mid, RESULT_OK], 0).await;
    assert_eq!(next_message(&block), "next", "200K and a finished task: the host's fresh note would be refused here");
    assert!(!crate::backend::context_reading::get(&block).unwrap().task_boundary, "the boundary ends with the turn");
    crate::backend::context_reading::forget(&block);
}

#[tokio::test]
async fn a_failed_container_turn_gives_no_hint_and_clears_the_task_boundary() {
    let fake = FakeDocker::start().await;
    let block = unique("blk");
    let ctrl = controller(&block, None);
    let big = call_of("m1", 500_000);
    crate::backend::context_reading::note_task_boundary(&block);
    another_turn(&fake, &ctrl, cli(), &[INIT, &big], 1).await;
    assert_eq!(next_message(&block), "next");
    assert!(!crate::backend::context_reading::get(&block).unwrap().task_boundary);
    crate::backend::context_reading::forget(&block);
}

#[tokio::test]
async fn a_container_codex_turn_gets_no_hint_since_it_cannot_compact_there() {
    let fake = FakeDocker::start().await;
    let block = unique("blk");
    let ctrl = controller(&block, None);
    let big = call_of("m1", 500_000);
    let codex = vec!["codex".to_string(), "exec".to_string()];
    another_turn(&fake, &ctrl, codex, &[INIT, &big, RESULT_OK], 0).await;
    assert_eq!(next_message(&block), "next");
    crate::backend::context_reading::forget(&block);
}

/// A `/compact` that AgentMux sends (the agent's own `Agents compact`, or srv's backstop) is a system turn.
fn compaction(text: &str) -> SubprocessSpawnConfig {
    let origin = crate::backend::message_origin::MessageOrigin::system();
    SubprocessSpawnConfig { record: Some(crate::backend::message_origin::RecordOrigin::new(origin)), ..config(text) }
}

fn queued_messages(ctrl: &SubprocessController) -> Vec<String> {
    ctrl.inner.lock().unwrap().pending_messages.iter().map(|c| c.message.clone()).collect()
}

/// A busy agent's queue is never empty, so a compaction put at the back waits for every message ahead of it, and the
/// context it is meant to shrink grows meanwhile. It runs next instead; nothing is dropped and the others keep the
/// order they were sent in.
#[tokio::test]
async fn a_compaction_runs_next_ahead_of_the_queue_and_the_rest_keep_their_order() {
    let fake = FakeDocker::start().await;
    fake.script(vec![
        Turn::says(&[INIT, RESULT_OK], 0),
        Turn::says(&[RESULT_OK], 0),
        Turn::says(&[RESULT_OK], 0),
        Turn::says(&[RESULT_OK], 0),
    ]);
    let ctrl = controller(&unique("blk"), None);
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("running")).unwrap();
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("first behind")).unwrap();
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("second behind")).unwrap();
    ctrl.spawn_container_turn(cm, name, cli(), compaction("/compact keep: the PR")).expect("a compaction is queued like any message");

    assert_eq!(queued_messages(&ctrl), ["/compact keep: the PR", "first behind", "second behind"], "ahead of the waiting messages");

    wait_for("all four turns", || fake.execs(Kind::Turn).len() == 4 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    wait_done(&ctrl).await;
    let texts: Vec<String> = fake.uploads().into_iter().map(|u| u.3).collect();
    assert_eq!(texts, ["running", "/compact keep: the PR", "first behind", "second behind"], "the compaction is the turn after the running one; none is lost");
}

#[tokio::test]
async fn compactions_keep_their_order_among_themselves_and_a_persons_compact_is_an_ordinary_message() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { hold_open: true, ..Turn::says(&[INIT, RESULT_OK], 0) }]);
    let ctrl = controller(&unique("blk"), None);
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("running")).unwrap();
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("a")).unwrap();
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("/compact")).unwrap();
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), compaction("/compact one")).unwrap();
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), compaction("/compact")).unwrap();
    ctrl.spawn_container_turn(cm, name, cli(), config("b")).unwrap();
    assert_eq!(queued_messages(&ctrl), ["/compact one", "/compact", "a", "/compact", "b"], "AgentMux's compactions first, in order; a person's /compact stays where it was sent");

    wait_for("the CLI to be started", || ctrl.session_id().as_deref() == Some("sid-one")).await;
    assert_eq!(fake.execs(Kind::Turn).len(), 1, "a compaction never interrupts the turn in flight: it waits with the rest");

    Controller::stop(ctrl.as_ref(), true, STATUS_DONE).expect("the stop is accepted");
    wait_done(&ctrl).await;
}

#[test]
fn only_a_claude_compaction_from_agentmux_goes_ahead() {
    let queue = std::collections::VecDeque::from([config("a")]);
    let ahead = |c: &SubprocessSpawnConfig| super::super::queue_position(&queue, c);
    assert_eq!(ahead(&compaction("/compact")), (0, true));
    assert_eq!(ahead(&compaction("/compact keep: x")), (0, true));
    assert_eq!(ahead(&compaction("/compaction notes")), (1, false), "only the /compact command");
    assert_eq!(ahead(&compaction("please /compact")), (1, false));
    assert_eq!(ahead(&config("/compact")), (1, false), "not from AgentMux");
    let codex = SubprocessSpawnConfig { resume_strategy: "codex-exec".into(), ..compaction("/compact") };
    assert_eq!(ahead(&codex), (1, false), "a Codex compaction has its own path");
}

const TASK_DONE: &str = r#"{"type":"system","subtype":"task_notification","summary":"the watch finished"}"#;

/// The CLI's `result` ends the pass, and the turn is idle from then on even while the exec lives on for a command the
/// model sent to the background: an upgrade must not wait for it, and the pane must not read it as working.
#[tokio::test]
async fn a_turn_whose_cli_has_answered_is_idle_while_a_background_command_keeps_the_exec_alive() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { hold_open: true, ..Turn::says(&[INIT, ANSWER, RESULT_OK], 0) }]);
    let ctrl = controller(&unique("blk"), None);
    ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), config("watch the PR in the background")).unwrap();
    wait_for("the turn to read idle", || ctrl.session_id().as_deref() == Some("sid-one") && !ctrl.get_status_snapshot().turn_active).await;
    let status = ctrl.get_status_snapshot();
    assert_eq!(status.shellprocstatus, STATUS_RUNNING, "the process is still there");
    assert!(!status.turn_active, "the turn is over, so a restart for an upgrade has nothing to wait for");
    assert!(ctrl.turn_in_flight(), "the container is still held: a second exec on the session would fork its history");

    Controller::stop(ctrl.as_ref(), true, STATUS_DONE).expect("the stop is accepted");
    wait_done(&ctrl).await;
    assert!(!ctrl.get_status_snapshot().turn_active);
}

/// The model a reply came from reaches the pane's chip when the reply arrives, not when the exec exits: a CLI that has
/// answered but keeps its exec for a background command would otherwise show no mismatch for as long as it runs.
#[tokio::test]
async fn the_model_of_a_reply_reaches_the_chip_while_a_background_command_keeps_the_exec_alive() {
    const REPLY: &str = r#"{"type":"assistant","message":{"id":"m1","model":"claude-fable-5-2","role":"assistant","content":[{"type":"text","text":"pong"}],"usage":{"input_tokens":2,"cache_creation_input_tokens":1000,"cache_read_input_tokens":99000}}}"#;
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { hold_open: true, ..Turn::says(&[INIT, REPLY, RESULT_OK], 0) }]);
    let block = unique("blk");
    let ctrl = controller(&block, Some(Arc::new(Broker::new())));
    ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), config("watch the PR in the background")).unwrap();
    wait_for("the reply's model to be told", || {
        crate::backend::agent_runtime_latest::get(&block).and_then(|e| e.observed_model).as_deref() == Some("claude-fable-5-2")
    })
    .await;
    assert!(ctrl.turn_in_flight(), "and the exec is still alive: this is before the turn ends");

    Controller::stop(ctrl.as_ref(), true, STATUS_DONE).expect("the stop is accepted");
    wait_done(&ctrl).await;
    crate::backend::context_reading::forget(&block);
    crate::backend::agent_runtime_latest::forget(&block);
}

/// While the CLI is answering, the turn is active; the `result` is what ends it.
#[tokio::test]
async fn a_turn_is_active_until_the_cli_answers() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { hold_open: true, ..Turn::says(&[INIT, ANSWER], 0) }]);
    let ctrl = controller(&unique("blk"), None);
    ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), config("think")).unwrap();
    wait_for("the CLI to be started", || ctrl.session_id().as_deref() == Some("sid-one")).await;
    assert!(ctrl.get_status_snapshot().turn_active, "no result yet: the CLI is mid-pass");

    Controller::stop(ctrl.as_ref(), true, STATUS_DONE).expect("the stop is accepted");
    wait_done(&ctrl).await;
}

/// A finished background command wakes the CLI for a pass of its own: the agent reads busy for it again, and idle
/// again at its `result`.
#[tokio::test]
async fn a_pass_the_cli_starts_for_a_finished_background_command_is_a_turn_again() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { hold_open: true, ..Turn::says(&[INIT, RESULT_OK, TASK_DONE, INIT, ANSWER], 0) }]);
    let ctrl = controller(&unique("blk"), None);
    ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), config("start the build")).unwrap();
    wait_for("the woken pass to read active", || ctrl.get_status_snapshot().turn_active).await;

    Controller::stop(ctrl.as_ref(), true, STATUS_DONE).expect("the stop is accepted");
    wait_done(&ctrl).await;
    assert!(!ctrl.get_status_snapshot().turn_active, "a stopped turn is not active");
}

/// An `init` that nothing explains (no background task finished) never leaves the agent reported busy.
#[tokio::test]
async fn an_init_after_the_result_with_no_finished_task_does_not_start_a_pass() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn { hold_open: true, ..Turn::says(&[INIT, RESULT_OK, INIT], 0) }]);
    let ctrl = controller(&unique("blk"), None);
    ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), config("go")).unwrap();
    wait_for("the CLI to be started", || ctrl.session_id().as_deref() == Some("sid-one")).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!ctrl.get_status_snapshot().turn_active);

    Controller::stop(ctrl.as_ref(), true, STATUS_DONE).expect("the stop is accepted");
    wait_done(&ctrl).await;
}

const RESULT_ERROR: &str = r#"{"type":"result","subtype":"success","is_error":true,"result":"Invalid API key"}"#;
const AUTH_ERROR: &str = r#"{"type":"assistant","isApiErrorMessage":true,"message":{"role":"assistant","content":[{"type":"text","text":"Invalid API key"}]}}"#;

/// A result that carries a failure does not end the pass on its own: the exit classifies it, so the turn's ledger
/// records the failure, not a completed turn.
#[tokio::test]
async fn a_result_that_carries_a_failure_is_left_to_the_exit_to_classify() {
    for lines in [&[INIT, RESULT_ERROR][..], &[INIT, AUTH_ERROR, RESULT_OK][..]] {
        let fake = FakeDocker::start().await;
        fake.script(vec![Turn { hold_open: true, ..Turn::says(lines, 1) }]);
        let ctrl = controller(&unique("blk"), None);
        ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), config("go")).unwrap();
        wait_for("the CLI to be started", || ctrl.session_id().as_deref() == Some("sid-one")).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(ctrl.get_status_snapshot().turn_active, "the failure is not yet classified, so the turn is not ended as completed");

        Controller::stop(ctrl.as_ref(), true, STATUS_DONE).expect("the stop is accepted");
        wait_done(&ctrl).await;
    }
}

const SESSION_CONTEXT: &str = "# Session Context
## Identity
- **Name:** Mirin";

fn from_the_pane(message: &str) -> SubprocessSpawnConfig {
    SubprocessSpawnConfig { message_id: Some("m-1".into()), ..config(message) }
}

#[tokio::test]
async fn a_brief_that_comes_before_the_session_context_block_runs_after_it() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn::says(&[INIT, RESULT_OK], 0), Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    ctrl.expect_session_context();
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("the brief")).unwrap();
    assert!(!ctrl.run_lock.load(Ordering::SeqCst), "the brief waits: no turn has started");
    assert_eq!(ctrl.inner.lock().unwrap().pending_messages.len(), 1);
    // The pane's startup sequence arrives, typed through the pane's send (it carries a message id).
    ctrl.spawn_container_turn(cm, name, cli(), from_the_pane(SESSION_CONTEXT)).unwrap();

    wait_for("both turns", || fake.execs(Kind::Turn).len() == 2 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    let texts: Vec<String> = fake.uploads().into_iter().map(|u| u.3).collect();
    assert_eq!(texts, [SESSION_CONTEXT, "the brief"], "the agent's first turn is its session context");
    assert_eq!(&fake.execs(Kind::Turn)[1].0[5..], ["claude", "-p", "--resume", "sid-one"], "the brief follows in the same session");
}

#[tokio::test]
async fn a_brief_whose_session_context_block_never_comes_runs_after_the_wait() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn::says(&[INIT, RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    ctrl.expect_session_context();
    ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), config("the brief")).unwrap();
    assert!(!ctrl.run_lock.load(Ordering::SeqCst) && fake.uploads().is_empty(), "it waits first");

    wait_for("the brief to run", || fake.execs(Kind::Turn).len() == 1 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    let texts: Vec<String> = fake.uploads().into_iter().map(|u| u.3).collect();
    assert_eq!(texts, ["the brief"]);
    assert!(ctrl.inner.lock().unwrap().pending_messages.is_empty());
}

/// An interrupt while the brief waits for the block is not undone by the timer: the brief is held, and runs behind the next
/// turn that is accepted.
#[tokio::test]
async fn an_interrupt_while_a_brief_waits_for_the_session_context_block_holds_it() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn::says(&[INIT, RESULT_OK], 0), Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    ctrl.expect_session_context();
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("the brief")).unwrap();
    assert_eq!(ctrl.inner.lock().unwrap().pending_messages.len(), 1, "it waits");

    ctrl.stop_subprocess(true).expect("the interrupt is accepted");
    {
        let inner = ctrl.inner.lock().unwrap();
        assert!(inner.pending_messages.is_empty() && inner.held_after_stop.len() == 1, "it is held, not queued");
    }
    tokio::time::sleep(first_turn_hold::WAIT + Duration::from_millis(400)).await;
    assert!(fake.uploads().is_empty() && !ctrl.run_lock.load(Ordering::SeqCst), "the timer starts nothing after an interrupt");

    // The next turn that is accepted is followed by the held brief.
    ctrl.spawn_container_turn(cm, name, cli(), from_the_pane("hello")).unwrap();
    wait_for("both turns", || fake.execs(Kind::Turn).len() == 2 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    let texts: Vec<String> = fake.uploads().into_iter().map(|u| u.3).collect();
    assert_eq!(texts, ["hello", "the brief"]);
}

/// A message that waits is in the queue in the same moment the gate says so: the block's turn, which can start and end
/// at any point, never finds the gate open to a wait and the queue empty.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_waiting_brief_is_queued_as_the_gate_says_it_waits() {
    for _ in 0..200 {
        let ctrl = controller(&unique("blk"), None);
        ctrl.expect_session_context();
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let watcher = {
            let (ctrl, done) = (ctrl.clone(), done.clone());
            std::thread::spawn(move || {
                let mut seen = 0;
                while !done.load(Ordering::SeqCst) {
                    let inner = ctrl.inner.lock().unwrap();
                    if inner.session_context_gate == first_turn_hold::SessionContextGate::Waiting && inner.pending_messages.is_empty() {
                        seen += 1;
                    }
                    drop(inner);
                    std::thread::yield_now();
                }
                seen
            })
        };
        assert!(ctrl.hold_for_session_context(config("the brief")).is_none(), "the brief is taken to wait");
        done.store(true, Ordering::SeqCst);
        assert_eq!(watcher.join().unwrap(), 0, "the gate said waiting while nothing was queued");
    }
}

#[tokio::test]
async fn a_message_typed_in_the_pane_never_waits_for_the_session_context_block() {
    let fake = FakeDocker::start().await;
    let (ctrl, ended) = {
        fake.script(vec![Turn::says(&[INIT, RESULT_OK], 0)]);
        let ctrl = controller(&unique("blk"), None);
        ctrl.expect_session_context();
        ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), from_the_pane("hello")).unwrap();
        assert!(ctrl.run_lock.load(Ordering::SeqCst), "it runs at once");
        let ended = wait_done(&ctrl).await;
        (ctrl, ended)
    };
    assert_eq!(ended, (STATUS_DONE.to_string(), 0));
    // The wait is over for good: a later message from elsewhere runs at once.
    fake.script(vec![Turn::says(&[RESULT_OK], 0)]);
    ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), config("later")).unwrap();
    assert!(ctrl.run_lock.load(Ordering::SeqCst));
    wait_done(&ctrl).await;
}

#[tokio::test]
async fn a_controller_nobody_asked_to_wait_runs_the_first_message_at_once() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn::says(&[INIT, RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), config("the brief")).unwrap();
    assert!(ctrl.run_lock.load(Ordering::SeqCst));
    wait_done(&ctrl).await;
}

#[tokio::test]
async fn a_message_for_a_session_that_already_exists_does_not_wait() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    ctrl.expect_session_context();
    let resumed = SubprocessSpawnConfig { session_id: Some("sid-old".into()), ..config("the brief") };
    ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), resumed).unwrap();
    assert!(ctrl.run_lock.load(Ordering::SeqCst));
    wait_done(&ctrl).await;
}

/// An update of the container asked for while a turn runs (`Agents update_container`): it runs at the turn's end, once, BEFORE
/// the message queued behind that turn starts (which would otherwise start the moment the turn ends, so the update's gate would
/// never be free), and a message sent while it runs queues behind it.
#[tokio::test]
async fn an_update_asked_for_during_a_turn_runs_at_its_end_before_the_message_queued_behind_it() {
    let fake = Arc::new(FakeDocker::start().await);
    fake.script(vec![Turn::says(&[INIT, RESULT_OK], 0), Turn::says(&[RESULT_OK], 0), Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    let ran = Arc::new(AtomicUsize::new(0));
    startup_counting(&ctrl, &ran, 200);
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("first")).unwrap();
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("second")).unwrap();
    assert_eq!(ctrl.inner.lock().unwrap().pending_messages.len(), 1);

    // Asked for while the first turn runs.
    let log: Arc<Mutex<Vec<String>>> = Arc::default();
    let (seen, turns_then) = (log.clone(), Arc::new(AtomicUsize::new(99)));
    let (in_action, started_turns) = (turns_then.clone(), fake.clone());
    crate::backend::container::drift::defer_update_to_turn_end(
        &name,
        Box::new(move || {
            Box::pin(async move {
                in_action.store(started_turns.execs(Kind::Turn).len(), Ordering::SeqCst);
                seen.lock().unwrap().push("update begins".into());
                tokio::time::sleep(Duration::from_millis(300)).await;
                seen.lock().unwrap().push("update ends".into());
            })
        }),
    );

    // A message sent while the update runs finds the run lock held and queues behind it.
    wait_for("the update to begin", || log.lock().unwrap().iter().any(|l| l == "update begins")).await;
    ctrl.spawn_container_turn(cm, name.clone(), cli(), config("third")).expect("a message sent during the update queues");
    wait_for("all three turns", || fake.execs(Kind::Turn).len() == 3 && !ctrl.run_lock.load(Ordering::SeqCst)).await;

    assert_eq!(turns_then.load(Ordering::SeqCst), 1, "only the first turn had started when the update began: the queued message waited for it");
    assert_eq!(*log.lock().unwrap(), ["update begins", "update ends"], "once");
    let texts: Vec<String> = fake.uploads().into_iter().map(|u| u.3).collect();
    assert_eq!(texts, ["first", "second", "third"], "the message queued behind the turn still runs, after the update, and so does the later one");
    assert!(crate::backend::container::drift::take_deferred_update(&name).is_none(), "nothing is left asked for");
    assert!(crate::backend::container::drift::update_gate(&name).try_write_owned().is_ok(), "the gate is free again");
}

/// With nothing queued, the update still runs when the turn ends, and the agent is free for its next message after it.
#[tokio::test]
async fn an_update_asked_for_during_a_turn_runs_when_it_ends_even_with_nothing_queued() {
    let fake = Arc::new(FakeDocker::start().await);
    fake.script(vec![Turn::says(&[INIT, RESULT_OK], 0), Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    let ran = Arc::new(AtomicUsize::new(0));
    startup_counting(&ctrl, &ran, 200);
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("only")).unwrap();
    let updated = Arc::new(AtomicUsize::new(0));
    let count = updated.clone();
    crate::backend::container::drift::defer_update_to_turn_end(
        &name,
        Box::new(move || {
            Box::pin(async move {
                count.fetch_add(1, Ordering::SeqCst);
            })
        }),
    );
    wait_for("the update", || updated.load(Ordering::SeqCst) == 1 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    assert_eq!(wait_done(&ctrl).await, (STATUS_DONE.to_string(), 0));
    ctrl.spawn_container_turn(cm, name, cli(), config("next")).expect("the agent takes its next message");
    wait_for("the next turn", || fake.execs(Kind::Turn).len() == 2 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    assert_eq!(updated.load(Ordering::SeqCst), 1, "the update ran once, not again at the next turn's end");
}

/// A turn whose exec failed ends at the same boundary: the update asked for runs, then the queued message.
#[tokio::test]
async fn an_update_asked_for_during_a_turn_that_fails_still_runs_before_the_queued_message() {
    let fake = Arc::new(FakeDocker::start().await);
    fake.script(vec![Turn { refuse: true, ..Default::default() }, Turn::says(&[INIT, RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    let ran = Arc::new(AtomicUsize::new(0));
    startup_counting(&ctrl, &ran, 200);
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("first")).unwrap();
    ctrl.spawn_container_turn(cm, name.clone(), cli(), config("second")).unwrap();
    let turns_then = Arc::new(AtomicUsize::new(99));
    let (in_action, started_turns) = (turns_then.clone(), fake.clone());
    crate::backend::container::drift::defer_update_to_turn_end(
        &name,
        Box::new(move || {
            Box::pin(async move {
                in_action.store(started_turns.execs(Kind::Turn).len(), Ordering::SeqCst);
            })
        }),
    );
    wait_for("the queued turn to run", || fake.execs(Kind::Turn).len() == 2 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    assert!(turns_then.load(Ordering::SeqCst) <= 1, "the update ran before the queued message's exec");
    let texts: Vec<String> = fake.uploads().into_iter().map(|u| u.3).collect();
    assert_eq!(texts, ["first", "second"]);
}

// ---- taking a waiting message back (`agentwithdraw`) ------------------------------------------------------------

fn typed(text: &str, id: &str) -> SubprocessSpawnConfig {
    use crate::backend::message_origin::{MessageOrigin, RecordOrigin};
    SubprocessSpawnConfig { message_id: Some(id.to_string()), record: Some(RecordOrigin::new(MessageOrigin::user())), ..config(text) }
}

fn sent_by(sender: &str, text: &str, id: &str) -> SubprocessSpawnConfig {
    use crate::backend::message_origin::{MessageOrigin, RecordOrigin};
    SubprocessSpawnConfig { message_id: Some(id.to_string()), record: Some(RecordOrigin::new(MessageOrigin::from_sender(sender))), ..config(text) }
}

/// The turn is held open by a background command, so every message sent now waits behind it: the case a person sees as
/// "Waiting ... Stop it and send now".
async fn running_with_a_held_exec(fake: &FakeDocker, block: &str) -> (Arc<SubprocessController>, crate::backend::container::ContainerManager, String) {
    fake.script(vec![Turn { hold_open: true, ..Turn::says(&[INIT, RESULT_OK], 0) }, Turn::says(&[RESULT_OK], 0), Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(block, None);
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), typed("start the build", "m-0")).unwrap();
    wait_for("the CLI to be started", || ctrl.session_id().as_deref() == Some("sid-one")).await;
    (ctrl, cm, name)
}

#[tokio::test]
async fn a_message_the_person_typed_can_be_taken_back_while_it_waits_and_never_reaches_the_agent() {
    let fake = FakeDocker::start().await;
    let (ctrl, cm, name) = running_with_a_held_exec(&fake, &unique("blk")).await;
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), typed("take me back", "m-1")).unwrap();
    ctrl.spawn_container_turn(cm, name, cli(), typed("stay", "m-2")).unwrap();

    assert_eq!((ctrl.ahead_of("m-0"), ctrl.ahead_of("m-1"), ctrl.ahead_of("m-2")), (None, Some(0), Some(1)));
    assert!(ctrl.withdraw_queued("m-1"), "it was still waiting");
    assert!(!ctrl.withdraw_queued("m-1"), "a second take-back finds nothing");
    assert_eq!(ctrl.inner.lock().unwrap().pending_messages.len(), 1, "only the other message is left");

    ctrl.stop_subprocess(true).unwrap();
    wait_for("the message that stayed to run", || fake.execs(Kind::Turn).len() == 2 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    let texts: Vec<String> = fake.uploads().into_iter().map(|u| u.3).collect();
    assert_eq!(texts, ["start the build", "stay"], "the message taken back was never delivered");
}

#[tokio::test]
async fn a_message_that_has_started_is_too_late_to_take_back() {
    let fake = FakeDocker::start().await;
    let (ctrl, cm, name) = running_with_a_held_exec(&fake, &unique("blk")).await;
    ctrl.spawn_container_turn(cm, name, cli(), typed("already going", "m-1")).unwrap();
    ctrl.stop_subprocess(true).unwrap();
    wait_for("the waiting message to run", || fake.execs(Kind::Turn).len() == 2).await;
    assert!(!ctrl.withdraw_queued("m-1"), "its delivery has started: nothing to take back, and it stays delivered");
    assert!(!ctrl.withdraw_queued("m-0"), "the message that began the turn is not a waiting one either");
    wait_for("the turn to end", || !ctrl.run_lock.load(Ordering::SeqCst)).await;
    let texts: Vec<String> = fake.uploads().into_iter().map(|u| u.3).collect();
    assert_eq!(texts, ["start the build", "already going"]);
}

#[tokio::test]
async fn only_what_the_person_typed_can_be_taken_back_not_a_jekt_or_anything_that_carries_its_id() {
    let fake = FakeDocker::start().await;
    let (ctrl, cm, name) = running_with_a_held_exec(&fake, &unique("blk")).await;
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), sent_by("some-agent", "a jekt", "j-1")).unwrap();
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), SubprocessSpawnConfig { record: None, ..typed("no origin", "n-1") }).unwrap();
    ctrl.spawn_container_turn(cm, name, cli(), typed("mine", "m-1")).unwrap();

    assert!(!ctrl.withdraw_queued("j-1"), "a jekt is not the person's, whatever id it carries");
    assert!(!ctrl.withdraw_queued("n-1"), "a message with no recorded origin is never taken as the person's");
    assert!(!ctrl.withdraw_queued("nobody"), "an unknown id changes nothing");
    assert_eq!(ctrl.inner.lock().unwrap().pending_messages.len(), 3, "nothing was removed");
    assert!(ctrl.withdraw_queued("m-1"));

    ctrl.stop_subprocess(true).unwrap();
    wait_for("both others to run", || fake.execs(Kind::Turn).len() == 3 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    let texts: Vec<String> = fake.uploads().into_iter().map(|u| u.3).collect();
    assert_eq!(texts, ["start the build", "a jekt", "no origin"]);
}

#[tokio::test]
async fn a_message_a_stop_held_can_still_be_taken_back() {
    let fake = FakeDocker::start().await;
    let (ctrl, cm, name) = running_with_a_held_exec(&fake, &unique("blk")).await;
    ctrl.spawn_container_turn(cm, name, cli(), typed("held by the stop", "m-1")).unwrap();
    Controller::stop(ctrl.as_ref(), true, STATUS_DONE).expect("the stop is accepted");
    wait_done(&ctrl).await;
    assert_eq!(ctrl.inner.lock().unwrap().held_after_stop.len(), 1, "the stop held it");
    assert!(ctrl.withdraw_queued("m-1"));
    assert!(ctrl.inner.lock().unwrap().held_after_stop.is_empty());
}

#[tokio::test]
async fn the_block_level_call_reaches_the_registered_controller_and_answers_false_for_an_unknown_block() {
    let fake = FakeDocker::start().await;
    let block = unique("blk");
    let (ctrl, cm, name) = running_with_a_held_exec(&fake, &block).await;
    crate::backend::blockcontroller::register_controller(&block, ctrl.clone());
    ctrl.spawn_container_turn(cm, name, cli(), typed("through the registry", "m-1")).unwrap();

    assert!(!crate::backend::blockcontroller::withdraw_queued_message("blk-that-does-not-exist", "m-1"));
    assert!(crate::backend::blockcontroller::withdraw_queued_message(&block, "m-1"));
    assert!(!crate::backend::blockcontroller::withdraw_queued_message(&block, "m-1"));

    Controller::stop(ctrl.as_ref(), true, STATUS_DONE).expect("the stop is accepted");
    wait_done(&ctrl).await;
    crate::backend::blockcontroller::delete_controller(&block);
}

#[test]
fn a_message_handed_on_to_a_replacement_can_still_be_taken_back() {
    let ctrl = controller(&unique("blk"), None);
    {
        let mut inner = ctrl.inner.lock().unwrap();
        inner.queued_for_replacement.push_back(sent_by("some-agent", "a jekt", "j-1"));
        inner.queued_for_replacement.push_back(typed("mine", "m-1"));
    }
    assert!(!ctrl.withdraw_queued("j-1"), "a jekt is not the person's");
    assert!(ctrl.withdraw_queued("m-1"));
    assert_eq!(ctrl.inner.lock().unwrap().queued_for_replacement.len(), 1, "only the jekt is left");
}

/// The held session of a turn whose ended exec will not exit, with the waits for an unanswering daemon made short: a message waits
/// behind it. Returns once the wait for the exec to be gone has begun.
async fn held_behind_an_exec_that_will_not_exit(fake: &FakeDocker, gone: Waits) -> (Arc<SubprocessController>, crate::backend::container::ContainerManager, String) {
    fake.script(vec![Turn { hold_open: true, still_running: true, ..Turn::says(&[INIT, RESULT_OK], 0) }, Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    {
        let mut inner = ctrl.inner.lock().unwrap();
        inner.pass.grace = Duration::from_millis(50);
        inner.pass.exit_waits = [Duration::from_millis(100), Duration::from_millis(100)];
        inner.pass.set_gone_waits(gone);
    }
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("start the build")).unwrap();
    wait_for("the CLI to answer", || ctrl.inner.lock().unwrap().pass.over).await;
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("waits")).unwrap();
    wait_for("the KILL", || fake.execs(Kind::Interrupt).len() == 2).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    (ctrl, cm, name)
}

/// `(first, longest, note after, give up after)`.
type Waits = (Duration, Duration, Duration, Duration);

fn quick_waits() -> Waits {
    (Duration::from_millis(5), Duration::from_millis(20), Duration::from_secs(60), Duration::from_secs(60))
}

/// A daemon that fails to say whether the ended exec is gone, again and again, says nothing about the exec: the session stays held
/// through any number of failed asks, and is let go only when the daemon says the exec has stopped.
#[tokio::test]
async fn a_daemon_that_cannot_say_does_not_free_the_session_until_it_does() {
    let fake = FakeDocker::start().await;
    let (ctrl, _cm, _name) = held_behind_an_exec_that_will_not_exit(&fake, quick_waits()).await;
    fake.state.lock().unwrap().inspect_script.extend([InspectReply::Fail(500); 12]);
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(ctrl.turn_in_flight(), "twelve failed asks later the session is still held");
    assert_eq!(fake.execs(Kind::Turn).len(), 1, "no second process on the session");
    fake.state.lock().unwrap().inspect_script.push_back(InspectReply::Stopped);
    wait_for("the queue to run once the daemon says it stopped", || fake.execs(Kind::Turn).len() == 2).await;
}

/// The daemon saying the exec does not exist is a definite answer: the session is let go at once.
#[tokio::test]
async fn an_exec_the_daemon_does_not_know_frees_the_session_at_once() {
    let fake = FakeDocker::start().await;
    let (_ctrl, _cm, _name) = held_behind_an_exec_that_will_not_exit(&fake, quick_waits()).await;
    fake.state.lock().unwrap().inspect_script.push_back(InspectReply::Fail(404));
    wait_for("the queue to run", || fake.execs(Kind::Turn).len() == 2).await;
}

/// A daemon silent for the whole limit has lost the container with the exec: the session is let go, after the pane was told.
#[tokio::test]
async fn a_daemon_silent_for_the_whole_limit_lets_the_session_go() {
    let fake = FakeDocker::start().await;
    let waits = (Duration::from_millis(5), Duration::from_millis(20), Duration::from_millis(60), Duration::from_millis(200));
    let (_ctrl, _cm, _name) = held_behind_an_exec_that_will_not_exit(&fake, waits).await;
    fake.state.lock().unwrap().inspect_script.extend([InspectReply::Fail(500); 400]);
    wait_for("the queue to run after the limit", || fake.execs(Kind::Turn).len() == 2).await;
}

#[tokio::test]
async fn a_resume_the_container_does_not_have_starts_over_and_the_message_still_arrives() {
    const GONE: &str = r#"{"type":"result","subtype":"error_during_execution","is_error":true,"errors":["No conversation found with session ID: parent-sid"]}"#;
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn::says(&[GONE], 1), Turn::says(&[INIT, ANSWER, RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    let mut fork = config("hello");
    fork.session_id = Some("parent-sid".into());
    ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), fork).unwrap();

    assert_eq!(wait_done(&ctrl).await, (STATUS_DONE.to_string(), 0));
    let turns = fake.execs(Kind::Turn);
    assert_eq!(turns.len(), 2);
    assert_eq!(&turns[0].0[5..], ["claude", "-p", "--resume", "parent-sid"]);
    assert_eq!(&turns[1].0[5..], ["claude", "-p"], "no resume the second time");
    assert_eq!(fake.uploads().last().unwrap().3, "hello");
    assert_eq!(ctrl.session_id().as_deref(), Some("sid-one"), "the new session is the one kept");
}

/// Runs one turn whose CLI answers as the session `session`, with the running total `total` when it has one; what the
/// turn ledger says the turn cost.
async fn turn_cost(ctrl: &Arc<SubprocessController>, fake: &FakeDocker, name: &str, config: SubprocessSpawnConfig, session: &str, total: Option<f64>) -> f64 {
    let init = format!(r#"{{"type":"system","subtype":"init","session_id":"{session}"}}"#);
    let total = total.map(|t| format!(r#","total_cost_usd":{t}"#)).unwrap_or_default();
    let result = format!(r#"{{"type":"result","subtype":"success","is_error":false,"result":"pong","session_id":"{session}","num_turns":1{total}}}"#);
    fake.script(vec![Turn::says(&[&init, &result], 0)]);
    ctrl.spawn_container_turn(fake.manager(), name.to_string(), cli(), config).expect("the turn is accepted");
    wait_done(ctrl).await;
    ctrl.health_monitor.ledger().expect("a turn was recorded").cost_usd
}

#[tokio::test]
async fn each_container_turn_costs_the_rise_of_its_sessions_total() {
    let fake = FakeDocker::start().await;
    let (ctrl, name) = (controller(&unique("blk"), None), unique("c"));
    let mut costs = Vec::new();
    for total in [Some(0.25), Some(0.75), None, Some(1.5), Some(2.5)] {
        costs.push(turn_cost(&ctrl, &fake, &name, config("go"), "sid-one", total).await);
    }
    assert_eq!(costs, [0.25, 0.5, 0.0, 0.75, 1.0]);
}

#[tokio::test]
async fn a_container_agents_cap_is_reached_by_a_later_turn() {
    let fake = FakeDocker::start().await;
    let (ctrl, name) = (controller(&unique("blk"), None), unique("c"));
    let first = turn_cost(&ctrl, &fake, &name, config("go"), "sid-one", Some(0.25)).await;
    assert!(!crate::backend::jobs::caps::reached(first, 1.0), "{first}");
    let second = turn_cost(&ctrl, &fake, &name, config("go"), "sid-one", Some(1.5)).await;
    assert!(crate::backend::jobs::caps::reached(second, 1.0), "{second}");
}

#[tokio::test]
async fn a_turn_is_not_measured_from_another_sessions_total_nor_from_one_before_a_restart() {
    let fake = FakeDocker::start().await;
    let (ctrl, name) = (controller(&unique("blk"), None), unique("c"));
    assert_eq!(turn_cost(&ctrl, &fake, &name, config("go"), "sid-one", Some(0.25)).await, 0.25);
    // Resuming sid-one, the CLI answers as another session.
    assert_eq!(turn_cost(&ctrl, &fake, &name, config("go"), "sid-two", Some(9.0)).await, 0.0);
    assert_eq!(turn_cost(&ctrl, &fake, &name, config("go"), "sid-two", Some(9.5)).await, 0.5);

    // A new controller, as after a restart, resumes the saved session: nothing says what the first total held.
    let ctrl = controller(&unique("blk"), None);
    let resume = || SubprocessSpawnConfig { session_id: Some("sid-two".into()), ..config("go") };
    assert_eq!(turn_cost(&ctrl, &fake, &name, resume(), "sid-two", Some(10.0)).await, 0.0);
    assert_eq!(turn_cost(&ctrl, &fake, &name, resume(), "sid-two", Some(10.25)).await, 0.25);
}

/// The CLI prices a model it does not know as one of its own, so on a model route its figure is no cost.
#[tokio::test]
async fn a_routed_models_reported_total_does_not_trip_a_cap() {
    use crate::backend::obj::{Block, MetaMapType};
    let fake = FakeDocker::start().await;
    let store = Arc::new(crate::backend::storage::store::Store::open_in_memory().unwrap());
    let oid = uuid::Uuid::new_v4().to_string();
    let mut meta = MetaMapType::new();
    let route = serde_json::json!({ "route": "openrouter", "model": "a-free-model" });
    meta.insert(crate::backend::model_gateway::launch::BLOCK_META_KEY.to_string(), route);
    let mut block = Block { oid: oid.clone(), parentoref: String::new(), version: 0, runtimeopts: None, stickers: None, meta, subblockids: None };
    store.insert(&mut block).unwrap();
    let ctrl = Arc::new(SubprocessController::new("tab-1".into(), oid, None, None, Some(store), None, None, Arc::from("test-boot")));
    ctrl.set_self_ref();
    let name = unique("c");
    for total in [5.0, 12.0] {
        let cost = turn_cost(&ctrl, &fake, &name, config("go"), "sid-one", Some(total)).await;
        assert!(!crate::backend::jobs::caps::reached(cost, 1.0), "{cost}");
    }
    assert_eq!(ctrl.health_monitor.ledger().unwrap().steps, 1, "the turn itself is still counted");
}

/// A message queued behind a turn runs with its own arguments, not with the running turn's.
#[tokio::test]
async fn a_queued_message_runs_with_the_arguments_it_was_sent_with() {
    use crate::backend::runtime_adapter::RuntimeAdapter;
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn::says(&[INIT, RESULT_OK], 0), Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    let adapter = adapter_for(&fake, &unique("c"));
    adapter.materialize(&ctrl);
    let models = ["model-one", "model-two"];
    for model in models {
        // A message id marks it as typed in the pane, so a first turn does not wait for the Session Context block.
        let mut message = with_cli_args(SubprocessSpawnConfig { message_id: Some(model.to_string()), ..config(model) });
        message.cli_args.extend(["--model".to_string(), model.to_string()]);
        adapter.launch(&ctrl, message).unwrap();
    }
    assert_eq!(ctrl.inner.lock().unwrap().pending_messages.len(), 1);
    wait_for("both turns", || fake.execs(Kind::Turn).len() == 2 && !ctrl.run_lock.load(Ordering::SeqCst)).await;

    for (turn, model) in fake.execs(Kind::Turn).iter().zip(models) {
        assert!(turn.0.windows(2).any(|w| w[0] == "--model" && w[1] == model), "{model}: {:?}", turn.0);
    }
}

/// A container whose sign-in is missing until `signed_in` says otherwise.
fn startup_needing_sign_in(ctrl: &SubprocessController, signed_in: &Arc<AtomicBool>) {
    let signed_in = signed_in.clone();
    ctrl.set_container_startup(Arc::new(move || {
        let signed_in = signed_in.clone();
        Box::pin(async move {
            if signed_in.load(Ordering::SeqCst) {
                return Ok(());
            }
            let check: super::super::SignInCheck = Arc::new(move || {
                let signed_in = signed_in.clone();
                Box::pin(async move { signed_in.load(Ordering::SeqCst) })
            });
            Err(super::super::StartupFailure { message: "not signed in".into(), signed_in: Some(check) })
        })
    }));
}

/// A controller whose pane is stored, so what it says of its last failure can be read.
fn stored_controller() -> (Arc<SubprocessController>, Arc<crate::backend::storage::store::Store>, String) {
    let store = Arc::new(crate::backend::storage::store::Store::open_in_memory().unwrap());
    let oid = uuid::Uuid::new_v4().to_string();
    let mut block = crate::backend::obj::Block { oid: oid.clone(), ..Default::default() };
    store.insert(&mut block).unwrap();
    let ctrl = Arc::new(SubprocessController::new("tab-1".into(), oid.clone(), None, None, Some(store.clone()), None, None, Arc::from("test-boot")));
    ctrl.set_self_ref();
    (ctrl, store, oid)
}

/// The class of the pane's last failure, if it has one.
fn failure_code(store: &crate::backend::storage::store::Store, oid: &str) -> Option<serde_json::Value> {
    let block = store.must_get::<crate::backend::obj::Block>(oid).unwrap();
    block.meta.get(crate::backend::blockcontroller::core::META_LAST_FAILURE).and_then(|f| f.get("code").cloned())
}

fn uploaded(fake: &FakeDocker) -> Vec<String> {
    fake.uploads().into_iter().map(|u| u.3).collect()
}

#[tokio::test]
async fn a_message_refused_for_sign_in_is_kept_marks_the_pane_and_runs_once_signed_in() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn::says(&[INIT, RESULT_OK], 0)]);
    let (ctrl, store, oid) = stored_controller();
    let signed_in = Arc::new(AtomicBool::new(false));
    startup_needing_sign_in(&ctrl, &signed_in);

    ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), config("hello")).unwrap();
    assert_eq!(wait_done(&ctrl).await, (STATUS_DONE.to_string(), 1));
    assert!(fake.uploads().is_empty(), "nothing ran");
    assert_eq!(ctrl.queued_len(), 1, "the message is kept");
    let auth = serde_json::to_value(crate::agents::failure::FailureClass::Auth).unwrap();
    assert_eq!(failure_code(&store, &oid), Some(auth), "the pane reads as signed out, so later messages are held");

    signed_in.store(true, Ordering::SeqCst);
    wait_for("the kept message", || fake.execs(Kind::Turn).len() == 1 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    assert_eq!(uploaded(&fake), ["hello"]);
    assert_eq!(ctrl.queued_len(), 0);
    assert_eq!(failure_code(&store, &oid), None, "signed in: the pane no longer says otherwise");
}

#[tokio::test]
async fn messages_queued_behind_a_refused_one_are_all_kept_and_run_in_order() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn::says(&[INIT, RESULT_OK], 0), Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    let signed_in = Arc::new(AtomicBool::new(false));
    startup_needing_sign_in(&ctrl, &signed_in);
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("one")).unwrap();
    ctrl.spawn_container_turn(cm, name, cli(), config("two")).unwrap();

    wait_done(&ctrl).await;
    assert_eq!(ctrl.queued_len(), 2, "the queue is not drained into the same refusal");

    signed_in.store(true, Ordering::SeqCst);
    wait_for("both turns", || fake.execs(Kind::Turn).len() == 2 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    assert_eq!(uploaded(&fake), ["one", "two"]);
}

#[tokio::test]
async fn a_message_whose_container_could_not_start_is_kept_and_runs_before_the_next() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn::says(&[INIT, RESULT_OK], 0), Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    let tries = Arc::new(AtomicUsize::new(0));
    let in_step = tries.clone();
    ctrl.set_container_startup(Arc::new(move || {
        let first = in_step.fetch_add(1, Ordering::SeqCst) == 0;
        Box::pin(async move { if first { Err("the image could not be downloaded".to_string().into()) } else { Ok(()) } })
    }));
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("one")).unwrap();
    wait_done(&ctrl).await;
    assert!(fake.uploads().is_empty());
    assert_eq!(ctrl.queued_len(), 1, "the message is kept");

    ctrl.spawn_container_turn(cm, name, cli(), config("two")).unwrap();
    wait_for("both turns", || fake.execs(Kind::Turn).len() == 2 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    assert_eq!(uploaded(&fake), ["one", "two"]);
}

#[tokio::test]
async fn a_stop_while_a_message_waits_for_the_sign_in_does_not_let_it_run_on_its_own() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn::says(&[INIT, RESULT_OK], 0), Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    let signed_in = Arc::new(AtomicBool::new(false));
    startup_needing_sign_in(&ctrl, &signed_in);
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("one")).unwrap();
    wait_done(&ctrl).await;

    ctrl.stop(true, STATUS_DONE).unwrap();
    signed_in.store(true, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(fake.uploads().is_empty(), "a stop stays a stop");

    ctrl.spawn_container_turn(cm, name, cli(), config("two")).unwrap();
    wait_for("both turns", || fake.execs(Kind::Turn).len() == 2 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    assert_eq!(uploaded(&fake), ["one", "two"], "what was held is not lost, and goes first");
}

#[tokio::test]
async fn a_resume_refused_by_its_reason_alone_starts_over() {
    const GONE: &str = r#"{"type":"result","subtype":"error_during_execution","is_error":true,"startup_failure_reason":"resume_target_not_found"}"#;
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn::says(&[GONE], 1), Turn::says(&[INIT, ANSWER, RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    let mut fork = config("hello");
    fork.session_id = Some("parent-sid".into());
    ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), fork).unwrap();

    assert_eq!(wait_done(&ctrl).await, (STATUS_DONE.to_string(), 0));
    let turns = fake.execs(Kind::Turn);
    assert_eq!(turns.len(), 2);
    assert_eq!(&turns[1].0[5..], ["claude", "-p"]);
}

#[tokio::test]
async fn starting_over_puts_the_record_of_the_conversation_in_front_of_the_message() {
    const GONE: &str = r#"{"type":"result","subtype":"error_during_execution","is_error":true,"errors":["No conversation found with session ID: sid-one"]}"#;
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn::says(&[INIT, ANSWER, RESULT_OK], 0), Turn::says(&[GONE], 1), Turn::says(&[RESULT_OK], 0)]);
    // A stored Claude pane: its messages are written to its transcript, which the record is built from.
    let store = Arc::new(crate::backend::storage::store::Store::open_in_memory().unwrap());
    let oid = uuid::Uuid::new_v4().to_string();
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert("agentOutputFormat".to_string(), serde_json::json!("claude-stream-json"));
    let mut block = crate::backend::obj::Block { oid: oid.clone(), meta, ..Default::default() };
    store.insert(&mut block).unwrap();
    let files = Arc::new(crate::backend::storage::filestore::FileStore::open_in_memory().unwrap());
    let ctrl = Arc::new(SubprocessController::new("tab-1".into(), oid, Some(Arc::new(Broker::new())), None, Some(store), Some(files), None, Arc::from("test-boot")));
    ctrl.set_self_ref();
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("one")).unwrap();
    wait_done(&ctrl).await;
    ctrl.spawn_container_turn(cm, name, cli(), config("two")).unwrap();
    wait_for("the retry", || fake.execs(Kind::Turn).len() == 3 && !ctrl.run_lock.load(Ordering::SeqCst)).await;

    let retried = &uploaded(&fake)[2];
    assert!(retried.contains("pong"), "the earlier answer is in the record: {retried}");
    assert!(retried.ends_with("two"), "and the message follows it: {retried}");
}

#[tokio::test]
async fn starting_over_leaves_a_command_first_and_gives_the_record_next() {
    const GONE: &str = r#"{"type":"result","subtype":"error_during_execution","is_error":true,"errors":["No conversation found with session ID: sid-one"]}"#;
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn::says(&[INIT, ANSWER, RESULT_OK], 0), Turn::says(&[GONE], 1), Turn::says(&[RESULT_OK], 0), Turn::says(&[RESULT_OK], 0)]);
    // A stored Claude pane: its messages are written to its transcript, which the record is built from.
    let store = Arc::new(crate::backend::storage::store::Store::open_in_memory().unwrap());
    let oid = uuid::Uuid::new_v4().to_string();
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert("agentOutputFormat".to_string(), serde_json::json!("claude-stream-json"));
    let mut block = crate::backend::obj::Block { oid: oid.clone(), meta, ..Default::default() };
    store.insert(&mut block).unwrap();
    let files = Arc::new(crate::backend::storage::filestore::FileStore::open_in_memory().unwrap());
    let ctrl = Arc::new(SubprocessController::new("tab-1".into(), oid, Some(Arc::new(Broker::new())), None, Some(store), Some(files), None, Arc::from("test-boot")));
    ctrl.set_self_ref();
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("one")).unwrap();
    wait_done(&ctrl).await;
    ctrl.spawn_container_turn(cm, name, cli(), config("/compact keep the plan")).unwrap();
    wait_for("the retry", || fake.execs(Kind::Turn).len() == 3 && !ctrl.run_lock.load(Ordering::SeqCst)).await;

    let retried = uploaded(&fake)[2].clone();
    assert!(retried.starts_with("/compact"), "the command is first: {retried}");
    ctrl.spawn_container_turn(fake.manager(), unique("c"), cli(), config("three")).unwrap();
    wait_for("the next turn", || fake.execs(Kind::Turn).len() == 4 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    let next = uploaded(&fake)[3].clone();
    assert!(next.ends_with("three") && next.len() > "three".len() && next.contains("one"), "the record goes with the next message: {next}");
}

/// A container whose first start fails and whose later ones work.
fn startup_failing_once(ctrl: &SubprocessController) {
    let tries = Arc::new(AtomicUsize::new(0));
    ctrl.set_container_startup(Arc::new(move || {
        let first = tries.fetch_add(1, Ordering::SeqCst) == 0;
        Box::pin(async move { if first { Err("the image could not be downloaded".to_string().into()) } else { Ok(()) } })
    }));
}

fn with_model(message: &str, model: &str) -> SubprocessSpawnConfig {
    let cli_args = ["claude", "-p", "--model", model].iter().map(|s| s.to_string()).collect();
    SubprocessSpawnConfig { cli_args, ..config(message) }
}

#[tokio::test]
async fn a_kept_message_is_not_lost_when_the_next_one_is_refused_for_an_update() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn::says(&[INIT, RESULT_OK], 0), Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    startup_failing_once(&ctrl);
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("one")).unwrap();
    wait_done(&ctrl).await;

    let mut update = None;
    wait_for("the container to be free", || {
        update = crate::backend::container::drift::update_gate(&name).try_write_owned().ok();
        update.is_some()
    })
    .await;
    let err = ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("two")).unwrap_err();
    assert!(err.contains("being updated"), "{err}");
    assert_eq!(queued_messages(&ctrl), ["one"], "the kept message stays, and the refused one is not queued");
    assert!(!ctrl.run_lock.load(Ordering::SeqCst));
    drop(update);

    ctrl.spawn_container_turn(cm, name, cli(), config("two")).unwrap();
    wait_for("both turns", || fake.execs(Kind::Turn).len() == 2 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    assert_eq!(uploaded(&fake), ["one", "two"], "each once, in order");
}

#[tokio::test]
async fn a_kept_message_is_not_lost_when_its_command_cannot_be_built() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn::says(&[INIT, RESULT_OK], 0), Turn::says(&[RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    startup_failing_once(&ctrl);
    let (cm, name) = (fake.manager(), unique("c"));
    // No resume flag: fine with no session, refused with one.
    let one = SubprocessSpawnConfig { resume_flag: String::new(), ..config("one") };
    ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), one).unwrap();
    wait_done(&ctrl).await;

    ctrl.inner.lock().unwrap().session_id = Some("sid-known".into());
    let err = ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), config("two")).unwrap_err();
    assert!(err.contains("requires a non-empty resume flag"), "{err}");
    assert_eq!(queued_messages(&ctrl), ["one"], "the kept message stays, and the refused one is not queued");
    assert!(!ctrl.run_lock.load(Ordering::SeqCst));

    ctrl.inner.lock().unwrap().session_id = None;
    ctrl.spawn_container_turn(cm, name, cli(), config("two")).unwrap();
    wait_for("both turns", || fake.execs(Kind::Turn).len() == 2 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    assert_eq!(uploaded(&fake), ["one", "two"], "each once, in order");
}

#[tokio::test]
async fn a_kept_message_runs_with_its_own_command_not_the_next_ones() {
    for own in [Some("haiku"), None] {
        let fake = FakeDocker::start().await;
        fake.script(vec![Turn::says(&[INIT, RESULT_OK], 0), Turn::says(&[RESULT_OK], 0)]);
        let ctrl = controller(&unique("blk"), None);
        startup_failing_once(&ctrl);
        let (cm, name) = (fake.manager(), unique("c"));
        let one = own.map_or_else(|| config("one"), |model| with_model("one", model));
        ctrl.spawn_container_turn(cm.clone(), name.clone(), cli(), one).unwrap();
        wait_done(&ctrl).await;

        ctrl.spawn_container_turn(cm, name, cli(), with_model("two", "opus")).unwrap();
        wait_for("both turns", || fake.execs(Kind::Turn).len() == 2 && !ctrl.run_lock.load(Ordering::SeqCst)).await;

        let turns = fake.execs(Kind::Turn);
        let model_of = |n: usize| turns[n].0.windows(2).find(|w| w[0] == "--model").map(|w| w[1].clone());
        assert_eq!(model_of(0), own.map(str::to_string), "the kept message's own, or the default");
        assert_eq!(model_of(1).as_deref(), Some("opus"));
    }
}

#[tokio::test]
async fn a_sign_in_that_arrives_during_an_update_does_not_lose_the_kept_message() {
    let fake = FakeDocker::start().await;
    fake.script(vec![Turn::says(&[INIT, RESULT_OK], 0)]);
    let ctrl = controller(&unique("blk"), None);
    let signed_in = Arc::new(AtomicBool::new(false));
    startup_needing_sign_in(&ctrl, &signed_in);
    let (cm, name) = (fake.manager(), unique("c"));
    ctrl.spawn_container_turn(cm, name.clone(), cli(), config("hello")).unwrap();
    wait_done(&ctrl).await;

    let mut update = None;
    wait_for("the container to be free", || {
        update = crate::backend::container::drift::update_gate(&name).try_write_owned().ok();
        update.is_some()
    })
    .await;
    signed_in.store(true, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(fake.uploads().is_empty(), "nothing starts during the update");
    assert_eq!(queued_messages(&ctrl), ["hello"], "and the message is still there");
    drop(update);

    wait_for("the kept message", || fake.execs(Kind::Turn).len() == 1 && !ctrl.run_lock.load(Ordering::SeqCst)).await;
    assert_eq!(uploaded(&fake), ["hello"]);
    assert_eq!(ctrl.queued_len(), 0);
}

/// On a model route the dollars are what the gateway was charged for the turn, not the CLI's own figure.
#[tokio::test]
async fn a_routed_models_turn_costs_what_the_gateway_was_charged() {
    use crate::backend::model_gateway::{catalog, spend};
    use crate::backend::obj::{Block, MetaMapType};
    let fake = FakeDocker::start().await;
    let store = Arc::new(crate::backend::storage::store::Store::open_in_memory().unwrap());
    let oid = uuid::Uuid::new_v4().to_string();
    let agent = unique("routed-agent");
    let mut meta = MetaMapType::new();
    let route = serde_json::json!({ "route": "openrouter", "model": "a-model" });
    meta.insert(crate::backend::model_gateway::launch::BLOCK_META_KEY.to_string(), route);
    meta.insert("agentId".to_string(), serde_json::json!(agent));
    let mut block = Block { oid: oid.clone(), parentoref: String::new(), version: 0, runtimeopts: None, stickers: None, meta, subblockids: None };
    store.insert(&mut block).unwrap();
    let ctrl = Arc::new(SubprocessController::new("tab-1".into(), oid, None, None, Some(store), None, None, Arc::from("test-boot")));
    ctrl.set_self_ref();
    let name = unique("c");
    let model = &catalog::ROUTES[0].models[0];
    let init = r#"{"type":"system","subtype":"init","session_id":"sid-one"}"#;
    // The CLI's running total grows with the session; the charges do not follow it.
    for (total, charge) in [(5.0, 0.006), (12.0, 0.004), (14.0, 0.009)] {
        let result = format!(r#"{{"type":"result","subtype":"success","is_error":false,"result":"pong","session_id":"sid-one","num_turns":1,"total_cost_usd":{total}}}"#);
        fake.script(vec![Turn::says(&[init, &result], 0)]);
        ctrl.spawn_container_turn(fake.manager(), name.clone(), cli(), config("go")).expect("the turn is accepted");
        // The turn's process has started; its requests reach the gateway before it says what it cost.
        let until = tokio::time::Instant::now() + Duration::from_secs(10);
        while !ctrl.health_monitor.is_active_turn() {
            assert!(tokio::time::Instant::now() < until, "the turn was never seen to run");
            tokio::task::yield_now().await;
        }
        spend::record(&agent, &agent, "openrouter", model, &Default::default(), Some(charge), agentmux_common::time::now_ms());
        wait_done(&ctrl).await;
        let cost = ctrl.health_monitor.ledger().expect("a turn was recorded").cost_usd;
        assert!((cost - charge).abs() < 1e-9, "charged {charge}, counted {cost}");
    }
}
