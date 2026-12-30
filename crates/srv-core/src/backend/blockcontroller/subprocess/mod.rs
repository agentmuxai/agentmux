// Copyright 2025, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! SubprocessController: manages agent CLI as stateless per-turn subprocess invocations.
//!
//! Architecture:
//!   Each user message spawns a fresh `claude -p` process.
//!   Multi-turn continuity uses `--resume <session-id>`.
//!   The process reads one JSON message from stdin, runs the agentic loop,
//!   streams NDJSON on stdout, then exits.
//!
//! State machine:
//!   INIT ─(spawn)─> RUNNING ─(process exits)─> DONE
//!   DONE ─(new message)─> RUNNING (re-spawn with --resume)
//!
//! I/O model (2 async tasks per turn):
//! 1. stdout_reader: piped stdout → .jsonl persistence + MPS blockfile events on "output" subject
//! 2. process_waiter: wait for exit, update status, publish lifecycle event
//!
//! ## Module layout
//!
//! This module was split from a single ~1770-line `subprocess` file into a
//! directory so each piece of the (large) turn state machines could live in
//! its own file:
//!   - `mod.rs` (this file): spawn config, inner state, controller struct +
//!     bookkeeping (`new`/lock helpers/status snapshot/publish), and
//!     `impl Controller for SubprocessController`.
//!   - `session`: session-id capture/hydration state machine.
//!   - `host_spawn`: `spawn_turn` — host-subprocess turn via `std::process`,
//!     in named phases.
//!   - `container_spawn`: `spawn_container_turn` — Docker-exec turn via
//!     `bollard`, plus its `publish_line` output helper.
//!   - `tests` (cfg(test)): unit tests, mostly session-id focused.
//!   - `turn_tests` (cfg(test)): what a host turn does, with a stub CLI.
//!
//! `host_spawn` and `container_spawn` are `impl SubprocessController` blocks
//! in their own files — Rust allows multiple `impl <Type>` blocks across
//! files/modules for the same type. `spawn_container_turn` takes a request in its
//! file and runs the accepted turn through the steps in `container_spawn_steps`.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::health::TurnActivityTracker;
use crate::backend::message_origin::RecordOrigin;
use super::{BlockControllerRuntimeStatus, BlockInputUnion, Controller, STATUS_INIT};
use crate::backend::eventbus::EventBus;
use crate::backend::storage::filestore::FileStore;
use crate::backend::storage::store::Store;
use crate::backend::mps;

// `pub(crate)` (not private): `argv::build_side_question_argv` is reused by
// the `/btw` side-question turn builder in
// `server/agent_handlers/side_question.rs`, outside this module. Every
// other item in `argv` keeps its own narrower visibility.
pub mod argv;
pub mod codex_compact;
pub mod codex_context;
pub mod codex_usage;
mod codex_turn_key;
pub mod codex_mcp;
mod codex_route;
pub mod codex_fresh;
pub mod gemini_mcp;
pub mod container_spawn;
mod first_turn_hold;
mod yield_to_queue;
mod withdraw;
pub mod host_spawn;
pub(crate) mod replace;
pub use replace::forget_left_for_replacement;
pub mod session;
mod session_missing;
mod unsent;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod turn_tests;
#[cfg(test)]
#[path = "container_fake_docker.rs"]
pub(crate) mod fake_docker;

/// MPS file subject name for subprocess output (replaces "term" from PTY).
pub const SUBPROCESS_OUTPUT_SUBJECT: &str = "output";

pub const BLOCK_CONTROLLER_SUBPROCESS: &str = "subprocess";

/// Set on a turn that runs as its own process.
const PER_TURN_VAR: &str = "AGENTMUX_PER_TURN";

/// The turn's environment, saying its process tree lasts for this turn only: the agent's tools run in a process that
/// ends with it, so they refuse what they could not keep running (a timer).
fn one_turn(mut config: SubprocessSpawnConfig) -> SubprocessSpawnConfig {
    config.env_vars.insert(PER_TURN_VAR.to_string(), "1".to_string());
    config
}

