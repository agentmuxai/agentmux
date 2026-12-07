// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The steps of [`AcpController::spawn_process`], one function each, in the order they ran: launch
//! the child, drain its stderr, mark it running, start the stdin writer, the stdout reader and the
//! process waiter, then send `initialize`. Moved out of `spawn_process` without a change in
//! behaviour.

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
    mstore_clone: Option<Arc<Store>>,
    event_bus_clone: Option<Arc<EventBus>>,
    global_output_zone: Option<String>,
    /// What the brakes have seen of this process's output.
    watch: Mutex<Brakes>,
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
    pub(super) fn spawn_stderr_drain(&self, stderr_pipe: tokio::process::ChildStderr) {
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

    pub(super) fn spawn_stdin_writer(&self, stdin: tokio::process::ChildStdin, mut msg_rx: mpsc::Receiver<String>) {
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
    pub(super) fn spawn_stdout_reader(&self, stdout: tokio::process::ChildStdout) {
        let block_id_stdout = self.block_id.clone();
        let broker_clone = self.broker.clone();
        let filestore_clone = self.filestore.clone();
        let inner_clone = self.inner.clone();
        let health_clone = self.health_monitor.clone();
        let rpc_id_clone = self.next_rpc_id.clone();
        let outstanding_prompt_ids_clone = self.outstanding_prompt_ids.clone();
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
            mstore_clone,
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
        });
    }

    pub(super) fn spawn_process_waiter(&self, mut child: tokio::process::Child, kill_rx: tokio::sync::oneshot::Receiver<bool>) {
        let generation = self.begin_process();
        let block_id_wait = self.block_id.clone();
        let inner_wait = self.inner.clone();
        let broker_wait = self.broker.clone();
        let health_wait = self.health_monitor.clone();
        let outstanding_prompt_ids_wait = self.outstanding_prompt_ids.clone();
        let root_pid = child.id();
        tokio::spawn(async move {
            tokio::select! {
                _ = kill_rx => {
                    let _ = agentmux_common::process::kill_child_and_group(&mut child).await;
                    tracing::info!(block_id = %block_id_wait, "ACP process killed");
                    reap_children_of(&block_id_wait, root_pid);

                    let mut inner = inner_wait.lock().unwrap();
                    if inner.generation != generation {
                        // A newer process owns the controller now.
                        return;
                    }
                    inner.stdin_tx = None;
                    inner.current_pid = None;
                    AcpController::set_status(&mut inner, STATUS_DONE);
                    drop(inner);

                    health_wait.set_active_turn(false);
                    // resync_controller (mod.rs) can REUSE this exact
                    // AcpController instance across a kill+restart cycle
                    // (needs_replace false, status STATUS_DONE — the
                    // non-forced pane-reopen path, or after watchdog.rs's
                    // max-runtime/idle-timeout stop) — outstanding_prompt_ids
                    // is the SAME Arc across that reuse. Any prompt ids still
                    // outstanding at kill time will never get a response (no
                    // process left to answer), so without clearing here they
                    // would linger forever: the NEXT turn's own prompt id
                    // resolving would never empty the set, permanently
                    // stranding turn_active at true for the rest of this
                    // instance's lifetime. reagentx P1 on PR #2338
                    // (thirty-third re-review).
                    outstanding_prompt_ids_wait.lock().unwrap().clear();
                    // A compaction in progress died with the process: nothing will end its turn.
                    crate::backend::context_reading::cancel_acp_compaction(&block_id_wait);

                    if let Some(ref broker) = broker_wait {
                        let status = agent_runtime_status(&block_id_wait, 0, STATUS_DONE, -1, false);
                        super::super::publish_controller_status(broker, &status);
                    }
                }
                status = child.wait() => {
                    let exit_code = status.map(|s| s.code().unwrap_or(-1)).unwrap_or(-1);
                    tracing::info!(
                        block_id = %block_id_wait,
                        exit_code = exit_code,
                        "ACP process exited"
                    );
                    reap_children_of(&block_id_wait, root_pid);
                    let mut inner = inner_wait.lock().unwrap();
                    if inner.generation != generation {
                        // A newer process owns the controller now.
                        return;
                    }
                    inner.proc_exit_code = exit_code;
                    inner.stdin_tx = None;
                    AcpController::set_status(&mut inner, STATUS_DONE);
                    drop(inner);

                    health_wait.set_active_turn(false);
                    // See the matching comment in the kill_rx branch above —
                    // same reasoning applies to a natural process exit.
                    outstanding_prompt_ids_wait.lock().unwrap().clear();
                    // A compaction in progress died with the process: nothing will end its turn.
                    crate::backend::context_reading::cancel_acp_compaction(&block_id_wait);

                    if let Some(ref broker) = broker_wait {
                        let status = agent_runtime_status(&block_id_wait, 0, STATUS_DONE, exit_code, false);
                        super::super::publish_controller_status(broker, &status);
                    }
                }
            }
        });
    }

    /// ACP v1 handshake: `initialize` only. Its result decides between
    /// `session/new` and `session/load`; the stdout reader sends that.
    pub(super) fn send_initialize(&self, working_dir: &str) {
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
        inner.session_cwd = session_cwd(working_dir);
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
            let loaded = self.advance_handshake(&json, &mut state);
            self.on_session(&json, loaded);
            self.on_prompt_resolved(&json, &mut state);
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

    /// `session/cancel` for the open session. `false` when there is none or the agent's stdin is gone or full.
    fn cancel_turn(&self) -> bool {
        let inner = self.inner_clone.lock().unwrap();
        let (Some(tx), Some(session_id)) = (inner.stdin_tx.as_ref(), inner.session_id.as_ref()) else { return false };
        let cancel = serde_json::json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": session_id } });
        tx.try_send(cancel.to_string()).is_ok()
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
                let env = &inner.mcp_env;
                let lookup = |k: &str| env.get(k).cloned().or_else(|| std::env::var(k).ok());
                let servers = inner.mcp_json.as_deref().map_or_else(Vec::new, |raw| {
                    let (http, sse) = (takes("http"), takes("sse"));
                    let path = env.get("PATH").map(String::as_str);
                    let resolve = |c: &str| super::super::acp_mcp::resolve_command(c, path);
                    let mut servers = super::super::acp_mcp::acp_mcp_servers(raw, http, sse, resolve, lookup);
                    // dsh starts the MCP server with only the env listed here, not the agent's own.
                    super::super::acp_mcp::carry_agentmux_env(&mut servers, env);
                    servers
                });
                inner.mcp_servers = servers;
                let resume = inner.resume_session_id.clone();
                let loading = if restore != SessionRestore::No { resume.clone() } else { None };
                let req = session_request(resume.as_deref(), restore, &inner.session_cwd, &inner.mcp_servers);
                Some((req, loading))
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
                // initialize refused (an unsupported protocol
                // version): no session will ever open.
                inner.init_request_id = None;
                inner.pending_prompt = None;
                inner.session_failed = true;
                state.turn_ended_by_error = true;
            }
            if next.is_none() && is(inner.session_request_id) && json.get("error").is_some() {
                // session/new refused (pi: "Authentication
                // required"): the queued prompt can't run.
                inner.pending_prompt = None;
                inner.session_failed = true;
                state.turn_ended_by_error = true;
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

    /// The provider of this reader's pane, from the store.
    fn pane_provider(&self) -> Option<String> {
        let block = self.mstore_clone.as_ref()?.get::<crate::backend::obj::Block>(&self.block_id_stdout).ok().flatten()?;
        Some(crate::backend::providers::resolve_provider_alias(&crate::backend::obj::meta_get_string(&block.meta, "agentProvider", "")).to_string())
    }

    /// What a message says of the harness's model and effort (`session/new`, `session/load`, `session/resume`, a
    /// `config_option_update` or the answer to a switch): the model is the pane's, the models it lists are what its harness's
    /// menu offers, the pane carries what it runs and can take, and the answer to a switch ends that switch's wait. A session
    /// that has just opened is then moved to what the person picked for the pane.
    fn observe_harness_options(&self, json: &serde_json::Value, opened: Option<&str>) {
        let Some(config_options) = harness_options::config_options_of(json) else { return };
        let options = harness_options::options_of(config_options);
        let provider = self.pane_provider();
        if let Some(model) = provider.as_deref().and_then(|p| model_the_harness_reports(p, json)) {
            crate::backend::context_reading::observe_acp_model(&self.block_id_stdout, &model);
        } else {
            self.publish_effective(&options);
        }
        if let Some(provider) = provider.as_deref() {
            harness_options::record(provider, harness_options::catalog_models(json.get("result").or_else(|| json.get("params")).unwrap_or(json), &options));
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
        let inner = self.inner_clone.lock().unwrap();
        let Some(tx) = inner.stdin_tx.as_ref() else { return };
        // A model the harness does not list is never switched to: it runs its own instead. Say so, rather than
        // let a local provider that the harness left out (an Ollama one without its key) look like success.
        if let Some(text) = model_fallback_warning(&choice, options) {
            crate::backend::reactive::held_notes::hold(&self.block_id_stdout, MODEL_FALLBACK_NOTE_KEY, &text);
        } else {
            crate::backend::reactive::held_notes::forget_key(&self.block_id_stdout, MODEL_FALLBACK_NOTE_KEY);
        }
        for (config_id, value) in harness_options::switches_to_apply(options, Some(&choice)) {
            let id = self.rpc_id_clone.fetch_add(1, Ordering::Relaxed);
            let request = serde_json::json!({
                "jsonrpc": "2.0", "id": id, "method": "session/set_config_option",
                "params": { "sessionId": session, "configId": config_id, "value": value },
            });
            if tx.try_send(request.to_string()).is_err() {
                tracing::warn!(block_id = %self.block_id_stdout, "[acp] the picked model could not be sent — channel full or closed");
            }
        }
    }

    /// The answer to a switch `switch_harness_option` sent: ends its wait, with the harness's own words when it refused.
    fn answer_option_switch(&self, json: &serde_json::Value) {
        let Some(id) = json.get("id").and_then(|v| v.as_u64()) else { return };
        let Some(waiting) = self.inner_clone.lock().unwrap().option_switches.remove(&id) else { return };
        let answer = match json.get("error") {
            Some(e) if !e.is_null() => Err(e.get("message").and_then(|m| m.as_str()).unwrap_or("the harness refused").to_string()),
            _ => Ok(()),
        };
        let _ = waiting.send(answer);
    }

    fn on_session(&self, json: &serde_json::Value, loaded: Option<String>) {
        let session = json
            .pointer("/result/sessionId")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .or(loaded);
        self.answer_option_switch(json);
        self.observe_harness_options(json, session.as_deref());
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
        if let Some(prompt) = inner.pending_prompt.take() {
            let id = self.rpc_id_clone.fetch_add(1, Ordering::Relaxed);
            self.outstanding_prompt_ids_clone.lock().unwrap().insert(id);
            // Mark the turn active + publish, mirroring
            // send_input's identical pattern — without
            // this, a prompt flushed here (queued before
            // the controller finished starting) is
            // invisible to is_active_turn()/wasTurnActive:
            // a concurrently-deferred /login controller
            // refresh could then read
            // isBackendTurnConfirmedIdle() as true and
            // force-restart the controller while this
            // flushed prompt is genuinely in flight.
            // reagentx P2 on PR #2338 (thirty-first
            // re-review).
            self.health_clone.mark_turn_active_returning_was_active();
            if let Some(ref broker) = self.broker_clone {
                let status = agent_runtime_status(
                    &self.block_id_stdout,
                    inner.status_version,
                    &inner.proc_status,
                    inner.proc_exit_code,
                    true,
                );
                super::super::publish_controller_status(broker, &status);
            }
            let req = serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "session/prompt",
                "params": prompt_params(sid, &prompt),
            }).to_string();
            if let Some(ref tx) = inner.stdin_tx {
                if tx.try_send(req).is_err() {
                    tracing::warn!(block_id = %self.block_id_stdout, "[acp] session/prompt send failed — channel full or closed");
                    // The text goes back to the head of the queue: the sender was told it would be sent, and the next turn end
                    // or the next start sends it.
                    inner.pending_prompt = Some(match inner.pending_prompt.take() {
                        Some(later) => format!("{prompt}\n\n{later}"),
                        None => prompt,
                    });
                    // Mirror send_input's enqueue-failure
                    // rollback: this prompt was never
                    // really sent, so it must not be
                    // left occupying the outstanding set
                    // or leave the turn marked active
                    // when nothing else is genuinely
                    // outstanding.
                    let now_empty = {
                        let mut outstanding = self.outstanding_prompt_ids_clone.lock().unwrap();
                        outstanding.remove(&id);
                        outstanding.is_empty()
                    };
                    if now_empty {
                        self.health_clone.set_active_turn(false);
                        if let Some(ref broker) = self.broker_clone {
                            let status = agent_runtime_status(
                                &self.block_id_stdout,
                                inner.status_version,
                                &inner.proc_status,
                                inner.proc_exit_code,
                                false,
                            );
                            super::super::publish_controller_status(broker, &status);
                        }
                    }
                }
            }
        }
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
            let turn_is_over = {
                let mut outstanding = self.outstanding_prompt_ids_clone.lock().unwrap();
                resolve_prompt_and_check_idle(&mut outstanding, resolved_id)
            };
            if turn_is_over && json.get("error").is_some() {
                state.turn_ended_by_error = true;
            }
            state.turn_over = turn_is_over;
            if turn_is_over {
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
                let clean = json.get("error").is_none();
                if let Some(note) = crate::backend::context_reading::acp_compaction_turn_ended(&self.block_id_stdout, resolved_id, clean) {
                    crate::backend::reactive::held_notes::hold(&self.block_id_stdout, crate::backend::context_reading::COMPACTION_NOTE_KEY, &note);
                }
                if clean {
                    crate::backend::context_reading::hold_hint_for_kind(&self.block_id_stdout, crate::backend::context_reading::HintFor::acp(self.offers_compaction()));
                    self.auto_compact_if_due();
                }
                self.flush_queued_prompt();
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
        self.outstanding_prompt_ids_clone.lock().unwrap().insert(id);
        self.health_clone.mark_turn_active_returning_was_active();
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
        } else if state.replaying {
            // Earlier turns the agent replays while loading: the pane
            // already has them, and their tool-call ids would collide.
        } else if let Some(ref broker) = self.broker_clone {
            let line_with_newline = format!("{}\n", line);
            super::super::shell::handle_append_block_file(
                broker,
                &self.block_id_stdout,
                ACP_OUTPUT_SUBJECT,
                line_with_newline.as_bytes(),
                self.filestore_clone.as_ref(),
                self.global_output_zone.as_deref(),
            );
            if state.turn_ended_by_error {
                let end = format!("{}\n", TURN_ENDED_BY_ERROR);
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

/// The model a harness says it runs in its `session/new` or `session/resume` answer, for the harnesses whose answer is read for it.
/// Only the DeepSeek Harness's: its choice's name is the model id, and its pane has no model of its own to show. Another
/// harness's model is read from its options as they are (`harness_options`) and told as the CLI's own report.
pub(super) fn model_the_harness_reports(provider: &str, json: &serde_json::Value) -> Option<String> {
    (provider == "dsh").then(|| model_of_config_options(json)).flatten()
}

/// The model an ACP harness runs, from the `configOptions` of its `session/new` or `session/resume` answer: the option whose
/// category is `model`, shown as the name of the choice its `currentValue` selects (the harness's own name for it, such as
/// `deepseek-v4-flash`), else the `currentValue` itself when it is plain text. `None` when the answer lists no model option.
pub(super) fn model_of_config_options(json: &serde_json::Value) -> Option<String> {
    let option = json
        .pointer("/result/configOptions")?
        .as_array()?
        .iter()
        .find(|o| o.get("category").and_then(|c| c.as_str()) == Some("model") || o.get("id").and_then(|c| c.as_str()) == Some("model"))?;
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
    if select.offers(asked) {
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

#[cfg(test)]
mod brake_tests {
    use super::*;
    use serde_json::json;

    fn reader_of(c: &AcpController) -> AcpStdoutReader {
        AcpStdoutReader {
            block_id_stdout: "brake-block".into(),
            broker_clone: None,
            filestore_clone: None,
            inner_clone: c.inner.clone(),
            health_clone: c.health_monitor.clone(),
            rpc_id_clone: c.next_rpc_id.clone(),
            outstanding_prompt_ids_clone: c.outstanding_prompt_ids.clone(),
            mstore_clone: None,
            event_bus_clone: None,
            global_output_zone: None,
            watch: Default::default(),
        }
    }

    fn reader() -> (AcpStdoutReader, mpsc::Receiver<String>) {
        let c = AcpController::new("tab".into(), "brake-block".into(), None, None, None, None);
        let (tx, rx) = mpsc::channel(32);
        {
            let mut inner = c.inner.lock().unwrap();
            inner.stdin_tx = Some(tx);
            inner.session_id = Some("sess-1".into());
        }
        (reader_of(&c), rx)
    }

    fn failing_round(r: &AcpStdoutReader, n: usize) {
        let call = json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": { "sessionUpdate": "tool_call", "toolCallId": format!("c{n}"), "title": "web_fetch", "status": "in_progress", "rawInput": { "url": "https://x.test" } } } });
        let ended = json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": { "sessionUpdate": "tool_call_update", "toolCallId": format!("c{n}"), "status": "failed" } } });
        r.handle_line(call.to_string());
        r.handle_line(ended.to_string());
    }

    /// What the DeepSeek Harness answers `session/new` with (0.2.2-rc.5, recorded): its model is a choice whose value is an opaque
    /// pair and whose name is the model.
    #[test]
    fn the_model_a_harness_runs_is_the_name_of_the_choice_its_config_selects() {
        let dsh = serde_json::json!({"jsonrpc":"2.0","id":2,"result":{"sessionId":"s","configOptions":[
            {"id":"model","name":"Model","category":"model","type":"select","currentValue":"[\"deepseek-official\",\"deepseek-v4-flash\"]","options":[
                {"group":"deepseek-official","name":"DeepSeek","options":[{"value":"[\"deepseek-official\",\"deepseek-v4-flash\"]","name":"deepseek-v4-flash"}]}]},
            {"id":"reasoning_effort","name":"Reasoning effort","category":"thought_level","type":"select","currentValue":"high","options":[{"value":"high","name":"High"}]}]}});
        assert_eq!(model_of_config_options(&dsh).as_deref(), Some("deepseek-v4-flash"));
        let flat = serde_json::json!({"result":{"configOptions":[{"id":"model","category":"model","currentValue":"m2","options":[{"value":"m1","name":"Model One"},{"value":"m2","name":"Model Two"}]}]}});
        assert_eq!(model_of_config_options(&flat).as_deref(), Some("Model Two"));
        let plain = serde_json::json!({"result":{"configOptions":[{"id":"model","category":"model","currentValue":"gpt-x","options":[]}]}});
        assert_eq!(model_of_config_options(&plain).as_deref(), Some("gpt-x"), "no named choice: the value itself, when it is text");
        let opaque = serde_json::json!({"result":{"configOptions":[{"id":"model","category":"model","currentValue":"[\"a\",\"b\"]","options":[]}]}});
        assert_eq!(model_of_config_options(&opaque), None, "an opaque pair with no name is no model");
        assert_eq!(model_of_config_options(&serde_json::json!({"result":{"sessionId":"s"}})), None, "an answer with no options");
        let listed = serde_json::json!({"result":{"configOptions":[{"id":"model","category":"model","currentValue":"m","options":[{"value":"m","name":"Gemini 2.5 Pro"}]}]}});
        assert_eq!(model_the_harness_reports("dsh", &listed).as_deref(), Some("Gemini 2.5 Pro"));
        assert_eq!(model_the_harness_reports("gemini", &listed), None, "another harness's display name is not a model id");
        assert_eq!(model_the_harness_reports("opencode", &dsh), None);
        crate::backend::context_reading::observe_acp_model("brake-model-block", "deepseek-v4-flash");
        assert_eq!(crate::backend::context_reading::get("brake-model-block").and_then(|r| r.model).as_deref(), Some("deepseek-v4-flash"));
        crate::backend::context_reading::forget("brake-model-block");
    }

    fn grok_rows() -> Vec<String> {
        include_str!("acp_fixtures/grok-1.0.92-signed-in-model-options.jsonl").lines().map(str::to_string).collect()
    }

    /// An open session on a Grok Build that has said what it lists; `rx` is what the controller writes to it.
    fn grok_session() -> (AcpController, AcpStdoutReader, mpsc::Receiver<String>) {
        let c = AcpController::new("tab".into(), "brake-grok-block".into(), None, None, None, None);
        let (tx, rx) = mpsc::channel(32);
        c.set_session_for_test(tx, "sess-1");
        let r = reader_of(&c);
        r.handle_line(grok_rows()[0].clone());
        (c, r, rx)
    }

    #[tokio::test]
    async fn a_switch_is_sent_as_plain_text_and_ends_when_the_harness_answers() {
        let (c, r, mut rx) = grok_session();
        let answered = grok_rows()[2].replace("\"id\":4", "\"id\":99");
        let switch = c.switch_harness_option("model", "grok-4.6");
        let harness = async {
            let sent: serde_json::Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
            assert_eq!(sent["method"], "session/set_config_option");
            assert_eq!(sent["params"], json!({ "sessionId": "sess-1", "configId": "model", "value": "grok-4.6" }));
            r.handle_line(answered.replace("\"id\":99", &format!("\"id\":{}", sent["id"])));
        };
        let (result, ()) = tokio::join!(switch, harness);
        assert_eq!(result, Ok(()));
        assert!(c.inner.lock().unwrap().option_switches.is_empty(), "nothing is left waiting");
    }

    #[tokio::test]
    async fn the_harness_refusing_a_switch_gives_its_reason() {
        let (c, r, mut rx) = grok_session();
        let refusal = grok_rows()[3].clone();
        let switch = c.switch_harness_option("effort", "low");
        let harness = async {
            let sent: serde_json::Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
            assert_eq!(sent["params"]["configId"], "reasoning_effort");
            r.handle_line(refusal.replace("\"id\":5", &format!("\"id\":{}", sent["id"])));
        };
        let (result, ()) = tokio::join!(switch, harness);
        assert_eq!(result, Err("Invalid params".to_string()));
    }

    #[tokio::test]
    async fn a_value_the_harness_never_listed_is_refused_before_anything_is_sent() {
        let (c, _r, mut rx) = grok_session();
        assert!(c.switch_harness_option("model", "opus").await.unwrap_err().contains("does not list"));
        assert!(c.switch_harness_option("mode", "x").await.unwrap_err().contains("unknown setting"));
        assert!(rx.try_recv().is_err());
        let fresh = AcpController::new("tab".into(), "brake-none".into(), None, None, None, None);
        assert_eq!(fresh.switch_harness_option("model", "grok-4.6").await.unwrap_err(), SESSION_NOT_OPEN, "before a session opens the pick is only kept, not refused");
        let (tx, _rx) = mpsc::channel(4);
        fresh.set_session_for_test(tx, "s");
        assert!(fresh.switch_harness_option("model", "grok-4.6").await.unwrap_err().contains("lists no model"), "an open session whose harness lists nothing");
    }

    #[test]
    fn an_update_from_the_harness_replaces_what_it_is_known_to_run() {
        let (c, r, _rx) = grok_session();
        let before = c.inner.lock().unwrap().harness.clone();
        assert_eq!(before.model.as_ref().unwrap().current, "grok-4.7");
        r.handle_line(grok_rows()[1].replace("\"currentValue\":\"grok-4.7\"", "\"currentValue\":\"grok-4.6\""));
        assert_eq!(c.inner.lock().unwrap().harness.model.as_ref().unwrap().current, "grok-4.6");
    }

    /// A model the harness does not list is named in a warning, not silently replaced by the harness's own (#49470).
    #[test]
    fn a_model_the_harness_does_not_list_is_named_in_a_warning() {
        let options = harness_options::options_of(&json!([{
            "id": "model", "category": "model", "currentValue": "grok-4.7",
            "options": [{"value": "grok-4.7", "name": "Grok 4.7"}, {"value": "grok-4.6", "name": "Grok 4.6"}]
        }]));
        let warning = model_fallback_warning(&json!({ "model": "ollama/llama3" }), &options).expect("a warning");
        assert!(warning.contains("ollama/llama3") && warning.contains("Grok 4.7") && warning.contains("Grok 4.6"), "{warning}");
        assert!(warning.contains("local provider"), "{warning}");
        assert!(model_fallback_warning(&json!({ "model": "grok-4.6" }), &options).is_none(), "a listed model is switched to, not warned about");
        assert!(model_fallback_warning(&json!({}), &options).is_none(), "nothing was asked for");
    }

    /// A session that opens on a model the pane did not ask for (the harness left the asked one out) holds the
    /// warning in the pane; a later session that can take the asked model drops it.
    #[tokio::test]
    async fn a_session_that_cannot_take_the_asked_model_says_so_in_the_pane() {
        let block_id = uuid::Uuid::new_v4().to_string();
        let store = std::sync::Arc::new(crate::backend::storage::store::Store::open_in_memory().unwrap());
        let mut block = crate::backend::obj::Block { oid: block_id.clone(), ..Default::default() };
        block.meta.insert("agentProvider".into(), json!("grok"));
        block.meta.insert(harness_options::CHOICE_META_KEY.into(), json!({ "model": "ollama/llama3" }));
        store.insert(&mut block).unwrap();
        let c = AcpController::new("tab".into(), block_id.clone(), None, None, None, None);
        let (tx, _rx) = mpsc::channel(32);
        c.set_session_for_test(tx, "sess-1");
        let mut r = reader_of(&c);
        r.block_id_stdout = block_id.clone();
        r.mstore_clone = Some(store.clone());

        r.handle_line(grok_rows()[0].clone());
        assert!(crate::backend::reactive::held_notes::holds(&block_id, MODEL_FALLBACK_NOTE_KEY), "the asked model is not one the harness lists");

        let mut update = crate::backend::obj::MetaMapType::new();
        update.insert(harness_options::CHOICE_META_KEY.into(), json!({ "model": "grok-4.6" }));
        crate::backend::wcore::object_meta::update_object_meta(&store, &format!("block:{block_id}"), &update).unwrap();
        r.handle_line(grok_rows()[0].clone());
        assert!(!crate::backend::reactive::held_notes::holds(&block_id, MODEL_FALLBACK_NOTE_KEY), "the harness lists it now: no warning");
    }

    #[tokio::test]
    async fn the_fifth_identical_failing_call_cancels_the_turn_once_and_the_next_turn_is_watched_again() {
        let (r, mut rx) = reader();
        for n in 1..=4 {
            failing_round(&r, n);
        }
        assert!(rx.try_recv().is_err(), "four failures are not a loop");
        failing_round(&r, 5);
        let cancel: serde_json::Value = serde_json::from_str(&rx.try_recv().expect("session/cancel")).unwrap();
        assert_eq!((cancel["method"].as_str(), cancel["params"]["sessionId"].as_str(), cancel.get("id")), (Some("session/cancel"), Some("sess-1"), None), "a notification for the open session");
        for n in 6..=9 {
            failing_round(&r, n);
        }
        assert!(rx.try_recv().is_err(), "once per turn, not at every failure after it");
        // The agent answers the prompt with `cancelled`: the turn is over and the guard looks again.
        r.handle_line(json!({ "jsonrpc": "2.0", "id": 3, "result": { "stopReason": "cancelled" } }).to_string());
        for n in 10..=14 {
            failing_round(&r, n);
        }
        assert!(rx.try_recv().is_ok(), "the next turn's loop is cut too");
    }

    /// A steering prompt the agent rejects while an earlier prompt still runs answers a prompt, but the turn goes on: the
    /// guard keeps what it counted, and a turn it already cancelled is not cancelled again (#47457).
    #[tokio::test]
    async fn a_rejected_steering_prompt_does_not_reset_the_guard_while_the_turn_goes_on() {
        let (r, mut rx) = reader();
        r.outstanding_prompt_ids_clone.lock().unwrap().extend([3, 4]);
        for n in 1..=4 {
            failing_round(&r, n);
        }
        r.handle_line(json!({ "jsonrpc": "2.0", "id": 4, "error": { "code": -32000, "message": "busy" } }).to_string());
        assert!(rx.try_recv().is_err(), "four failures are not a loop");
        failing_round(&r, 5);
        assert!(rx.try_recv().is_ok(), "the four counted before the rejection still count");
        r.outstanding_prompt_ids_clone.lock().unwrap().insert(5);
        r.handle_line(json!({ "jsonrpc": "2.0", "id": 5, "error": { "code": -32000, "message": "busy" } }).to_string());
        for n in 6..=10 {
            failing_round(&r, n);
        }
        assert!(rx.try_recv().is_err(), "the turn was cancelled once and a rejected prompt does not cancel it again");
        // The last prompt running answers: the turn is over and the guard looks again.
        r.handle_line(json!({ "jsonrpc": "2.0", "id": 3, "result": { "stopReason": "cancelled" } }).to_string());
        for n in 11..=15 {
            failing_round(&r, n);
        }
        assert!(rx.try_recv().is_ok(), "the next turn is watched");
    }

    #[tokio::test]
    async fn nothing_is_watched_while_a_loaded_session_replays() {
        let (r, mut rx) = reader();
        r.inner_clone.lock().unwrap().loading_session = Some("old".into());
        for n in 1..=6 {
            failing_round(&r, n);
        }
        assert!(rx.try_recv().is_err(), "an earlier conversation's failures are history, not a loop");
    }

    fn prompt_sent(rx: &mut mpsc::Receiver<String>) -> (u64, String) {
        let sent: serde_json::Value = serde_json::from_str(&rx.try_recv().expect("a session/prompt")).unwrap();
        assert_eq!(sent["method"], "session/prompt");
        (sent["id"].as_u64().unwrap(), sent["params"]["prompt"][0]["text"].as_str().unwrap().to_string())
    }

    /// An agent that takes one prompt at a time (dsh) refuses a second with "a prompt is already in flight", and the
    /// message was lost while the sender was told it was delivered: it waits for the turn's end instead (#49083).
    #[tokio::test]
    async fn a_message_sent_during_a_turn_waits_for_its_end_and_goes_then_as_the_next_prompt() {
        let c = AcpController::new("tab".into(), "brake-block".into(), None, None, None, None);
        let (tx, mut rx) = mpsc::channel(32);
        {
            let mut inner = c.inner.lock().unwrap();
            inner.stdin_tx = Some(tx);
            inner.session_id = Some("sess-1".into());
        }
        let r = reader_of(&c);
        assert_eq!(c.submit_input(BlockInputUnion::data(b"first".to_vec())).unwrap(), SendOutcome::Sent);
        let (first_id, text) = prompt_sent(&mut rx);
        assert_eq!(text, "first");

        assert_eq!(c.submit_input(BlockInputUnion::data(b"second".to_vec())).unwrap(), SendOutcome::Deferred, "the answer says it waits");
        assert_eq!(c.submit_input(BlockInputUnion::data(b"third".to_vec())).unwrap(), SendOutcome::Deferred);
        assert!(rx.try_recv().is_err(), "nothing is sent while the first prompt is in flight");

        r.handle_line(json!({ "jsonrpc": "2.0", "id": first_id, "result": { "stopReason": "end_turn" } }).to_string());
        let (next_id, text) = prompt_sent(&mut rx);
        assert_eq!(text, "second\n\nthird", "what arrived during the turn goes as one prompt");
        assert_ne!(next_id, first_id);
        assert!(c.health_monitor.is_active_turn(), "the queued prompt starts the next turn");
        assert_eq!(*c.outstanding_prompt_ids.lock().unwrap(), HashSet::from([next_id]));
        assert!(c.inner.lock().unwrap().pending_prompt.is_none());

        r.handle_line(json!({ "jsonrpc": "2.0", "id": next_id, "result": { "stopReason": "end_turn" } }).to_string());
        assert!(rx.try_recv().is_err(), "nothing more is waiting");
        assert!(!c.health_monitor.is_active_turn());
        assert_eq!(c.submit_input(BlockInputUnion::data(b"after".to_vec())).unwrap(), SendOutcome::Sent, "an idle agent gets it at once");
    }

    /// The turn ends by an error (the agent refused the prompt): a message queued behind it still goes.
    #[tokio::test]
    async fn a_message_queued_behind_a_turn_that_ends_in_an_error_still_goes() {
        let c = AcpController::new("tab".into(), "brake-block".into(), None, None, None, None);
        let (tx, mut rx) = mpsc::channel(32);
        {
            let mut inner = c.inner.lock().unwrap();
            inner.stdin_tx = Some(tx);
            inner.session_id = Some("sess-1".into());
        }
        let r = reader_of(&c);
        c.submit_input(BlockInputUnion::data(b"first".to_vec())).unwrap();
        let (first_id, _) = prompt_sent(&mut rx);
        c.submit_input(BlockInputUnion::data(b"second".to_vec())).unwrap();
        r.handle_line(json!({ "jsonrpc": "2.0", "id": first_id, "error": { "code": -32000, "message": "model error" } }).to_string());
        assert_eq!(prompt_sent(&mut rx).1, "second");
    }

    /// The process is gone when the turn ends: the message stays queued for the next start, which sends it.
    #[tokio::test]
    async fn a_queued_message_stays_queued_when_the_process_is_gone_at_the_turns_end() {
        let c = AcpController::new("tab".into(), "brake-block".into(), None, None, None, None);
        let (tx, mut rx) = mpsc::channel(32);
        {
            let mut inner = c.inner.lock().unwrap();
            inner.stdin_tx = Some(tx);
            inner.session_id = Some("sess-1".into());
        }
        let r = reader_of(&c);
        c.submit_input(BlockInputUnion::data(b"first".to_vec())).unwrap();
        let (first_id, _) = prompt_sent(&mut rx);
        c.submit_input(BlockInputUnion::data(b"second".to_vec())).unwrap();
        c.inner.lock().unwrap().stdin_tx = None;
        r.handle_line(json!({ "jsonrpc": "2.0", "id": first_id, "result": { "stopReason": "end_turn" } }).to_string());
        assert_eq!(c.inner.lock().unwrap().pending_prompt.as_deref(), Some("second"));
        assert!(c.outstanding_prompt_ids.lock().unwrap().is_empty());
        assert!(!c.health_monitor.is_active_turn());
    }

    /// A message that arrives after the turn ended, before the queue was flushed, goes first with what waited, in one
    /// prompt; the flush then finds a turn in flight and sends nothing (a second prompt would be refused).
    #[tokio::test]
    async fn a_message_between_the_turns_end_and_the_flush_takes_the_queue_with_it() {
        let c = AcpController::new("tab".into(), "brake-block".into(), None, None, None, None);
        let (tx, mut rx) = mpsc::channel(32);
        {
            let mut inner = c.inner.lock().unwrap();
            inner.stdin_tx = Some(tx);
            inner.session_id = Some("sess-1".into());
        }
        let r = reader_of(&c);
        c.submit_input(BlockInputUnion::data(b"first".to_vec())).unwrap();
        let (first_id, _) = prompt_sent(&mut rx);
        c.submit_input(BlockInputUnion::data(b"queued".to_vec())).unwrap();
        // The reader has emptied the outstanding set and not yet flushed.
        c.outstanding_prompt_ids.lock().unwrap().remove(&first_id);
        assert_eq!(c.submit_input(BlockInputUnion::data(b"late".to_vec())).unwrap(), SendOutcome::Sent);
        assert_eq!(prompt_sent(&mut rx).1, "queued\n\nlate");
        r.flush_queued_prompt();
        assert!(rx.try_recv().is_err(), "nothing is sent while that prompt is in flight");
        assert!(c.inner.lock().unwrap().pending_prompt.is_none());
    }

    /// The flush leaves the queue alone while a prompt is in flight.
    #[tokio::test]
    async fn the_flush_waits_while_a_prompt_is_in_flight() {
        let c = AcpController::new("tab".into(), "brake-block".into(), None, None, None, None);
        let (tx, mut rx) = mpsc::channel(32);
        {
            let mut inner = c.inner.lock().unwrap();
            inner.stdin_tx = Some(tx);
            inner.session_id = Some("sess-1".into());
            inner.pending_prompt = Some("queued".into());
        }
        c.outstanding_prompt_ids.lock().unwrap().insert(9);
        reader_of(&c).flush_queued_prompt();
        assert!(rx.try_recv().is_err());
        assert_eq!(c.inner.lock().unwrap().pending_prompt.as_deref(), Some("queued"));
    }

    fn controller_in_session(block: &str) -> (AcpController, mpsc::Receiver<String>) {
        let c = AcpController::new("tab".into(), block.into(), None, None, None, None);
        let (tx, rx) = mpsc::channel(32);
        c.set_session_for_test(tx, "sess-1");
        (c, rx)
    }

    fn reader_for(c: &AcpController, block: &str) -> AcpStdoutReader {
        let mut r = reader_of(c);
        r.block_id_stdout = block.into();
        r
    }

    fn usage(used: u64) -> String {
        json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": { "sessionUpdate": "usage_update", "used": used, "size": 256_000 } } }).to_string()
    }

    fn end_turn(id: u64) -> String {
        json!({ "jsonrpc": "2.0", "id": id, "result": { "stopReason": "end_turn" } }).to_string()
    }

    fn announce(names: &[&str]) -> String {
        let cmds: Vec<_> = names.iter().map(|n| json!({ "name": n, "description": "x" })).collect();
        json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": { "sessionUpdate": "available_commands_update", "availableCommands": cmds } } }).to_string()
    }

    /// The agent's usage feeds the reading, and the turn's clean end holds the note naming what its harness can do.
    #[tokio::test]
    async fn a_turn_end_over_the_hint_size_holds_the_note_for_what_the_harness_offers() {
        for (names, expect_compact) in [(vec!["init", "review"], false), (vec!["init", "compact"], true)] {
            let block = format!("acp-hint-{}", uuid::Uuid::new_v4());
            let (c, mut rx) = controller_in_session(&block);
            let r = reader_for(&c, &block);
            r.handle_line(announce(&names));
            c.submit_input(BlockInputUnion::data(b"work".to_vec())).unwrap();
            let (id, _) = prompt_sent(&mut rx);
            r.handle_line(usage(130_000));
            assert_eq!(crate::backend::context_reading::get(&block).and_then(|x| x.tokens), Some(130_000));
            r.handle_line(end_turn(id));
            let (message, _held) = crate::backend::reactive::held_notes::attach(&block, "next");
            assert!(message.contains("Your context is 130K of 256K tokens."), "{message}");
            assert_eq!(message.contains("Agents compact"), expect_compact, "{message}");
            crate::backend::context_reading::forget(&block);
        }
    }

    /// A turn that ends in an error gives no hint.
    #[tokio::test]
    async fn a_turn_that_ends_in_an_error_holds_no_note() {
        let block = format!("acp-hint-{}", uuid::Uuid::new_v4());
        let (c, mut rx) = controller_in_session(&block);
        let r = reader_for(&c, &block);
        c.submit_input(BlockInputUnion::data(b"work".to_vec())).unwrap();
        let (id, _) = prompt_sent(&mut rx);
        r.handle_line(usage(130_000));
        r.handle_line(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32603, "message": "model error" } }).to_string());
        let (message, _held) = crate::backend::reactive::held_notes::attach(&block, "next");
        assert_eq!(message, "next");
        crate::backend::context_reading::forget(&block);
    }

    /// A new process has announced nothing yet: the commands of the old one don't count for it.
    #[tokio::test]
    async fn the_announced_commands_are_forgotten_when_the_agent_starts_again() {
        let block = format!("acp-cmds-{}", uuid::Uuid::new_v4());
        let (c, _rx) = controller_in_session(&block);
        let r = reader_for(&c, &block);
        r.handle_line(announce(&["/compact"]));
        assert!(r.offers_compaction(), "a leading slash is not part of the name");
        c.inner.lock().unwrap().announced_commands = None;
        assert!(!r.offers_compaction());
    }

    /// The flush cannot enqueue (the writer has gone): what was queued stays queued for the next start.
    #[tokio::test]
    async fn a_queue_the_flush_cannot_enqueue_stays_queued() {
        let block = format!("acp-flush-{}", uuid::Uuid::new_v4());
        let (c, rx) = controller_in_session(&block);
        let r = reader_for(&c, &block);
        c.inner.lock().unwrap().pending_prompt = Some("queued".into());
        drop(rx);
        r.flush_queued_prompt();
        assert_eq!(c.inner.lock().unwrap().pending_prompt.as_deref(), Some("queued"));
        assert!(c.outstanding_prompt_ids.lock().unwrap().is_empty());
        assert!(!c.health_monitor.is_active_turn());
    }

    /// What each pinned harness announced in a recorded signed-out probe, and so whether AgentMux offers its agents
    /// compaction: only OpenCode answers `session/new` signed out, with commands that do not include `compact`; the
    /// others announce nothing there (dsh) or need a sign-in first (Pi, Copilot, Grok), so nothing is offered yet.
    #[tokio::test]
    async fn the_recorded_harness_answers_say_what_each_announces() {
        let fixtures: [(&str, &str, Option<Vec<&str>>); 5] = [
            ("dsh", include_str!("acp_fixtures/dsh-0.2.2-rc.5-signed-out.jsonl"), None),
            ("pi", include_str!("acp_fixtures/pi-acp-0.0.35-signed-out.jsonl"), None),
            ("grok", include_str!("acp_fixtures/grok-1.0.92-signed-out.jsonl"), None),
            ("copilot", include_str!("acp_fixtures/copilot-1.0.115-signed-out.jsonl"), None),
            ("opencode", include_str!("acp_fixtures/opencode-1.19.6-signed-out.jsonl"), Some(vec!["customize-opencode", "init", "review"])),
        ];
        for (name, lines, announced) in fixtures {
            let c = AcpController::new("tab".into(), format!("acp-fixture-{name}"), None, None, None, None);
            let r = reader_of(&c);
            for line in lines.lines() {
                r.handle_line(line.to_string());
            }
            assert_eq!(c.inner.lock().unwrap().announced_commands.as_ref().map(|v| v.iter().map(|c| c.name.as_str()).collect::<Vec<_>>()), announced, "{name}");
            assert!(!r.offers_compaction(), "{name} offers no compaction");
        }
    }

    /// A harness announces what it can do before it answers `session/load`: those commands count, because a restored agent
    /// would otherwise refuse `Agents compact` until the harness happened to announce them again (#8943).
    #[tokio::test]
    async fn commands_announced_while_a_session_loads_are_kept() {
        let c = AcpController::new("tab".into(), "acp-load".into(), None, None, None, None);
        let r = reader_of(&c);
        {
            let mut inner = c.inner.lock().unwrap();
            inner.loading_session = Some("old-sid".into());
            inner.session_request_id = Some(5);
        }
        r.handle_line(announce(&["compact"]));
        assert!(r.offers_compaction(), "announced during the replay");
    }

    /// The compaction is the `/compact` prompt's, and only that prompt's end finishes it: an error answering another prompt
    /// while it runs neither drops it nor ends it (#8943).
    #[tokio::test]
    async fn a_compaction_belongs_to_the_prompt_that_carried_it() {
        let block = format!("acp-compact-{}", uuid::Uuid::new_v4());
        let (c, mut rx) = controller_in_session(&block);
        let r = reader_for(&c, &block);
        r.handle_line(usage(400_000));
        crate::backend::context_reading::begin_acp_compaction(&block);
        c.submit_input(BlockInputUnion::data(b"/compact".to_vec())).unwrap();
        let (id, text) = prompt_sent(&mut rx);
        assert_eq!(text, "/compact");
        r.handle_line(json!({ "jsonrpc": "2.0", "id": id + 100, "error": { "code": -32603, "message": "an earlier prompt" } }).to_string());
        assert!(crate::backend::context_reading::get(&block).is_some_and(|x| x.compacting), "still compacting");
        r.handle_line(usage(390_000));
        r.handle_line(end_turn(id));
        r.handle_line(usage(60_000));
        let (message, _held) = crate::backend::reactive::held_notes::attach(&block, "next");
        assert!(message.contains("Compacted: 400K to 60K tokens."), "{message}");
        crate::backend::context_reading::forget(&block);
    }

    /// `Agents fresh` forgets the saved session, so the launch that follows asks every harness for `session/new` and not
    /// `session/resume` of the old one: checked against each harness's recorded `initialize` answer, where the same answer
    /// with a saved session asks to load or resume it.
    #[tokio::test]
    async fn after_a_fresh_start_every_recorded_harness_is_asked_for_a_new_session() {
        let fixtures = [
            ("dsh", include_str!("acp_fixtures/dsh-0.2.2-rc.5-signed-out.jsonl")),
            ("pi", include_str!("acp_fixtures/pi-acp-0.0.35-signed-out.jsonl")),
            ("grok", include_str!("acp_fixtures/grok-1.0.92-signed-out.jsonl")),
            ("copilot", include_str!("acp_fixtures/copilot-1.0.115-signed-out.jsonl")),
            ("opencode", include_str!("acp_fixtures/opencode-1.19.6-signed-out.jsonl")),
        ];
        for (name, lines) in fixtures {
            let initialized = lines.lines().find(|l| l.contains("\"agentCapabilities\"")).expect("the initialize answer");
            let method_after = |saved: Option<&str>| {
                let c = AcpController::new("tab".into(), format!("acp-fresh-{name}"), None, None, None, None);
                let (tx, mut rx) = mpsc::channel(8);
                {
                    let mut inner = c.inner.lock().unwrap();
                    inner.stdin_tx = Some(tx);
                    inner.init_request_id = Some(1);
                    inner.resume_session_id = saved.map(str::to_string);
                }
                reader_of(&c).handle_line(initialized.to_string());
                serde_json::from_str::<serde_json::Value>(&rx.try_recv().expect("a session request")).unwrap()["method"].as_str().unwrap().to_string()
            };
            assert_eq!(method_after(None), "session/new", "{name}: a fresh start opens a new session");
            assert_ne!(method_after(Some("old-sid")), "session/new", "{name}: a saved session would be taken back");
        }
    }

    /// `Agents compact` is offered by what the harness announced: a `compact` with an input hint takes a focus, one
    /// without takes none, and a harness that announced no `compact` is refused with what to do instead.
    #[tokio::test]
    async fn the_compaction_request_follows_what_the_harness_announced() {
        let c = AcpController::new("tab".into(), "acp-request".into(), None, None, None, None);
        let r = reader_of(&c);
        assert_eq!(c.compaction_request(), Err(crate::backend::context_reading::ACP_NO_COMPACT));
        r.handle_line(announce(&["init", "review"]));
        assert_eq!(c.compaction_request(), Err(crate::backend::context_reading::ACP_NO_COMPACT));
        r.handle_line(announce(&["compact"]));
        assert_eq!(c.compaction_request(), Ok(false));
        r.handle_line(json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": { "sessionUpdate": "available_commands_update", "availableCommands": [{ "name": "compact", "description": "x", "input": { "hint": "instructions" } }] } } }).to_string());
        assert_eq!(c.compaction_request(), Ok(true));
    }

    fn one_turn(r: &AcpStdoutReader, c: &AcpController, rx: &mut mpsc::Receiver<String>, text: &str, used: u64) {
        c.submit_input(BlockInputUnion::data(text.as_bytes().to_vec())).unwrap();
        let (id, sent) = prompt_sent(rx);
        assert_eq!(sent, text);
        r.handle_line(usage(used));
        r.handle_line(end_turn(id));
    }

    /// Reaching `agent:compactat` (600K when unset) sends one `/compact` after the turn. A later turn still over the
    /// line sends none; dropping under it and crossing again sends one more. The count is the manual compact's.
    #[tokio::test]
    async fn crossing_the_compact_point_sends_one_compact_after_the_turn() {
        let block = format!("acp-auto-{}", uuid::Uuid::new_v4());
        let (c, mut rx) = controller_in_session(&block);
        let r = reader_for(&c, &block);
        r.handle_line(announce(&["compact"]));
        one_turn(&r, &c, &mut rx, "work", 599_999);
        assert!(rx.try_recv().is_err(), "under the point");
        one_turn(&r, &c, &mut rx, "work", 600_000);
        let (cid, text) = prompt_sent(&mut rx);
        assert_eq!(text, "/compact");
        assert!(crate::backend::context_reading::get(&block).is_some_and(|x| x.compacting));
        r.handle_line(usage(610_000));
        r.handle_line(end_turn(cid));
        r.handle_line(usage(610_000));
        assert_eq!(crate::backend::context_reading::get(&block).unwrap().compactions, 1);
        let (message, _held) = crate::backend::reactive::held_notes::attach(&block, "next");
        assert!(message.contains("still 610K"), "{message}");
        one_turn(&r, &c, &mut rx, "work", 620_000);
        assert!(rx.try_recv().is_err(), "still over the line");
        one_turn(&r, &c, &mut rx, "work", 100_000);
        one_turn(&r, &c, &mut rx, "work", 600_000);
        assert_eq!(prompt_sent(&mut rx).1, "/compact");
        crate::backend::context_reading::forget(&block);
    }

    /// After the session's first turn, silence means it can't be compacted. A later `compact` clears that;
    /// a list without it sets it again. An error turn counts. Nothing is sent, including before the turn.
    #[tokio::test]
    async fn a_harness_without_the_compact_command_gets_none() {
        let block = format!("acp-auto-{}", uuid::Uuid::new_v4());
        let (c, mut rx) = controller_in_session(&block);
        let r = reader_for(&c, &block);
        let note = || crate::backend::context_reading::get(&block).and_then(|reading| crate::backend::context_reading::acp_compact_note(&reading));
        assert_eq!(note(), None, "before any turn");
        c.submit_input(BlockInputUnion::data(b"work".to_vec())).unwrap();
        let (id, _) = prompt_sent(&mut rx);
        r.handle_line(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32603, "message": "model error" } }).to_string());
        assert_eq!(note(), Some(crate::backend::context_reading::ACP_NO_COMPACT));
        assert!(rx.try_recv().is_err(), "an error turn sends nothing");
        r.handle_line(announce(&["compact"]));
        assert_eq!(note(), None, "a compact command clears it");
        r.handle_line(announce(&["init", "review"]));
        assert_eq!(note(), Some(crate::backend::context_reading::ACP_NO_COMPACT));
        one_turn(&r, &c, &mut rx, "work", 700_000);
        assert!(rx.try_recv().is_err(), "a list without compact sends nothing");
        crate::backend::context_reading::forget(&block);
    }
}
