// Copyright 2025, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
// STATUS_DONE isn't used by mod.rs's own code after the module split (only
// by host_spawn/container_spawn, which import it separately), so it isn't
// glob-visible via `use super::*` above — import it directly here.
use crate::backend::blockcontroller::STATUS_DONE;

#[test]
fn test_subprocess_controller_new() {
    let ctrl = SubprocessController::new(
        "tab-1".to_string(),
        "block-1".to_string(),
        None,
        None,
        None,
        None,
        None,
        std::sync::Arc::from("test-boot"),
    );
    assert_eq!(ctrl.controller_type(), BLOCK_CONTROLLER_SUBPROCESS);
    assert_eq!(ctrl.block_id(), "block-1");

    let status = ctrl.get_runtime_status();
    assert_eq!(status.shellprocstatus, STATUS_INIT);
    assert_eq!(status.blockid, "block-1");
}

#[test]
fn test_subprocess_controller_rejects_raw_input() {
    let ctrl = SubprocessController::new(
        "tab-1".to_string(),
        "block-1".to_string(),
        None,
        None,
        None,
        None,
        None,
        std::sync::Arc::from("test-boot"),
    );
    let result = ctrl.send_input(BlockInputUnion::data(b"hello".to_vec()), None);
    assert!(result.is_err());
    assert!(result.unwrap_err().contains("AgentInputCommand"));
}

#[test]
fn test_subprocess_controller_start_is_noop() {
    let ctrl = SubprocessController::new(
        "tab-1".to_string(),
        "block-1".to_string(),
        None,
        None,
        None,
        None,
        None,
        std::sync::Arc::from("test-boot"),
    );
    let result = ctrl.start(HashMap::new(), None, false);
    assert!(result.is_ok());

    // Still in init state — no auto-start
    let status = ctrl.get_runtime_status();
    assert_eq!(status.shellprocstatus, STATUS_INIT);
}

#[test]
fn test_subprocess_controller_stop_when_idle() {
    let ctrl = SubprocessController::new(
        "tab-1".to_string(),
        "block-1".to_string(),
        None,
        None,
        None,
        None,
        None,
        std::sync::Arc::from("test-boot"),
    );
    let result = ctrl.stop(true, STATUS_DONE);
    assert!(result.is_ok());

    let status = ctrl.get_runtime_status();
    assert_eq!(status.shellprocstatus, STATUS_DONE);
}

#[test]
fn test_subprocess_controller_session_id_initially_none() {
    let ctrl = SubprocessController::new(
        "tab-1".to_string(),
        "block-1".to_string(),
        None,
        None,
        None,
        None,
        None,
        std::sync::Arc::from("test-boot"),
    );
    assert!(ctrl.session_id().is_none());
}

#[test]
fn test_subprocess_controller_concurrent_spawn_blocked() {
    let ctrl = SubprocessController::new(
        "tab-1".to_string(),
        "block-1".to_string(),
        None,
        None,
        None,
        None,
        None,
        std::sync::Arc::from("test-boot"),
    );

    // Manually acquire run lock
    ctrl.run_lock.store(true, Ordering::SeqCst);

    let config = SubprocessSpawnConfig {
        cli_command: "echo".to_string(),
        cli_args: vec![],
        working_dir: String::new(),
        env_vars: HashMap::new(),
        message: "test".to_string(),
        resume_flag: String::new(),
        resume_strategy: "none".to_string(),
        session_id_field: "session_id".to_string(),
        prompt_arg_flag: String::new(),
        message_id: None,
        session_id: None,
        instance_id: String::new(),
        record: None,
    };

    let result = ctrl.spawn_turn(config);
    // spawn_turn now queues instead of rejecting when busy
    assert!(result.is_ok());

    // Verify the message was queued
    let inner = ctrl.inner.lock().unwrap();
    assert_eq!(inner.pending_messages.len(), 1);
    assert_eq!(inner.pending_messages[0].message, "test");
    drop(inner);

    // Release lock
    ctrl.run_lock.store(false, Ordering::SeqCst);
}