/// Configuration for spawning a subprocess turn.
#[derive(Debug, Clone, Default)]
pub struct SubprocessSpawnConfig {
    /// CLI executable (e.g., "claude").
    pub cli_command: String,
    /// CLI arguments (e.g., ["-p", "--output-format", "stream-json", ...]).
    pub cli_args: Vec<String>,
    /// Working directory for the subprocess.
    pub working_dir: String,
    /// Environment variables to set.
    pub env_vars: HashMap<String, String>,
    /// The user's JSON message to write to stdin.
    pub message: String,
    /// Flag used to resume a previous session, e.g. "--resume" (Claude), "-r" (Gemini).
    /// Empty string means this provider does not support simple-flag resume.
    pub resume_flag: String,
    /// Resume argv strategy: `none`, `flag`, or `codex-exec`.
    /// Empty preserves compatibility with blocks created before this metadata
    /// existed by inferring `flag` from a non-empty `resume_flag`.
    pub resume_strategy: String,
    /// When non-empty, the flag that passes the prompt as an argument
    /// (`<cli> -p <prompt>`) instead of on stdin; stdin then gets nothing.
    /// From `agent:prompt_arg_flag`, see `ProviderConfig::prompt_arg_flag`.
    pub prompt_arg_flag: String,
    /// JSON field name in the CLI's init event that contains the session/thread ID.
    /// e.g. "session_id" (Claude/Gemini) or "thread_id" (Codex).
    pub session_id_field: String,
    /// Optional client-supplied message id. Echoed back via the
    /// `agent-message-accepted` event when this config transitions from
    /// queued → running so the frontend can pair the event with a
    /// pending `PendingMessage`. None means no feedback is emitted.
    pub message_id: Option<String>,
    /// Session id to hydrate `inner.session_id` with BEFORE the first
    /// turn — used by the picker "My Agents" reattach path. The
    /// caller reads this from `block.meta["agent:sessionid"]` which
    /// the frontend pre-populates from the prior block's session id
    /// when launching with `continueOfInstanceId`. Without this
    /// hydration `spawn_turn` would only see the captured session id
    /// AFTER the first turn — meaning the first turn always launches
    /// the CLI fresh (no `--resume <sid>`) and starts a new
    /// conversation that re-injects the startup context.
    ///
    /// Empty / `None` means "no prior session" (greenfield launch).
    ///
    /// Best-effort, not authoritative: if the hydrated id is stale,
    /// the CLI's stdout-emitted session id always overwrites it at
    /// capture time (see `spawn_turn`'s stdout-reader block). The
    /// reattach turn passes the (possibly stale) hydrated id via
    /// `--resume`; the CLI either accepts it or starts a new
    /// session and emits its own id, which then becomes the in-
    /// memory authority for every subsequent turn.
    pub session_id: Option<String>,
    /// The registry's `instance_id` (`block.meta["agentId"]`) for this
    /// agent — the cross-process session-lease key (see
    /// `registry::LeaseStore`; NOT `session_id` above, which can be
    /// `None` on a greenfield first turn). Empty string disables
    /// leasing for this spawn (e.g. the container-mode branch in this
    /// PR — see `host_spawn::spawn_turn`'s own doc comment).
    pub instance_id: String,
    /// Where `message` came from and the notes that went with it, for the
    /// record of it ([`UserRecordSink`]). `None` stores it with no origin: a
    /// reader then takes it as untyped, never as the human.
    pub record: Option<crate::backend::message_origin::RecordOrigin>,
}

/// Whether this turn is AgentMux's own `/compact` of a Claude agent: the one the agent asked for with `Agents compact` or
/// the srv backstop sent (both are system turns). A person's own `/compact` is an ordinary message.
pub(super) fn is_agentmux_compaction(config: &SubprocessSpawnConfig) -> bool {
    let message = config.message.trim();
    let is_compact = message == "/compact" || message.strip_prefix("/compact").is_some_and(|rest| rest.starts_with(char::is_whitespace));
    is_compact
        && config.resume_strategy != "codex-exec"
        && config.record.as_ref().is_some_and(|r| r.origin.kind == crate::backend::blockcontroller::health::TriggerKind::System)
}

impl SubprocessController {
    /// Drop the turns waiting to start that another person under one of `person_ids` sent.
    pub fn drop_queued_from(&self, person_ids: &[String]) -> usize {
        let mut inner = self.inner.lock().unwrap();
        let inner = &mut *inner;
        let mut dropped = 0;
        for queue in [&mut inner.pending_messages, &mut inner.held_after_stop, &mut inner.queued_for_replacement] {
            let before = queue.len();
            queue.retain(|c| {
                let theirs = c.record.as_ref().filter(|r| r.from_other_person_in(person_ids));
                theirs.inspect(|r| r.origin.copy.discarded()).is_none()
            });
            dropped += before - queue.len();
        }
        dropped
    }
}

/// The next message to start a turn with: one that is over (stopped, expired, given up) is left out.
pub(super) fn pop_runnable(queue: &mut VecDeque<SubprocessSpawnConfig>) -> Option<SubprocessSpawnConfig> {
    loop {
        let next = queue.pop_front()?;
        if !next.record.as_ref().is_some_and(|r| r.origin.copy.is_over()) {
            return Some(next);
        }
    }
}

