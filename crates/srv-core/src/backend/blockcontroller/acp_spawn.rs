// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The steps of [`AcpController::spawn_process`], one function each, in the order they ran: launch
//! the child, drain its stderr, mark it running, start the stdin writer, the stdout reader and the
//! process waiter, then send `initialize`. Moved out of `spawn_process` without a change in
//! behaviour.

use crate::backend::local_models::model_is_local;
use super::*;
use crate::backend::harness_options;

/// The stdout reader task's captures, and the handling of one line of the agent's output.
struct AcpStdoutReader {
    block_id_stdout: String,
    broker_clone: Option<Arc<mps::Broker>>,
    filestore_clone: Option<Arc<FileStore>>,
    inner_clone: Arc<Mutex<AcpInner>>,
    health_clone: Arc<TurnActivityTracker>,
    rpc_id_clone: Arc<AtomicU64>,
    outstanding_prompt_ids_clone: Arc<Mutex<HashSet<u64>>>,
    /// The outstanding prompts srv asked `session/cancel` for: their `cancelled` answer is srv's doing.
    srv_cancelled_prompts_clone: Arc<Mutex<HashSet<u64>>>,
    mstore_clone: Option<Arc<Store>>,
    /// The Vault's store: the DeepSeek key a harness signs in with is read from it (`dsh_key`).
    identity_store_clone: Option<Arc<Store>>,
    event_bus_clone: Option<Arc<EventBus>>,
    global_output_zone: Option<String>,
    /// What the brakes have seen of this process's output.
    watch: Arc<Mutex<Brakes>>,
}

/// The agent's context size, in tokens, at which its leader is told how much each call now reads. Once per level and process.
const CONTEXT_NOTICES: [u64; 2] = [300_000, 600_000];

/// The brakes' state for one ACP process (`docs/specs/SPEC_ROUTE_AGENT_BRAKES_2026_11_10.md` sections 5 and 12).
#[derive(Default)]
struct Brakes {
    loop_guard: crate::agents::loop_guard::LoopGuard,
    /// The guard ended this turn with `session/cancel`; it sees the turn's end before it looks again.
    ended_by_guard: bool,
    /// How many of [`CONTEXT_NOTICES`] the leader has been told.
    context_told: usize,
    /// What the agent has said so far this turn, kept only while it is short (`acp_quota`): a harness that shows the gateway's
    /// refusal as its reply ends the turn as an answered one, and the reply is all there is to tell it by.
    reply: String,
    /// How many times this turn was sent again because the provider said it was busy (`acp_busy`); 0 once a turn works.
    busy_attempts: usize,
    /// This turn was moved to the fallback model: it is not moved again, so its ladder is started again once at most.
    busy_moved: bool,
}

impl Brakes {
    /// The turn's busy ladder is over: the next one has all its waits and may move the model.
    fn end_busy_turn(&mut self) {
        self.busy_attempts = 0;
        self.busy_moved = false;
    }
}

/// What one line of output turned out to be, for how it is written to the pane.
#[derive(Default)]
struct LineState {
    /// A failed `session/load` the handshake recovers from (it opens a new session): not shown,
    /// or the pane reads it as an error that ended a turn.
    recovered_error: bool,
    /// A line the agent sends while it replays a loaded session.
    replaying: bool,
    /// An error that ended the turn: a turn end follows it, since the error itself doesn't say
    /// whether other prompts are still running.
    turn_ended_by_error: bool,
    /// The line answered the last prompt still running: the turn is over. A rejected steering prompt sent while an
    /// earlier one runs is an answer too, but the turn goes on.
    turn_over: bool,
    /// The reply to a prompt a newer message replaced (`AcpController::replace_unanswered`): not shown, or the pane reads
    /// its `cancelled` as the end of the turn the replacement is still running.
    replaced_reply: bool,
    /// The resolved prompt was cancelled by srv (user Stop or loop guard): its error answer is not a failure to report.
    srv_cancelled: bool,
    /// The line answered an outstanding `session/prompt` (not a handshake step or config switch).
    prompt_resolved: bool,
    /// srv is waiting to resend this busy prompt itself (`Busy::Retrying`): do not write `TURN_ENDED_BY_ERROR` so the
    /// pane does not show "Failed" during the wait.
    busy_retrying: bool,
    /// A queued prompt was flushed as this turn ended and is already in flight: do not publish a live failure or write
    /// `TURN_ENDED_BY_ERROR` for the old turn over the running new one.
    next_in_flight: bool,
    /// The resolved prompt carried `/compact` (auto or manual) and failed: do not publish `AgentFailed` (which would
    /// arm auto-retry and resend the already-completed last user message).
    compaction_failed: bool,
    /// A non-prompt JSON-RPC error on an idle pane (e.g. a refused `session/set_config_option`): its error text is
    /// shown, so follow it with `NON_TURN_ERROR_END` to close the text run and settle the pane back to Idle.
    non_turn_error: bool,
}

/// Whether a line answers a prompt srv cancelled while a different prompt is still outstanding: the replaced prompt's reply.
/// One that answers the last prompt running is the turn's end and is shown: the loop guard's cancel leaves its prompt in
/// `outstanding` until this reply resolves it, so the replying id itself does not count as another prompt.
fn replaced_prompt_reply(json: &serde_json::Value, srv_cancelled: &HashSet<u64>, outstanding: &HashSet<u64>) -> bool {
    let is_reply = json.get("result").is_some() || json.get("error").is_some();
    let Some(id) = json.get("id").and_then(|v| v.as_u64()) else { return false };
    is_reply && srv_cancelled.contains(&id) && outstanding.iter().any(|other| *other != id)
}

/// The agent's process, on whichever side of Docker it runs: the three pipes of either are read and written by the same
/// controller code, and the waiter ends either the same way (`SPEC_ACP_AGENTS_IN_CONTAINERS_2026_12_09.md` section 3).
pub(super) enum AcpProcess {
    /// A child of srv, in the block's process tracker.
    Host(tokio::process::Child),
    /// One long-lived exec in the agent's container (`container::acp_channel`), started by `acp_container`.
    Container(crate::backend::container::acp_channel::ContainerAcpProcess),
}

impl AcpProcess {
    /// The pid whose descendants are ended with it: a host process's own; a container's is not a pid of this machine.
    fn root_pid(&self) -> Option<u32> {
        match self {
            AcpProcess::Host(child) => child.id(),
            AcpProcess::Container(_) => None,
        }
    }

    /// Ends the process and what it started.
    async fn kill(&mut self) {
        match self {
            AcpProcess::Host(child) => {
                let _ = agentmux_common::process::kill_child_and_group(child).await;
            }
            AcpProcess::Container(process) => process.kill().await,
        }
    }

    /// Waits for the process to end.
    async fn wait(&mut self) -> AcpExit {
        match self {
            AcpProcess::Host(child) => match child.wait().await {
                Ok(status) => AcpExit { code: status.code().unwrap_or(-1), signal: core::exit_signal(&status), reason: None },
                Err(_) => AcpExit { code: -1, signal: None, reason: None },
            },
            AcpProcess::Container(process) => {
                let exit = process.wait().await;
                AcpExit { code: exit.code, signal: None, reason: exit.reason }
            }
        }
    }
}

/// How a harness's process ended.
struct AcpExit {
    /// `-1` when none was reported.
    code: i32,
    /// The signal that ended it, for a process of this machine.
    signal: Option<i32>,
    /// Why, when the code alone does not say it.
    reason: Option<String>,
}

/// How long an exit waits for the last lines the harness wrote: something it started can hold its output open.
const LAST_LINES_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// What ends with a harness's process, whichever way it ended. The controller can be used again for the next process with this
/// same set of prompts: one left in it would never be answered, and no later turn would be seen to end.
fn settle_prompts(block_id: &str, outstanding: &Mutex<HashSet<u64>>, broker: Option<&mps::Broker>, exit_code: i32) {
    outstanding.lock().unwrap().clear();
    // A compaction in progress died with the process: nothing will end its turn.
    crate::backend::context_reading::cancel_acp_compaction(block_id);
    if let Some(broker) = broker {
        let status = agent_runtime_status(block_id, 0, STATUS_DONE, exit_code, false);
        super::super::publish_controller_status(broker, &status);
    }
}

