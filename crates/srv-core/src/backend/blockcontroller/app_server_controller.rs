// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! First-class controller shell for a Codex App Server process.
//!
//! The protocol implementation lives in [`super::app_server`] and
//! [`super::app_server_protocol`]. This module owns the AgentMux controller
//! lifecycle: command construction, process/thread startup, turn dispatch,
//! block output publication, and shutdown. Codex remains opt-in until the
//! provider registry flips its controller type.

use crate::backend::message_origin::RecordOrigin;
#[cfg(windows)]
use agentmux_common::win32::NoWindow;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use tokio::process::Command;

use super::app_server::{AppServerError, AppServerExit, AppServerIncoming, AppServerLimits, AppServerProcess};
use super::app_server_protocol::{
    CodexAppServerEvent, CodexAppServerProtocolError, CodexAppServerSession, ThreadStartOptions,
};
use super::core;
use super::health::{PassStats, TurnActivityTracker};
use super::{
    BlockControllerRuntimeStatus, BlockInputUnion, Controller, STATUS_DONE, STATUS_INIT,
    STATUS_RUNNING,
};
use crate::backend::eventbus::EventBus;
use crate::backend::storage::filestore::FileStore;
use crate::backend::storage::store::Store;
use crate::backend::mps;

const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(10);
const OPERATION_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a turn that could not be started waits to see whether the process is ending.
const EXIT_WAIT: Duration = Duration::from_secs(2);

/// A message waiting for its turn: the words, and the pictures that go with them (paths of files on this machine).
#[derive(Debug, Clone, PartialEq, Eq)]
struct QueuedMessage {
    text: String,
    images: Vec<String>,
    /// Who sent it, and srv's own notes appended to `text`. Another person's goes with them if they are removed while it waits.
    record: Option<RecordOrigin>,
}

impl From<String> for QueuedMessage {
    fn from(text: String) -> Self {
        Self { text, images: Vec::new(), record: None }
    }
}

struct AppServerInner {
    proc_status: String,
    proc_exit_code: i32,
    /// The last process was ended because it was asked to; cleared when one runs.
    stop_asked: bool,
    status_version: i32,
    process: Option<Arc<AppServerProcess>>,
    session: Option<Arc<CodexAppServerSession>>,
    pending_messages: VecDeque<QueuedMessage>,
}

/// Controller for one isolated `codex app-server --listen stdio://` child.
pub struct AppServerController {
    block_id: String,
    inner: Arc<Mutex<AppServerInner>>,
    broker: Option<Arc<mps::Broker>>,
    event_bus: Option<Arc<EventBus>>,
    mstore: Option<Arc<Store>>,
    identity_store: Option<Arc<Store>>,
    filestore: Option<Arc<FileStore>>,
    health_monitor: Arc<TurnActivityTracker>,
    self_ref: Mutex<Option<Weak<Self>>>,
    /// One start at a time: a message and the window that shows the pane can't both start it.
    start_lock: Mutex<()>,
}

impl AppServerController {
    pub fn new(
        block_id: String,
        broker: Option<Arc<mps::Broker>>,
        event_bus: Option<Arc<EventBus>>,
        mstore: Option<Arc<Store>>,
        filestore: Option<Arc<FileStore>>,
    ) -> Self {
        let broker_for_turns = broker.clone();
        Self {
            block_id: block_id.clone(),
            inner: Arc::new(Mutex::new(AppServerInner {
                proc_status: STATUS_INIT.to_string(),
                proc_exit_code: 0,
                stop_asked: false,
                status_version: 0,
                process: None,
                session: None,
                pending_messages: VecDeque::new(),
            })),
            broker,
            event_bus,
            mstore,
            identity_store: None,
            filestore,
            health_monitor: Arc::new(TurnActivityTracker::for_block(block_id, broker_for_turns.as_ref())),
            self_ref: Mutex::new(None),
            start_lock: Mutex::new(()),
        }
    }

    /// Run the app server of the pane `block_meta` describes, in the block's process tracker.
    fn spawn_tracked(&self, block_meta: &crate::backend::obj::MetaMapType) -> Result<Arc<AppServerProcess>, String> {
        let mut command = self.command_from_meta(block_meta)?;
        crate::backend::process_tracker::registry::place_spawn(&self.block_id, &mut command, true);
        let process = Arc::new(AppServerProcess::spawn(command, AppServerLimits::default()).map_err(|error| error.to_string())?);
        if let Some(pid) = process.pid() {
            crate::backend::process_tracker::registry::track_spawned_agent(&self.block_id, pid);
        }
        let (runs, ended) = (super::one_live_pane::Process::started_in(&self.block_id), process.ended());
        tokio::spawn(async move {
            ended.await;
            drop(runs);
        });
        Ok(process)
    }

    /// The store the Vault is opened from, for a `vault:<entry id>` held by a credential variable.
    pub fn with_identity_store(mut self, identity_store: Option<Arc<Store>>) -> Self {
        self.identity_store = identity_store;
        self
    }

    pub fn set_self_ref(self: &Arc<Self>) {
        *self.self_ref.lock().unwrap() = Some(Arc::downgrade(self));
    }

    fn set_status(&self, status: &str) {
        // Scoped: `publish_status` -> `get_runtime_status` re-locks `self.inner`.
        // Holding this guard across that call deadlocks (std::sync::Mutex isn't
        // reentrant) — masked in the existing unit tests because they all
        // construct the controller with `broker: None`, which short-circuits
        // `publish_status` before it ever re-locks. Any real controller (always
        // built with `Some(broker)`) would hang the instant `start()` calls
        // `set_status(STATUS_RUNNING)`.
        {
            let mut inner = self.inner.lock().unwrap();
            inner.proc_status = status.to_string();
            inner.status_version += 1;
            inner.stop_asked &= status != STATUS_RUNNING;
        }
        self.publish_status();
    }