/// Where a message waiting for the running turn goes in the queue, and whether that is ahead of messages already
/// waiting. A compaction runs next: the context it shrinks only grows while the messages ahead of it run, so it goes
/// behind the compactions already waiting (their order is kept) and in front of everything else. Any other message
/// goes to the back, in the order it was sent.
fn queue_position(queue: &VecDeque<SubprocessSpawnConfig>, config: &SubprocessSpawnConfig) -> (usize, bool) {
    if !is_agentmux_compaction(config) {
        return (queue.len(), false);
    }
    let waiting = queue.iter().take_while(|queued| is_agentmux_compaction(queued)).count();
    (waiting, waiting < queue.len())
}

/// Inner state protected by mutex.
struct SubprocessControllerInner {
    /// Current process status.
    proc_status: String,
    /// Process exit code from the most recent turn.
    proc_exit_code: i32,
    /// The most recent turn was ended by a Stop or an interrupt; cleared when a turn runs.
    stop_asked: bool,
    /// The disk copy of the message the running turn was started with, for a Stop to end.
    turn_copy: Option<crate::backend::reactive::queued_copy::CopyTicket>,
    /// Status version counter (incremented on each change).
    status_version: i32,
    /// Session ID captured from the first `system/init` message.
    session_id: Option<String>,
    /// PID of the currently running subprocess (None if idle).
    current_pid: Option<u32>,
    /// Handle to kill the current subprocess.
    kill_tx: Option<tokio::sync::oneshot::Sender<bool>>,
    /// Messages queued while a turn is in progress.
    /// Drained sequentially after the current turn exits.
    pending_messages: VecDeque<SubprocessSpawnConfig>,
    /// Messages that were queued behind a turn when the agent was stopped. A stop stays a stop: they
    /// do not run on their own (which would start the agent again and flip it back to wanted
    /// running); the next turn that is accepted queues them right behind itself, in the order they were sent.
    held_after_stop: VecDeque<SubprocessSpawnConfig>,
    /// Messages that were queued behind a turn when `stop_for_replace` ended it: the replacement runs them
    /// (see `replace.rs`).
    queued_for_replacement: VecDeque<SubprocessSpawnConfig>,
    /// Session ids the agent ended on purpose (`Agents fresh`, `codex_fresh`):
    /// a queued message or a stale `agent:sessionid` that still names one must
    /// not resume it.
    retired_sessions: Vec<String>,
    /// The front of the queue is a message whose turn did not start: it runs before the next one accepted (unsent.rs).
    unsent_first: bool,
    /// The container is being asked whether it is signed in yet (unsent.rs).
    sign_in_watch: bool,
    /// A fresh container agent waiting for its Session Context block before its first turn (first_turn_hold.rs).
    session_context_gate: first_turn_hold::SessionContextGate,
    /// Whether the container turn's pass is over while its exec lives on (yield_to_queue.rs).
    pass: yield_to_queue::Pass,
    /// The rebuilt history a command went without when the container had to start a new session: it goes in front of
    /// the next ordinary message (container_spawn_steps.rs).
    owed_history: Option<String>,
}

/// SubprocessController manages per-turn subprocess lifecycle for agent blocks.
///
/// Unlike `ShellController` which maintains a long-running PTY process,
/// `SubprocessController` spawns a fresh process for each user turn.
/// Multi-turn continuity comes from `--resume <session-id>`.
pub struct SubprocessController {
    #[allow(dead_code)]
    tab_id: String,
    block_id: String,
    /// Prevents concurrent spawns.
    run_lock: Arc<AtomicBool>,
    /// Protected inner state.
    inner: Arc<Mutex<SubprocessControllerInner>>,
    /// MPS broker for publishing events (blockfile, controllerstatus).
    broker: Option<Arc<mps::Broker>>,
    /// Event bus for obj:update broadcasts.
    event_bus: Option<Arc<EventBus>>,
    /// AgentMux object store for block metadata persistence.
    mstore: Option<Arc<Store>>,
    /// FileStore for write-through persistence of output lines (Phase 1.3).
    filestore: Option<Arc<FileStore>>,
    /// Per-block turn-activity tracker.
    health_monitor: Arc<TurnActivityTracker>,
    /// Weak self-reference for queue drain. Set by `set_self_ref` after
    /// the controller is wrapped in Arc.
    self_ref: Mutex<Option<std::sync::Weak<Self>>>,
    /// Cross-process session-ownership lease store. `None` when the
    /// shared registry can't be resolved (CI / unusual envs) — leasing
    /// degrades to a no-op in that case, same convention as
    /// `shared_agent_registry()` elsewhere. See
    /// `docs/retro/RETRO_DEV_BUILD_SHARED_AGENT_SESSION_COLLISION_2026_07_29.md`.
    lease_store: Option<Arc<crate::registry::LeaseStore>>,
    /// This process's boot id — the lease owner id. See `AppState::boot_id`.
    boot_id: Arc<str>,
    /// Container agents: what a turn does before its `docker exec` (start the
    /// container, install the CLI). Set by the handler that accepts a message,
    /// run at the start of the turn's own task, so it is not cut short with the
    /// request. `None` for a host agent.
    container_startup: Mutex<Option<StartupStep>>,
    /// How the last accepted message was launched (host process or container exec), so a replacement can launch
    /// what the replaced controller had queued the same way.
    adapter: Mutex<Option<Arc<dyn crate::backend::runtime_adapter::RuntimeAdapter>>>,
    /// The replaced controller's run lock, until the replacement has waited for its killed turn to exit.
    left_old_run_lock: Mutex<Option<Arc<AtomicBool>>>,
    /// The container, and the command, the last container turn ran with (replace.rs).
    container_context: Mutex<Option<replace::ContainerContext>>,
}

