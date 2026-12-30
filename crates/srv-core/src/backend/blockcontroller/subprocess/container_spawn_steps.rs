// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The steps of one container turn (`spawn_container_turn`): ready the container, upload the prompt, start the
//! exec, read its output, and settle the turn from the exit code, then hand the container to the next message.

use std::sync::Arc;

use futures_util::StreamExt as _;

use crate::backend::blockcontroller::{core, persistent, publish_controller_status, session_recovery, session_stats, shell, STATUS_DONE, STATUS_RUNNING};
use crate::backend::container::{ContainerError, ContainerManager, ExecSession};

use super::*;

/// One container turn: what its task owns from the moment it starts to the moment it hands the container on.
pub(super) struct Turn {
    cm: ContainerManager,
    container_name: String,
    /// The same container, name and base command, for the message queued behind this turn.
    cm_for_drain: ContainerManager,
    container_name_for_drain: String,
    base_cmd_for_drain: Vec<String>,
    /// This turn's prompt path inside the container, which names its wrapper there (`ContainerManager::signal_turn`);
    /// empty until the prompt is uploaded, and then there is nothing to signal.
    prompt_path: String,
    /// The CLI's argv (taken when the exec opens).
    cmd: Vec<String>,
    container_env: Vec<(String, String)>,
    inner_arc: Arc<std::sync::Mutex<SubprocessControllerInner>>,
    run_lock: Arc<std::sync::atomic::AtomicBool>,
    broker: Option<Arc<super::super::mps::Broker>>,
    event_bus: Option<Arc<super::super::EventBus>>,
    mstore: Option<Arc<super::super::Store>>,
    filestore: Option<Arc<super::super::FileStore>>,
    health_monitor: Arc<super::super::TurnActivityTracker>,
    block_id: String,
    turn_id: String,
    turn_message: String,
    startup: Option<super::super::StartupStep>,
    /// The request as accepted, kept to put back when the turn does not start (unsent.rs).
    config: SubprocessSpawnConfig,
    user_record: super::super::UserRecordSink,
    self_ref_done: std::sync::Weak<SubprocessController>,
    session_id_field: String,
    /// The session this turn's argv resumes, for a CLI that resumes by flag.
    pub(super) resumed: Option<String>,
}

/// How the first step of a turn ended.
enum Readiness {
    Ready,
    /// A stop ended the wait: the message goes with the turn it was stopped in.
    Stopped,
    Refused(super::super::StartupFailure),
}

/// What reading the exec's output left behind.
#[derive(Default)]
pub(super) struct Read {
    /// Set when the turn is interrupted via stop_subprocess (Esc / agent.stop)
    /// — drives a non-zero exit so an interrupted turn isn't reported as Idle.
    killed: bool,
    /// Tracks an aborted output stream (`Some(Err(_))`). The exec may have
    /// exited cleanly with a non-zero code OR the attach stream itself
    /// failed mid-turn; either way the turn did not complete normally, so
    /// this forces a non-zero exit even if inspect_exec can't be reached.
    stream_errored: bool,
    /// Capture a bounded tail of stderr so a non-zero exit can be classified
    /// into a real cause, mirroring host_spawn.rs's `stderr_tail`. No
    /// Arc<Mutex<>> needed here (unlike host_spawn.rs) — this whole turn
    /// runs in a single task, so a plain owned Vec captured by this async
    /// block is sufficient.
    stderr_tail: Vec<String>,
    /// Retain the terminal `result` frame and any in-band API error
    /// (e.g. a synthetic assistant message carrying a 401/auth failure
    /// with exit 0 / is_error:false) so a completion-time classifier has
    /// the same inputs host_spawn.rs's process_waiter does — this
    /// controller has no HealthMonitor-driven route to AgentFailure now
    /// that the silence watchdog is gone, so this is its only path.
    last_result_frame: Option<serde_json::Value>,
    last_inband_error: Option<serde_json::Value>,
    /// A `result` that reported a failure, whose figures the turn takes when it closes.
    failed_result: Option<serde_json::Value>,
    /// The CLI's `result` came and its exec is still alive (a command the model sent to the background keeps it
    /// up): the pass is over. A `system/init` after a finished background task's notice starts the next one.
    pass_over: bool,
    /// The exec was ended for a waiting message (yield_to_queue.rs): behind a command in the background after the CLI had
    /// answered, or for an urgent one behind a silent turn. The turn counts as completed, not as interrupted.
    yielded: bool,
    /// ...and the exec had not exited after the TERM and the KILL.
    alive: bool,
    /// The turn's end came with no word of the process: the output stream broke, or the daemon gave no exit code.
    exit_unseen: bool,
}

/// Run one container turn to its end.
///
/// `runs` is held to the end: a CLI that ignores the stop is still there when the turn reads as done (`wait_exec_gone`).
pub(super) async fn run_turn(mut turn: Turn, update_guard: tokio::sync::OwnedRwLockReadGuard<()>, runs: crate::backend::blockcontroller::one_live_pane::Process) {
    let _held = (update_guard, runs);

    let mut kill_rx = turn.begin();
    // Whose key a turn on an API key is for, before readying the container: that can recreate it, which ends the spawn's token.
    let key_claim = match crate::backend::container::key_route::claim(&turn.container_env) {
        Ok(claim) => claim,
        Err(e) => {
            turn.fail_exec(Some(e)).await;
            return;
        }
    };

    // Start the exec via Docker socket — env vars travel through
    // CreateExecOptions.env (Docker API), never in process argv.
    // Set once the upload succeeds; the interrupt path uses it to remove
    // a prompt file whose wrapper was killed before it could.
    let mut prompt_path_for_kill = String::new();
    let startup_failed = match turn.ready_container(&mut kill_rx).await {
        Readiness::Ready => false,
        Readiness::Stopped => true,
        Readiness::Refused(refused) => {
            turn.keep_unsent(refused).await;
            return;
        }
    };
    // Starting the container is what binds the listener on a first turn.
    crate::backend::container::listener::point_env_at_listener(&mut turn.container_env);
    // A key account's token is made fresh for this turn and tied to this container (or the turn says why it can't be).
    if let (false, Some(claim)) = (startup_failed, key_claim.as_ref()) {
        if let Err(e) = crate::backend::container::key_route::bind(&turn.cm, &turn.container_name, &mut turn.container_env, claim).await {
            turn.fail_exec(Some(e)).await;
            return;
        }
    }
    // What the kernel has killed for memory in this container so far: a rise by the end of the turn says why
    // something in it died (SPEC_CONTAINER_AGENT_RESOURCE_LIMITS_2026_10_29.md §5).
    let oom_before = if startup_failed { None } else { turn.cm.oom_kill_count(&turn.container_name).await };
    let exec_session = match turn.open_exec(startup_failed, &mut prompt_path_for_kill).await {
        Ok(s) => s,
        Err(e) => {
            turn.fail_exec(e).await;
            return;
        }
    };

    // `input` is unused by design — the CLI reads its prompt from the
    // uploaded file, and only that file's PATH travels in argv (see
    // `container_turn_exec`). Dropping it immediately keeps no handle
    // on a write half that can never be closed anyway.
    turn.prompt_path = prompt_path_for_kill.clone();
    let crate::backend::container::ExecSession { exec_id, input, output } = exec_session;
    drop(input);
    let mut exec_id = exec_id;
    let mut read = turn.read_output(output, &mut kill_rx, &prompt_path_for_kill).await;
    // A session the container does not have (a fork's starts with none): the same message again, in a new one.
    if let Some(sid) = turn.resumed.take().filter(|_| !read.killed && no_such_conversation(&read)) {
        turn.start_over(&sid);
        let again = match turn.open_exec(false, &mut prompt_path_for_kill).await {
            Ok(s) => s,
            Err(e) => {
                turn.fail_exec(e).await;
                return;
            }
        };
        turn.prompt_path = prompt_path_for_kill.clone();
        drop(again.input);
        exec_id = again.exec_id;
        read = turn.read_output(again.output, &mut kill_rx, &prompt_path_for_kill).await;
    }
    turn.finish(exec_id, read, oom_before).await;
}