#[test]
fn hydrate_session_id_populates_inner_when_none() {
    // Regression test for the 2026-05-24 "clicking My Agents
    // re-inserts the startup context" report. A fresh
    // SubprocessController is created for the reattached block;
    // its inner.session_id starts as None. The picker reattach
    // flow persists the prior block's session id into
    // `agent:sessionid` meta, the caller plumbs it into
    // `SubprocessSpawnConfig::session_id`, and spawn_turn calls
    // `hydrate_session_id_from_config` before building args.
    // After hydration, the existing args-builder appends
    // `--resume <sid>` on this very first turn — no
    // re-injected startup context.
    let ctrl = SubprocessController::new(
        "tab-1".to_string(),
        "block-reattach".to_string(),
        None,
        None,
        None,
        None,
        None,
        std::sync::Arc::from("test-boot"),
    );
    assert!(ctrl.inner.lock().unwrap().session_id.is_none());

    ctrl.hydrate_session_id_from_config(Some("prior-sid-from-meta"));
    assert_eq!(
        ctrl.inner.lock().unwrap().session_id.as_deref(),
        Some("prior-sid-from-meta")
    );
}

#[test]
fn hydrate_session_id_is_noop_when_value_already_present() {
    // Hydration is best-effort, not authoritative — it only
    // sets `inner.session_id` when None. The reason isn't
    // captured-id-wins (that's enforced at CAPTURE time below);
    // it's just to avoid re-hydrating on every spawn_turn call
    // within a controller lifetime. A stale value here is fine
    // because the next CLI emit at `record_captured_session_id_inner`
    // will overwrite.
    let ctrl = SubprocessController::new(
        "tab-1".to_string(),
        "block-resume".to_string(),
        None,
        None,
        None,
        None,
        None,
        std::sync::Arc::from("test-boot"),
    );
    ctrl.inner.lock().unwrap().session_id = Some("captured-sid".to_string());

    ctrl.hydrate_session_id_from_config(Some("different-config-sid"));
    assert_eq!(
        ctrl.inner.lock().unwrap().session_id.as_deref(),
        Some("captured-sid"),
        "hydration must not overwrite an existing value"
    );
}

#[test]
fn record_captured_overwrites_hydrated_value() {
    // The CLI is authoritative for session id once it speaks.
    // Codex P1 on PR #1018 first cut: my original
    // `if !already_captured` guard in the stdout reader meant
    // that a hydrated (possibly stale) session id would lock
    // out every subsequent CLI-emitted value, so a wrong
    // `--resume <stale>` would be passed forever. The fix
    // (`record_captured_session_id_inner`) always overwrites
    // and returns whether the value changed.
    let ctrl = SubprocessController::new(
        "tab-1".to_string(),
        "block-overwrite".to_string(),
        None,
        None,
        None,
        None,
        None,
        std::sync::Arc::from("test-boot"),
    );
    ctrl.hydrate_session_id_from_config(Some("stale-hydrated-sid"));
    assert_eq!(
        ctrl.session_id().as_deref(),
        Some("stale-hydrated-sid")
    );

    let changed = ctrl.record_captured_session_id("authoritative-sid");
    assert!(changed, "value differs from hydrated; must report changed");
    assert_eq!(
        ctrl.session_id().as_deref(),
        Some("authoritative-sid"),
        "CLI-emitted id must overwrite hydrated value"
    );
}

#[test]
fn record_captured_dedups_same_value() {
    // Real CLI streams emit `session_id` on every NDJSON frame,
    // not just the first. The dedup is a perf knob (skips the
    // meta-update broadcast on repeats), not a correctness
    // gate — captured-id is still authoritative on first emit.
    let ctrl = SubprocessController::new(
        "tab-1".to_string(),
        "block-dedup".to_string(),
        None,
        None,
        None,
        None,
        None,
        std::sync::Arc::from("test-boot"),
    );
    assert!(ctrl.record_captured_session_id("sid-1"));
    assert!(!ctrl.record_captured_session_id("sid-1"),
        "second call with same value must return false (no broadcast)");
    assert_eq!(ctrl.session_id().as_deref(), Some("sid-1"));
}