/// A container turn's first step: ready the container. `Err` says why it could not; the turn ends without running,
/// and its message is kept (unsent.rs).
pub type StartupStep =
    Arc<dyn Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), StartupFailure>> + Send>> + Send + Sync>;

/// Whether a container is signed in now. Asks without saying anything to the pane.
pub type SignInCheck = Arc<dyn Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send>> + Send + Sync>;

/// Why a container turn's first step refused.
pub struct StartupFailure {
    /// The text the pane has already been shown.
    pub message: String,
    /// Set when only the sign-in is missing.
    pub signed_in: Option<SignInCheck>,
}

impl From<String> for StartupFailure {
    fn from(message: String) -> Self {
        Self { message, signed_in: None }
    }
}

impl SubprocessController {
    /// Create a new SubprocessController.
    ///
    /// `registry`/`boot_id` back the cross-process session-ownership
    /// lease (see `lease_store` field doc). Passing `registry: None`
    /// (or a registry whose root can't be opened as a `LeaseStore`,
    /// which is logged and degrades the same way) disables leasing
    /// for every turn this controller spawns — used by test call
    /// sites that don't need a real registry.
    pub fn new(
        tab_id: String,
        block_id: String,
        broker: Option<Arc<mps::Broker>>,
        event_bus: Option<Arc<EventBus>>,
        mstore: Option<Arc<Store>>,
        filestore: Option<Arc<FileStore>>,
        registry: Option<Arc<crate::registry::Registry>>,
        boot_id: Arc<str>,
    ) -> Self {
        let health_monitor = Arc::new(TurnActivityTracker::for_block(block_id.clone(), broker.as_ref()));
        let lease_store = registry.and_then(|r| {
            crate::registry::LeaseStore::open(r.root())
                .map(Arc::new)
                .map_err(|e| {
                    tracing::warn!(
                        block_id = %block_id,
                        error = %e,
                        "subprocess controller: failed to open lease store — leasing disabled for this controller"
                    );
                })
                .ok()
        });
        let left = replace::take_left_for_replacement(&block_id);
        let (held, queued, session_id, adapter, old_run_lock, container) = match left {
            Some(l) => (l.held, l.queued, l.session_id, l.adapter, l.old_run_lock, l.container),
            None => Default::default(),
        };
        Self {
            tab_id,
            block_id,
            run_lock: Arc::new(AtomicBool::new(false)),
            container_startup: Mutex::new(None),
            adapter: Mutex::new(adapter),
            left_old_run_lock: Mutex::new(old_run_lock),
            container_context: Mutex::new(container),
            inner: Arc::new(Mutex::new(SubprocessControllerInner {
                proc_status: STATUS_INIT.to_string(),
                proc_exit_code: 0,
                stop_asked: false,
                turn_copy: None,
                status_version: 0,
                session_id,
                current_pid: None,
                kill_tx: None,
                pending_messages: queued,
                held_after_stop: held,
                queued_for_replacement: VecDeque::new(),
                retired_sessions: Vec::new(),
                session_context_gate: Default::default(),
                unsent_first: false,
                sign_in_watch: false,
                pass: Default::default(),
                owed_history: None,
            })),
            broker,
            event_bus,
            mstore,
            filestore,
            health_monitor,
            self_ref: Mutex::new(None),
            lease_store,
            boot_id,
        }
    }

    /// Store a weak self-reference so the process_waiter can drain queued
    /// messages by calling spawn_turn after the current turn exits.
    /// Must be called after wrapping in Arc.
    pub fn set_self_ref(self: &Arc<Self>) {
        *self.self_ref.lock().unwrap() = Some(Arc::downgrade(self));
    }