impl AcpController {
    /// Start the child with its three pipes; it is in the block's process tracker before it runs.
    pub(super) fn launch_child(
        &self,
        cli_command: &str,
        cli_args: &[String],
        working_dir: &str,
        env_vars: &HashMap<String, String>,
    ) -> Result<(tokio::process::Child, u32), String> {
        let mut cmd = crate::backend::pane_env::make_cli_cmd(cli_command);
        cmd.args(cli_args);

        core::apply_working_dir(&mut cmd, &self.block_id, working_dir, env_vars);
        // Identity M4a: record what this process is actually given.
        crate::backend::identity_spawn::record_process_spawn(
            &self.block_id,
            crate::backend::identity_spawn::SpawnPath::Acp,
            env_vars,
        );
        crate::backend::blockcontroller::launch_note::note(&self.block_id, &self.mstore, env_vars, working_dir);
        // On Windows: suppress console-window allocation. Without CREATE_NO_WINDOW,
        // node.exe spawned from a windowless sidecar may try to create/attach to a
        // console, causing stdout to go to that console rather than the pipe.
        #[cfg(windows)]
        {
            cmd.no_window();
        }

        cmd.stdin(std::process::Stdio::piped());
        cmd.stdout(std::process::Stdio::piped());
        cmd.stderr(std::process::Stdio::piped());

        // In the block's tracker before it runs (`spawn_tracked`); closes the
        // Process Broker Phase B gap for ACP agent panes
        // (SPEC_PROCESS_BROKER_PHASE_B_SHELL_ACP_REGISTRATION_2026_07_31.md).
        let child = crate::backend::process_tracker::registry::spawn_tracked(&self.block_id, &mut cmd, crate::backend::process_tracker::registry::Join::Agent).map_err(|e| {
            tracing::error!(block_id = %self.block_id, error = %e, "ACP process spawn failed");
            format!("failed to spawn ACP process: {e}")
        })?;

        let pid = child.id().unwrap_or(0);

        tracing::info!(
            block_id = %self.block_id,
            pid = pid,
            cmd = %cli_command,
            args = ?cli_args,
            "ACP agent process spawned"
        );
        Ok((child, pid))
    }

    /// Drain stderr with explicit error/EOF logging.
    pub(super) fn spawn_stderr_drain<R: tokio::io::AsyncRead + Send + Unpin + 'static>(&self, stderr_pipe: R) {
        let block_id_stderr = self.block_id.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(stderr_pipe).lines();
            loop {
                match reader.next_line().await {
                    Err(e) => {
                        tracing::warn!(block_id = %block_id_stderr, error = %e, "ACP stderr read error");
                        break;
                    }
                    Ok(None) => break,
                    Ok(Some(line)) => {
                        if !line.trim().is_empty() {
                            crate::backend::blockcontroller::stderr_log::log_stderr_line(&block_id_stderr, "ACP agent", &line, true);
                        }
                    }
                }
            }
        });
    }

    /// Mark the process running and open the stdin channel; returns its receiving end.
    pub(super) fn register_running(&self, pid: u32, kill_tx: tokio::sync::oneshot::Sender<bool>) -> mpsc::Receiver<String> {
        let (msg_tx, msg_rx) = mpsc::channel::<String>(32);

        {
            let mut inner = self.inner.lock().unwrap();
            inner.current_pid = Some(pid);
            inner.kill_tx = Some(kill_tx);
            inner.stdin_tx = Some(msg_tx.clone());
            Self::set_status(&mut inner, STATUS_RUNNING);
        }
        self.health_monitor.note_spawned();
        self.publish_status();
        msg_rx
    }

    pub(super) fn spawn_stdin_writer<W: tokio::io::AsyncWrite + Send + Unpin + 'static>(&self, stdin: W, mut msg_rx: mpsc::Receiver<String>) {
        let block_id_stdin = self.block_id.clone();
        tokio::spawn(async move {
            let mut stdin = tokio::io::BufWriter::new(stdin);
            while let Some(line) = msg_rx.recv().await {
                if let Err(e) = stdin.write_all(line.as_bytes()).await {
                    tracing::error!(block_id = %block_id_stdin, error = %e, "ACP stdin write error");
                    break;
                }
                if let Err(e) = stdin.write_all(b"\n").await {
                    tracing::error!(block_id = %block_id_stdin, error = %e, "ACP stdin newline error");
                    break;
                }
                if let Err(e) = stdin.flush().await {
                    tracing::error!(block_id = %block_id_stdin, error = %e, "ACP stdin flush error");
                    break;
                }
            }
        });
    }

    /// Reads NDJSON lines from the agent and broadcasts them via MPS.
    pub(super) fn spawn_stdout_reader<R: tokio::io::AsyncRead + Send + Unpin + 'static>(&self, stdout: R) -> tokio::task::JoinHandle<()> {
        let block_id_stdout = self.block_id.clone();
        let broker_clone = self.broker.clone();
        let filestore_clone = self.filestore.clone();
        let inner_clone = self.inner.clone();
        let health_clone = self.health_monitor.clone();
        let rpc_id_clone = self.next_rpc_id.clone();
        let outstanding_prompt_ids_clone = self.outstanding_prompt_ids.clone();
        let srv_cancelled_prompts_clone = self.srv_cancelled_prompts.clone();
        let mstore_clone = self.mstore.clone();
        let event_bus_clone = self.event_bus.clone();
        // Resolve the agent's GLOBAL transcript zone once (see persistent/spawn.rs).
        let global_output_zone =
            crate::backend::transcript::append::resolve_global_output_zone(&self.mstore, &self.block_id);
        let reader_state = AcpStdoutReader {
            block_id_stdout,
            broker_clone,
            filestore_clone,
            inner_clone,
            health_clone,
            rpc_id_clone,
            outstanding_prompt_ids_clone,
            srv_cancelled_prompts_clone,
            mstore_clone,
            identity_store_clone: self.identity_store.clone(),
            event_bus_clone,
            global_output_zone,
            watch: Default::default(),
        };
        tokio::spawn(async move {
            let mut reader = BufReader::new(stdout).lines();
            tracing::info!(block_id = %reader_state.block_id_stdout, "ACP stdout_reader started");

            loop {
                let line = match reader.next_line().await {
                    Err(e) => {
                        tracing::warn!(block_id = %reader_state.block_id_stdout, error = %e, "ACP stdout read error");
                        break;
                    }
                    Ok(None) => {
                        tracing::info!(block_id = %reader_state.block_id_stdout, "ACP stdout EOF");
                        break;
                    }
                    Ok(Some(l)) => l,
                };
                reader_state.handle_line(line);
            }
        })
    }

    pub(super) fn spawn_process_waiter(&self, process: AcpProcess, stdout_reader: tokio::task::JoinHandle<()>, kill_rx: tokio::sync::oneshot::Receiver<bool>) {
        let generation = self.begin_process();
        self.wait_for_process(generation, process, stdout_reader, kill_rx);
    }

    /// The waiter of the process that began `generation` (`begin_process`), whose output `stdout_reader` reads.
    pub(super) fn wait_for_process(
        &self,
        generation: u64,
        mut process: AcpProcess,
        stdout_reader: tokio::task::JoinHandle<()>,
        kill_rx: tokio::sync::oneshot::Receiver<bool>,
    ) {
        let block_id_wait = self.block_id.clone();
        let inner_wait = self.inner.clone();
        let broker_wait = self.broker.clone();
        let health_wait = self.health_monitor.clone();
        let (filestore_wait, mstore_wait, event_bus_wait) = (self.filestore.clone(), self.mstore.clone(), self.event_bus.clone());
        let outstanding_prompt_ids_wait = self.outstanding_prompt_ids.clone();
        let root_pid = process.root_pid();
        // The Vertex token endpoint made for the launch this process is: its exit ends that one, never a later launch's.
        let vertex_run = self.inner.lock().unwrap().agy_vertex.as_ref().map(|r| r.id());
        tokio::spawn(async move {
            tokio::select! {
                _ = kill_rx => {
                    process.kill().await;
                    tracing::info!(block_id = %block_id_wait, "ACP process killed");
                    reap_children_of(&block_id_wait, root_pid);

                    let mut inner = inner_wait.lock().unwrap();
                    if inner.generation != generation {
                        // A newer process owns the controller now.
                        return;
                    }
                    inner.stdin_tx = None;
                    inner.current_pid = None;
                    inner.option_switches.clear();
                    if inner.agy_vertex.as_ref().map(|r| r.id()) == vertex_run {
                        inner.agy_vertex = None;
                    }
                    let (reservations, vertex_usage) = take_open_vertex_prompts(&mut inner);
                    AcpController::set_status(&mut inner, STATUS_DONE);
                    drop(inner);
                    settle_vertex_reservations(reservations, vertex_usage);
                    health_wait.set_active_turn(false);
                    settle_prompts(&block_id_wait, &outstanding_prompt_ids_wait, broker_wait.as_deref(), -1);
                }
                AcpExit { code: exit_code, signal, reason } = process.wait() => {
                    tracing::info!(
                        block_id = %block_id_wait,
                        exit_code = exit_code,
                        signal = signal,
                        reason = reason.as_deref().unwrap_or(""),
                        "ACP process exited"
                    );
                    reap_children_of(&block_id_wait, root_pid);
                    // The end of the process can be seen before its last lines are read, and the answer to the prompt be among them.
                    if health_wait.is_active_turn() {
                        let _ = tokio::time::timeout(LAST_LINES_WAIT, stdout_reader).await;
                    }
                    let mut inner = inner_wait.lock().unwrap();
                    if inner.generation != generation {
                        // A newer process owns the controller now.
                        return;
                    }
                    inner.proc_exit_code = exit_code;
                    inner.stdin_tx = None;
                    inner.option_switches.clear();
                    // The Vertex token endpoint serves only while the harness lives.
                    if inner.agy_vertex.as_ref().map(|r| r.id()) == vertex_run {
                        inner.agy_vertex = None;
                    }
                    let (reservations, vertex_usage) = take_open_vertex_prompts(&mut inner);
                    AcpController::set_status(&mut inner, STATUS_DONE);
                    // A stop takes the kill channel; the harness can still end by itself before the kill reaches it.
                    let stop_asked = inner.kill_tx.is_none();
                    let in_container = inner.in_container;
                    drop(inner);
                    settle_vertex_reservations(reservations, vertex_usage);

                    let turn_was_active = health_wait.is_active_turn();
                    if turn_was_active && !stop_asked {
                        // The failure first: whoever reacts to the turn's end reads it from the block.
                        let failure = crate::agents::failure::classify_cut_off(exit_code, signal, reason.as_deref().unwrap_or(""));
                        super::super::persistent::surface_failure(&block_id_wait, &failure, broker_wait.as_deref(), &mstore_wait, &event_bus_wait);
                        health_wait.set_exited(exit_code);
                    } else {
                        health_wait.set_active_turn(false);
                    }
                    settle_prompts(&block_id_wait, &outstanding_prompt_ids_wait, broker_wait.as_deref(), exit_code);
                    // A harness in a container says why it ended; one on this computer is seen by its exit code.
                    if in_container {
                        let end = super::container_start::HarnessEnd { code: exit_code, reason: reason.as_deref(), turn_was_active };
                        end.note_in_pane(&block_id_wait, broker_wait.as_ref(), filestore_wait.as_ref(), &mstore_wait);
                    }
                }
            }
        });
    }

    /// ACP v1 handshake: `initialize` only. Its result decides between
    /// `session/new` and `session/load`; the stdout reader sends that.
    pub(super) fn send_initialize(&self, working_dir: &str) {
        self.send_initialize_at(session_cwd(working_dir));
    }

    /// [`send_initialize`](Self::send_initialize) for a session whose folder is `cwd` as the harness sees it.
    pub(super) fn send_initialize_at(&self, cwd: String) {
        let init_id = self.next_id();
        let init_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": init_id,
            "method": "initialize",
            "params": initialize_params(),
        })
        .to_string();
        let mut inner = self.inner.lock().unwrap();
        inner.init_request_id = Some(init_id);
        inner.session_cwd = cwd;
        if let Some(ref tx) = inner.stdin_tx {
            if tx.try_send(init_req).is_err() {
                tracing::error!(block_id = %self.block_id, "[acp] initialize dropped — channel full or closed; agent will not start");
            }
        }
    }
}