#[test]
fn record_captured_ignores_empty() {
    // Defensive: empty string from a malformed CLI emit must
    // not clear a valid prior value.
    let ctrl = SubprocessController::new(
        "tab-1".to_string(),
        "block-empty".to_string(),
        None,
        None,
        None,
        None,
        None,
        std::sync::Arc::from("test-boot"),
    );
    ctrl.record_captured_session_id("real-sid");
    assert!(!ctrl.record_captured_session_id(""),
        "empty CLI emit must be ignored");
    assert_eq!(ctrl.session_id().as_deref(), Some("real-sid"));
}

#[test]
fn hydrate_session_id_ignores_empty_and_none() {
    // Greenfield launches pass `None` (or `Some("")` if the
    // caller didn't filter) — hydration must be a no-op in
    // either case so inner.session_id stays None until the CLI
    // captures its own.
    let ctrl = SubprocessController::new(
        "tab-1".to_string(),
        "block-greenfield".to_string(),
        None,
        None,
        None,
        None,
        None,
        std::sync::Arc::from("test-boot"),
    );
    ctrl.hydrate_session_id_from_config(None);
    assert!(ctrl.inner.lock().unwrap().session_id.is_none());

    ctrl.hydrate_session_id_from_config(Some(""));
    assert!(ctrl.inner.lock().unwrap().session_id.is_none());
}

#[test]
fn spawn_turn_preserves_session_id_in_queued_config() {
    // When the controller is busy, spawn_turn queues the config
    // for the drain-from-queue path. The hydration ONLY runs on
    // the direct-spawn path (after try_lock_run), so the queued
    // config must carry session_id through unchanged for the
    // drain path's recursive call to see it.
    let ctrl = SubprocessController::new(
        "tab-1".to_string(),
        "block-queued".to_string(),
        None,
        None,
        None,
        None,
        None,
        std::sync::Arc::from("test-boot"),
    );
    ctrl.run_lock.store(true, Ordering::SeqCst);

    let config = SubprocessSpawnConfig {
        cli_command: "claude".to_string(),
        cli_args: vec!["-p".to_string()],
        working_dir: String::new(),
        env_vars: HashMap::new(),
        message: "hi".to_string(),
        resume_flag: "--resume".to_string(),
        resume_strategy: "flag".to_string(),
        session_id_field: "session_id".to_string(),
        prompt_arg_flag: String::new(),
        message_id: None,
        session_id: Some("prior-sid".to_string()),
        instance_id: String::new(),
        record: None,
    };
    let _ = ctrl.spawn_turn(config);

    let inner = ctrl.inner.lock().unwrap();
    assert_eq!(inner.pending_messages.len(), 1);
    assert_eq!(
        inner.pending_messages[0].session_id.as_deref(),
        Some("prior-sid"),
    );
    // Hydration didn't run yet — direct-spawn path was bypassed
    // by the busy lock; the drain will hydrate when it dequeues.
    assert!(inner.session_id.is_none());
}