    /// Try to acquire the run lock. Returns false if a turn is already in progress.
    fn try_lock_run(&self) -> bool {
        self.run_lock
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    /// Release the run lock.
    fn unlock_run(&self) {
        self.run_lock.store(false, Ordering::SeqCst);
    }

    /// Update process status and increment version (must hold inner lock).
    fn set_status(inner: &mut SubprocessControllerInner, status: &str) {
        inner.proc_status = status.to_string();
        inner.status_version += 1;
        inner.stop_asked &= status != super::STATUS_RUNNING;
    }

    pub(crate) fn exit_was_asked_for(&self) -> bool {
        self.inner.lock().unwrap().stop_asked
    }

    /// Build a `BlockControllerRuntimeStatus` snapshot from inner state.
    ///
    /// Factored out of 4+ verbatim-duplicated struct literals (one here, one
    /// in `host_spawn`'s process_waiter, two in `container_spawn`'s
    /// running/done/failure transitions) — an audit finding from the
    /// modularization pass. `turn_active` is passed explicitly because call
    /// sites disagree on its value: `get_status_snapshot` reads the live
    /// health-monitor flag, while every turn-completion / exec-failure site
    /// always publishes `false` (the turn is over by construction at that
    /// point).
    fn build_status_snapshot(
        inner: &SubprocessControllerInner,
        block_id: &str,
        turn_active: bool,
    ) -> BlockControllerRuntimeStatus {
        BlockControllerRuntimeStatus {
            durable: false,
            blockid: block_id.to_string(),
            version: inner.status_version,
            shellprocstatus: inner.proc_status.clone(),
            shellprocconnname: "local".to_string(),
            shellprocexitcode: inner.proc_exit_code,
            shellprocpid: None,
            shellprocname: String::new(),
            spawn_ts_ms: None,
            is_agent_pane: false,
            turn_active,
        }
    }

    /// Get the runtime status (snapshot).
    fn get_status_snapshot(&self) -> BlockControllerRuntimeStatus {
        let inner = self.inner.lock().unwrap();
        Self::build_status_snapshot(&inner, &self.block_id, self.health_monitor.is_active_turn())
    }

    /// Publish current controller status via the MPS broker.
    fn publish_status(&self) {
        if let Some(ref broker) = self.broker {
            let status = self.get_status_snapshot();
            super::publish_controller_status(broker, &status);
        }
    }

    /// Emit `agent-message-accepted` for the given config, if it carries
    /// a `message_id`. Called from `spawn_turn` / `spawn_container_turn`;
    /// a queued message gets here too, when the process-waiter task's drain
    /// calls that same spawn function for it. No-op if the config
    /// has no id, or the broker isn't configured.
    fn emit_message_accepted(&self, config: &SubprocessSpawnConfig) {
        let Some(id) = config.message_id.as_deref() else { return };
        let Some(ref broker) = self.broker else { return };
        super::publish_message_accepted(broker, &self.block_id, id);
        tracing::info!(
            block_id = %self.block_id,
            message_id = %id,
            "emitted agent-message-accepted"
        );
    }

    /// Queue `config` behind the running process, and tell the pane what it waits for (`what` names the path in
    /// the log).
    fn queue_behind_running_process(&self, config: SubprocessSpawnConfig, what: &str) {
        let (message_id, ahead) = {
            let mut inner = self.inner.lock().unwrap();
            self.insert_queued(&mut inner, config, what)
        };
        self.emit_message_queued(message_id.as_deref(), ahead);
        yield_to_queue::watch(&self.inner, &self.block_id);
        yield_to_queue::watch_urgent(&self.inner, &self.block_id, &self.health_monitor);
    }

    /// Start `next`, taken from the queue; one that can't start is reported (`failed`) and the one behind it is tried, so
    /// nothing is left waiting with nothing running. The same failure twice in a row is the agent's and not the message's
    /// (its session held elsewhere, its CLI not starting): the second goes back to the front, and it and those behind it
    /// wait for the next turn. `start` queues it again if a turn has started meanwhile.
    fn start_queued(
        &self,
        mut next: Option<SubprocessSpawnConfig>,
        mut start: impl FnMut(SubprocessSpawnConfig) -> Result<(), String>,
        mut failed: impl FnMut(&str),
    ) {
        let mut last_failure = None;
        while let Some(config) = next {
            let again = config.clone();
            let Err(error) = start(config) else { return };
            // Digits apart: a lease refusal says how long ago the lease was renewed.
            let failure: String = error.chars().filter(|c| !c.is_ascii_digit()).collect();
            if last_failure.as_ref() == Some(&failure) {
                self.inner.lock().unwrap().pending_messages.push_front(again);
                return;
            }
            failed(&error);
            // A failed try of this message: counted, and its agent's held messages wait (`reactive::start_wait`).
            again.record.iter().for_each(|r| r.origin.copy.turn_began());
            last_failure = Some(failure);
            next = pop_runnable(&mut self.inner.lock().unwrap().pending_messages);
        }
    }

    /// Put `config` in the queue, under the lock the caller already holds: where it went (`ahead` messages in front of
    /// it) and its message id, for the notice [`Self::emit_message_queued`] sends once the lock is released.
    fn insert_queued(&self, inner: &mut SubprocessControllerInner, config: SubprocessSpawnConfig, what: &str) -> (Option<String>, usize) {
        let message_id = config.message_id.clone();
        let (ahead, jumped) = queue_position(&inner.pending_messages, &config);
        tracing::info!(block_id = %self.block_id, queue_depth = inner.pending_messages.len() + 1, jumped, "{what} — message queued");
        config.record.iter().for_each(|r| r.origin.copy.queued());
        inner.pending_messages.insert(ahead, config);
        (message_id, ahead)
    }

    /// Emit `agent-message-queued` for a message that has to wait for the running process, if it carries a
    /// `message_id`: the pane says what it waits for and how many are ahead of it. `ahead` is the number of messages
    /// already queued in front of it.
    fn emit_message_queued(&self, message_id: Option<&str>, ahead: usize) {
        let Some(id) = message_id else { return };
        let Some(ref broker) = self.broker else { return };
        super::publish_message_queued(broker, &self.block_id, id, ahead);
    }

    /// A handle that writes the user's message to the transcript — see
    /// [`UserRecordSink`]. Cloned out so the delivery paths (the stdin writer
    /// thread, the container exec task) can write it once the prompt has
    /// actually reached the CLI.
    ///
    /// `shown_by_pane`: the pane typed this message and already shows it (the
    /// turn carries the pane's `message_id`). A message from anywhere else (a
    /// jekt, a broadcast, a schedule, the app API) is not on screen, so its
    /// record is published for the pane to show.
    pub(super) fn user_record_sink(&self, shown_by_pane: bool, record: Option<RecordOrigin>) -> UserRecordSink {
        // Until the sink writes, the prompt is only in memory.
        record.iter().for_each(|r| r.origin.copy.turn_began());
        // The program started: what waits after a failed try goes.
        crate::backend::reactive::start_wait::end(&self.block_id);
        self.inner.lock().unwrap().turn_copy = record.as_ref().and_then(|r| r.origin.copy.ticket());
        UserRecordSink {
            shown_by_pane,
            record,
            broker: self.broker.clone(),
            block_id: self.block_id.clone(),
            filestore: self.filestore.clone(),
            mstore: self.mstore.clone(),
        }
    }

    /// Get the stored session ID (if any).
    #[allow(dead_code)]
    pub fn session_id(&self) -> Option<String> {
        self.inner.lock().unwrap().session_id.clone()
    }

    /// Whether a turn is running (or being started): a message sent now is queued behind it.
    pub fn turn_in_flight(&self) -> bool {
        self.run_lock.load(Ordering::SeqCst)
    }

    /// Move the messages queued behind the running turn to the held list (see
    /// `SubprocessControllerInner::held_after_stop`).
    fn hold_queue_for_stop(&self) {
        let mut inner = self.inner.lock().unwrap();
        if inner.pending_messages.is_empty() {
            return;
        }
        tracing::info!(
            block_id = %self.block_id,
            held = inner.pending_messages.len(),
            "agent stopped: messages queued behind its turn are held, not run"
        );
        let queued = std::mem::take(&mut inner.pending_messages);
        inner.held_after_stop.extend(queued);
    }

    /// [`Self::try_lock_run`] for a turn that is about to start: once it holds the lock, the messages a stop held
    /// are queued behind it (see [`Self::release_held_behind_this_turn`]).
    fn take_run_lock_for_turn(&self) -> bool {
        let locked = self.try_lock_run();
        if locked {
            self.release_held_behind_this_turn();
        }
        locked
    }

    /// A turn has been accepted: the messages a stop held go to the front of the queue, so they run
    /// right after it, in the order they were sent. They are in the ordinary queue from here, so a turn
    /// that fails to start does not lose them.
    fn release_held_behind_this_turn(&self) {
        let mut inner = self.inner.lock().unwrap();
        while let Some(held) = inner.held_after_stop.pop_back() {
            inner.pending_messages.push_front(held);
        }
    }

    /// Stop the currently running subprocess.
    pub fn stop_subprocess(&self, force: bool) -> Result<(), String> {
        let kill_tx = {
            let mut inner = self.inner.lock().unwrap();
            let kill_tx = inner.kill_tx.take();
            inner.stop_asked |= kill_tx.is_some();
            // A stop that lands first keeps the turn a stopped one.
            inner.pass.yield_requested = false;
            // No process to kill yet: a message that waits for the Session Context block is what the interrupt is for.
            if kill_tx.is_none() {
                first_turn_hold::cancel_wait(&mut inner, &self.block_id);
            }
            kill_tx
        };
        match kill_tx {
            Some(tx) => {
                let _ = tx.send(force);
                Ok(())
            }
            None => Ok(()), // No running process
        }
    }
}

impl SubprocessController {
    /// Messages queued behind the running turn: a container CLI can finish its turn while its exec is alive with messages
    /// waiting, and the next turn is theirs.
    pub fn queued_len(&self) -> usize {
        self.inner.lock().unwrap().pending_messages.len()
    }
}

impl super::resync_steps::LeftStopped for SubprocessController {
    fn left_stopped(&self) {
        Self::set_status(&mut self.inner.lock().unwrap(), super::STATUS_DONE);
        self.publish_status();
    }
}

impl Controller for SubprocessController {
    fn start(
        &self,
        _block_meta: super::super::obj::MetaMapType,
        _rt_opts: Option<serde_json::Value>,
        _force: bool,
    ) -> Result<(), String> {
        // SubprocessController doesn't auto-start on resync.
        // Turns are initiated by SubprocessSpawnCommand / AgentInputCommand.
        tracing::info!(
            block_id = %self.block_id,
            "subprocess controller registered (no auto-start)"
        );
        Ok(())
    }