/// Ends what the harness `root_pid` left running in the pane's process tree (its runner workers, shells and MCP servers). On
/// Windows killing a process does not end its children, so a stopped harness's tree would otherwise stay until the pane's
/// job closed, held in memory and counted under the agent. Only descendants of that harness's pid are touched, so a harness
/// started since is not.
fn reap_children_of(block_id: &str, root_pid: Option<u32>) {
    let (Some(root), Some(registry)) = (root_pid, crate::backend::process_tracker::registry::global()) else { return };
    let leftovers = registry.descendants_of_pid(block_id, root);
    let ended = leftovers.iter().filter(|pid| registry.kill_pid(block_id, **pid)).count();
    if !leftovers.is_empty() {
        tracing::info!(block_id, root, left = leftovers.len(), ended, "ACP: ended what the stopped harness left running");
    }
}

impl AcpStdoutReader {
    fn handle_line(&self, line: String) {
        if line.is_empty() {
            return;
        }
        self.health_clone.note_output();
        let mut state = LineState::default();
        // Parse as JSON to check for session/update notifications
        if let Ok(json) = serde_json::from_str::<serde_json::Value>(&line) {
            self.reply_to_agent_request(&json);
            if super::super::first_answer_watch::is_answer(&json) && !self.answers_a_prompt_srv_cancelled(&json) {
                self.health_clone.note_answer();
            }
            let loaded = self.advance_handshake(&json, &mut state);
            self.on_session(&json, loaded);
            // Before the prompt is resolved: that takes its id out of the set.
            // The locks are taken in the order every other place takes them: outstanding, then the cancelled set.
            state.replaced_reply = {
                let outstanding = self.outstanding_prompt_ids_clone.lock().unwrap();
                let cancelled = self.srv_cancelled_prompts_clone.lock().unwrap();
                replaced_prompt_reply(&json, &cancelled, &outstanding)
            };
            self.on_prompt_resolved(&json, &mut state);
            self.note_provider_limit(&json, &mut state);
            self.note_missing_dsh_key(&json, &state);
            // What the harness can do is not history: its commands count while it replays a session it loads.
            self.watch_commands(&json);
            if !state.replaying && !state.recovered_error {
                self.watch_for_loops(&json, &state);
                self.watch_context(&json);
            }
        }

        self.append_line(&line, &state);
    }

    /// Feeds the line to the loop guard and ends the turn with `session/cancel` when it says the agent is stuck (the same
    /// brake the Claude controller has: `blockcontroller/loop_stop.rs`).
    fn watch_for_loops(&self, json: &serde_json::Value, state: &LineState) {
        let mut brakes = self.watch.lock().unwrap();
        let is_answer = json.get("id").is_some() && (json.pointer("/result/stopReason").is_some() || json.get("error").is_some());
        if is_answer {
            // Only the answer to the last prompt running ends the turn: the guard's count and its cancel survive a
            // steering prompt the agent rejects while an earlier one goes on.
            if state.turn_over {
                brakes.loop_guard.observe_acp(json);
                brakes.ended_by_guard = false;
            }
            return;
        }
        if brakes.ended_by_guard {
            return;
        }
        if let Some(stuck) = brakes.loop_guard.observe_acp(json) {
            brakes.ended_by_guard = self.cancel_turn();
            if brakes.ended_by_guard {
                crate::backend::blockcontroller::loop_stop::after_ending(&self.block_id_stdout, self.mstore_clone.as_ref(), &stuck);
            }
        }
    }

    /// Whether the line is the answer (`cancelled`) to a prompt srv itself asked to cancel: that is not the harness answering.
    fn answers_a_prompt_srv_cancelled(&self, json: &serde_json::Value) -> bool {
        json.get("id").and_then(|v| v.as_u64()).is_some_and(|id| self.srv_cancelled_prompts_clone.lock().unwrap().contains(&id))
    }

    /// `session/cancel` for the open session. `false` when there is none or the agent's stdin is gone or full.
    fn cancel_turn(&self) -> bool {
        let mut inner = self.inner_clone.lock().unwrap();
        // A stopped turn is not sent again after a busy wait (`acp_busy`).
        inner.last_prompt = None;
        let (Some(tx), Some(session_id)) = (inner.stdin_tx.as_ref(), inner.session_id.as_ref()) else { return false };
        let cancel = serde_json::json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": session_id } });
        if tx.try_send(cancel.to_string()).is_err() {
            return false;
        }
        // srv asked for this cancel: the answers' `cancelled` is not the harness aborting mid-task.
        let outstanding = self.outstanding_prompt_ids_clone.lock().unwrap();
        self.srv_cancelled_prompts_clone.lock().unwrap().extend(outstanding.iter().copied());
        true
    }

    /// The commands the agent announces (`available_commands_update`): compaction is offered when `compact` is one.
    fn watch_commands(&self, json: &serde_json::Value) {
        let Some(update) = json.pointer("/params/update").filter(|u| u.get("sessionUpdate").and_then(|k| k.as_str()) == Some("available_commands_update")) else { return };
        let commands = update.get("availableCommands").and_then(|c| c.as_array()).map(|list| {
            list.iter()
                .filter_map(|c| {
                    let name = c.get("name").and_then(|n| n.as_str())?.trim_start_matches('/').to_string();
                    Some(AnnouncedCommand { name, takes_input: c.get("input").is_some_and(|i| !i.is_null()) })
                })
                .collect::<Vec<_>>()
        });
        self.inner_clone.lock().unwrap().announced_commands = Some(commands.unwrap_or_default());
        let offers = self.offers_compaction();
        crate::backend::context_reading::note_acp_commands(&self.block_id_stdout, offers);
    }

    /// Whether this agent offers compaction: it has announced a `compact` command.
    fn offers_compaction(&self) -> bool {
        self.inner_clone.lock().unwrap().announced_commands.as_ref().is_some_and(|cmds| cmds.iter().any(|c| c.name == "compact"))
    }