/// End-to-end proof of the fix for
/// `RETRO_DEV_BUILD_SHARED_AGENT_SESSION_COLLISION_2026_07_29.md`: a
/// session already leased by a different boot_id refuses `spawn_turn`
/// before any child process is spawned, rather than silently racing a
/// second driver against the same session.
#[test]
fn spawn_turn_refuses_when_lease_held_by_another_process() {
    let tmp = tempfile::tempdir().unwrap();
    let registry = std::sync::Arc::new(
        crate::registry::Registry::open(tmp.path().to_path_buf()).unwrap(),
    );

    // Simulate another live process already owning this instance_id.
    let lease_store = crate::registry::LeaseStore::open(registry.root()).unwrap();
    lease_store
        .claim(
            "instance-under-test",
            &std::sync::Arc::from("other-process-boot-id"),
            "other-block-id",
            None,
        )
        .unwrap();

    let ctrl = SubprocessController::new(
        "tab-1".to_string(),
        "block-1".to_string(),
        None,
        None,
        None,
        None,
        Some(registry),
        std::sync::Arc::from("this-process-boot-id"),
    );

    let config = SubprocessSpawnConfig {
        cli_command: "claude".to_string(),
        cli_args: vec!["-p".to_string()],
        working_dir: String::new(),
        env_vars: HashMap::new(),
        message: "hi".to_string(),
        resume_flag: String::new(),
        resume_strategy: "none".to_string(),
        session_id_field: "session_id".to_string(),
        prompt_arg_flag: String::new(),
        message_id: None,
        session_id: None,
        instance_id: "instance-under-test".to_string(),
        record: None,
    };

    let result = ctrl.spawn_turn(config);
    let err = result.expect_err("spawn_turn must refuse when another process holds the lease");
    assert!(
        err.contains("already owned by another AgentMux process"),
        "unexpected error message: {err}"
    );

    // The run lock must be released on refusal too — otherwise a
    // legitimate retry against the SAME process would be permanently
    // blocked by this controller's own busy-lock, not just the lease.
    assert!(!ctrl.run_lock.load(Ordering::SeqCst));
}

// ---- User-message records (SPEC_AGENT_PANE_BOUNDED_LIVE_WINDOW_MIGRATION_2026_09_23.md §6.9) ----

#[test]
fn persists_user_record_only_for_clis_that_dont_echo_the_prompt() {
    assert!(persists_user_record("claude-stream-json"));
    assert!(persists_user_record("codex-json"));
    assert!(persists_user_record("kimi-stream-json"));
    assert!(persists_user_record("agy-stream-json"));
    // Gemini's CLI writes the prompt into its own output: a second record
    // would show the message twice on replay.
    assert!(!persists_user_record("gemini-json"));
    // Qwen's headless stream echoes only subagent prompts, never the user's.
    assert!(persists_user_record("qwen-stream-json"));
    assert!(!persists_user_record("acp"));
    assert!(!persists_user_record(""));
}

#[test]
fn only_gemini_echoes_the_prompt_for_its_origin_to_be_paired() {
    assert!(echoes_prompt("gemini-json"));
    for f in ["claude-stream-json", "codex-json", "qwen-stream-json", "acp", ""] {
        assert!(!echoes_prompt(f), "{f}");
    }
}

#[test]
fn user_record_matches_the_persistent_controllers_stdin_line() {
    let rec = user_record("hello\nworld");
    assert_eq!(rec["type"], "user");
    assert_eq!(rec["message"]["role"], "user");
    assert_eq!(rec["message"]["content"], "hello\nworld");
    // One JSON line: an embedded newline is escaped, so the record stays a
    // single transcript line.
    assert!(!rec.to_string().contains('\n'));
}

#[test]
fn an_injected_user_record_is_the_stdin_line_marked_as_not_typed_in_a_pane() {
    let text = "[JEKT:FROM=a TO=b]\nhi\n[/JEKT]";
    let rec = injected_user_record(text);
    assert_eq!(rec["type"], "user");
    assert_eq!(rec["message"]["content"], text);
    assert_eq!(rec["amx"], serde_json::json!({ "via": "inject" }));
    assert!(!rec.to_string().contains('\n'));
    assert!(user_record("hi").get("amx").is_none(), "a message the pane typed carries no origin");
}