    fn stop(&self, _graceful: bool, new_status: &str) -> Result<(), String> {
        // A stop keeps what was queued behind the turn it ends: taken before the kill, so the
        // process-waiter's drain finds nothing to run.
        self.hold_queue_for_stop();
        // Stop any running subprocess
        self.stop_subprocess(true)?;

        let mut inner = self.inner.lock().unwrap();
        if inner.proc_status != new_status {
            Self::set_status(&mut inner, new_status);
        }

        Ok(())
    }

    fn end_turn_for_stop(&self) {
        self.end_the_turns_copy();
    }

    /// A replace is not a user's stop: what was queued behind the turn goes to the replacement to run, not into
    /// `held_after_stop` (replace.rs).
    fn stop_for_replace(&self, new_status: &str) -> Result<(), String> {
        self.stop_keeping_queue_for_replacement(new_status)
    }

    fn get_runtime_status(&self) -> BlockControllerRuntimeStatus {
        self.get_status_snapshot()
    }

    fn take_waiting_typed(&self) -> Vec<String> {
        let mut inner = self.inner.lock().unwrap();
        let inner = &mut *inner;
        let mut words = Vec::new();
        let typed = |c: &SubprocessSpawnConfig| {
            let words = super::waiting_typed::typed_words(&c.message, c.record.as_ref().map(|r| r.notes.as_slice()).unwrap_or_default(), c.record.as_ref().map(|r| &r.origin));
            if let (Some(_), Some(id)) = (&words, c.message_id.as_deref()) {
                super::message_states::note_returned(id);
            }
            words
        };
        // In the order sent: what a stop held came before what was queued since.
        for queue in [&mut inner.held_after_stop, &mut inner.pending_messages, &mut inner.queued_for_replacement] {
            super::waiting_typed::take_from(queue, &mut words, typed);
        }
        inner.unsent_first &= !inner.pending_messages.is_empty();
        words
    }