    /// A turn that did not start is over. The process goes on, idle, unless it is gone: the status says which, as the check
    /// for a second pane (`one_live_pane::runs_in`) and a window read it.
    fn turn_did_not_start(&self) {
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.process.is_none() {
                inner.proc_status = STATUS_DONE.to_string();
            }
            inner.status_version += 1;
        }
        self.publish_status();
    }

    pub(crate) fn exit_was_asked_for(&self) -> bool {
        self.inner.lock().unwrap().stop_asked
    }

    fn publish_status(&self) {
        if let Some(broker) = &self.broker {
            super::publish_controller_status(broker, &self.get_runtime_status());
        }
    }

    fn command_from_meta(
        &self,
        block_meta: &crate::backend::obj::MetaMapType,
    ) -> Result<Command, String> {
        let pane = crate::backend::cli_saved_path::PaneHandles { broker: self.broker.as_ref(), filestore: self.filestore.as_ref(), mstore: self.mstore.as_ref(), block_id: &self.block_id };
        let executable = crate::backend::cli_saved_path::cli_for_start(&crate::backend::obj::meta_get_string(block_meta, "cmd", "codex"), pane);
        let args = match block_meta.get("cmd:args") {
            Some(serde_json::Value::Array(values)) => values
                .iter()
                .filter_map(|value| value.as_str().map(str::to_string))
                .collect::<Vec<_>>(),
            _ => vec![
                "app-server".to_string(),
                "--listen".to_string(),
                "stdio://".to_string(),
            ],
        };
        if args.is_empty() {
            return Err("App Server command must include app-server arguments".to_string());
        }
        let working_dir = crate::backend::obj::meta_get_string(block_meta, "cmd:cwd", "");
        let mut env_vars = super::cmd_env_of(block_meta);
        crate::backend::spawn_env::vault_refs::resolve_for_launch(
            &mut env_vars,
            block_meta,
            &self.block_id,
            self.mstore.as_deref(),
            self.identity_store.as_deref(),
        );
        // Identity M4b-2 (spec §6.5.8): carry the block's row UID + token.
        // Buys no attribution today — no provider maps to App Server, and
        // codex is not given agentmux-mcp — but keeps the counters true.
        if let Some(mstore) = &self.mstore {
            crate::backend::spawn_env::block_identity::carry_block_identity_env(
                mstore,
                &self.block_id,
                &mut env_vars,
            );
        }
        // The workspace the "Your workspace" Operator Config entry points at.
        crate::backend::spawn_env::block_identity::carry_agent_workdir_env(&mut env_vars, block_meta);
        crate::backend::spawn_env::workspaces::record_launch_workspace(&self.block_id, &env_vars);
        crate::backend::gh_guard::apply_gh_guard(&mut env_vars);
        crate::backend::git_program_settings::apply_for_spawn(&mut env_vars, block_meta);
        crate::backend::account_login_guard::strip_account_login(&mut env_vars);
        // Identity M4a: record what this process is actually given.
        crate::backend::identity_spawn::record_process_spawn(
            &self.block_id,
            crate::backend::identity_spawn::SpawnPath::AppServer,
            &env_vars,
        );
        super::launch_note::note(&self.block_id, &self.mstore, &env_vars, &working_dir);
        let mut command = crate::backend::pane_env::make_cli_cmd(&executable);
        command.args(args);
        core::apply_working_dir(&mut command, &self.block_id, &working_dir, &env_vars);
        #[cfg(windows)]
        {
            command.no_window();
        }
        Ok(command)
    }

    /// `global_zone` is resolved once per process by `spawn_event_loop`, not
    /// per frame: resolving reads the block from the store, and frames arrive
    /// many times a second while a turn streams.
    fn publish_protocol_frame(&self, frame: serde_json::Value, global_zone: Option<&str>) {
        let line = format!("{}\n", frame);
        if let Some(broker) = &self.broker {
            broker.publish_event::<crate::backend::mps_events::AppServerOutput>(&crate::backend::mps_events::ProtocolFrame(frame.clone()), vec![format!("block:{}", self.block_id)], 1);
        }
        if let (Some(filestore), Some(broker)) = (&self.filestore, &self.broker) {
            // Mirrored into the agent's global zone like every other agent's
            // output (Phase 5a-3c): a pane reads the global zone when the
            // block has an agentId, so frames written only to the block file
            // were missing from its history.
            super::shell::handle_append_block_file(
                broker,
                &self.block_id,
                "output",
                line.as_bytes(),
                Some(filestore),
                global_zone,
            );
        }
    }

    fn spawn_event_loop(
        &self,
        process: Arc<AppServerProcess>,
        session: Arc<CodexAppServerSession>,
    ) {
        let weak = self.self_ref.lock().unwrap().clone();
        // The agent's global transcript zone, resolved once for this process
        // (as the host and container spawn paths do), not per frame.
        let global_zone = crate::backend::transcript::append::resolve_global_output_zone(&self.mstore, &self.block_id);
        tokio::spawn(async move {
            // The running turn's figures, for its ledger: summed over its model
            // calls, reset when a call reports a different turn.
            let mut turn_usage = CodexTurnUsage::default();
            while let Some(incoming) = process.transport.next_incoming().await {
                if let AppServerIncoming::Notification { method, params } = &incoming {
                    turn_usage.note(method, params);
                }
                // KNOWN GAP (ReAgent P1, PR #3215, tracked for a follow-up PR, not
                // fixed here): frontend/app/view/agent/providers/codex-translator.ts
                // (selected for outputFormat "codex-json") only understands the
                // dotted `codex exec --json` event shapes (e.g. `item.completed`) —
                // it has no branch for either envelope type below, so this frame is
                // persisted/broadcast but never rendered in the pane. Fixing this is
                // a frontend rendering-pipeline change (needs its own dev-server
                // verification per this repo's UI-change policy), not a mechanical
                // backend patch, so it's deliberately left for a follow-up PR rather
                // than rushed in alongside this one's already-large fix history.
                let frame = match &incoming {
                    AppServerIncoming::Notification { method, params } => {
                        serde_json::json!({"type":"codex_app_server","method":method,"params":params})
                    }
                    AppServerIncoming::Request {
                        id: _,
                        method,
                        params,
                    } => {
                        serde_json::json!({"type":"codex_app_server_request","method":method,"params":params})
                    }
                };
                if let Some(controller) = weak.as_ref().and_then(Weak::upgrade) {
                    controller.health_monitor.note_output();
                    controller.publish_protocol_frame(frame, global_zone.as_deref());
                    match incoming {
                        notification @ AppServerIncoming::Notification { .. } => {
                            if let Ok(event) = session.apply_incoming(notification) {
                                if let CodexAppServerEvent::TurnCompleted { status, .. } = &event {
                                    if status == "failed" {
                                        controller.health_monitor.note_turn_failed();
                                    }
                                    controller.health_monitor.end_pass(turn_usage.take());
                                    controller.set_status(STATUS_RUNNING);
                                    if status == "completed" {
                                        crate::backend::agent_state::clear_launch_mark(&controller.block_id, &controller.mstore, &controller.event_bus);
                                    }
                                    // Send the next queued message (if any) now that
                                    // the turn it collided with has finished — one at
                                    // a time, since only one turn can be active. Any
                                    // remainder stays queued for the NEXT completion.
                                    let next_message =
                                        controller.inner.lock().unwrap().pending_messages.pop_front();
                                    if let Some(next_message) = next_message {
                                        controller.spawn_turn(session.clone(), next_message);
                                    }
                                }
                            }
                        }
                        request @ AppServerIncoming::Request { .. } => {
                            if let Err(error) = session.accept_server_request(request) {
                                tracing::warn!(block_id = %controller.block_id, error = %error, "Codex App Server request rejected");
                            }
                        }
                    }
                }
            }
            // The transport closed (EOF/crash/shutdown). Reap the child for its
            // real exit status instead of hardcoding one, and clear the process/
            // session so a subsequent `start()` (resync) doesn't see a stale
            // `process.is_some()` and wrongly no-op on a controller that is, from
            // here on, actually done.
            let exit_code = match process.wait_for_exit().await {
                Ok(AppServerExit::Clean { code, .. })
                | Ok(AppServerExit::BeforeInitialize { code, .. })
                | Ok(AppServerExit::NonZero { code, .. }) => code.unwrap_or(1),
                _ => 1,
            };
            if let Some(controller) = weak.as_ref().and_then(Weak::upgrade) {
                controller.on_process_exit(&process, exit_code);
            }
        });
    }

    /// `process` has ended and its last frames are read. A turn it left unfinished is a failure of the agent; the state is cleared
    /// so that a later `start()` starts a new process.
    fn on_process_exit(&self, process: &Arc<AppServerProcess>, exit_code: i32) {
        let mut inner = self.inner.lock().unwrap();
        // Only for the process that is still this controller's. A stop, or a signal sent to the pane, takes the process out at once,
        // and a restart can have put a new one in before the old one's end is seen here.
        if !inner.process.as_ref().is_some_and(|current| Arc::ptr_eq(current, process)) {
            return;
        }
        inner.process = None;
        inner.session = None;
        inner.proc_exit_code = exit_code;
        drop(inner);
        if self.health_monitor.is_active_turn() {
            // The failure first: whoever reacts to the turn's end reads it from the block.
            let failure = crate::agents::failure::classify_cut_off(exit_code, process.exit_signal(), &process.stderr_snapshot());
            super::persistent::surface_failure(&self.block_id, &failure, self.broker.as_deref(), &self.mstore, &self.event_bus);
        }
        self.health_monitor.set_exited(exit_code);
        self.set_status(STATUS_DONE);
    }

    /// The process a stop took out has ended. Not told once a message sent right after the stop started another: the turn is that one's.
    fn on_stopped_process_exit(&self, exit_code: i32) {
        let mut inner = self.inner.lock().unwrap();
        if inner.process.is_some() {
            return;
        }
        inner.proc_exit_code = exit_code;
        drop(inner);
        self.health_monitor.set_exited(exit_code);
    }

    fn spawn_turn(&self, session: Arc<CodexAppServerSession>, message: QueuedMessage) {
        let health = self.health_monitor.clone();
        let weak = self.self_ref.lock().unwrap().clone();
        let process = self.inner.lock().unwrap().process.clone();
        health.set_active_turn(true);
        self.set_status(STATUS_RUNNING);
        // Kept alongside `message` (which `start_turn` consumes) so a
        // `TurnAlreadyActive` rejection can be requeued instead of lost.
        let requeue_message = message.clone();
        tokio::spawn(async move {
            if let Err(error) = session.start_turn(message.text, message.images, OPERATION_TIMEOUT).await {
                // `TurnAlreadyActive` means a DIFFERENT turn is still running —
                // this attempt (queued via `send_message`, which already returned
                // `Ok` to its caller) was rejected, but the original turn and the
                // process behind it are still very much alive. Treating that the
                // same as a real failure marked a live controller STATUS_DONE and
                // health inactive out from under its own running turn.
                let turn_already_active =
                    matches!(error, CodexAppServerProtocolError::TurnAlreadyActive(_));
                // The process ended before it answered: what sees its end (`on_process_exit`, or the stop that ended it) ends the
                // turn too, and says why.
                if let (CodexAppServerProtocolError::Transport(AppServerError::Closed | AppServerError::Io(_)), Some(process)) = (&error, process) {
                    if tokio::time::timeout(EXIT_WAIT, process.wait_for_exit()).await.is_ok() {
                        return;
                    }
                }
                if !turn_already_active {
                    health.note_turn_failed();
                    health.set_active_turn(false);
                }
                if let Some(controller) = weak.and_then(|weak| Weak::upgrade(&weak)) {
                    if turn_already_active {
                        // ReAgent P1 on PR #3215's second review: don't just log and
                        // drop it — `send_message` already told its caller `Ok`, so
                        // this is the only chance to actually deliver it. Queue it
                        // for `spawn_event_loop`'s `TurnCompleted` handler to send
                        // once the turn that's currently active finishes.
                        controller
                            .inner
                            .lock()
                            .unwrap()
                            .pending_messages
                            .push_back(requeue_message);
                    } else {
                        controller.turn_did_not_start();
                    }
                    tracing::warn!(
                        block_id = %controller.block_id,
                        error = %error,
                        turn_already_active,
                        "Codex App Server turn failed to start"
                    );
                }
            }
        });
    }

    pub fn send_message(&self, message: String) -> Result<(), String> {
        self.send_message_from(message, Vec::new(), false, None)
    }

    /// [`send_message`](Self::send_message), saying where the message came from. The App Server puts
    /// the user's words in no frame of its own, so srv stores them as a user record with that origin
    /// (`prompt_record`) once the controller has them; with no `record` nothing is stored. `shown_by_pane`:
    /// the pane typed it and already shows it.
    /// `images`: the pictures the message carries, as paths of files on this machine; the App Server's model
    /// sees each one (`localImage`), besides the numbered path list the words already hold.
    pub fn send_message_from(&self, message: String, images: Vec<String>, shown_by_pane: bool, record: Option<&RecordOrigin>) -> Result<(), String> {
        let words = record.map(|_| message.clone());
        self.queue_or_start_turn(QueuedMessage { text: message, images, record: record.cloned() })?;
        if let Some(words) = words {
            let records = super::prompt_record::PromptRecords { broker: self.broker.clone(), filestore: self.filestore.clone(), mstore: self.mstore.clone() };
            records.write(&self.block_id, &words, shown_by_pane, record);
        }
        Ok(())
    }

    /// Drop the messages waiting for a turn that another person under one of `person_ids` sent.
    pub fn drop_queued_from(&self, person_ids: &[String]) -> usize {
        let mut inner = self.inner.lock().unwrap();
        let before = inner.pending_messages.len();
        inner.pending_messages.retain(|m| !m.record.as_ref().is_some_and(|r| r.from_other_person_in(person_ids)));
        before - inner.pending_messages.len()
    }

    fn queue_or_start_turn(&self, message: QueuedMessage) -> Result<(), String> {
        let session = {
            let mut inner = self.inner.lock().unwrap();
            match inner.session.clone() {
                Some(session) => Some(session),
                None if inner.process.is_some() => {
                    inner.pending_messages.push_back(message.clone());
                    None
                }
                None => return Err("Codex App Server is not initialized".to_string()),
            }
        };
        if let Some(session) = session {
            self.spawn_turn(session, message);
        }
        Ok(())
    }

    /// Clear a dead process/session so a later `start()` (resync) doesn't see
    /// its own stale `process.is_some()` guard and wrongly no-op instead of
    /// respawning. ReAgent P1 on PR #3215's third review: `start()`'s own
    /// initialize/thread-setup failure branches set STATUS_DONE and shut the
    /// process down without this, unlike the analogous EOF path in
    /// `spawn_event_loop` — a handshake failure permanently bricked the block
    /// with no recovery short of replacing the controller entirely.
    fn clear_process_and_session(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.process = None;
        inner.session = None;
    }

    fn stop_process(&self) {
        // Cleared SYNCHRONOUSLY, before the async shutdown even starts —
        // not after it completes. ReAgent P1, PR 3215 (3rd review): stop()
        // sets the caller's new_status synchronously right after calling
        // this, but the old version only cleared inner.process/session
        // inside the spawned task, after up to the 2s shutdown grace
        // period. A resync_controller call landing in that window saw the
        // new terminal status, called start(), but start()'s
        // process.is_some() guard was still true from the stale handle —
        // silently no-op'd instead of respawning. Taking the process out
        // of `inner` here (not just cloning it) means start()'s guard sees
        // the truth immediately; the actual OS-level kill still happens in
        // the background using this locally-owned handle.
        let process = {
            let mut inner = self.inner.lock().unwrap();
            inner.session = None;
            inner.stop_asked |= inner.process.is_some();
            inner.process.take()
        };
        let weak = self.self_ref.lock().unwrap().clone();
        if let Some(process) = process {
            // Now, not at the exit: the caller tells the status next, and that is the last one a window hears.
            self.health_monitor.cut_off_turn();
            tokio::spawn(async move {
                let exit = process.shutdown(Duration::from_secs(2)).await;
                let exit_code = match exit {
                    Ok(AppServerExit::Clean { code, .. })
                    | Ok(AppServerExit::BeforeInitialize { code, .. })
                    | Ok(AppServerExit::NonZero { code, .. }) => code.unwrap_or(0),
                    _ => 0,
                };
                if let Some(controller) = weak.and_then(|weak| Weak::upgrade(&weak)) {
                    controller.on_stopped_process_exit(exit_code);
                }
            });
        }
    }
}