/// Whether the CLI refused to resume: Claude Code's answer for a session it does not have, in its error result (its
/// words, or the start-up failure reason) or on stderr. A successful answer that quotes the words is not one.
fn no_such_conversation(read: &Read) -> bool {
    const SAID: &str = "No conversation found with session ID";
    let failed = read.last_result_frame.as_ref().filter(|f| f.get("is_error").and_then(|v| v.as_bool()) == Some(true));
    let in_frame = failed.is_some_and(|f| {
        f.get("startup_failure_reason").and_then(|v| v.as_str()) == Some("resume_target_not_found")
            || f.get("errors").is_some_and(|errors| errors.to_string().contains(SAID))
    });
    in_frame || read.stderr_tail.iter().any(|line| line.contains(SAID))
}

/// Name a failure from the exit code and what the CLI said, on stdout or stderr.
fn classify_failure(exit_code: i32, read: &Read) -> Option<crate::agents::failure::AgentFailure> {
    let Read { stderr_tail, last_result_frame, last_inband_error, .. } = read;
    // Classify a genuine non-zero exit OR a failure reported in-band as
    // an error `result` frame / synthetic assistant error (auth /
    // rate-limit / usage — the container CLI may even exit 0), mirroring
    // host_spawn.rs's own independent completion-time classifier. This
    // controller has no HealthMonitor-driven route to AgentFailure now
    // that the silence watchdog is gone — this is its only path to a
    // persisted/published failure for container-backed agents.
    let mut run_failure: Option<crate::agents::failure::AgentFailure> = None;
    {
        let frame_is_error = last_result_frame
            .as_ref()
            .and_then(|f| f.get("is_error"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let inband_is_api_error = last_inband_error.is_some();
        if exit_code != 0 || frame_is_error || inband_is_api_error {
            let tail = stderr_tail.join("\n");
            // The in-band error arrived on stdout, not stderr: `classify_turn` reads it first.
            let inband_text = last_inband_error.as_ref().map(crate::agents::limit_reset::inband_error_text).unwrap_or_default();
            run_failure = Some(crate::agents::failure::classify_turn(
                Some(exit_code),
                None, // container exec has no OS process signal
                &tail,
                &inband_text,
                last_result_frame.as_ref(),
            ));
        }
    }
    run_failure
}

impl SubprocessController {
    /// Everything the container turn's task needs, taken from this controller and the request.
    pub(super) fn begin_container_turn(
        &self,
        cm: ContainerManager,
        container_name: String,
        base_cmd: Vec<String>,
        cmd: Vec<String>,
        config: &SubprocessSpawnConfig,
    ) -> Turn {
        // Derive the exec env from THIS message's own env_vars (leave out
        // host-only names, `agent_env_scope`, here, per-turn) rather than carrying a pre-filtered
        // list across drains — so a message queued behind a running turn uses its
        // own freshly-resolved auth/env, not the prior turn's stale values.
        // The instance key is swapped for this block's container token, which
        // srv honours only on agent routes (backend::container::credential).
        let container_env: Vec<(String, String)> =
            crate::backend::runtime_adapter::RuntimeKind::Container.adapter().credentials(&self.block_id, &config.env_vars);
        // Identity M4a: record what this turn's `docker exec` is actually given.
        crate::backend::identity_spawn::record_process_spawn(
            &self.block_id,
            crate::backend::identity_spawn::SpawnPath::Container,
            &container_env.iter().cloned().collect(),
        );
        // A container's CLI reaches its API from the container's network (a Docker-only name, `host.docker.internal`),
        // which a probe from srv can't judge, so a container pane has no address of its own in the status: this
        // clears any recorded by an earlier run on the host.
        core::attach_model_api(&self.block_id, &std::collections::HashMap::new(), &self.mstore, &self.event_bus);

        // Snapshot container params for the queue-drain path before base_cmd is consumed.
        let cm_for_drain = cm.clone();
        let container_name_for_drain = container_name.clone();
        let base_cmd_for_drain = base_cmd.clone();

        // Clone all self fields needed by the inner tokio::spawn so we don't
        // borrow `self` across the async boundary (which would make the future
        // non-'static and break tokio::spawn).
        let inner_arc = Arc::clone(&self.inner);
        let run_lock = Arc::clone(&self.run_lock);
        let broker = self.broker.clone();
        let event_bus = self.event_bus.clone();
        let mstore = self.mstore.clone();
        let filestore = self.filestore.clone();
        let health_monitor = Arc::clone(&self.health_monitor);
        let block_id = self.block_id.clone();
        // The prompt is written into the container as a file per turn (see
        // `container_turn_exec`). A fresh id per turn keeps two turns — this
        // block's next one, or another block sharing the container — from
        // racing on the same path, including the `rm -f` that cleans it up.
        let turn_id = uuid::Uuid::new_v4().to_string();
        let turn_message = config.message.clone();
        let startup = self.container_startup.lock().unwrap().clone();
        let user_record = self.user_record_sink(config.message_id.is_some(), config.record.clone());
        let self_ref_done = self.self_ref.lock().unwrap().clone().unwrap_or_default();

        Turn {
            cm,
            container_name,
            cm_for_drain,
            container_name_for_drain,
            base_cmd_for_drain,
            prompt_path: String::new(),
            cmd,
            container_env,
            inner_arc,
            run_lock,
            broker,
            event_bus,
            mstore,
            filestore,
            health_monitor,
            block_id,
            turn_id,
            turn_message,
            startup,
            config: config.clone(),
            user_record,
            self_ref_done,
            session_id_field: config.session_id_field.clone(),
            resumed: None,
        }
    }
}

impl Turn {
    /// Let go of a session that cannot be resumed, tell the pane a new one starts, and set this turn up to run the
    /// CLI without it, with AgentMux's record of the conversation in front of the message when there is one. The
    /// message is already in the transcript, so it is not recorded again (and the record never is).
    fn start_over(&mut self, sid: &str) {
        tracing::warn!(block_id = %self.block_id, session_id = %sid, "container turn: no such conversation in this container, starting a new session");
        {
            let mut inner = self.inner_arc.lock().unwrap();
            inner.session_id = None;
            inner.retired_sessions.push(sid.to_string());
        }
        core::persist_session_id(&self.block_id, "", &self.mstore, &self.event_bus);
        let packet = persistent::resume_retry::continuation_packet_for(self.mstore.as_deref(), self.filestore.as_deref(), None, &self.block_id);
        let continued = packet.is_some();
        if let Some(packet) = packet {
            // A command goes alone: behind the record it would be read as words. The record waits for the next message.
            let command = crate::backend::message_origin::is_cli_command(&self.turn_message);
            self.inner_arc.lock().unwrap().owed_history = command.then(|| packet.clone());
            if !command {
                self.turn_message = crate::backend::continuity::prefix_user_message(&self.turn_message, &packet)
                    .unwrap_or_else(|| format!("{packet}\n\n{}", self.turn_message));
            }
        }
        if let Some(broker) = &self.broker {
            let zone = crate::backend::transcript::append::resolve_global_output_zone(&self.mstore, &self.block_id);
            shell::handle_append_block_file(
                broker,
                &self.block_id,
                SUBPROCESS_OUTPUT_SUBJECT,
                persistent::outcome_line::fresh_after_missing_session_line(sid.to_string(), continued).as_bytes(),
                self.filestore.as_ref(),
                zone.as_deref(),
            );
        }
        if let Some(store) = &self.mstore {
            if continued {
                session_recovery::clear_resume_failed(store, &self.event_bus, &self.block_id);
            } else {
                session_recovery::mark_resume_failed(store, &self.event_bus, &self.block_id);
            }
        }
        self.cmd = self.base_cmd_for_drain.clone();
        self.user_record.mstore = None;
    }

    /// Install the kill channel, mark the turn running and tell the pane. Returns the receiving end.
    fn begin(&self) -> tokio::sync::oneshot::Receiver<bool> {
        let inner_arc = &self.inner_arc;
        let broker = &self.broker;
        let health_monitor = &self.health_monitor;
        let block_id = &self.block_id;
        // Install the kill channel BEFORE any await, so a stop issued
        // while this turn is still starting is recorded rather than
        // dropped.
        //
        // `stop_subprocess` reports success if `inner.kill_tx` is None,
        // treating "nothing to interrupt" as "already stopped". While
        // kill_tx was installed only after the exec had started, every
        // await before that point was a hole: a stop landing in it was
        // silently discarded and the turn then ran on, flipping the status
        // back to running (codex P2, PR #2883). That hole always existed
        // for the exec round-trip, and this change widened it materially —
        // the identity probe plus a prompt upload that can be hundreds of
        // KB now sit inside it.
        //
        // A stop that arrives during startup is not lost: `kill_rx` holds
        // the value, and the reader loop in `read_output` selects on it `biased`, so
        // it is observed on the first poll and interrupted immediately —
        // including the prompt-file cleanup. The failure paths in `fail_exec` and the closing steps
        // clear `kill_tx` again, so nothing is left dangling.
        let (kill_tx, kill_rx) = tokio::sync::oneshot::channel::<bool>();
        let resumed = {
            let mut inner = inner_arc.lock().unwrap();
            inner.kill_tx = Some(kill_tx);
            inner.pass.begin_turn();
            SubprocessController::set_status(&mut inner, STATUS_RUNNING);
            inner.session_id.clone()
        };
        // turn_active=true on the start publish — the start edge the
        // notification Router needs (same as host_spawn).
        health_monitor.set_active_turn(true);
        // Each turn runs its own exec: the watchdog's runtime counts from here.
        super::super::session::note_turn_start(&self.mstore, block_id, health_monitor, resumed.as_deref());
        // An urgent message still waiting behind the queue the last turn left is timed from this turn's start.
        super::super::yield_to_queue::watch_urgent(&inner_arc, block_id, &health_monitor);
        if let Some(ref b) = broker {
            let status = {
                let inner = inner_arc.lock().unwrap();
                SubprocessController::build_status_snapshot(&inner, block_id, true)
            };
            publish_controller_status(b, &status);
        }
        kill_rx
    }

    /// Get the container ready.
    async fn ready_container(&self, kill_rx: &mut tokio::sync::oneshot::Receiver<bool>) -> Readiness {
        let block_id = &self.block_id;
        let startup = &self.startup;
        // Write the prompt into the container FIRST, then run the CLI with
        // its stdin redirected from that file. See `container_turn_exec`
        // and `ContainerManager::upload_turn_prompt` for why neither the
        // exec's own stdin, nor argv, nor an env var can carry it.
        //
        // Before that, get the container ready (first message: download the
        // image, create the container, install the CLI). That is minutes of
        // work, so it happens here and not in the handler that took the
        // message. Its failure has already been written to the pane.
        //
        // A stop during that wait ends the turn here: dropping the step
        // cancels the download at the daemon, and the exec never starts.
        let Some(step) = startup else { return Readiness::Ready };
        tokio::select! {
            done = step() => match done {
                Ok(()) => Readiness::Ready,
                Err(refused) => Readiness::Refused(refused),
            },
            _ = &mut *kill_rx => {
                tracing::info!(block_id = %block_id, "container turn stopped while its container was starting");
                if let Some(ctrl) = self.self_ref_done.upgrade() {
                    ctrl.hold_stopped(&self.config);
                }
                Readiness::Stopped
            }
        }
    }

    /// The container could not be readied: end the turn without draining, keep its message, and where only the
    /// sign-in is missing mark the pane signed out (so later messages are held) and watch for the sign-in.
    async fn keep_unsent(&self, refused: super::super::StartupFailure) {
        // A controller that is gone has no queue to keep anything in.
        let Some(ctrl) = self.self_ref_done.upgrade() else { return self.fail_exec(None).await };
        ctrl.keep_unsent(self.config.clone());
        if refused.signed_in.is_some() {
            let failure = sign_in_failure(&refused.message);
            core::persist_last_failure(&self.block_id, Some(&failure), &self.mstore, &self.event_bus);
            if let Some(b) = &self.broker {
                b.publish_event::<crate::backend::mps_events::AgentFailed>(&failure, vec![format!("block:{}", self.block_id)], 1);
            }
        } else {
            self.note_in_pane("your message is kept and was not lost: it is sent first, as soon as any message starts this agent. There is no need to type it again.");
        }
        self.end_unstarted();
        self.run_lock.store(false, std::sync::atomic::Ordering::SeqCst);
        if let Some(signed_in) = refused.signed_in {
            ctrl.wait_for_sign_in(signed_in);
        }
    }

    /// Upload the prompt and start the exec. `Err(None)`: the start-up step failed and already told the pane.
    async fn open_exec(
        &mut self,
        startup_failed: bool,
        prompt_path_for_kill: &mut String,
    ) -> Result<ExecSession, Option<ContainerError>> {
        let cmd = std::mem::take(&mut self.cmd);
        self.drop_reply_of_another_model(&cmd);
        let (cm, container_name, turn_id, turn_message) = (&self.cm, &self.container_name, &self.turn_id, &self.turn_message);
        let (container_env, user_record) = (&self.container_env, &self.user_record);
        // History a command went without goes with this message; the transcript keeps the message as sent.
        let owed = self.inner_arc.lock().unwrap().owed_history.clone().filter(|_| !crate::backend::message_origin::is_cli_command(turn_message));
        let with_owed = owed.as_ref().map(|packet| format!("{packet}\n\n{turn_message}"));
        if startup_failed {
            Err(None)
        } else {
            match cm
                .upload_turn_prompt(container_name, turn_id, with_owed.as_deref().unwrap_or(turn_message))
                .await
            {
                Ok(prompt_path) => {
                    // Retained for `read_output`'s interrupt path, which has to do
                    // the cleanup the killed wrapper can't.
                    *prompt_path_for_kill = prompt_path.clone();
                    let wrapped = container_turn_exec(&prompt_path, cmd);
                    // attach_stdin: false — the CLI's stdin is the prompt file.
                    match cm.exec(container_name, &wrapped, None, container_env, false).await {
                        Ok(session) => {
                            // The exec started with the prompt as its stdin:
                            // now the transcript may say so (Codex review).
                            user_record.write(turn_message);
                            if owed.is_some() {
                                self.inner_arc.lock().unwrap().owed_history = None;
                            }
                            Ok(session)
                        }
                        Err(e) => {
                            // The wrapper never ran, so neither did its
                            // `rm -f "$F"` — clean up here or the prompt is
                            // orphaned in the container (reagent P2, PR #2883).
                            cm.remove_turn_prompt(container_name, &prompt_path).await;
                            Err(Some(e))
                        }
                    }
                }
                Err(e) => Err(Some(e)),
            }
        }
    }

    /// The exec never started: tell the pane, end the turn as failed and hand the container to the next message.
    async fn fail_exec(&self, e: Option<ContainerError>) {
        let inner_arc = &self.inner_arc;
        let broker = &self.broker;
        let mstore = &self.mstore;
        let filestore = &self.filestore;
        let health_monitor = &self.health_monitor;
        let block_id = &self.block_id;
        // `None`: the start-up step failed and already told the pane.
        if let Some(e) = &e {
            tracing::warn!(block_id = %block_id, error = %e, "container exec failed");
            // Surface the error in the agent pane so the user sees what went wrong.
            if let Some(ref b) = broker {
                let error_frame = serde_json::json!({
                    "type": "result",
                    "is_error": true,
                    "subtype": "error_during_execution",
                    "error": {"message": format!("[AgentMux] container exec failed: {e}")}
                }).to_string();
                // Into the agent's global zone too, like every other
                // record: that is what the pane reads on reload
                // (Phase 5a-3c).
                let global_zone = crate::backend::transcript::append::resolve_global_output_zone(mstore, block_id);
                shell::handle_append_block_file(
                    b, block_id, SUBPROCESS_OUTPUT_SUBJECT,
                    format!("{error_frame}\n").as_bytes(),
                    filestore.as_ref(), global_zone.as_deref(),
                );
            }
        }
        // A failed exec must still run the SAME completion + queue
        // drain as the normal-exit path below: publish a terminal
        // status so the client sees the turn end (exit 1), mark the
        // health monitor exited, release run_lock, AND drain any
        // queued message — otherwise the run_lock is freed but
        // pending_messages is never popped, stranding the queue.
        self.end_unstarted();
        self.release_and_drain();
    }

    /// A turn that never ran: done, with exit code 1.
    fn end_unstarted(&self) {
        let inner_arc = &self.inner_arc;
        let broker = &self.broker;
        let health_monitor = &self.health_monitor;
        let block_id = &self.block_id;
        {
            let mut inner = inner_arc.lock().unwrap();
            inner.proc_exit_code = 1;
            SubprocessController::set_status(&mut inner, STATUS_DONE);
            inner.current_pid = None;
            inner.kill_tx = None;
        }
        // Clears active_turn as well as recording the exit code —
        // which is why the `set_active_turn(true)` in `begin`, which
        // runs above the upload, needs no explicit undo here.
        health_monitor.set_exited(1);
        if let Some(ref b) = broker {
            let status = {
                let inner = inner_arc.lock().unwrap();
                SubprocessController::build_status_snapshot(&inner, block_id, false)
            };
            publish_controller_status(b, &status);
        }
    }

    /// Read the exec's output until it ends, errors or is interrupted, publishing each line.
    async fn read_output(
        &self,
        output: std::pin::Pin<Box<dyn futures_util::Stream<Item = Result<bollard::container::LogOutput, bollard::errors::Error>> + Send>>,
        mut kill_rx: &mut tokio::sync::oneshot::Receiver<bool>,
        prompt_path_for_kill: &str,
    ) -> Read {
        use bollard::container::LogOutput;
        let inner_arc = &self.inner_arc;
        let mstore = &self.mstore;
        let health_monitor = &self.health_monitor;
        let block_id = &self.block_id;
        // Read stdout — accumulate bytes into lines. A line is decoded only when whole: a frame can end inside a letter.
        let mut line_buf: Vec<u8> = Vec::new();
        let mut stats = session_stats::SessionStatsAccumulator::new(block_id.clone());
        let tagged = crate::backend::blockcontroller::subprocess::codex_turn_key::tagger(); // one exec is one turn
        let mut read = Read::default();

        // A compaction boundary was seen and its summary hasn't followed yet: the memory card parked for it
        // is written after the summary, as on the host (`persistent/stdout_reader.rs`).
        let mut parked_notices_due = false;

        // Resolve the agent's GLOBAL transcript zone once (see persistent/spawn.rs)
        // so every container-exec `output` line is also mirrored to the
        // cross-channel store. `None` for non-agent blocks.
        let global_output_zone =
            crate::backend::transcript::append::resolve_global_output_zone(mstore, block_id);

        tracing::info!(block_id = %block_id, "container exec output reader started");

        let mut pinned = std::pin::pin!(output);
        loop {
            tokio::select! {
                // Prioritise the kill signal so Esc is responsive even under a
                // steady output stream.
                biased;
                kill = &mut kill_rx => {
                    let force = kill.unwrap_or(false);
                    let yield_requested = std::mem::take(&mut inner_arc.lock().unwrap().pass.yield_requested);
                    self.interrupt(force, prompt_path_for_kill).await;
                    read.killed = true;
                    read.yielded = yield_requested;
                    break;
                }
                item = pinned.next() => {
                    match item {
                        None => {
                            // Stream ended — flush any remaining partial line.
                            let line = String::from_utf8_lossy(&line_buf).into_owned();
                            if !line.trim().is_empty() {
                                self.take_line(&line, &tagged, &mut stats, global_output_zone.as_deref(), &mut parked_notices_due, &mut read);
                            }
                            tracing::info!(block_id = %block_id, "container exec output EOF");
                            break;
                        }
                        Some(Err(e)) => {
                            tracing::warn!(block_id = %block_id, error = %e, "container exec output read error");
                            read.stream_errored = true;
                            break;
                        }
                        Some(Ok(log_output)) => {
                            let bytes = match log_output {
                                LogOutput::StdOut { message } => {
                                    health_monitor.note_output();
                                    message
                                }
                                LogOutput::StdErr { message } => {
                                    self.note_stderr(&message, &mut read.stderr_tail);
                                    continue;
                                }
                                _ => continue,
                            };
                            for &byte in bytes.iter() {
                                if byte == b'\n' {
                                    let mut line = String::from_utf8_lossy(&line_buf).into_owned();
                                    if !line.trim().is_empty() {
                                        if let Some(real) = super::super::session::route_result_line(mstore, block_id, line.trim()) {
                                            line = real;
                                        }
                                        self.take_line(&line, &tagged, &mut stats, global_output_zone.as_deref(), &mut parked_notices_due, &mut read);
                                    }
                                    line_buf.clear();
                                } else {
                                    line_buf.push(byte);
                                }
                            }
                        }
                    }
                }
            }
        }

        tracing::info!(block_id = %block_id, "container exec output reader exiting");

        read
    }

    /// One whole line of the exec's output: published under the turn's key, then read for a pass boundary.
    fn take_line(
        &self,
        line: &str,
        tagged: &dyn Fn(&str) -> String,
        stats: &mut session_stats::SessionStatsAccumulator,
        global_output_zone: Option<&str>,
        parked_notices_due: &mut bool,
        read: &mut Read,
    ) {
        SubprocessController::publish_line(&tagged(line), &self.block_id, &self.session_id_field, &self.inner_arc, &self.mstore, &self.event_bus, &self.broker, &self.filestore, stats, global_output_zone, &mut read.last_result_frame, &mut read.last_inband_error, parked_notices_due);
        self.note_pass_frame(line, read);
    }

    /// The CLI's own pass boundaries, read from its frames, as the host's persistent reader reads them: a `result` ends the
    /// pass, and the turn is idle from then on even while the exec lives on for a command the model sent to the
    /// background (an upgrade waits for no such turn; a restart ends the command). A finished background task's notice
    /// followed by a fresh `system/init` is a pass the CLI starts by itself, and the agent reads busy for it again.
    fn note_pass_frame(&self, line: &str, read: &mut Read) {
        let pass = line.contains("\"result\"") || line.contains("task_notification") || line.contains("\"init\"");
        if !(pass || crate::backend::subagent_watcher::live_end::may_change_helpers(line)) {
            return;
        }
        let Ok(frame) = serde_json::from_str::<serde_json::Value>(line.trim()) else { return };
        let kind = frame.get("type").and_then(|v| v.as_str());
        let subtype = frame.get("subtype").and_then(|v| v.as_str());
        // Its helpers' starts and ends, from whichever line says so, as for an agent on the host.
        crate::backend::subagent_watcher::live_end::note_stream_line(&self.block_id, &frame);
        let flipped = match (kind, subtype) {
            // A result that carries a failure (an error result, or an in-band auth or limit error before it) is left to
            // `finish`, which classifies it: ending the pass here would record the turn as completed first.
            (Some("result"), _) if frame.get("is_error").and_then(|v| v.as_bool()) == Some(true) || read.last_inband_error.is_some() => {
                read.failed_result = Some(frame.clone());
                false
            }
            (Some("result"), _) => {
                read.pass_over = true;
                self.inner_arc.lock().unwrap().pass.ended();
                self.health_monitor.end_turn_pass(&frame);
                read.failed_result = None;
                super::super::yield_to_queue::watch(&self.inner_arc, &self.block_id);
                true
            }
            (Some("system"), Some("task_notification")) => {
                self.health_monitor.note_cli_task_notification(frame.get("summary").and_then(|v| v.as_str()));
                false
            }
            (Some("system"), Some("init")) if read.pass_over && self.health_monitor.mark_turn_active_from_cli() => {
                read.pass_over = false;
                self.inner_arc.lock().unwrap().pass.over = false;
                true
            }
            _ => false,
        };
        if let (true, Some(b)) = (flipped, &self.broker) {
            let status = {
                let inner = self.inner_arc.lock().unwrap();
                SubprocessController::build_status_snapshot(&inner, &self.block_id, self.health_monitor.is_active_turn())
            };
            publish_controller_status(b, &status);
        }
    }

    /// Signal this turn's CLI in the container, TERM or KILL. Nothing to signal before the prompt was uploaded.
    async fn signal_cli(&self, force: bool) -> Result<(), ContainerError> {
        if self.prompt_path.is_empty() {
            return Ok(());
        }
        self.cm.signal_turn(&self.container_name, &self.prompt_path, force).await
    }

    /// A stop arrived mid-turn: interrupt the CLI inside the container and remove its prompt.
    async fn interrupt(&self, force: bool, prompt_path_for_kill: &str) {
        let block_id = &self.block_id;
        let cm = &self.cm;
        let container_name = &self.container_name;
        tracing::info!(block_id = %block_id, force, "container turn interrupt: signalling this turn's CLI in the container");
        // Best-effort: actually terminate the in-container process.
        // Even if this fails (e.g. no procps on an old image), we
        // still break + finalize so AgentMux honours the stop.
        if let Err(e) = self.signal_cli(force).await {
            tracing::warn!(block_id = %block_id, error = %e, "container interrupt signal failed");
        }
        // The wrapper carries the `rm -f` and is left alive, so it removes the prompt when the CLI is gone. A CLI that
        // ignores the signal keeps the wrapper too, and a prompt that may hold a pasted secret must not outlive the turn
        // in a container that does (#2883): it is removed from out here as well. The CLI has the file open as its stdin.
        cm.remove_turn_prompt(container_name, prompt_path_for_kill).await;
    }

    /// Log the CLI's stderr and keep its last lines for classifying a failure.
    fn note_stderr(&self, message: &[u8], stderr_tail: &mut Vec<String>) {
        let block_id = &self.block_id;
        // Log stderr but don't publish as blockfile output.
        let s = String::from_utf8_lossy(message);
        for line in s.lines() {
            if !line.trim().is_empty() {
                crate::backend::blockcontroller::stderr_log::log_stderr_line(block_id, "container exec", line, false);
                // Retain the last ~40 non-empty lines for classification
                // (mirrors host_spawn.rs's stderr_tail cap).
                stderr_tail.push(line.to_string());
                let overflow = stderr_tail.len().saturating_sub(40);
                if overflow > 0 {
                    stderr_tail.drain(0..overflow);
                }
            }
        }
    }

    /// The exec has ended: settle the turn from its exit code and what the CLI said.
    async fn finish(&self, exec_id: String, mut read: Read, oom_before: Option<u64>) {
        // An exec ended for a waiting message is gone before this turn lets go of the session (the next turn resumes it).
        if read.yielded {
            read.alive = !self.wait_exec_ended(&exec_id).await;
        }
        let exit_code = self.exit_code_of(&exec_id, &mut read).await;
        // Such a CLI may still be writing the session the next turn resumes: it is ended first, as for a waiting message.
        if read.exit_unseen && self.exec_may_run(&exec_id).await {
            if let Err(e) = self.signal_cli(false).await {
                tracing::warn!(block_id = %self.block_id, error = %e, "signalling a CLI whose output was lost failed");
            }
            read.alive = !self.wait_exec_ended(&exec_id).await;
        }
        let mut run_failure = classify_failure(exit_code, &read);
        self.note_memory_kill(read.killed, oom_before, &mut run_failure).await;
        self.mark_done(exit_code, &run_failure, read.failed_result.as_ref());
        self.record_outcome(&run_failure);
        if read.alive {
            self.wait_exec_gone(&exec_id).await;
        }
        self.release_and_drain();
    }

    /// Whether the exec may still be running: only the daemon saying it is not, or does not exist, says it is not.
    async fn exec_may_run(&self, exec_id: &str) -> bool {
        match self.cm.exec_running(exec_id).await {
            Ok(running) => running,
            Err(e) => !exec_is_gone(&e),
        }
    }

    /// Wait for the exec being ended to exit, TERM first and then KILL, each for a bounded time. The queue
    /// runs the next turn on the same session, so it must not start while this process can still write to it.
    async fn wait_exec_ended(&self, exec_id: &str) -> bool {
        let waits = self.inner_arc.lock().unwrap().pass.exit_waits;
        for (round, wait) in waits.into_iter().enumerate() {
            if round > 0 {
                if let Err(e) = self.signal_cli(true).await {
                    tracing::warn!(block_id = %self.block_id, error = %e, "container exec kill after a yield failed");
                }
            }
            let deadline = tokio::time::Instant::now() + wait;
            loop {
                match self.cm.exec_running(exec_id).await {
                    Ok(false) => return true,
                    Ok(true) => {}
                    Err(e) => tracing::warn!(block_id = %self.block_id, error = %e, "container exec inspect after a yield failed"),
                }
                if tokio::time::Instant::now() >= deadline {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        }
        false
    }

    /// The exec being ended did not exit on TERM or KILL. The run lock stays held, so a message sent now
    /// queues as it does behind any running turn, until the exec is gone: a second process on the session forks its history.
    /// Only the daemon saying the exec does not exist (404) or does not run ends the wait at once. An answer that fails for
    /// another reason (the daemon busy, restarting, or not reachable for a moment) says nothing about the exec, so it is asked
    /// again, with a longer pause each time up to a limit; the pane is told when that lasts, and after a long time of no answer
    /// at all the wait ends, since a daemon silent that long has lost the container with the exec.
    async fn wait_exec_gone(&self, exec_id: &str) {
        tracing::warn!(block_id = %self.block_id, "the ended exec did not exit: the session stays held until it does");
        let waits = self.inner_arc.lock().unwrap().pass.gone;
        let (mut pause, mut failing_since, mut told) = (waits.first, None::<tokio::time::Instant>, false);
        loop {
            match self.cm.exec_running(exec_id).await {
                Ok(false) => return,
                Ok(true) => (pause, failing_since) = (waits.first, None),
                Err(e) if exec_is_gone(&e) => return,
                Err(e) => {
                    let failing = failing_since.get_or_insert_with(tokio::time::Instant::now).elapsed();
                    tracing::warn!(block_id = %self.block_id, error = %e, "asking the daemon whether the ended exec is gone failed; the session stays held");
                    if failing >= waits.give_up_after {
                        tracing::warn!(block_id = %self.block_id, "the daemon has not answered for a long time: the session is let go");
                        return;
                    }
                    if failing >= waits.note_after && !told {
                        told = true;
                        self.note_in_pane("the container's daemon is not answering, so AgentMux cannot tell whether the command it ended has stopped. Messages wait until it does, or for a few minutes more.");
                    }
                    pause = (pause * 2).min(waits.longest);
                }
            }
            tokio::time::sleep(pause).await;
        }
    }

    /// A line of AgentMux's own in the agent's pane.
    fn note_in_pane(&self, text: &str) {
        let Some(broker) = &self.broker else { return };
        let frame = serde_json::json!({
            "type": "result",
            "is_error": true,
            "subtype": "error_during_execution",
            "error": {"message": format!("[AgentMux] {text}")}
        })
        .to_string();
        let global_zone = crate::backend::transcript::append::resolve_global_output_zone(&self.mstore, &self.block_id);
        shell::handle_append_block_file(broker, &self.block_id, SUBPROCESS_OUTPUT_SUBJECT, format!("{frame}\n").as_bytes(), self.filestore.as_ref(), global_zone.as_deref());
    }

    /// The turn's real exit code: the output ending is not the process ending, so ask the daemon.
    async fn exit_code_of(&self, exec_id: &str, read: &mut Read) -> i32 {
        let (killed, stream_errored) = (read.killed, read.stream_errored);
        let block_id = &self.block_id;
        let cm = &self.cm;
        // Determine the real turn exit code. The output stream ending is NOT
        // the process exit status (unlike the host path's `child.wait()`), so
        // inspect the exec over the Docker socket. A mid-turn stream error, an
        // unavailable code, or a failed inspect is treated as a failure so a
        // crashed / non-zero in-container CLI is never misreported to the
        // client and to the health monitor as a successful (Idle) turn.
        let exit_code: i32 = if read.yielded {
            // Ended for a waiting message (after the CLI had answered, or for an urgent one behind a silent turn): the turn is
            // complete once its process is gone.
            if read.alive { -1 } else { 0 }
        } else if killed {
            // Interrupted by stop_subprocess — report non-zero (matches the
            // host spawn_turn kill path) so health treats it as not-Idle.
            -1
        } else if stream_errored {
            read.exit_unseen = true;
            1
        } else {
            match cm.inspect_exec(exec_id).await {
                Ok(Some(code)) => code as i32,
                Ok(None) => {
                    read.exit_unseen = true;
                    tracing::warn!(block_id = %block_id, "inspect_exec returned no exit code; treating turn as failed");
                    1
                }
                Err(e) => {
                    read.exit_unseen = true;
                    tracing::warn!(block_id = %block_id, error = %e, "inspect_exec failed; treating turn as failed");
                    1
                }
            }
        };
        exit_code
    }

    /// A memory kill in the container is named in the failure and written to the pane.
    async fn note_memory_kill(&self, killed: bool, oom_before: Option<u64>, run_failure: &mut Option<crate::agents::failure::AgentFailure>) {
        let broker = &self.broker;
        let mstore = &self.mstore;
        let filestore = &self.filestore;
        let block_id = &self.block_id;
        let cm = &self.cm;
        let container_name = &self.container_name;
        // A memory kill in the container is often a child of the CLI (the `cargo` of a Bash tool), so the turn may
        // have ended cleanly: the pane says so either way, and a turn that died of it says why.
        if !killed {
            if let Some(event) = cm.oom_since(container_name, oom_before).await {
                crate::backend::container::oom::note_in_pane(&event, block_id, broker, filestore, mstore);
                if let Some(failure) = run_failure.as_mut() {
                    crate::backend::container::oom::explain_failure(failure, &event);
                }
            }
        }
    }

    /// This turn's process runs on the model its argv names: a reply from another model, seen before it, says nothing about
    /// it, so the pane's chip is told it has none until this turn's own reply names one.
    fn drop_reply_of_another_model(&self, cmd: &[String]) {
        let Some(model) = crate::backend::agent_runtime::flag_value(cmd, &["--model", "-m"]) else { return };
        crate::backend::context_reading::drop_model_other_than(&self.block_id, model);
        if let Some(b) = self.broker.as_deref() {
            crate::backend::agent_runtime_container::publish_container_reply(b, &self.block_id);
        }
    }

    /// Record the exit, mark the turn done and publish the status.
    fn mark_done(&self, exit_code: i32, run_failure: &Option<crate::agents::failure::AgentFailure>, failed_result: Option<&serde_json::Value>) {
        let inner_arc = &self.inner_arc;
        let broker = &self.broker;
        let health_monitor = &self.health_monitor;
        let block_id = &self.block_id;
        // This turn's process echoes nothing more; the run lock still holds the next turn's words back.
        crate::backend::transcript::origin_ledger::forget(block_id);
        // Mark done
        {
            let mut inner = inner_arc.lock().unwrap();
            inner.proc_exit_code = exit_code;
            SubprocessController::set_status(&mut inner, STATUS_DONE);
            inner.current_pid = None;
            inner.kill_tx = None;
            inner.pass.over = false;
        }

        {
            let inner = inner_arc.lock().unwrap();
            health_monitor.set_turn_exited_with(inner.proc_exit_code, inner.proc_exit_code == 0 && run_failure.is_none(), failed_result);
        }

        if let Some(ref b) = broker {
            let status = {
                let inner = inner_arc.lock().unwrap();
                SubprocessController::build_status_snapshot(&inner, block_id, false)
            };
            publish_controller_status(b, &status);
        }
    }

    /// Persist or clear the last failure, report the turn, and tell the pane what failed.
    fn record_outcome(&self, run_failure: &Option<crate::agents::failure::AgentFailure>) {
        let broker = &self.broker;
        let event_bus = &self.event_bus;
        let mstore = &self.mstore;
        let block_id = &self.block_id;
        // Persist or clear agent:last_failure in block meta so the recovery
        // banner survives tab switches and page reloads, and a previously
        // persisted failure is cleared after a later successful turn — this
        // call handles both cases regardless of whether run_failure is
        // Some or None. Mirrors host_spawn.rs's process_waiter.
        core::persist_last_failure(block_id, run_failure.as_ref(), mstore, event_bus);
        core::report_provider_turn(block_id, run_failure.as_ref(), mstore);
        // The turn's reply names the model it came from: the pane's chip holds it against the selection.
        if let Some(b) = broker.as_deref() {
            crate::backend::agent_runtime_container::publish_container_reply(b, block_id);
        }
        // A finished turn is when the agent's running summary may be due for an update (a host agent's
        // persistent reader does this; without it a container agent never got one, so a compaction
        // delivered its memory but no summary).
        if run_failure.is_none() {
            crate::backend::limit_evidence::clean_turn(block_id, mstore, event_bus);
            crate::backend::continuity_state::after_successful_turn(mstore.clone(), block_id.clone());
            self.hold_context_hint();
        } else {
            // A turn that ended in failure gives no hint, and the task it finished does not carry over.
            crate::backend::context_reading::clear_task_boundary(block_id);
        }

        // Surface the classified failure cause to the pane. persist:1 so
        // reconnecting subscribers also receive the last failure without a
        // separate meta read (belt-and-suspenders with the meta write above).
        if let (Some(failure), Some(b)) = (run_failure.as_ref(), broker.as_ref()) {
            b.publish_event::<crate::backend::mps_events::AgentFailed>(failure, vec![format!("block:{}", block_id)], 1);
        }
    }

    /// A large context when the work may continue: the same turn-end note the persistent reader holds for a
    /// host agent (SPEC_AGENT_SELF_COMPACTION §3.5), held for this agent's next message. Only a Claude agent
    /// is told: it is the one whose compaction a container can run, and a container agent can't start a
    /// fresh session, so its note names compaction alone.
    fn hold_context_hint(&self) {
        let runs_claude = self
            .base_cmd_for_drain
            .first()
            .and_then(|cmd| std::path::Path::new(cmd).file_stem())
            .is_some_and(|stem| stem == "claude");
        if runs_claude {
            crate::backend::context_reading::hold_turn_end_hint(&self.block_id, false);
            // srv's own backstop looks at the context too, for an agent that does not act on the note.
            crate::backend::context_reading::container_turn_ended(&self.block_id);
        } else {
            crate::backend::context_reading::clear_task_boundary(&self.block_id);
        }
    }

    /// The boundary of a turn, a normal end or a failed exec: free the run lock and start the message queued behind it, if any.
    /// An update of the container asked for while this turn ran (`drift::defer_update_to_turn_end`) comes first: the run lock
    /// stays held (a message sent meanwhile queues behind it, as behind a turn), the update takes the container's gate once this
    /// turn's hold on it is gone, and only then is the queue's first message started, so it starts the new container.
    fn release_and_drain(&self) {
        let drain = QueueDrain {
            inner_arc: Arc::clone(&self.inner_arc),
            run_lock: Arc::clone(&self.run_lock),
            broker: self.broker.clone(),
            mstore: self.mstore.clone(),
            filestore: self.filestore.clone(),
            block_id: self.block_id.clone(),
            self_ref_done: self.self_ref_done.clone(),
            cm: self.cm_for_drain.clone(),
            container_name: self.container_name_for_drain.clone(),
            base_cmd: self.base_cmd_for_drain.clone(),
        };
        if let Some(action) = crate::backend::container::drift::take_deferred_update(&drain.container_name) {
            tracing::info!(block_id = %drain.block_id, container = %drain.container_name, "updating the container at the end of the turn, before the next queued message");
            tokio::spawn(async move {
                let gate = crate::backend::container::drift::update_gate(&drain.container_name);
                // Waits for this turn's own hold, released as its task returns; a turn that tries to start meanwhile is turned away,
                // and a message that arrives meanwhile finds the run lock held and queues.
                let updating = gate.write_owned().await;
                action().await;
                drop(updating);
                drain.run();
            });
            return;
        }
        drain.run();
    }
}

/// What starting the message queued behind a finished turn needs, owned, so it can wait for an update of the container first.
struct QueueDrain {
    inner_arc: Arc<std::sync::Mutex<SubprocessControllerInner>>,
    run_lock: Arc<std::sync::atomic::AtomicBool>,
    broker: Option<Arc<super::super::mps::Broker>>,
    mstore: Option<Arc<super::super::Store>>,
    filestore: Option<Arc<super::super::FileStore>>,
    block_id: String,
    self_ref_done: std::sync::Weak<SubprocessController>,
    cm: ContainerManager,
    container_name: String,
    base_cmd: Vec<String>,
}

impl QueueDrain {
    /// Frees the run lock and starts the message queued behind the finished turn, if any.
    fn run(self) {
        let QueueDrain { inner_arc, run_lock, broker, mstore, filestore, block_id, self_ref_done, cm, container_name, base_cmd } = self;
        let (broker, mstore, filestore, block_id) = (&broker, &mstore, &filestore, &block_id);
        let cm_for_drain = &cm;
        let container_name_for_drain = &container_name;
        let base_cmd_for_drain = &base_cmd;
        run_lock.store(false, std::sync::atomic::Ordering::SeqCst);

        // Drain queued messages via spawn_container_turn so the container
        // context (cm, container_name, base_cmd, container_env) is preserved.
        // spawn_turn has no container awareness and would spawn an empty command
        // on the host, silently losing the queued message.
        let next_config = {
            let mut inner = inner_arc.lock().unwrap();
            inner.pending_messages.pop_front()
        };
        if let Some(ctrl) = self_ref_done.upgrade() {
            ctrl.start_queued(
                next_config,
                |cfg| {
                    tracing::info!(block_id = %block_id, "draining queued container message via spawn_container_turn");
                    ctrl.spawn_container_turn(cm_for_drain.clone(), container_name_for_drain.clone(), base_cmd_for_drain.clone(), cfg)
                },
                |e| {
                    tracing::warn!(error = %e, "failed to spawn queued container turn");
                    SubprocessController::publish_queued_spawn_error(block_id, e, broker, filestore, mstore);
                },
            );
        }
    }
}


/// A missing sign-in as the pane's last failure.
fn sign_in_failure(message: &str) -> crate::agents::failure::AgentFailure {
    crate::agents::failure::AgentFailure {
        code: crate::agents::failure::FailureClass::Auth,
        title: "Not signed in".to_string(),
        detail: message.to_string(),
        exit_code: None,
        signal: None,
        stderr_tail: String::new(),
        retryable: false,
        resets_at_ms: None,
        limit_window: None,
        holder_block_id: None,
    }
}

/// Whether the daemon's answer says the exec does not exist (it, or its container, is gone): the one answer that ends the wait.
fn exec_is_gone(e: &ContainerError) -> bool {
    matches!(e, ContainerError::Docker(bollard::errors::Error::DockerResponseServerError { status_code: 404, .. }))
}