    fn take_waiting_others(&self) -> Vec<super::waiting_others::WaitingOther> {
        let mut inner = self.inner.lock().unwrap();
        let inner = &mut *inner;
        let mut taken = Vec::new();
        for queue in [&mut inner.held_after_stop, &mut inner.pending_messages, &mut inner.queued_for_replacement] {
            super::waiting_typed::take_from(queue, &mut taken, |c| super::waiting_others::WaitingOther::of(&c.message, c.record.as_ref(), false));
        }
        inner.unsent_first &= !inner.pending_messages.is_empty();
        taken
    }

    fn send_input(&self, input: BlockInputUnion, _seq: Option<u64>) -> Result<(), String> {
        // SubprocessController doesn't accept raw PTY input — user messages
        // go through spawn_turn() (via AgentInputCommand RPC).
        //
        // Signals ARE accepted though: the agent-pane composer's Esc
        // handler sends SIGINT via `ControllerInputCommand({signame:"SIGINT"})`
        // when the user wants to cancel an in-flight turn. Route that to
        // `stop_subprocess(force=true)` so the current subprocess is
        // killed via `kill_tx`. Without this, Esc was silently rejected
        // and the agent kept running.
        if let Some(sig) = input.sig_name.as_deref() {
            if sig == "SIGINT" || sig == "SIGTERM" {
                tracing::info!(
                    block_id = %self.block_id,
                    sig = %sig,
                    "subprocess controller: received signal, killing current turn"
                );
                self.end_the_turns_copy();
                return self.stop_subprocess(true);
            }
            return Err(format!(
                "subprocess controller: unsupported signal {sig} (only SIGINT/SIGTERM)"
            ));
        }
        if input.input_data.is_some() {
            return Err("subprocess controller does not accept raw input; use AgentInputCommand".to_string());
        }
        // Term resize / other input types: accepted-no-op.
        Ok(())
    }