    /// The agent's `usage_update` says how much its conversation holds. An ACP harness has no knob AgentMux can set for
    /// it, so its leader is told, held and never waking it, when it passes a level.
    fn watch_context(&self, json: &serde_json::Value) {
        let Some(update) = json.pointer("/params/update").filter(|u| u.get("sessionUpdate").and_then(|k| k.as_str()) == Some("usage_update")) else { return };
        if let Some(usage) = crate::backend::agy_vertex::usage::turn_usage(update) {
            self.inner_clone.lock().unwrap().vertex_last_usage = Some(usage);
        }
        let Some(used) = update.get("used").and_then(|u| u.as_u64()) else { return };
        crate::backend::context_reading::observe_acp(&self.block_id_stdout, used, update.get("size").and_then(|s| s.as_u64()));
        let level = CONTEXT_NOTICES.iter().filter(|at| used >= **at).count();
        {
            let mut brakes = self.watch.lock().unwrap();
            if level <= brakes.context_told {
                return;
            }
            brakes.context_told = level;
        }
        let Some(mstore) = self.mstore_clone.clone() else { return };
        let (block_id, size) = (self.block_id_stdout.clone(), update.get("size").and_then(|s| s.as_u64()));
        tokio::task::spawn_blocking(move || {
            let Some(agent) = crate::identity::resolver::block_agent_id(&mstore, &block_id) else { return };
            let name = mstore.agent_def_get(&agent).ok().flatten().map(|d| d.name).unwrap_or_else(|| agent.clone());
            let window = size.map(|s| format!(" of its {}K window", s / 1000)).unwrap_or_default();
            let note = format!("{name}'s conversation holds {}K tokens{window}; every call reads all of it. The agent is told at its turn ends.", used / 1000);
            crate::backend::worker_notes::tell_leader_held(&mstore, &agent, &note, &format!("acp-context-{block_id}"));
        });
    }

    fn reply_to_agent_request(&self, json: &serde_json::Value) {
        // A request from the agent (permission, fs, terminal):
        // answer it, or the agent waits forever.
        if let Some(reply) = reply_to_agent_request(json) {
            let inner = self.inner_clone.lock().unwrap();
            if let Some(ref tx) = inner.stdin_tx {
                if tx.try_send(reply.to_string()).is_err() {
                    tracing::warn!(block_id = %self.block_id_stdout, "[acp] reply to an agent request dropped — channel full or closed");
                }
            }
        }
    }

    /// A handshake step was refused (`initialize`, `session/new`, `authenticate`): no session will open,
    /// so the queued prompt can't run, and the refusal is the turn's end.
    fn refuse_handshake(inner: &mut AcpInner, state: &mut LineState) {
        inner.pending_prompt = None;
        inner.pending_failed_write = false;
        inner.session_failed = true;
        state.turn_ended_by_error = true;
    }

    /// Handshake: `initialize` answered → open or load the session; a failed `session/load` → open
    /// a new one. Returns the session a successful `session/load` loaded.
    fn advance_handshake(&self, json: &serde_json::Value, state: &mut LineState) -> Option<String> {
        // A loaded session's result carries no id: it is the one we asked for.
        let msg_id = json.get("id").and_then(|v| v.as_u64());
        let mut loaded: Option<String> = None;
        {
            let mut inner = self.inner_clone.lock().unwrap();
            let is = |id: Option<u64>| msg_id.is_some() && msg_id == id;
            state.replaying = is_session_replay(inner.loading_session.is_some(), is(inner.session_request_id));
            let next = if is(inner.init_request_id) && json.get("result").is_some() {
                inner.init_request_id = None;
                let can_load = json
                    .pointer("/result/agentCapabilities/loadSession")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                // dsh offers `session/resume` (sessionCapabilities.resume, an object or true) and no load.
                let can_resume = json
                    .pointer("/result/agentCapabilities/sessionCapabilities/resume")
                    .is_some_and(|v| !v.is_null() && v.as_bool() != Some(false));
                let restore = SessionRestore::of(can_load, can_resume);
                let takes = |t: &str| {
                    json.pointer(&format!("/result/agentCapabilities/mcpCapabilities/{t}"))
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                };
                let in_container = inner.in_container;
                let env = &inner.mcp_env;
                let lookup = |k: &str| env.get(k).cloned().or_else(|| if in_container { None } else { std::env::var(k).ok() });
                let servers = inner.mcp_json.as_deref().map_or_else(Vec::new, |raw| {
                    let (http, sse) = (takes("http"), takes("sse"));
                    let path = env.get("PATH").map(String::as_str);
                    let resolve = |c: &str| super::super::acp_mcp::resolve_session_command(c, path, in_container);
                    let mut servers = super::super::acp_mcp::acp_mcp_servers(raw, http, sse, resolve, lookup);
                    // dsh starts the MCP server with only the env listed here, not the agent's own.
                    super::super::acp_mcp::carry_agentmux_env(&mut servers, env);
                    servers
                });
                inner.mcp_servers = servers;
                let resume = inner.resume_session_id.clone();
                let loading = if restore != SessionRestore::No { resume.clone() } else { None };
                let req = session_request(resume.as_deref(), restore, &inner.session_cwd, &inner.mcp_servers);
                // An agent on Application Default Credentials signs in first: its session request waits for the answer.
                match super::super::acp_auth::authenticate_method(&inner.mcp_env) {
                    Some(method) => {
                        self.send_authenticate(&mut inner, method, (req, loading));
                        None
                    }
                    None => Some((req, loading)),
                }
            } else if is(inner.authenticate_request_id) {
                inner.authenticate_request_id = None;
                let held = inner.after_authenticate.take();
                if json.get("result").is_some() {
                    held
                } else {
                    // Refused (no credentials found): no session will open, as when `session/new` is refused.
                    Self::refuse_handshake(&mut inner, state);
                    None
                }
            } else if is(inner.session_request_id) && json.get("error").is_some() && inner.loading_session.is_some() {
                inner.loading_session = None;
                state.recovered_error = true;
                Some((session_request(None, SessionRestore::No, &inner.session_cwd, &inner.mcp_servers), None))
            } else {
                None
            };
            if is(inner.session_request_id) && json.get("result").is_some() {
                loaded = inner.loading_session.take();
            }
            if next.is_none() && is(inner.init_request_id) && json.get("error").is_some() {
                // initialize refused (an unsupported protocol version): no session will ever open.
                inner.init_request_id = None;
                Self::refuse_handshake(&mut inner, state);
            }
            if next.is_none() && is(inner.session_request_id) && json.get("error").is_some() {
                // session/new refused (pi: "Authentication required"): the queued prompt can't run.
                Self::refuse_handshake(&mut inner, state);
            }
            if let Some(((method, params), loading)) = next {
                let id = self.rpc_id_clone.fetch_add(1, Ordering::Relaxed);
                inner.session_request_id = Some(id);
                inner.loading_session = loading;
                let req = serde_json::json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string();
                if let Some(ref tx) = inner.stdin_tx {
                    if tx.try_send(req).is_err() {
                        tracing::error!(block_id = %self.block_id_stdout, method, "[acp] session request dropped — channel full or closed; agent will not start");
                    }
                }
            }
        }
        loaded
    }