/// The watchdog's inputs for a one-shot agent: each turn's process stamps its
/// spawn time (the max-runtime limit) and its stdout stamps the last output
/// (the idle limit).
#[tokio::test]
async fn a_turn_stamps_its_spawn_time_and_last_output() {
    // A PATH lookup, not a probe spawn (see persistent/tests/shutdown.rs).
    let has_node = std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|dir| dir.join("node").is_file() || dir.join("node.exe").is_file())
    });
    if !has_node {
        eprintln!("subprocess tests: `node` not on PATH — skipping");
        return;
    }
    let script = std::env::temp_dir().join(format!("agentmux-subprocess-stamp-{}.js", uuid::Uuid::new_v4()));
    std::fs::write(&script, "console.log(JSON.stringify({ type: 'system', subtype: 'init' }));\n").unwrap();
    let ctrl = SubprocessController::new(
        "tab-1".to_string(),
        "block-watchdog-stamps".to_string(),
        None,
        None,
        None,
        None,
        None,
        std::sync::Arc::from("test-boot"),
    );
    let tracker = ctrl.turn_tracker().unwrap();
    assert_eq!(tracker.spawned_at_ms(), None);
    let config = SubprocessSpawnConfig {
        cli_command: "node".to_string(),
        cli_args: vec![script.to_string_lossy().into_owned()],
        working_dir: String::new(),
        env_vars: HashMap::new(),
        message: "hi".to_string(),
        resume_flag: String::new(),
        resume_strategy: "none".to_string(),
        session_id_field: "session_id".to_string(),
        prompt_arg_flag: String::new(),
        message_id: None,
        session_id: None,
        instance_id: String::new(),
        record: None,
    };
    ctrl.spawn_turn(config).unwrap();
    let spawned = tracker.spawned_at_ms().expect("the turn's process stamps its spawn time");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while ctrl.last_output_ms().is_none() && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let output = ctrl.last_output_ms().expect("its stdout stamps the last output");
    assert!(output >= spawned, "output {output} before spawn {spawned}");
    let _ = std::fs::remove_file(script);
}


// ---- container start-up runs in the turn's task, not in the caller ----

fn container_config() -> SubprocessSpawnConfig {
    SubprocessSpawnConfig {
        cli_command: String::new(),
        cli_args: vec![],
        working_dir: String::new(),
        env_vars: Default::default(),
        message: "hello".to_string(),
        resume_flag: "--resume".to_string(),
        resume_strategy: "flag".to_string(),
        prompt_arg_flag: String::new(),
        session_id_field: "session_id".to_string(),
        message_id: None,
        session_id: None,
        instance_id: "inst-1".to_string(),
        record: None,
    }
}

async fn container_turn_status(ctrl: &SubprocessController) -> (String, i32) {
    let s = ctrl.get_runtime_status();
    (s.shellprocstatus, s.shellprocexitcode)
}