    fn turn_tracker(&self) -> Option<Arc<TurnActivityTracker>> {
        Some(Arc::clone(&self.health_monitor))
    }

    fn controller_type(&self) -> &str {
        BLOCK_CONTROLLER_SUBPROCESS
    }

    fn block_id(&self) -> &str {
        &self.block_id
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// Output formats whose CLI never writes the user's prompt into its own
/// output, so the transcript would otherwise hold no record of it. Gemini's
/// CLI echoes the prompt itself (rendered since #3620) — a second record would
/// show the message twice on replay. ACP and the Codex App Server run through
/// other controllers.
pub(crate) fn persists_user_record(output_format: &str) -> bool {
    matches!(
        output_format,
        // agy-stream-json: `agy` doesn't echo the prompt either.
        "claude-stream-json" | "codex-json" | "kimi-stream-json" | "agy-stream-json" | "qwen-stream-json"
    )
}

/// Output formats whose CLI writes the user's prompt into its own output.
pub(crate) fn echoes_prompt(output_format: &str) -> bool {
    output_format == "gemini-json"
}

/// The transcript record for a user message: the same shape the persistent
/// Claude controller writes, which every replay translator reads.
pub(crate) fn user_record(message: &str) -> serde_json::Value {
    serde_json::json!({
        "type": "user",
        "message": { "role": "user", "content": message }
    })
}

/// [`user_record`] for a message no pane typed: `amx.via` says so, and the pane
/// shows a live record that carries it (`injectedOrigin`, translator.ts).
pub(crate) fn injected_user_record(message: &str) -> serde_json::Value {
    let mut record = user_record(message);
    record["amx"] = serde_json::json!({ "via": "inject" });
    record
}

/// Writes the user's message to the transcript, as the record the persistent
/// Claude controller writes for each stdin line (Phase 5a-3c): a
/// `{"type":"user","message":{...}}` line in the block's file and the agent's
/// global zone, published as an `echo: "stdin"` event — the pane already shows
/// the message (its `agent-message-accepted` node), so the event only keeps
/// its stream gap-free. A message the pane did not type (`shown_by_pane` false:
/// a jekt, a broadcast, a schedule) is published as a plain record instead, so
/// the pane shows it as an incoming turn, as it does for a Claude agent. Without
/// it these CLIs' transcripts hold no trace of
/// what the user sent: gone on reload, absent from History, and a turn the
/// live feed can't roll off
/// (SPEC_AGENT_PANE_BOUNDED_LIVE_WINDOW_MIGRATION_2026_09_23.md §6.9).
///
/// Written only AFTER the prompt was delivered — the stdin write succeeded,
/// or the container exec started — like the persistent controller's
/// delivery-before-persistence order: a failed spawn, pipe or exec must not
/// leave the transcript claiming a turn that never happened (Codex review).
/// Only for output formats whose CLI doesn't echo the prompt itself (see
/// [`persists_user_record`]).
pub(super) struct UserRecordSink {
    shown_by_pane: bool,
    /// Where the message came from; `None` stores it with no origin (untyped).
    record: Option<RecordOrigin>,
    broker: Option<Arc<mps::Broker>>,
    block_id: String,
    filestore: Option<Arc<FileStore>>,
    mstore: Option<Arc<Store>>,
}

impl UserRecordSink {
    pub(super) fn write(&self, message: &str) {
        // The prompt has reached the CLI.
        self.record.iter().for_each(|r| r.origin.copy.written());
        // The CLI has the words: what waits for the notes in them runs (`held_notes::written_in`).
        crate::backend::reactive::held_notes::written_in(&self.block_id, message);
        let Some(store) = self.mstore.as_ref() else {
            return;
        };
        let Ok(block) = store.must_get::<crate::backend::obj::Block>(&self.block_id) else {
            return;
        };
        let format = crate::backend::obj::meta_get_string(&block.meta, "agentOutputFormat", "");
        if !persists_user_record(&format) {
            // The CLI echoes the prompt itself: the echo is stored with this origin when it comes.
            if let (true, Some(record)) = (echoes_prompt(&format), self.record.as_ref()) {
                crate::backend::transcript::origin_ledger::expect(&self.block_id, message, record.delivered(self.shown_by_pane));
            }
            return;
        }
        super::prompt_record::PromptRecords { broker: self.broker.clone(), filestore: self.filestore.clone(), mstore: self.mstore.clone() }
            .write(&self.block_id, message, self.shown_by_pane, self.record.as_ref());
    }
}