    /// Asks the agent to sign in with `method`, keeping `first` (its session request) for when it answers.
    fn send_authenticate(&self, inner: &mut AcpInner, method: &str, first: ((&'static str, serde_json::Value), Option<String>)) {
        let id = self.rpc_id_clone.fetch_add(1, Ordering::Relaxed);
        let (name, params) = super::super::acp_auth::authenticate_request(method);
        inner.authenticate_request_id = Some(id);
        inner.after_authenticate = Some(first);
        let req = serde_json::json!({ "jsonrpc": "2.0", "id": id, "method": name, "params": params }).to_string();
        if let Some(ref tx) = inner.stdin_tx {
            if tx.try_send(req).is_err() {
                tracing::error!(block_id = %self.block_id_stdout, "[acp] authenticate dropped — channel full or closed; agent will not start");
            }
        }
    }

    /// The provider of this reader's pane, from the store.
    fn pane_provider(&self) -> Option<String> {
        let block = self.mstore_clone.as_ref()?.get::<crate::backend::obj::Block>(&self.block_id_stdout).ok().flatten()?;
        Some(crate::backend::providers::resolve_provider_alias(&crate::backend::obj::meta_get_string(&block.meta, "agentProvider", "")).to_string())
    }

    /// Whether this reader's pane was launched on a model route.
    fn on_route(&self) -> bool {
        let block = self.mstore_clone.as_ref().and_then(|s| s.get::<crate::backend::obj::Block>(&self.block_id_stdout).ok().flatten());
        block.is_some_and(|b| crate::backend::model_gateway::launch::pane_on_route(&b.meta))
    }

    /// What a message says of the harness's model and effort (`session/new`, `session/load`, `session/resume`, a
    /// `config_option_update` or the answer to a switch): the model is the pane's, the models it lists are what its harness's
    /// menu offers, the pane carries what it runs and can take, and the answer to a switch ends that switch's wait. A session
    /// that has just opened is then moved to what the person picked for the pane.
    fn observe_harness_options(&self, json: &serde_json::Value, opened: Option<&str>) {
        let Some(options) = harness_options::options_in(json) else { return };
        let provider = self.pane_provider();
        if let Some(model) = provider.as_deref().and_then(|p| model_the_harness_reports(p, json)) {
            crate::backend::context_reading::observe_acp_model(&self.block_id_stdout, &model);
        } else {
            self.publish_effective(&options);
        }
        // On a route the harness lists the route's model, not its own: that list is not what its menu offers other agents.
        if let Some(provider) = provider.as_deref().filter(|_| !self.on_route()) {
            // Each sign-in keeps its own list: an agent on Vertex lists models another agy sign-in does not.
            let sign_in = harness_options::sign_in_of(provider, &self.inner_clone.lock().unwrap().mcp_env);
            harness_options::record_for(provider, sign_in, harness_options::catalog_models(json.get("result").or_else(|| json.get("params")).unwrap_or(json), &options));
        }
        self.write_pane_options(&options);
        self.inner_clone.lock().unwrap().harness = options.clone();
        if let Some(session) = opened {
            self.move_to_choice(session, &options);
        }
    }

    /// The model and effort the harness reports running, told to the Agents list and the pane's header as the CLI's own
    /// report (`effective`), which is what a harness's `configOptions` are.
    fn publish_effective(&self, options: &harness_options::Options) {
        let Some(broker) = self.broker_clone.as_ref() else { return };
        let model = options.model.as_ref().map(|m| m.current.clone());
        let effort = options.effort.as_ref().map(|e| e.current.clone());
        if model.is_none() && effort.is_none() {
            return;
        }
        let running = crate::backend::agent_runtime::SpawnRuntime { model: model.clone(), effort: effort.clone(), permission_mode: None };
        let effective = crate::backend::agent_runtime::EffectiveRuntime { model, effort };
        crate::backend::agent_runtime::publish_agent_runtime(broker, &self.block_id_stdout, Some(&running), false, Some(&effective));
    }

    /// Put what the harness runs (and the levels it takes) on the pane, for its model menu and header.
    fn write_pane_options(&self, options: &harness_options::Options) {
        let (Some(store), Some(bus)) = (self.mstore_clone.as_ref(), self.event_bus_clone.as_ref()) else { return };
        let mut update = crate::backend::obj::MetaMapType::new();
        update.insert(harness_options::META_KEY.to_string(), harness_options::pane_meta(options));
        let oref = format!("block:{}", self.block_id_stdout);
        match crate::backend::wcore::object_meta::update_object_meta(store, &oref, &update) {
            Ok(()) => core::broadcast_block_update(store, bus, &self.block_id_stdout),
            Err(e) => tracing::warn!(block_id = %self.block_id_stdout, error = %e, "could not put the harness's model on the pane"),
        }
    }

    /// A session just opened: switch it to the model and effort the person picked for the pane (`agent:harness-choice`), and
    /// to the model the pane's runtime names when the harness lists it (an agent created with a model picked).
    fn move_to_choice(&self, session: &str, options: &harness_options::Options) {
        let Some(block) = self.mstore_clone.as_ref().and_then(|s| s.get::<crate::backend::obj::Block>(&self.block_id_stdout).ok().flatten()) else { return };
        let mut choice = block.meta.get(harness_options::CHOICE_META_KEY).cloned().unwrap_or_else(|| serde_json::json!({}));
        if choice.get("model").is_none() {
            if let Some(model) = block.meta.get("agent:runtime").and_then(|r| r.get("model")).cloned() {
                choice["model"] = model;
            }
        }
        // On a route the model is the route's: a pick among the harness's own models does not apply to it. A harness that keeps
        // the model a session began with (Pi, resuming one from before the route) is moved to the route's.
        if crate::backend::model_gateway::launch::pane_on_route(&block.meta) {
            let route_model = block.meta.get(crate::backend::model_gateway::launch::BLOCK_META_KEY).and_then(|m| m.get("model")).and_then(|m| m.as_str());
            let in_menu = self.pane_provider().zip(route_model).and_then(|(provider, model)| crate::backend::model_gateway::launch::route_model_in_menu(&provider, model));
            if let Some(picked) = choice.as_object_mut() {
                picked.remove("model");
                if let Some(value) = in_menu {
                    picked.insert("model".to_string(), serde_json::json!(value));
                }
            }
        }
        let held = local_to_hosted_fallback(&choice, options);
        {
            let mut inner = self.inner_clone.lock().unwrap();
            if inner.stdin_tx.is_none() {
                return;
            }
            inner.pending_model_choice = held.clone();
        }
        self.write_model_choice(held.as_ref());
        // A model the harness does not list is never switched to: it runs its own instead. A local one the harness left
        // out (an Ollama one without its key) is held for the person to accept the hosted model (#49491); a hosted one is
        // named in a note rather than let it look like success.
        if held.is_some() {
            crate::backend::reactive::held_notes::forget_key(&self.block_id_stdout, MODEL_FALLBACK_NOTE_KEY);
        } else if let Some(text) = model_fallback_warning(&choice, options) {
            crate::backend::reactive::held_notes::hold(&self.block_id_stdout, MODEL_FALLBACK_NOTE_KEY, &text);
        } else {
            crate::backend::reactive::held_notes::forget_key(&self.block_id_stdout, MODEL_FALLBACK_NOTE_KEY);
        }
        let tx = self.inner_clone.lock().unwrap().stdin_tx.clone();
        let Some(tx) = tx else { return };
        for (config_id, value) in harness_options::switches_to_apply(options, Some(&choice)) {
            let id = self.rpc_id_clone.fetch_add(1, Ordering::Relaxed);
            let request = harness_options::switch_request(id, session, &config_id, &options.wire_value(&config_id, &value));
            // A model of the `models` block is answered with no options: the answer's handler shows the one it moved to.
            if config_id == harness_options::MODELS_BLOCK_ID {
                let (nobody, _) = tokio::sync::oneshot::channel();
                self.inner_clone.lock().unwrap().option_switches.insert(id, (nobody, Some(value.clone())));
            }
            if tx.try_send(request.to_string()).is_err() {
                self.inner_clone.lock().unwrap().option_switches.remove(&id);
                tracing::warn!(block_id = %self.block_id_stdout, "[acp] the picked model could not be sent — channel full or closed");
            }
        }
    }

    /// Publish a held local→hosted model choice on the pane, or clear it with `None`.
    fn write_model_choice(&self, choice: Option<&PendingModelChoice>) {
        publish_model_choice(self.mstore_clone.as_ref(), self.event_bus_clone.as_ref(), &self.block_id_stdout, choice);
    }

    /// The answer to a switch `switch_harness_option` sent: ends its wait, with the harness's own words when it refused.
    fn answer_option_switch(&self, json: &serde_json::Value) {
        let Some(id) = json.get("id").and_then(|v| v.as_u64()) else { return };
        let Some((waiting, moved_model)) = self.inner_clone.lock().unwrap().option_switches.remove(&id) else { return };
        let answer = match json.get("error") {
            Some(e) if !e.is_null() => Err(e.get("message").and_then(|m| m.as_str()).unwrap_or("the harness refused").to_string()),
            _ => Ok(()),
        };
        // A `session/set_model` answer is empty: the pane's model is what the switch asked for once the harness took it.
        if let (Ok(()), Some(model)) = (&answer, moved_model) {
            self.show_model_switched_to(model);
        }
        let _ = waiting.send(answer);
    }

    /// Show `model` as the one the harness runs after a `session/set_model` it took (its answer carries no options).
    fn show_model_switched_to(&self, model: String) {
        let options = {
            let mut inner = self.inner_clone.lock().unwrap();
            if let Some(select) = inner.harness.model.as_mut() {
                select.current = model;
            }
            inner.harness.clone()
        };
        self.publish_effective(&options);
        self.write_pane_options(&options);
    }

    fn on_session(&self, json: &serde_json::Value, loaded: Option<String>) {
        let session = json
            .pointer("/result/sessionId")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .or(loaded);
        // Its options first: whoever waits for a switch then sees the model the answer shows.
        self.observe_harness_options(json, session.as_deref());
        self.answer_option_switch(json);
        if let Some(sid_owned) = session {
            {
                let sid = sid_owned.as_str();
                {
                    let mut inner = self.inner_clone.lock().unwrap();
                    inner.session_id = Some(sid_owned.clone());
                    // Flush pending prompt now that session is ready.
                    self.flush_pending_prompt(&mut inner, sid);
                }
                tracing::info!(
                    block_id = %self.block_id_stdout,
                    session_id = %sid_owned,
                    "ACP session established"
                );
                // Persist to block metadata and broadcast so the frontend's
                // "My Agents" reattach path can read agent:sessionid from
                // block.meta. ACP previously captured the ID in memory only —
                // this mirrors the careful path from persistent/stdout_reader.rs /
                // subprocess/host_spawn.rs.
                core::persist_session_id(&self.block_id_stdout, &sid_owned, &self.mstore_clone, &self.event_bus_clone);
            }
        }
    }

    /// Send the prompt queued before the session was ready.
    fn flush_pending_prompt(&self, inner: &mut AcpInner, sid: &str) {
        // A first prompt held for the person's local→hosted model choice sends nothing until they answer (#49491).
        if inner.pending_model_choice.is_some() {
            return;
        }
        flush_held_prompt(
            &self.block_id_stdout,
            &self.rpc_id_clone,
            &self.outstanding_prompt_ids_clone,
            &self.health_clone,
            self.broker_clone.as_ref(),
            self.filestore_clone.as_ref(),
            self.global_output_zone.as_deref(),
            inner,
            sid,
        );
    }

    fn on_prompt_resolved(&self, json: &serde_json::Value, state: &mut LineState) {
        // A prompt is RESOLVED — one way or another — by either
        // a real `stopReason` completion or a JSON-RPC `error`
        // rejection (mid-turn prompt acceptance is agent-
        // dependent; some agents reject a steering prompt sent
        // while an earlier one is still being processed).
        // Either way, remove it from the outstanding set and
        // only declare the turn genuinely over once NOTHING is
        // left outstanding — never based on "was this the most
        // recently sent prompt," which breaks under steering:
        // an earlier prompt's completion can arrive after a
        // newer one was sent, or a newer prompt's rejection can
        // arrive after an earlier one already completed. codex
        // P2 on PR #2338 (twenty-seventh through thirtieth
        // re-reviews).
        let resolved_id = if json.get("id").is_some()
            && json.get("result").and_then(|r| r.get("stopReason")).is_some()
        {
            json.get("id").and_then(|v| v.as_u64())
        } else if json.get("id").is_some() && json.get("error").is_some() {
            json.get("id").and_then(|v| v.as_u64())
        } else {
            None
        };
        if let Some(resolved_id) = resolved_id {
            self.settle_resolved_vertex_booking(resolved_id, json);
            // srv's own cancel (the loop guard, a restart) answers `cancelled` too: that is not a
            // harness abort, so it is never recorded as a cancelled turn or resumed.
            let srv_cancelled = self.srv_cancelled_prompts_clone.lock().unwrap().remove(&resolved_id);
            state.srv_cancelled = srv_cancelled;
            let (was_prompt, turn_is_over) = {
                let mut outstanding = self.outstanding_prompt_ids_clone.lock().unwrap();
                let was_prompt = outstanding.contains(&resolved_id);
                (was_prompt, resolve_prompt_and_check_idle(&mut outstanding, resolved_id))
            };
            state.prompt_resolved = was_prompt;
            if was_prompt && turn_is_over && json.get("error").is_some() {
                state.turn_ended_by_error = true;
            } else if !was_prompt && turn_is_over && json.get("error").is_some() {
                state.non_turn_error = true;
            }
            state.turn_over = turn_is_over;
            if turn_is_over {
                // `cancelled` is a turn the harness aborted mid-way (a mid-turn abort, e.g. inside a
                // compaction), not one that finished: its turn is recorded as cancelled so the quiet
                // watch can say so and srv can resume it once, and it is not a clean turn for the
                // compaction/hint bookkeeping below.
                let cancelled = !srv_cancelled && json.pointer("/result/stopReason").and_then(|v| v.as_str()) == Some("cancelled");
                if cancelled {
                    self.health_clone.note_cancelled();
                }
                if self.answer_failed(json) {
                    self.health_clone.note_turn_failed();
                }
                self.health_clone.set_active_turn(false);
                // Publish turn_active: false now. Nothing else does for an ACP
                // controller until kill or exit, so wasTurnActive stays stuck and a
                // /login-deferred restart never runs (#2338).
                if let Some(ref broker) = self.broker_clone {
                    let status = {
                        let locked = self.inner_clone.lock().unwrap();
                        agent_runtime_status(
                            &self.block_id_stdout,
                            locked.status_version,
                            &locked.proc_status,
                            locked.proc_exit_code,
                            false,
                        )
                    };
                    super::super::publish_controller_status(broker, &status);
                }
                let unannounced = {
                    let inner = self.inner_clone.lock().unwrap();
                    inner.session_id.is_some() && inner.announced_commands.is_none()
                };
                if unannounced {
                    crate::backend::context_reading::note_acp_commands(&self.block_id_stdout, false);
                }
                let clean = json.get("error").is_none() && !cancelled;
                if let Some(note) = crate::backend::context_reading::acp_compaction_turn_ended(&self.block_id_stdout, resolved_id, clean) {
                    state.compaction_failed = true;
                    crate::backend::reactive::held_notes::hold(&self.block_id_stdout, crate::backend::context_reading::COMPACTION_NOTE_KEY, &note);
                }
                if clean {
                    crate::backend::context_reading::hold_hint_for_kind(&self.block_id_stdout, crate::backend::context_reading::HintFor::acp(self.offers_compaction()));
                    self.auto_compact_if_due();
                }
                self.flush_queued_prompt();
                state.next_in_flight = !self.outstanding_prompt_ids_clone.lock().unwrap().is_empty();
            }
        }
    }

    /// Settle or release the local Vertex spend reservation for a resolved prompt.
    fn settle_resolved_vertex_booking(&self, resolved_id: u64, json: &serde_json::Value) {
        let (reservation, last_usage) = super::take_resolved_booking(&mut self.inner_clone.lock().unwrap(), resolved_id);
        if let Some(reservation) = reservation {
            // What the answer says the turn used, else what its last `usage_update` said.
            let usage = vertex_turn_usage(json).or(last_usage);
            let busy_refusal = busy::busy_refusal(json, &self.watch.lock().unwrap().reply);
            // A turn that made calls and then met a busy answer spent those calls: only one that used nothing is released.
            if release_vertex_booking(busy_refusal, usage.as_ref()) {
                crate::backend::agy_vertex::spend::release_prompt(reservation);
            } else {
                crate::backend::agy_vertex::spend::settle_prompt(reservation, usage);
            }
        }
    }

    /// The turn is over: send the messages that arrived during it (`AcpController::submit_input` queues them in
    /// `pending_prompt`) as the next prompt. Left queued when the process is gone: the next start sends it.
    fn flush_queued_prompt(&self) {
        let mut inner = self.inner_clone.lock().unwrap();
        if inner.pending_prompt.is_none() || inner.stdin_tx.is_none() {
            return;
        }
        // A message that arrived after the turn ended started the next one and took the queue with it; if another
        // prompt is in flight now, what is queued waits for that turn's end.
        if !self.outstanding_prompt_ids_clone.lock().unwrap().is_empty() {
            return;
        }
        if let Some(sid) = inner.session_id.clone() {
            self.flush_pending_prompt(&mut inner, &sid);
        }
    }

    /// A clean turn ended over `agent:compactat` and the harness announced `compact`: send `/compact` once for this
    /// crossing, ahead of anything queued. A failed send leaves the crossing open for the next clean turn.
    fn auto_compact_if_due(&self) {
        if !self.offers_compaction() {
            return;
        }
        let at = crate::backend::providers::compact_at_setting();
        if !crate::backend::context_reading::acp_auto_compact_due(&self.block_id_stdout, at) {
            return;
        }
        self.send_auto_compact();
    }

    /// Write `/compact` as the next prompt, the same bookkeeping a manual compact uses. Returns whether it was written.
    fn send_auto_compact(&self) -> bool {
        let mut inner = self.inner_clone.lock().unwrap();
        let (Some(sid), Some(tx)) = (inner.session_id.clone(), inner.stdin_tx.clone()) else { return false };
        if !self.outstanding_prompt_ids_clone.lock().unwrap().is_empty() {
            return false;
        }
        let id = self.rpc_id_clone.fetch_add(1, Ordering::Relaxed);
        let reservation = match super::reserve_vertex_prompt(&inner, &self.block_id_stdout, "/compact") {
            Ok(reservation) => reservation,
            Err(error) => {
                tracing::debug!(block_id = %self.block_id_stdout, error = %error, "[acp] automatic compact blocked by Vertex spend guardrail");
                crate::backend::context_reading::cancel_acp_compaction(&self.block_id_stdout);
                return false;
            }
        };
        // `/compact` is not a turn to send again: the last prompt is the one before it.
        inner.last_prompt = None;
        if let Some(reservation) = reservation {
            super::register_vertex_reservation(&mut inner, id, reservation);
        }
        self.outstanding_prompt_ids_clone.lock().unwrap().insert(id);
        self.health_clone.mark_turn_active_returning_was_active();
        inner.hold_turn_gate();
        crate::backend::context_reading::begin_acp_compaction(&self.block_id_stdout);
        let req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "session/prompt",
            "params": prompt_params(&sid, "/compact"),
        })
        .to_string();
        if tx.try_send(req).is_err() {
            let now_empty = {
                let mut outstanding = self.outstanding_prompt_ids_clone.lock().unwrap();
                outstanding.remove(&id);
                outstanding.is_empty()
            };
            if now_empty {
                self.health_clone.set_active_turn(false);
                if let Some(ref broker) = self.broker_clone {
                    let status = agent_runtime_status(&self.block_id_stdout, inner.status_version, &inner.proc_status, inner.proc_exit_code, false);
                    super::super::publish_controller_status(broker, &status);
                }
            }
            if let Some(reservation) = inner.vertex_reservations.remove(&id) {
                crate::backend::agy_vertex::spend::release_prompt(reservation);
            }
            crate::backend::context_reading::cancel_acp_compaction(&self.block_id_stdout);
            return false;
        }
        crate::backend::context_reading::acp_compaction_carried_by(&self.block_id_stdout, id);
        crate::backend::context_reading::mark_acp_auto_compact_sent(&self.block_id_stdout);
        if let Some(ref broker) = self.broker_clone {
            let status = agent_runtime_status(&self.block_id_stdout, inner.status_version, &inner.proc_status, inner.proc_exit_code, true);
            super::super::publish_controller_status(broker, &status);
        }
        true
    }