impl super::resync_steps::LeftStopped for AppServerController {
    fn left_stopped(&self) {
        self.set_status(STATUS_DONE);
    }
}

impl Controller for AppServerController {
    fn start(
        &self,
        block_meta: crate::backend::obj::MetaMapType,
        _rt_opts: Option<serde_json::Value>,
        _force: bool,
    ) -> Result<(), String> {
        let _one_at_a_time = self.start_lock.lock().unwrap();
        if self.inner.lock().unwrap().process.is_some() {
            return Ok(());
        }
        let _claim = super::one_live_pane::may_start(&self.mstore, &self.block_id, &block_meta)?;
        let process = self.spawn_tracked(&block_meta)?;
        let process_for_task = process.clone();
        let weak = self.self_ref.lock().unwrap().clone();
        self.inner.lock().unwrap().process = Some(process.clone());
        self.health_monitor.note_spawned();
        self.set_status(STATUS_RUNNING);
        super::one_live_pane::runs_here(&self.block_id, &self.mstore, &self.event_bus, self.broker.as_deref());
        tokio::spawn(async move {
            let Some(controller) = weak.and_then(|weak| Weak::upgrade(&weak)) else {
                return;
            };
            if let Err(error) = process_for_task
                .transport
                .initialize(INITIALIZE_TIMEOUT)
                .await
            {
                tracing::warn!(block_id = %controller.block_id, error = %error, "Codex App Server initialize failed");
                controller.set_status(STATUS_DONE);
                controller.clear_process_and_session();
                let _ = process_for_task.shutdown(Duration::from_secs(1)).await;
                return;
            }
            let transport = process_for_task.transport.clone();
            let session = Arc::new(CodexAppServerSession::new(transport));
            let cwd = crate::backend::obj::meta_get_string(&block_meta, "cmd:cwd", "");
            let model = crate::backend::obj::meta_get_string(&block_meta, "agent:model", "");
            let stored_thread =
                crate::backend::obj::meta_get_string(&block_meta, "agent:sessionid", "");
            let thread = if stored_thread.is_empty() {
                session
                    .start_thread(
                        ThreadStartOptions {
                            model: (!model.is_empty()).then_some(model),
                            cwd: (!cwd.is_empty()).then_some(cwd),
                            ..Default::default()
                        },
                        OPERATION_TIMEOUT,
                    )
                    .await
            } else {
                session
                    .resume_thread(
                        stored_thread,
                        (!model.is_empty()).then_some(model),
                        (!cwd.is_empty()).then_some(cwd),
                        OPERATION_TIMEOUT,
                    )
                    .await
            };
            let thread_id = match thread {
                Ok(thread_id) => thread_id,
                Err(error) => {
                    tracing::warn!(block_id = %controller.block_id, error = %error, "Codex App Server thread setup failed");
                    controller.set_status(STATUS_DONE);
                    controller.clear_process_and_session();
                    let _ = process_for_task.shutdown(Duration::from_secs(1)).await;
                    return;
                }
            };
            if let (Some(store), Some(event_bus)) = (&controller.mstore, &controller.event_bus) {
                core::persist_session_id(
                    &controller.block_id,
                    &thread_id,
                    &Some(store.clone()),
                    &Some(event_bus.clone()),
                );
            }
            controller.inner.lock().unwrap().session = Some(session.clone());
            controller.set_status(STATUS_RUNNING);
            // Only one turn can be active at a time — start just the first
            // queued message now; the rest stay queued and are sent one at a
            // time as each turn completes (spawn_event_loop's `TurnCompleted`
            // handler). Draining and spawning all of them here concurrently
            // meant every message but the first immediately hit
            // `TurnAlreadyActive` and was silently lost (ReAgent P1, PR #3215).
            let first_pending_message = controller.inner.lock().unwrap().pending_messages.pop_front();
            if let Some(first_pending_message) = first_pending_message {
                controller.spawn_turn(session.clone(), first_pending_message);
            }
            controller.spawn_event_loop(process_for_task, session);
        });
        Ok(())
    }