/// The reported bug: the image download ran inside the RPC handler, which the
/// engine drops after 5 s. The start-up now belongs to the turn's task, so
/// `spawn_container_turn` returns at once however long it takes, the pane's
/// agent is "running" meanwhile, and a failed start-up ends the turn without
/// ever reaching the exec.
#[tokio::test]
async fn a_slow_container_startup_does_not_hold_up_the_caller_and_a_failed_one_ends_the_turn() {
    let Ok(cm) = crate::backend::container::ContainerManager::connect() else {
        eprintln!("no Docker client on this machine: skipped");
        return;
    };
    let ctrl = std::sync::Arc::new(SubprocessController::new(
        "tab-1".to_string(),
        "block-startup".to_string(),
        None,
        None,
        None,
        None,
        None,
        std::sync::Arc::from("test-boot"),
    ));
    ctrl.set_self_ref();
    let ran = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let ran_in_step = ran.clone();
    ctrl.set_container_startup(std::sync::Arc::new(move || {
        let ran = ran_in_step.clone();
        Box::pin(async move {
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
            ran.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Err("the image could not be downloaded".to_string().into())
        })
    }));

    let began = std::time::Instant::now();
    ctrl.spawn_container_turn(cm, "agentmux-test-startup".to_string(), vec!["claude".to_string()], container_config())
        .expect("the turn is accepted");
    // The start-up step takes 400 ms; a caller that waited for it would be back after that. The bound leaves room for a busy
    // machine (a whole test run shares it), and `ran` below says the step was not awaited.
    assert!(began.elapsed() < std::time::Duration::from_millis(350), "the caller is not held up: {:?}", began.elapsed());
    assert_eq!(ran.load(std::sync::atomic::Ordering::SeqCst), 0, "the start-up has not finished yet");
    tokio::task::yield_now().await; // let the turn's task begin
    assert_eq!(container_turn_status(&ctrl).await.0, crate::backend::blockcontroller::STATUS_RUNNING);

    for _ in 0..100 {
        if container_turn_status(&ctrl).await.0 == STATUS_DONE {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(ran.load(std::sync::atomic::Ordering::SeqCst), 1, "the start-up ran once, in the turn's task");
    assert_eq!(container_turn_status(&ctrl).await, (STATUS_DONE.to_string(), 1), "the turn ended as failed");
}

/// An update takes the container's gate exclusively: a turn cannot start inside it, and an
/// update cannot start while a turn holds the gate.
#[tokio::test]
async fn a_turn_and_an_update_of_its_container_exclude_each_other() {
    let Ok(cm) = crate::backend::container::ContainerManager::connect() else {
        eprintln!("no Docker client on this machine: skipped");
        return;
    };
    let name = "agentmux-test-update-gate";
    let ctrl = std::sync::Arc::new(SubprocessController::new(
        "tab-1".to_string(), "block-gate".to_string(), None, None, None, None, None, std::sync::Arc::from("test-boot"),
    ));
    ctrl.set_self_ref();
    let gate = crate::backend::container::drift::update_gate(name);
    let updating = gate.clone().try_write_owned().unwrap();
    let err = ctrl.spawn_container_turn(cm.clone(), name.to_string(), vec!["claude".to_string()], container_config()).unwrap_err();
    assert!(err.contains("being updated"), "{err}");
    drop(updating);

    ctrl.set_container_startup(std::sync::Arc::new(|| Box::pin(async { tokio::time::sleep(std::time::Duration::from_millis(300)).await; Err("stop here".to_string().into()) })));
    ctrl.spawn_container_turn(cm, name.to_string(), vec!["claude".to_string()], container_config()).expect("accepted once the update is over");
    assert!(gate.clone().try_write_owned().is_err(), "an update waits for the turn");
    for _ in 0..100 {
        if container_turn_status(&ctrl).await.0 == STATUS_DONE {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(gate.try_write_owned().is_ok(), "the turn let go of the gate when it ended");
}

/// A stop while the container is still starting must end the turn then, and
/// cancel the start-up (dropping it cancels the image download), not wait for
/// the download to finish.
#[tokio::test]
async fn a_stop_during_container_startup_cancels_it_and_ends_the_turn() {
    struct DropFlag(std::sync::Arc<std::sync::atomic::AtomicBool>);
    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.0.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }
    let Ok(cm) = crate::backend::container::ContainerManager::connect() else {
        eprintln!("no Docker client on this machine: skipped");
        return;
    };
    let ctrl = std::sync::Arc::new(SubprocessController::new(
        "tab-1".to_string(),
        "block-startup-stop".to_string(),
        None,
        None,
        None,
        None,
        None,
        std::sync::Arc::from("test-boot"),
    ));
    ctrl.set_self_ref();
    let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let in_step = cancelled.clone();
    ctrl.set_container_startup(std::sync::Arc::new(move || {
        let flag = DropFlag(in_step.clone());
        Box::pin(async move {
            let _flag = flag;
            tokio::time::sleep(std::time::Duration::from_secs(600)).await;
            Ok(())
        })
    }));
    ctrl.spawn_container_turn(cm, "agentmux-test-startup-stop".to_string(), vec!["claude".to_string()], container_config())
        .expect("the turn is accepted");
    tokio::task::yield_now().await;
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert_eq!(container_turn_status(&ctrl).await.0, crate::backend::blockcontroller::STATUS_RUNNING);

    ctrl.stop_subprocess(false).expect("the stop is accepted");
    for _ in 0..100 {
        if container_turn_status(&ctrl).await.0 == STATUS_DONE {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(container_turn_status(&ctrl).await.0, STATUS_DONE, "the stop ended the turn during start-up");
    assert!(cancelled.load(std::sync::atomic::Ordering::SeqCst), "the start-up was dropped, which cancels the download");
}

#[test]
fn a_turn_says_it_is_its_own_process() {
    let config = one_turn(SubprocessSpawnConfig::default());
    assert_eq!(config.env_vars.get(PER_TURN_VAR).map(String::as_str), Some("1"));
}

#[test]
fn a_waiting_turn_from_a_removed_person_is_dropped_and_no_other() {
    use crate::backend::message_origin::{MessageOrigin, OriginPerson, OriginRelation, RecordOrigin};
    let ctrl = SubprocessController::new("tab-1".to_string(), "block-people".to_string(), None, None, None, None, None, std::sync::Arc::from("test-boot"));
    ctrl.run_lock.store(true, Ordering::SeqCst);
    let turn = |message: &str, person: Option<&str>| {
        let mut origin = MessageOrigin::from_sender("an-agent");
        origin.person = person.map(|id| OriginPerson { id: id.to_string(), name: "Pat".to_string(), relation: OriginRelation::Other });
        SubprocessSpawnConfig {
            cli_command: "claude".to_string(),
            cli_args: vec!["-p".to_string()],
            working_dir: String::new(),
            env_vars: HashMap::new(),
            message: message.to_string(),
            resume_flag: "--resume".to_string(),
            resume_strategy: "flag".to_string(),
            session_id_field: "session_id".to_string(),
            prompt_arg_flag: String::new(),
            message_id: None,
            session_id: None,
            instance_id: String::new(),
            record: Some(RecordOrigin::new(origin)),
        }
    };
    let _ = ctrl.spawn_turn(turn("theirs", Some("loc:pat")));
    let _ = ctrl.spawn_turn(turn("another's", Some("loc:kit")));
    let _ = ctrl.spawn_turn(turn("mine", None));

    assert_eq!(ctrl.drop_queued_from(&["loc:pat".to_string()]), 1);

    let inner = ctrl.inner.lock().unwrap();
    assert_eq!(inner.pending_messages.iter().map(|c| c.message.as_str()).collect::<Vec<_>>(), ["another's", "mine"]);
}

#[test]
fn shut_down_takes_the_persons_waiting_messages_from_every_queue_in_the_order_sent() {
    use crate::backend::reactive::sanitize::user_turn_message;
    let ctrl = SubprocessController::new(
        "tab-1".to_string(),
        "block-typed".to_string(),
        None,
        None,
        None,
        None,
        None,
        std::sync::Arc::from("test-boot"),
    );
    let queued = |message: String| SubprocessSpawnConfig { message, ..Default::default() };
    {
        let mut inner = ctrl.inner.lock().unwrap();
        inner.held_after_stop.push_back(queued(user_turn_message("held by a stop")));
        inner.pending_messages.push_back(queued(user_turn_message("kept")));
        inner.pending_messages.push_back(queued("another agent's".to_string()));
        inner.queued_for_replacement.push_back(queued(user_turn_message("for the replacement")));
        inner.unsent_first = true;
    }

    assert_eq!(ctrl.take_waiting_typed(), ["held by a stop", "kept", "for the replacement"]);

    let inner = ctrl.inner.lock().unwrap();
    assert_eq!(inner.pending_messages.len(), 1, "what another agent sent stays");
    assert!(inner.held_after_stop.is_empty() && inner.queued_for_replacement.is_empty());
}