    /// Persist + broadcast via the shared helper (same as subprocess/host_spawn.rs).
    fn append_line(&self, line: &str, state: &LineState) {
        if state.recovered_error {
            tracing::info!(block_id = %self.block_id_stdout, "[acp] session/load refused; opening a new session");
            super::super::tell_conversation_gone(&self.block_id_stdout);
        } else if state.replaying {
            // Earlier turns the agent replays while loading: the pane
            // already has them, and their tool-call ids would collide.
        } else if state.replaced_reply {
            // The cancelled prompt's reply: its turn is the one the replacement now runs.
        } else if let Some(ref broker) = self.broker_clone {
            // A busy warning that arrived as an ordinary reply (`stopReason: "end_turn"`) writes `ATTEMPT_RETRYING`
            // instead of the raw `end_turn` line so the pane stays on retrying instead of finalizing as "Worked".
            let line_to_write = if state.busy_retrying && !state.turn_ended_by_error { ATTEMPT_RETRYING } else { line };
            let line_with_newline = format!("{}\n", line_to_write);
            super::super::shell::handle_append_block_file(
                broker,
                &self.block_id_stdout,
                ACP_OUTPUT_SUBJECT,
                line_with_newline.as_bytes(),
                self.filestore_clone.as_ref(),
                self.global_output_zone.as_deref(),
            );
            let marker = if state.turn_ended_by_error {
                Some(if state.busy_retrying {
                    ATTEMPT_RETRYING
                } else if state.next_in_flight {
                    ATTEMPT_ENDED_BY_ERROR
                } else if state.srv_cancelled {
                    TURN_ENDED_BY_CANCEL
                } else {
                    TURN_ENDED_BY_ERROR
                })
            } else if state.non_turn_error {
                Some(if state.next_in_flight {
                    ATTEMPT_ENDED_BY_ERROR
                } else {
                    NON_TURN_ERROR_END
                })
            } else {
                None
            };
            if let Some(marker) = marker {
                let end = format!("{}\n", marker);
                super::super::shell::handle_append_block_file(
                    broker,
                    &self.block_id_stdout,
                    ACP_OUTPUT_SUBJECT,
                    end.as_bytes(),
                    self.filestore_clone.as_ref(),
                    self.global_output_zone.as_deref(),
                );
            }
        }
    }
}