    fn stop(&self, _graceful: bool, new_status: &str) -> Result<(), String> {
        self.stop_process();
        self.set_status(new_status);
        Ok(())
    }

    fn take_waiting_typed(&self) -> Vec<String> {
        use crate::backend::blockcontroller::waiting_typed::{take_from, typed_words};
        let mut words = Vec::new();
        take_from(&mut self.inner.lock().unwrap().pending_messages, &mut words, |m| {
            typed_words(&m.text, m.record.as_ref().map(|r| r.notes.as_slice()).unwrap_or_default(), m.record.as_ref().map(|r| &r.origin))
        });
        words
    }

    fn take_waiting_others(&self) -> Vec<super::waiting_others::WaitingOther> {
        use crate::backend::blockcontroller::{waiting_others::WaitingOther, waiting_typed::take_from};
        let mut taken = Vec::new();
        // Its record was written when it was queued (`send_message_from`).
        take_from(&mut self.inner.lock().unwrap().pending_messages, &mut taken, |m| WaitingOther::of(&m.text, m.record.as_ref(), true));
        taken
    }

    fn get_runtime_status(&self) -> BlockControllerRuntimeStatus {
        let inner = self.inner.lock().unwrap();
        super::agent_runtime_status(
            &self.block_id,
            inner.status_version,
            &inner.proc_status,
            inner.proc_exit_code,
            self.health_monitor.is_active_turn(),
        )
        .spawned_at(self.health_monitor.spawned_at_ms())
    }

    fn send_input(&self, input: BlockInputUnion, _seq: Option<u64>) -> Result<(), String> {
        if let Some(signal) = input.sig_name.as_deref() {
            if signal == "SIGINT" || signal == "SIGTERM" {
                self.stop_process();
                // ReAgent P1, PR 3215 (3rd review): stop_process() alone
                // never updates inner.proc_status -- its spawned task only
                // clears inner.process/session once the kill actually
                // completes. Without this, get_runtime_status kept
                // reporting the pre-signal status (e.g. "running") forever
                // after a signal-triggered kill, since nothing else updates
                // it for this path (unlike Controller::stop(), which
                // already sets a caller-provided status synchronously).
                self.set_status(STATUS_DONE);
                return Ok(());
            }
            return Err(format!("unsupported App Server signal {signal}"));
        }
        if let Some(data) = input.input_data {
            let message =
                String::from_utf8(data).map_err(|error| format!("input is not UTF-8: {error}"))?;
            return self.send_message(message);
        }
        Ok(())
    }

    fn turn_tracker(&self) -> Option<Arc<TurnActivityTracker>> {
        Some(Arc::clone(&self.health_monitor))
    }

    /// An approval or user-input request the App Server queued and nobody has
    /// answered yet.
    fn awaiting_user_reply(&self) -> bool {
        // Cloned out, so the inner lock isn't held across the session's own.
        let session = self.inner.lock().unwrap().session.clone();
        session.is_some_and(|s| !s.pending_server_requests().is_empty())
    }

    /// The first request the App Server queued for the user, by the item it is about (else its own id), and the
    /// messages waiting for their turn.
    fn pending_for_devices(&self) -> super::PendingFacts {
        use super::app_server::RpcId;
        use super::app_server_protocol::ServerRequestKind;
        let (session, queued) = {
            let inner = self.inner.lock().unwrap();
            (inner.session.clone(), inner.pending_messages.len())
        };
        let open = session.and_then(|s| s.pending_server_requests().into_iter().next()).map(|request| {
            let id = request.item_id.unwrap_or(match request.id {
                RpcId::Number(id) | RpcId::String(id) => id,
                RpcId::Null => String::new(),
            });
            let kind = match request.kind {
                ServerRequestKind::UserInput | ServerRequestKind::McpElicitation => "question",
                _ => "approval",
            };
            super::PendingRequest { id, kind }
        });
        super::PendingFacts { open, queued }
    }

    fn controller_type(&self) -> &str {
        super::BLOCK_CONTROLLER_APP_SERVER
    }