/// Whether a Vertex booking is given back unspent: the provider turned the prompt away as busy and the turn reported no tokens.
/// A turn that made calls before the busy answer spent them, so it settles with what it reported.
fn release_vertex_booking(busy_refusal: bool, usage: Option<&crate::backend::agy_vertex::usage::TurnUsage>) -> bool {
    busy_refusal && usage.is_none()
}

/// The Vertex bookings still open on `inner` and the usage its running turn last reported, taken for settling.
fn take_open_vertex_prompts(inner: &mut AcpInner) -> (Vec<u64>, Option<crate::backend::agy_vertex::usage::TurnUsage>) {
    (inner.vertex_reservations.drain().map(|(_, id)| id).collect(), inner.vertex_last_usage.take())
}

/// The prompts that were open when the agent stopped are settled: the one that ran first with what its last `usage_update`
/// said it had used, the others (queued, never sent) at their estimates.
pub(super) fn settle_vertex_reservations(mut reservations: Vec<u64>, usage: Option<crate::backend::agy_vertex::usage::TurnUsage>) {
    reservations.sort_unstable();
    for (index, reservation) in reservations.into_iter().enumerate() {
        crate::backend::agy_vertex::spend::settle_prompt(reservation, if index == 0 { usage } else { None });
    }
}

/// What the turn that `json` (the answer to its `session/prompt`) ended says it used, for the spend ledger. A usage report that
/// is there but cannot be read is logged with its text, so a change in its shape shows in the log and not only in the bill.
fn vertex_turn_usage(json: &serde_json::Value) -> Option<crate::backend::agy_vertex::usage::TurnUsage> {
    let result = json.get("result")?;
    let usage = crate::backend::agy_vertex::usage::turn_usage(result);
    if usage.is_none() {
        if let Some(report) = crate::backend::agy_vertex::usage::report(result) {
            tracing::warn!(report = %report, "Vertex spend: the turn's usage report could not be read, so it is settled at its estimate");
        }
    }
    usage
}

/// The pane's block meta key carrying a first prompt held for the person's local→hosted model choice
/// (`{"asked": ..., "hosted": ...}`), or null when none is held (#49491).
pub(super) const MODEL_CHOICE_META_KEY: &str = "agent:model-choice";

/// The choice to hold when the model the pane asked for is local and the harness would run a hosted model instead: the
/// two names for the person's panel. `None` when the asked model is one the harness lists (it is switched to), is not
/// local (a hosted-to-hosted mismatch keeps the note), or the harness itself runs a local model.
fn local_to_hosted_fallback(choice: &serde_json::Value, options: &harness_options::Options) -> Option<PendingModelChoice> {
    let asked = choice.get("model").and_then(|v| v.as_str()).map(str::trim).filter(|m| !m.is_empty())?;
    let select = options.model.as_ref()?;
    if select.resolve_value(asked).is_some() || !model_is_local(asked) || model_is_local(&select.current) {
        return None;
    }
    let hosted = select.choices.iter().find(|c| c.value == select.current).map_or_else(|| select.current.clone(), |c| c.name.clone());
    Some(PendingModelChoice { asked: asked.to_string(), hosted })
}

/// Send [`AcpInner::pending_prompt`] as `session/prompt` on `sid`: the reader does when a session opens, the controller
/// when the person accepts a held local→hosted model choice (#49491).
#[allow(clippy::too_many_arguments)]
fn flush_held_prompt(
    block_id: &str,
    next_id: &AtomicU64,
    outstanding_ids: &Mutex<HashSet<u64>>,
    health: &TurnActivityTracker,
    broker: Option<&Arc<mps::Broker>>,
    filestore: Option<&Arc<FileStore>>,
    global_output_zone: Option<&str>,
    inner: &mut AcpInner,
    sid: &str,
) {
    let Some(prompt) = inner.pending_prompt.take() else { return };
    inner.pending_failed_write = false;
    let reservation = match super::reserve_vertex_prompt(inner, block_id, &prompt) {
        Ok(reservation) => reservation,
        Err(error) => {
            tracing::warn!(block_id = %block_id, error = %error, "[acp] queued prompt blocked by Vertex spend guardrail");
            publish_vertex_guardrail_refusal(block_id, broker, filestore, global_output_zone, &error);
            inner.pending_prompt = Some(prompt);
            return;
        }
    };
    inner.last_prompt = Some(prompt.clone());
    let id = next_id.fetch_add(1, Ordering::Relaxed);
    if let Some(reservation) = reservation {
        super::register_vertex_reservation(inner, id, reservation);
    }
    outstanding_ids.lock().unwrap().insert(id);
    // Mark the turn active and publish, as send_input does: without it, a prompt flushed here before the controller
    // finished starting is invisible to is_active_turn()/wasTurnActive, so a deferred /login refresh could read the
    // pane as idle and force-restart the controller while this prompt is genuinely in flight.
    health.mark_turn_active_returning_was_active();
    inner.hold_turn_gate();
    if let Some(broker) = broker {
        let status = agent_runtime_status(block_id, inner.status_version, &inner.proc_status, inner.proc_exit_code, true);
        super::super::publish_controller_status(broker, &status);
    }
    let req = serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "session/prompt",
        "params": prompt_params(sid, &prompt),
    })
    .to_string();
    if let Some(ref tx) = inner.stdin_tx {
        if tx.try_send(req).is_err() {
            tracing::warn!(block_id = %block_id, "[acp] session/prompt send failed — channel full or closed");
            // The text goes back to the head of the queue: the sender was told it would be sent, and the next turn end
            // or the next start sends it.
            inner.pending_prompt = Some(match inner.pending_prompt.take() {
                Some(later) => format!("{prompt}\n\n{later}"),
                None => prompt,
            });
            // Mirror send_input's enqueue-failure rollback: this prompt was never really sent, so it must not be left
            // occupying the outstanding set or leave the turn marked active when nothing else is genuinely outstanding.
            let now_empty = {
                let mut outstanding = outstanding_ids.lock().unwrap();
                outstanding.remove(&id);
                outstanding.is_empty()
            };
            if now_empty {
                health.set_active_turn(false);
                if let Some(broker) = broker {
                    let status = agent_runtime_status(block_id, inner.status_version, &inner.proc_status, inner.proc_exit_code, false);
                    super::super::publish_controller_status(broker, &status);
                }
            }
            if let Some(reservation) = inner.vertex_reservations.remove(&id) {
                crate::backend::agy_vertex::spend::release_prompt(reservation);
            }
        }
    } else {
        inner.pending_prompt = Some(prompt);
        let now_empty = {
            let mut outstanding = outstanding_ids.lock().unwrap();
            outstanding.remove(&id);
            outstanding.is_empty()
        };
        if now_empty {
            health.set_active_turn(false);
            if let Some(broker) = broker {
                let status = agent_runtime_status(block_id, inner.status_version, &inner.proc_status, inner.proc_exit_code, false);
                super::super::publish_controller_status(broker, &status);
            }
        }
        if let Some(reservation) = inner.vertex_reservations.remove(&id) {
            crate::backend::agy_vertex::spend::release_prompt(reservation);
        }
    }
}

fn publish_vertex_guardrail_refusal(
    block_id: &str,
    broker: Option<&Arc<mps::Broker>>,
    filestore: Option<&Arc<FileStore>>,
    global_output_zone: Option<&str>,
    error: &str,
) {
    let response = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 0,
        "error": {
            "code": -32000,
            "message": format!("Vertex billing guardrail blocked the queued prompt: {error}"),
        },
    });
    let output = format!("{response}\n");
    if let Some(broker) = broker {
        super::super::shell::handle_append_block_file(
            broker,
            block_id,
            ACP_OUTPUT_SUBJECT,
            output.as_bytes(),
            filestore,
            global_output_zone,
        );
    }
}

/// Put a held local→hosted model choice on the pane (`MODEL_CHOICE_META_KEY`, for its two-button panel), or clear it.
fn publish_model_choice(store: Option<&Arc<Store>>, bus: Option<&Arc<EventBus>>, block_id: &str, choice: Option<&PendingModelChoice>) {
    let (Some(store), Some(bus)) = (store, bus) else { return };
    let mut update = crate::backend::obj::MetaMapType::new();
    update.insert(
        MODEL_CHOICE_META_KEY.to_string(),
        choice.map_or(serde_json::Value::Null, |c| serde_json::json!({ "asked": c.asked, "hosted": c.hosted })),
    );
    let oref = format!("block:{block_id}");
    match crate::backend::wcore::object_meta::update_object_meta(store, &oref, &update) {
        Ok(()) => core::broadcast_block_update(store, bus, block_id),
        Err(e) => tracing::warn!(block_id = %block_id, error = %e, "could not put the model choice on the pane"),
    }
}

impl AcpController {
    /// Publish a held local→hosted model choice on the pane, or clear it with `None`.
    pub(super) fn write_model_choice(&self, choice: Option<&PendingModelChoice>) {
        publish_model_choice(self.mstore.as_ref(), self.event_bus.as_ref(), &self.block_id, choice);
    }

    /// The person's answer to a held local→hosted model choice: `accept` sends the held prompt on the hosted model the
    /// harness runs; `stop` sends nothing and stops the agent, so a later message cannot reach the hosted model either.
    /// The queued messages stay for the next start (the hold is re-armed there if the pane still asks for the local
    /// model). Answers whether a prompt was sent.
    pub fn resolve_model_choice(&self, accept: bool) -> Result<bool, String> {
        let session_id = {
            let mut inner = self.inner.lock().unwrap();
            inner.pending_model_choice.take().ok_or_else(|| "no model choice is waiting on this agent".to_string())?;
            inner.session_id.clone()
        };
        if !accept {
            // The held prompt is not sent, and the agent is stopped: leaving the hosted session open would let the
            // next message go to the hosted provider, which is what this choice exists to prevent (#49491).
            self.stop(true, STATUS_DONE)?;
            return Ok(false);
        }
        self.write_model_choice(None);
        let Some(sid) = session_id else { return Ok(false) };
        let global_output_zone =
            crate::backend::transcript::append::resolve_global_output_zone(&self.mstore, &self.block_id);
        let mut inner = self.inner.lock().unwrap();
        flush_held_prompt(
            &self.block_id,
            &self.next_rpc_id,
            &self.outstanding_prompt_ids,
            &self.health_monitor,
            self.broker.as_ref(),
            self.filestore.as_ref(),
            global_output_zone.as_deref(),
            &mut inner,
            &sid,
        );
        Ok(inner.pending_prompt.is_none())
    }
}

/// The model select of an ACP answer's `configOptions` (category `model`, else id `model`), when it lists one.
fn model_select_of(json: &serde_json::Value) -> Option<&serde_json::Value> {
    json.pointer("/result/configOptions")?
        .as_array()?
        .iter()
        .find(|o| o.get("category").and_then(|c| c.as_str()) == Some("model") || o.get("id").and_then(|c| c.as_str()) == Some("model"))
}

/// The model a harness says it runs in its `session/new` or `session/resume` answer, for the harnesses whose answer is read for it.
/// Only the DeepSeek Harness's: its model is the model id in its opaque choice value `["provider","model"]`, else the
/// name of the choice its `currentValue` selects when that is plain text, and its pane has no model of its own to show.
/// Another harness's model is read from its options as they are (`harness_options`) and told as the CLI's own report.
pub(super) fn model_the_harness_reports(provider: &str, json: &serde_json::Value) -> Option<String> {
    if provider != "dsh" {
        return None;
    }
    model_select_of(json)
        .and_then(|option| option.get("currentValue"))
        .and_then(|v| v.as_str())
        .and_then(crate::backend::model_label::dsh_pair_model)
        .or_else(|| model_of_config_options(json))
}

/// The model an ACP harness runs, from the `configOptions` of its `session/new` or `session/resume` answer: the option whose
/// category is `model`, shown as the name of the choice its `currentValue` selects (the harness's own name for it), else the
/// `currentValue` itself when it is plain text. `None` when the answer lists no model option.
pub(super) fn model_of_config_options(json: &serde_json::Value) -> Option<String> {
    let option = model_select_of(json)?;
    let current = option.get("currentValue").and_then(|v| v.as_str())?;
    // A choice is `{value, name}`, listed flat or under groups (`{group, name, options: [...]}`).
    let choices = option.get("options")?.as_array()?;
    let named = choices
        .iter()
        .flat_map(|c| c.get("options").and_then(|o| o.as_array()).map_or(vec![c], |inner| inner.iter().collect()))
        .find(|c| c.get("value").and_then(|v| v.as_str()) == Some(current));
    let name = named.and_then(|c| c.get("name")).and_then(|n| n.as_str()).map(str::trim).filter(|n| !n.is_empty());
    name.map(str::to_string).or_else(|| (!current.trim().is_empty() && !current.trim_start().starts_with('[')).then(|| current.trim().to_string()))
}

/// The pane note key for "the model this agent was asked to run is not one its harness offers".
pub(super) const MODEL_FALLBACK_NOTE_KEY: &str = "harness-model-fallback";

/// The warning to hold in the pane when the model the pane asks for is not one the harness lists: the
/// harness runs its own instead, silently otherwise. How a local provider the harness left out (an
/// Ollama one without its `apiKey`, say) looked like success while the agent ran a hosted model (#49470).
fn model_fallback_warning(choice: &serde_json::Value, options: &harness_options::Options) -> Option<String> {
    let asked = choice.get("model").and_then(|v| v.as_str()).map(str::trim).filter(|m| !m.is_empty())?;
    let select = options.model.as_ref()?;
    // The harness already runs the asked model (or one a retired id maps to), even if its list leaves that model out:
    // nothing was replaced.
    if select.resolve_value(asked).is_some() || select.current == asked {
        return None;
    }
    let name_of = |value: &str| select.choices.iter().find(|c| c.value == value).map_or_else(|| value.to_string(), |c| c.name.clone());
    let mut listed: Vec<String> = select.choices.iter().map(|c| c.name.clone()).collect();
    let more = listed.len().saturating_sub(12);
    listed.truncate(12);
    let listed = if more > 0 { format!("{} and {more} more", listed.join(", ")) } else { listed.join(", ") };
    Some(format!(
        "This agent is set to run {asked}, but its harness does not list that model and is running {} instead. It lists: {listed}. A local provider (such as Ollama) is left out of a harness's model list when its own configuration is incomplete.",
        name_of(&select.current)
    ))
}

#[path = "acp_quota.rs"]
mod quota;

#[path = "acp_busy.rs"]
mod busy;

#[path = "acp_dsh_key.rs"]
mod dsh_key_note;

#[cfg(test)]
#[path = "acp_spawn_tests.rs"]
mod brake_tests;