    fn block_id(&self) -> &str {
        &self.block_id
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// A Codex turn's figures for the turn ledger (`PassStats`), from
/// `thread/tokenUsage/updated`: one per model call, whose `tokenUsage.last`
/// is that call's usage (`total` is the whole thread's). Codex reports no
/// cost or API time, so those stay zero.
#[derive(Default)]
struct CodexTurnUsage {
    turn_id: Option<String>,
    stats: PassStats,
}

impl CodexTurnUsage {
    fn note(&mut self, method: &str, params: &serde_json::Value) {
        if method != "thread/tokenUsage/updated" {
            return;
        }
        let Some(output) = params.pointer("/tokenUsage/last/outputTokens").and_then(|v| v.as_u64()) else {
            return;
        };
        let turn_id = params.get("turnId").and_then(|v| v.as_str()).map(str::to_string);
        if turn_id != self.turn_id {
            *self = CodexTurnUsage { turn_id, stats: PassStats::default() };
        }
        self.stats.output_tokens += output;
        self.stats.steps += 1;
    }

    /// The finished turn's figures, if any call reported usage; starts over.
    fn take(&mut self) -> Option<PassStats> {
        let stats = std::mem::take(self).stats;
        (stats.steps > 0).then_some(stats)
    }
}

#[cfg(test)]
#[path = "app_server_killed_tests.rs"]
mod killed_tests;

#[cfg(test)]
mod tests {

    /// Identity M4b-2 wiring (spec §6.5.8): with a store, the App Server
    /// command for a row-backed block carries the row's UID + token.
    #[test]
    fn an_app_server_command_carries_the_rows_identity() {
        use crate::backend::storage::agents::test_agent_def;
        let store = Arc::new(Store::open_in_memory().unwrap());
        let mut def = test_agent_def("uid-appsrv", "AppSrv", "codex", "agent", 1, "");
        store.agent_def_insert(&mut def).unwrap();
        let mut meta = crate::backend::obj::MetaMapType::new();
        meta.insert("agentId".to_string(), serde_json::json!("uid-appsrv"));
        let mut block = crate::backend::obj::Block {
            oid: "block-appsrv".to_string(),
            parentoref: String::new(),
            version: 0,
            runtimeopts: None,
            stickers: None,
            meta: meta.clone(),
            subblockids: None,
        };
        store.insert(&mut block).unwrap();
        let ctrl = AppServerController::new(
            "block-appsrv".to_string(),
            None,
            None,
            Some(store.clone()),
            None,
        );
        let command = ctrl.command_from_meta(&meta).unwrap();
        let env: std::collections::HashMap<String, String> = command
            .as_std()
            .get_envs()
            .filter_map(|(k, v)| Some((k.to_str()?.to_string(), v?.to_str()?.to_string())))
            .collect();
        assert_eq!(
            env.get("AGENTMUX_AGENT_UID").map(String::as_str),
            Some("uid-appsrv")
        );
        assert_eq!(
            env.get("AGENTMUX_AGENT_TOKEN"),
            store.agent_token_load("uid-appsrv").unwrap().as_ref()
        );
    }

    #[test]
    fn an_app_server_spawn_never_hands_the_process_a_vault_reference_as_a_credential() {
        let mut meta = crate::backend::obj::MetaMapType::new();
        meta.insert(
            "cmd:env".to_string(),
            serde_json::json!({
                "GOOGLE_CLOUD_API_KEY": "vault:entry-1",
                "GOOGLE_CLOUD_PROJECT": "a-project",
            }),
        );
        let ctrl = AppServerController::new("block-appsrv-ref".to_string(), None, None, None, None);
        let command = ctrl.command_from_meta(&meta).unwrap();
        let env: std::collections::HashMap<String, String> = command
            .as_std()
            .get_envs()
            .filter_map(|(k, v)| Some((k.to_str()?.to_string(), v?.to_str()?.to_string())))
            .collect();
        assert_eq!(env.get("GOOGLE_CLOUD_API_KEY"), None);
        assert_eq!(env.get("GOOGLE_CLOUD_PROJECT").map(String::as_str), Some("a-project"));
    }

    use super::*;
    use crate::backend::obj::MetaMapType;

    fn controller() -> AppServerController {
        AppServerController::new(
            "block-1".to_string(),
            None,
            None,
            None,
            None,
        )
    }

    #[test]
    fn starts_idle_and_reports_the_app_server_controller_type() {
        let controller = controller();
        let status = controller.get_runtime_status();
        assert_eq!(status.shellprocstatus, STATUS_INIT);
        assert_eq!(status.blockid, "block-1");
        assert!(status.is_agent_pane);
        assert_eq!(
            controller.controller_type(),
            super::super::BLOCK_CONTROLLER_APP_SERVER
        );
    }

    #[test]
    fn a_waiting_message_from_a_removed_person_is_dropped_and_no_other() {
        let controller = controller();
        let message = |text: &str, person: Option<&str>| {
            use crate::backend::message_origin::{MessageOrigin, OriginPerson, OriginRelation};
            let mut origin = MessageOrigin::from_sender("an-agent");
            origin.person = person.map(|id| OriginPerson { id: id.to_string(), name: "Pat".to_string(), relation: OriginRelation::Other });
            QueuedMessage { text: text.to_string(), images: Vec::new(), record: Some(RecordOrigin::new(origin)) }
        };
        {
            let mut inner = controller.inner.lock().unwrap();
            inner.pending_messages.push_back(message("theirs", Some("loc:pat")));
            inner.pending_messages.push_back(message("another's", Some("loc:kit")));
            inner.pending_messages.push_back(message("mine", None));
        }
        assert_eq!(controller.drop_queued_from(&["loc:pat".to_string()]), 1);
        let inner = controller.inner.lock().unwrap();
        assert_eq!(inner.pending_messages.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), ["another's", "mine"]);
    }

    #[test]
    fn rejects_empty_app_server_arguments_before_spawning() {
        let controller = controller();
        let mut meta = MetaMapType::new();
        meta.insert("cmd".to_string(), serde_json::json!("codex"));
        meta.insert("cmd:args".to_string(), serde_json::json!([]));
        let error = controller.command_from_meta(&meta).unwrap_err();
        assert!(error.contains("must include app-server arguments"));
    }

    #[tokio::test]
    async fn input_requires_a_completed_handshake() {
        let controller = controller();
        let error = controller
            .send_input(BlockInputUnion::data(b"hello".to_vec()), None)
            .unwrap_err();
        assert!(error.contains("not initialized"));
    }

    // ── Regression coverage for ReAgent's PR #3215 review ────────────────────
    // Four bugs: (1) `spawn_turn`'s error path couldn't tell "a second turn
    // was rejected because one is already running" from "the process is
    // actually dead", (2) `spawn_event_loop`'s EOF branch never reaped the
    // child or cleared stale process/session state, (3) `deliver_agent_message`
    // had no route to this controller at all (covered in blockcontroller/mod.rs's
    // own tests), (4) `agent_open.rs`'s cli_args selection never looked at
    // `provider.app_server` (covered in agent_open.rs's own tests). Plus one
    // deadlock this investigation found independently: `set_status` re-locks
    // its own mutex from inside the guard it's still holding, masked in every
    // pre-existing test here because they all use `broker: None`.

    fn controller_with_broker() -> (Arc<AppServerController>, Arc<mps::Broker>) {
        let broker = Arc::new(mps::Broker::new());
        let controller = Arc::new(AppServerController::new(
            "block-1".to_string(),
            Some(broker.clone()),
            None,
            None,
            None,
        ));
        controller.set_self_ref();
        (controller, broker)
    }

    #[test]
    fn set_status_with_a_broker_does_not_deadlock_locking_its_own_mutex() {
        let (controller, _broker) = controller_with_broker();
        let for_thread = controller.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for_thread.stop(false, STATUS_DONE).unwrap();
            let _ = tx.send(());
        });
        rx.recv_timeout(Duration::from_secs(2)).expect(
            "set_status must not deadlock re-locking its own mutex once a broker is configured \
             — every production controller has one",
        );
        assert_eq!(controller.get_runtime_status().shellprocstatus, STATUS_DONE);
    }

    fn fake_server_binary() -> &'static std::path::PathBuf {
        crate::test_support::fake_app_server_binary()
    }

    fn app_server_meta(mode: &str) -> MetaMapType {
        let mut meta = MetaMapType::new();
        meta.insert(
            "cmd".to_string(),
            serde_json::json!(fake_server_binary().to_string_lossy()),
        );
        meta.insert(
            "cmd:env".to_string(),
            serde_json::json!({"AGENTMUX_FAKE_APP_SERVER_MODE": mode}),
        );
        meta
    }

    async fn wait_until(predicate: impl Fn() -> bool, timeout: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if predicate() {
                return true;
            }
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// The session's own `turn_id`, straight from `CodexAppServerSession`'s
    /// state — unlike `health_monitor.is_active_turn()` (which flips to
    /// `true` synchronously in `spawn_turn`, BEFORE the `turn/start` request
    /// even goes out), this only becomes `Some` once the round-trip actually
    /// completes. Tests that need to guarantee a SECOND `send_message` hits
    /// `start_turn`'s local `TurnAlreadyActive` check (rather than racing it
    /// and sending its own concurrent `turn/start`) must synchronize on this,
    /// not on `is_active_turn()`.
    fn session_turn_id(controller: &AppServerController) -> Option<String> {
        controller
            .inner
            .lock()
            .unwrap()
            .session
            .as_ref()
            .and_then(|session| session.snapshot().turn_id)
    }

    #[tokio::test]
    async fn spawn_event_loop_reaps_the_process_and_clears_stale_state_on_exit() {
        let (controller, _broker) = controller_with_broker();
        controller
            .start(app_server_meta("exit-after-thread-start"), None, false)
            .unwrap();

        let reached_done = wait_until(
            || controller.get_runtime_status().shellprocstatus == STATUS_DONE,
            Duration::from_secs(5),
        )
        .await;
        assert!(
            reached_done,
            "controller never reached STATUS_DONE after the fake server exited"
        );

        let status = controller.get_runtime_status();
        assert_eq!(
            status.shellprocexitcode, 42,
            "must report the process's real exit code instead of a hardcoded stale one"
        );
        assert!(!status.turn_active);

        let error = controller
            .send_message("too late".to_string())
            .unwrap_err();
        assert!(
            error.contains("not initialized"),
            "process/session must be cleared on exit so a post-exit message is rejected \
             instead of silently accepted by a session bound to a dead transport, got {error:?}",
        );
    }

    #[tokio::test]
    async fn a_second_message_while_a_turn_is_active_does_not_kill_the_controller() {
        let (controller, _broker) = controller_with_broker();
        controller
            .start(app_server_meta("ready-for-turn"), None, false)
            .unwrap();

        // `start()` only completes the handshake/thread setup — it does not
        // start a turn on its own. Wait for the session to actually exist
        // before sending the first message.
        let session_ready = wait_until(
            || controller.inner.lock().unwrap().session.is_some(),
            Duration::from_secs(5),
        )
        .await;
        assert!(session_ready, "controller session was never established");

        controller
            .send_message("first message".to_string())
            .unwrap();

        // Wait for the ACTUAL turn/start round-trip to finish (not just
        // `is_active_turn()`, which flips true before the request is even
        // sent) so the second message below is guaranteed to hit the local
        // `TurnAlreadyActive` check instead of racing it.
        let turn_id_set =
            wait_until(|| session_turn_id(&controller).is_some(), Duration::from_secs(5)).await;
        assert!(turn_id_set, "first turn's turn/start round-trip never completed");
        assert!(controller.health_monitor.is_active_turn());
        assert_eq!(controller.get_runtime_status().shellprocstatus, STATUS_RUNNING);

        // `start_turn`'s `TurnAlreadyActive` check is local (state.turn_id is
        // already Some from the first turn) — this never touches the network,
        // so no fixture response is needed for it to fire.
        controller
            .send_message("second message while the first turn is still running".to_string())
            .unwrap();

        // Give the rejected turn's spawned task a moment to run (and, pre-fix,
        // wrongly tear down the controller out from under the live first turn).
        tokio::time::sleep(Duration::from_millis(200)).await;

        assert!(
            controller.health_monitor.is_active_turn(),
            "the ORIGINAL turn is still active; a rejected second turn must not clear that"
        );
        assert_eq!(
            controller.get_runtime_status().shellprocstatus,
            STATUS_RUNNING,
            "a rejected second turn must not mark a live controller done"
        );
        assert_eq!(
            controller.inner.lock().unwrap().pending_messages.len(),
            1,
            "the rejected message must be queued, not dropped (ReAgent P1, PR #3215 2nd review)"
        );

        // Cleanup: this fixture mode idles forever rather than exiting on its
        // own, and the event loop task holds its own Arc<AppServerProcess> for
        // as long as it's reading — `kill_on_drop` never fires without an
        // explicit stop, which would otherwise leak the child for the rest of
        // this test binary's run.
        controller.stop(true, STATUS_DONE).unwrap();
    }

    /// A turn the App Server refuses is over, and its process is not: the pane still runs its agent, which the check for a second
    /// pane reads from the status, and the next message starts a turn in the same process.
    #[tokio::test]
    async fn a_refused_turn_leaves_the_process_and_its_status_running() {
        let (controller, _broker) = controller_with_broker();
        controller.start(app_server_meta("refuses-turns"), None, false).unwrap();
        assert!(wait_until(|| controller.inner.lock().unwrap().session.is_some(), Duration::from_secs(5)).await);
        let process = controller.inner.lock().unwrap().process.clone().unwrap();
        for _ in 0..2 {
            controller.send_message("hello".to_string()).unwrap();
            assert!(controller.health_monitor.is_active_turn());
            assert!(wait_until(|| !controller.health_monitor.is_active_turn(), Duration::from_secs(5)).await, "the turn is over");
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert_eq!(controller.get_runtime_status().shellprocstatus, STATUS_RUNNING);
            assert!(controller.inner.lock().unwrap().process.as_ref().is_some_and(|p| Arc::ptr_eq(p, &process)));
        }
        controller.stop(true, STATUS_DONE).unwrap();
        assert_eq!(controller.get_runtime_status().shellprocstatus, STATUS_DONE);
    }

    /// The watchdog's inputs: the status carries the spawn time (max-runtime
    /// limit) and each protocol frame stamps the last output (idle limit).
    #[tokio::test]
    async fn the_status_carries_the_spawn_time_and_frames_stamp_the_last_output() {
        let (controller, _broker) = controller_with_broker();
        assert_eq!(controller.get_runtime_status().spawn_ts_ms, None, "not spawned yet");
        controller
            .start(app_server_meta("requeue-after-turn-completes"), None, false)
            .unwrap();
        assert!(controller.get_runtime_status().spawn_ts_ms.is_some());

        let session_ready = wait_until(
            || controller.inner.lock().unwrap().session.is_some(),
            Duration::from_secs(5),
        )
        .await;
        assert!(session_ready, "controller session was never established");
        controller.send_message("first message".to_string()).unwrap();
        // The fixture answers the turn with a `turn/completed` notification.
        let stamped = wait_until(|| controller.last_output_ms().is_some(), Duration::from_secs(5)).await;
        assert!(stamped, "a protocol frame never stamped the last output");

        controller.stop(true, STATUS_DONE).unwrap();
    }

    /// An approval or input request the App Server queued is srv's own record
    /// that the agent waits for the user: the watchdog never counts it idle.
    #[tokio::test]
    async fn a_queued_server_request_awaits_the_user() {
        let (controller, _broker) = controller_with_broker();
        assert!(!controller.awaiting_user_reply(), "no session yet");
        controller
            .start(app_server_meta("requeue-after-turn-completes"), None, false)
            .unwrap();
        let ready = wait_until(|| controller.inner.lock().unwrap().session.is_some(), Duration::from_secs(5)).await;
        assert!(ready, "controller session was never established");
        assert!(!controller.awaiting_user_reply());
        let session = controller.inner.lock().unwrap().session.clone().unwrap();
        session
            .accept_server_request(AppServerIncoming::Request {
                id: super::super::app_server::RpcId::String("elicit-1".to_string()),
                method: "mcpServer/elicitation/request".to_string(),
                params: serde_json::json!({}),
            })
            .unwrap();
        assert!(controller.awaiting_user_reply());

        controller.stop(true, STATUS_DONE).unwrap();
    }

    /// End-to-end version of the test above: the queued message must actually
    /// get SENT once the turn it collided with completes, not just survive in
    /// the queue forever. ReAgent P1 on PR #3215's second review.
    #[tokio::test]
    async fn a_queued_message_is_sent_once_the_active_turn_completes() {
        let (controller, _broker) = controller_with_broker();
        controller
            .start(app_server_meta("requeue-after-turn-completes"), None, false)
            .unwrap();

        let session_ready = wait_until(
            || controller.inner.lock().unwrap().session.is_some(),
            Duration::from_secs(5),
        )
        .await;
        assert!(session_ready, "controller session was never established");

        controller
            .send_message("first message".to_string())
            .unwrap();
        let turn_id_set =
            wait_until(|| session_turn_id(&controller).is_some(), Duration::from_secs(5)).await;
        assert!(turn_id_set, "first turn's turn/start round-trip never completed");

        // The fixture waits 300ms after responding to turn/start before
        // sending turn/completed specifically so this has time to land while
        // state.turn_id is still Some — i.e. the rejection-and-queue path,
        // not a normal second turn started after the first already finished.
        controller
            .send_message("queued while turn 1 is active".to_string())
            .unwrap();
        let queued = wait_until(
            || controller.inner.lock().unwrap().pending_messages.len() == 1,
            Duration::from_secs(1),
        )
        .await;
        assert!(queued, "second message was not queued — test is racing the fixture's notification");

        // Once turn/completed arrives, the event loop must drain the queue
        // and start the second turn — the fixture only responds to a SECOND
        // turn/start if the controller actually sends one.
        let requeued_message_was_sent = wait_until(
            || controller.inner.lock().unwrap().pending_messages.is_empty(),
            Duration::from_secs(5),
        )
        .await;
        assert!(
            requeued_message_was_sent,
            "queued message was never drained after the active turn completed"
        );
        let second_turn_active = wait_until(
            || controller.health_monitor.is_active_turn(),
            Duration::from_secs(5),
        )
        .await;
        assert!(
            second_turn_active,
            "the requeued message's turn never became active — it was drained but never actually sent"
        );

        controller.stop(true, STATUS_DONE).unwrap();
    }

    /// A message that waits for the turn before it has not reached the App Server: what waits for its notes runs when its
    /// own turn starts.
    #[tokio::test]
    async fn a_note_counts_as_delivered_only_once_the_app_server_has_the_words() {
        use crate::backend::message_origin::{MessageOrigin, RecordOrigin};
        use crate::backend::reactive::held_notes;
        use std::sync::atomic::{AtomicBool, Ordering};
        let block = "blk-app-server-note";
        let controller = Arc::new(AppServerController::new(block.to_string(), Some(Arc::new(mps::Broker::new())), None, None, None));
        controller.set_self_ref();
        controller.start(app_server_meta("requeue-after-turn-completes"), None, false).unwrap();
        assert!(wait_until(|| controller.inner.lock().unwrap().session.is_some(), Duration::from_secs(5)).await);
        controller.send_message("first message".to_string()).unwrap();
        assert!(wait_until(|| session_turn_id(&controller).is_some(), Duration::from_secs(5)).await);
        held_notes::hold(block, "note", "[AgentMux] a bulletin");
        let seen = Arc::new(AtomicBool::new(false));
        let flag = seen.clone();
        held_notes::when_delivered(block, "note", "[AgentMux] a bulletin", move || flag.store(true, Ordering::SeqCst));
        let (message, attached) = held_notes::attach(block, "second");
        let record = RecordOrigin { origin: MessageOrigin::user(), notes: attached.note_texts(), resend: false, unshown: false };
        controller.send_message_from(message, Vec::new(), false, Some(&record)).unwrap();
        attached.queued();
        assert!(wait_until(|| controller.inner.lock().unwrap().pending_messages.len() == 1, Duration::from_secs(1)).await);
        assert!(!seen.load(Ordering::SeqCst), "it waits for the turn before it");
        assert!(wait_until(|| seen.load(Ordering::SeqCst), Duration::from_secs(5)).await, "written");
        controller.stop(true, STATUS_DONE).unwrap();
    }

    /// ReAgent P1 on PR #3215's third review: a handshake failure (here,
    /// the child dying before `initialize` completes) must not permanently
    /// brick the block. `start()`'s own guard (`process.is_some()`) means a
    /// stale process/session left behind by a failed handshake makes every
    /// later resync a silent no-op instead of a real respawn.
    #[tokio::test]
    async fn a_failed_handshake_clears_state_so_a_later_start_can_actually_respawn() {
        let (controller, _broker) = controller_with_broker();
        controller
            .start(app_server_meta("exit-before-init"), None, false)
            .unwrap();

        let reached_done = wait_until(
            || controller.get_runtime_status().shellprocstatus == STATUS_DONE,
            Duration::from_secs(5),
        )
        .await;
        assert!(reached_done, "controller never reached STATUS_DONE after the failed handshake");
        assert!(
            controller.inner.lock().unwrap().process.is_none(),
            "a failed handshake must clear the dead process, not leave start()'s guard permanently tripped"
        );
        assert!(controller.inner.lock().unwrap().session.is_none());

        // If the bug were still present, this would silently no-op (the old
        // `process.is_some()` guard still passing) instead of actually
        // spawning a new child — and the assertions below would time out.
        controller
            .start(app_server_meta("ready-for-turn"), None, false)
            .unwrap();
        let respawned_session_ready = wait_until(
            || controller.inner.lock().unwrap().session.is_some(),
            Duration::from_secs(5),
        )
        .await;
        assert!(
            respawned_session_ready,
            "start() after a failed handshake never respawned — the block is permanently bricked"
        );

        controller.stop(true, STATUS_DONE).unwrap();
    }

    /// ReAgent P1, PR 3215 (3rd review): stop() sets new_status
    /// synchronously, but the process/session used to only get cleared
    /// once stop_process()'s spawned shutdown task finished (up to a 2s
    /// grace period later). A resync landing in that window saw the new
    /// terminal status, called start(), but start()'s process.is_some()
    /// guard was still true from the stale handle -- silently no-op'd
    /// instead of respawning. This asserts the fix synchronously, with no
    /// wait_until/sleep at all: process/session must already be cleared
    /// the instant stop() returns, and a start() called immediately after
    /// (not once some background task gets around to it) must actually
    /// respawn.
    #[tokio::test]
    async fn stop_clears_process_and_session_synchronously_so_an_immediate_restart_actually_respawns()
    {
        let (controller, _broker) = controller_with_broker();
        controller
            .start(app_server_meta("ready-for-turn"), None, false)
            .unwrap();
        let session_ready = wait_until(
            || controller.inner.lock().unwrap().session.is_some(),
            Duration::from_secs(5),
        )
        .await;
        assert!(session_ready, "controller session was never established");

        controller.stop(true, STATUS_DONE).unwrap();

        // No wait_until here on purpose -- this must already be true the
        // instant stop() returns, not eventually.
        {
            let inner = controller.inner.lock().unwrap();
            assert!(
                inner.process.is_none(),
                "stop() must clear the process handle synchronously, not after the async shutdown completes"
            );
            assert!(inner.session.is_none());
        }

        // Immediately, not after any delay: a resync landing right after
        // stop() must see a clean slate and actually respawn.
        controller
            .start(app_server_meta("ready-for-turn"), None, false)
            .unwrap();
        let respawned = wait_until(
            || controller.inner.lock().unwrap().session.is_some(),
            Duration::from_secs(5),
        )
        .await;
        assert!(
            respawned,
            "start() called immediately after stop() never respawned -- the stale process.is_some() guard silently no-op'd"
        );

        controller.stop(true, STATUS_DONE).unwrap();
    }

    /// A stop in the middle of a turn ends the turn: the last status told is replayed to a window that loads the pane later, which
    /// else shows it working, and holds back what the pane has to say.
    #[tokio::test]
    async fn a_stop_in_a_turn_is_told_as_done_and_not_in_a_turn() {
        for by_signal in [false, true] {
            let (controller, broker) = controller_with_broker();
            controller.start(app_server_meta("ready-for-turn"), None, false).unwrap();
            assert!(wait_until(|| controller.inner.lock().unwrap().session.is_some(), Duration::from_secs(5)).await);
            controller.health_monitor.set_active_turn(true);
            if by_signal {
                controller.send_input(BlockInputUnion { input_data: None, sig_name: Some("SIGINT".to_string()), term_size: None }, None).unwrap();
            } else {
                controller.stop(true, STATUS_DONE).unwrap();
            }
            let name = <crate::backend::mps_events::ControllerStatus as crate::backend::mps_events::Event>::NAME;
            let last = broker.read_event_history(name, &format!("block:{}", controller.block_id), 1);
            let told = last.last().and_then(|e| e.data.clone()).unwrap();
            assert_eq!((&told["shellprocstatus"], told["turn_active"].as_bool().unwrap_or(false)), (&serde_json::json!(STATUS_DONE), false), "{told}");
        }
    }

    /// ReAgent P2, PR #3215 (re-review): the send_input SIGINT/SIGTERM
    /// status-update fix (flagged in three prior review rounds) had no
    /// dedicated regression test, unlike every other fix in this file.
    /// stop_process() alone only clears inner.process/session once the
    /// spawned shutdown task completes; without the explicit
    /// set_status(STATUS_DONE) call, get_runtime_status kept reporting the
    /// pre-signal status forever after a signal-triggered kill.
    #[tokio::test]
    async fn send_input_with_a_kill_signal_updates_status_to_done() {
        let (controller, _broker) = controller_with_broker();
        controller
            .start(app_server_meta("ready-for-turn"), None, false)
            .unwrap();
        let session_ready = wait_until(
            || controller.inner.lock().unwrap().session.is_some(),
            Duration::from_secs(5),
        )
        .await;
        assert!(session_ready, "controller session was never established");
        assert_eq!(controller.get_runtime_status().shellprocstatus, STATUS_RUNNING);

        controller
            .send_input(BlockInputUnion::signal("SIGTERM"), None)
            .unwrap();

        assert_eq!(
            controller.get_runtime_status().shellprocstatus,
            STATUS_DONE,
            "a signal-triggered kill must update proc_status the same way stop() does -- \
             nothing else updates it for this path"
        );
    }

    /// ReAgent P0, PR #3215 (re-review): spawn_event_loop's EOF/reap branch
    /// unconditionally overwrote inner.process/session/proc_exit_code and
    /// forced STATUS_DONE, without checking it was still reaping ITS OWN
    /// process. stop_process() (from stop()/a signal-triggered kill)
    /// synchronously takes inner.process out -- possibly followed by a
    /// resync's start() installing a brand-new one -- well before the OLD
    /// event loop notices its own process's EOF, which can take up to the
    /// shutdown grace period. When that stale EOF finally fired, it wiped
    /// out the new, live process/session and stamped STATUS_DONE with the
    /// OLD exit code over an actually-running block.
    #[tokio::test]
    async fn a_stale_event_loop_does_not_clobber_a_respawned_process() {
        let (controller, _broker) = controller_with_broker();
        controller
            .start(app_server_meta("ready-for-turn"), None, false)
            .unwrap();
        let session_ready = wait_until(
            || controller.inner.lock().unwrap().session.is_some(),
            Duration::from_secs(5),
        )
        .await;
        assert!(session_ready, "controller session was never established");
        let old_process = controller.inner.lock().unwrap().process.clone().unwrap();

        // Simulates stop()/a signal-triggered kill: takes inner.process out
        // synchronously and starts the real (2s-timeout) shutdown in the
        // background -- exactly what stop_process() does.
        controller.stop_process();

        // Respawn immediately, well before the old process's real OS-level
        // kill + EOF can complete. This is the race window.
        controller
            .start(app_server_meta("ready-for-turn"), None, false)
            .unwrap();
        let respawned = wait_until(
            || controller.inner.lock().unwrap().session.is_some(),
            Duration::from_secs(5),
        )
        .await;
        assert!(
            respawned,
            "the respawn immediately after stop_process() never installed a new session"
        );
        let new_process_ptr =
            Arc::as_ptr(controller.inner.lock().unwrap().process.as_ref().unwrap());

        // Wait for the OLD process to actually finish exiting at the OS
        // level -- the old event loop awaits this same call internally, so
        // once this resolves its post-await reap logic is about to run (or
        // already has). A bounded number of scheduling turns afterward lets
        // it actually complete before asserting.
        let _ = old_process.wait_for_exit().await;
        for _ in 0..100 {
            tokio::task::yield_now().await;
        }

        assert_ne!(
            controller.get_runtime_status().shellprocstatus,
            STATUS_DONE,
            "the stale old event loop must not stamp STATUS_DONE over the respawned process"
        );
        let inner = controller.inner.lock().unwrap();
        assert!(
            inner.session.is_some(),
            "the stale old event loop must not clear the respawned session"
        );
        assert_eq!(
            Arc::as_ptr(inner.process.as_ref().unwrap()),
            new_process_ptr,
            "inner.process must still be the respawned process, not cleared by the stale old event loop"
        );
    }

    fn usage(turn: &str, output: u64) -> serde_json::Value {
        serde_json::json!({
            "threadId": "t",
            "turnId": turn,
            "tokenUsage": {
                "total": { "outputTokens": 9_999 },
                "last": { "outputTokens": output },
                "modelContextWindow": null,
            },
        })
    }

    #[test]
    fn a_codex_turn_s_figures_sum_its_calls_and_start_over_per_turn() {
        let mut u = CodexTurnUsage::default();
        assert_eq!(u.take(), None, "no call reported usage");
        u.note("thread/tokenUsage/updated", &usage("turn-1", 120));
        u.note("item/completed", &usage("turn-1", 5_000));
        u.note("thread/tokenUsage/updated", &usage("turn-1", 30));
        let stats = u.take().unwrap();
        assert_eq!((stats.output_tokens, stats.steps), (150, 2), "each call's last, not the thread total");
        assert_eq!(u.take(), None, "taken once");

        // Usage left from a turn that never completed is not the next turn's.
        u.note("thread/tokenUsage/updated", &usage("turn-2", 70));
        u.note("thread/tokenUsage/updated", &usage("turn-3", 40));
        let stats = u.take().unwrap();
        assert_eq!((stats.output_tokens, stats.steps), (40, 1));
        assert_eq!(stats.cost_usd, 0.0);
    }
}
