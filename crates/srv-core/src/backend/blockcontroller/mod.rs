// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Block controller: manages lifecycle of each block (terminal, command, web app).
//! Port of Go's pkg/blockcontroller/blockcontroller.go.

//!
//! Architecture:
//! - Global controller registry maps block_id → Controller
//! - Each controller manages the lifecycle of one block
//! - ShellController handles "shell" and "cmd" block types
//! - Controllers dispatch I/O between the user and the process/service

pub mod acp;
pub mod acp_prelaunch;
mod acp_auth;
mod agy_home;
mod grok_route;
mod hermes_default_model;
mod hermes_home;
mod hermes_model_block;
mod pi_route;
mod route_home;
pub mod acp_mcp;
pub mod agent_lock;
pub mod app_server;
mod app_server_input;
pub mod app_server_controller;
pub mod app_server_protocol;
pub mod asked_exit;
pub mod core;
pub(crate) mod launch_note;
pub mod durable_mode;
pub mod durable_ssh;
pub mod durable_tmux;
pub mod health;
pub mod loop_stop;
pub mod message_states;
pub mod msp;
mod msp_workspace_mcp;
pub mod msp_protocol;
pub mod msp_session;
pub mod persistent;
pub mod persistent_resume;
pub mod pidregistry;
pub mod prompt_record;
mod queued_from;
pub mod waiting_others;
mod waiting_prompt;
pub(crate) mod waiting_typed;
pub use queued_from::drop_queued_from;
pub mod one_live_pane;
pub mod resync_lock;
pub mod resync_steps;
pub mod process_tree;
pub mod session_agent;
pub mod session_recovery;
pub mod session_stats;
pub mod shell;
pub(crate) mod stderr_log;
pub mod subprocess;
pub mod term_size;
pub mod tmux_pane;
pub mod first_answer_watch;
pub mod watchdog;

use std::any::Any;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

use super::eventbus::EventBus;
use super::message_origin::{MessageOrigin, RecordOrigin};
use super::obj::{Block, MetaMapType, TermSize};
use super::storage::filestore::FileStore;
use super::storage::store::Store;
use super::mps::Broker;

// ---- Controller status constants (match Go) ----

pub const STATUS_INIT: &str = "init";
pub const STATUS_RUNNING: &str = "running";
pub const STATUS_DONE: &str = "done";

/// Sentinel error string `resync_controller` returns when it declines to
/// respawn a `STATUS_DONE` controller because its caller passed
/// `respawn_if_done: false` (see that parameter's own doc comment). Callers
/// that want to treat "already exited" differently from a genuine failure
/// (e.g. `try_attach_to_existing_shell` falling through to a fresh shell
/// instead of surfacing a 500) match on this exact string rather than
/// parsing every other possible error message `resync_controller` can
/// return.
pub const RESYNC_ERR_ALREADY_EXITED: &str = "resync_controller: controller already exited (respawn suppressed)";

// ---- Controller type constants (match Go) ----

pub const BLOCK_CONTROLLER_SHELL: &str = "shell";
pub const BLOCK_CONTROLLER_CMD: &str = "cmd";
pub const BLOCK_CONTROLLER_SUBPROCESS: &str = "subprocess";
pub const BLOCK_CONTROLLER_PERSISTENT: &str = "persistent";
pub const BLOCK_CONTROLLER_ACP: &str = "acp";
/// Muse Code over MSP (`muse serve`): msp.rs.
pub const BLOCK_CONTROLLER_MSP: &str = "msp";
/// A pane of a mirrored tmux session (`tmux_pane.rs`).
pub const BLOCK_CONTROLLER_TMUX: &str = "tmux";
pub const BLOCK_CONTROLLER_APP_SERVER: &str = "app-server";

// ---- Block metadata key constants (match Go) ----

pub const META_KEY_CONTROLLER: &str = "controller";
pub const META_KEY_CONNECTION: &str = "connection";
pub const META_KEY_CMD: &str = "cmd";
pub const META_KEY_CMD_CWD: &str = "cmd:cwd";
pub const META_KEY_CMD_ARGS: &str = "cmd:args";
pub const META_KEY_CMD_ENV: &str = "cmd:env";
/// On an agent block: the block id of its shell drawer, the headless terminal
/// the drawer, the agent's PtyShell and a paired device's pane list share.
pub const META_KEY_SHELL_SUBBLOCK_ID: &str = "term:shellsubblockid";

/// A meta value that is an object of strings, or a JSON string encoding one,
/// as a string map. Non-string values are skipped; any other shape is empty.
/// A value still sealed with the Vault key (the key could not open it when the block was read) is skipped too:
/// a process never gets the ciphertext in place of the value. [`refuse_sealed_env`] stops the launch before that matters.
pub fn meta_string_map(meta: &MetaMapType, key: &str) -> HashMap<String, String> {
    let mut map: HashMap<String, String> = match meta.get(key) {
        Some(serde_json::Value::Object(values)) => values
            .iter()
            .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
            .collect(),
        Some(serde_json::Value::String(s)) => serde_json::from_str(s).unwrap_or_default(),
        _ => HashMap::new(),
    };
    map.retain(|_, v| !crate::backend::storage::block_env_seal::is_unopened(v));
    map
}

/// A pane saved from a harness that was removed starts nothing: its saved command would launch the removed CLI.
fn refuse_removed_harness(meta: &MetaMapType) -> Result<(), String> {
    let provider = super::obj::meta_get_string(meta, "agentProvider", "");
    super::providers::retired_reason(&provider).map_or(Ok(()), |why| Err(why.to_string()))
}

/// Stops a launch whose pane environment holds a value the Vault key could not open (it is still sealed text): the
/// process would run without it, against the provider's defaults. Names the pane and says how to fix it.
pub fn refuse_sealed_env(block_id: &str, meta: &MetaMapType) -> Result<(), String> {
    match crate::backend::storage::block_env_seal::unopened_var(meta) {
        Some(name) => Err(format!(
            "pane {block_id} is not started: its environment variable {name} is sealed with the Vault key, which is not available to AgentMux right now; {}",
            crate::identity::linux_keyring::vault_key_fix()
        )),
        None => Ok(()),
    }
}

/// A block's `cmd:env` as a string map. The frontend writes an object; the
/// JSON-string form is accepted too, so every spawn path reads the same env.
pub fn cmd_env_of(meta: &MetaMapType) -> HashMap<String, String> {
    meta_string_map(meta, META_KEY_CMD_ENV)
}

/// A line from AgentMux in a terminal pane's output: mid grey (#808080), in
/// brackets, on a line of its own, so it reads as AgentMux's and not the
/// shell's. Not SGR 2 (dim): the terminal's WebGL renderer draws a dim cell on
/// an opaque band in the theme's background colour, which shows as a black bar
/// in a light theme, and fades the text twice. Not bright black either, which
/// is only 1.4 to 2:1 on several light palettes. #808080 is 2.9 to 6.6:1 on
/// every shipped palette's background.
pub fn pane_note(text: &str) -> Vec<u8> {
    format!("\r\n\x1b[38;2;128;128;128m[{text}]\x1b[0m\r\n").into_bytes()
}

/// The agent id an env map names: `AGENTMUX_AGENT_ID`, else the legacy
/// `WAVEMUX_AGENT_ID`, trimmed, skipping blank values.
pub(crate) fn agent_id_from_env<'a>(lookup: impl Fn(&str) -> Option<&'a str>) -> Option<String> {
    ["AGENTMUX_AGENT_ID", "WAVEMUX_AGENT_ID"]
        .into_iter()
        .filter_map(lookup)
        .map(str::trim)
        .find(|v| !v.is_empty())
        .map(str::to_string)
}
#[allow(dead_code)]
pub const META_KEY_CMD_JWT: &str = "cmd:jwt";
pub const META_KEY_CMD_RUN_ON_START: &str = "cmd:runonstart";
pub const META_KEY_CMD_RUN_ONCE: &str = "cmd:runonce";
pub const META_KEY_CMD_CLEAR_ON_START: &str = "cmd:clearonstart";
pub const META_KEY_CMD_CLOSE_ON_EXIT: &str = "cmd:closeonexit";
pub const META_KEY_CMD_CLOSE_ON_EXIT_FORCE: &str = "cmd:closeonexitforce";
pub const META_KEY_CMD_CLOSE_ON_EXIT_DELAY: &str = "cmd:closeonexitdelay";
pub const META_KEY_TERM_LOCAL_SHELL_PATH: &str = "term:localshellpath";
pub const META_KEY_TERM_LOCAL_SHELL_OPTS: &str = "term:localshellopts";

// ---- Default timeouts ----

/// Default controller operation timeout in milliseconds.
#[allow(dead_code)]
pub const DEFAULT_TIMEOUT_MS: u64 = 2000;

/// Grace period before forceful kill in milliseconds.
#[allow(dead_code)]
pub const DEFAULT_GRACEFUL_KILL_WAIT_MS: u64 = 400;

// ---- Input union (matches Go's BlockInputUnion) ----

/// Input sent to a block controller.
/// Can be raw terminal data, a signal, or a resize event.
#[derive(Debug, Clone)]
pub struct BlockInputUnion {
    /// Raw terminal input bytes (base64 decoded from wire format).
    pub input_data: Option<Vec<u8>>,
    /// Signal name (e.g., "SIGTERM", "SIGINT").
    pub sig_name: Option<String>,
    /// Terminal resize event.
    pub term_size: Option<TermSize>,
}

impl BlockInputUnion {
    pub fn data(data: Vec<u8>) -> Self {
        Self {
            input_data: Some(data),
            sig_name: None,
            term_size: None,
        }
    }

    pub fn signal(name: &str) -> Self {
        Self {
            input_data: None,
            sig_name: Some(name.to_string()),
            term_size: None,
        }
    }

    pub fn resize(size: TermSize) -> Self {
        Self {
            input_data: None,
            sig_name: None,
            term_size: Some(size),
        }
    }
}

fn is_false(v: &bool) -> bool {
    !v
}

// ---- Runtime status (matches Go's BlockControllerRuntimeStatus) ----

/// Runtime status of a block controller, sent to the UI.
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct BlockControllerRuntimeStatus {
    pub blockid: String,
    #[serde(default)]
    pub version: i32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    #[ts(optional, as = "Option<String>")]
    pub shellprocstatus: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    #[ts(optional, as = "Option<String>")]
    pub shellprocconnname: String,
    #[serde(default)]
    pub shellprocexitcode: i32,
    /// A durable SSH pane (`durable_ssh`): its shell lives on the host.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub durable: bool,
    /// Unix timestamp (ms) when the process was spawned; None until first spawn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub spawn_ts_ms: Option<i64>,
    /// PID of the controller's own child process. Set by the shell
    /// controller, which is the one the UI needs it for: the agent pane's
    /// Shell drawer identifies its shell by PID (see
    /// docs/specs/SPEC_AGENT_SHELL_DRAWER_INFO_PANEL_2026_09_19.md §4.1).
    /// None before the first spawn, and for controllers that don't set it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub shellprocpid: Option<u32>,
    /// Program name of that child (`pwsh`, `bash`, …). The process tracker
    /// can't supply it — it omits each block's root process by design, and
    /// for a shell sub-block the root IS the shell.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    #[ts(optional, as = "Option<String>")]
    pub shellprocname: String,
    /// True if this pane is running an agent CLI (e.g. claude, codex, gemini, kimi, openclaw, pi).
    #[serde(default, skip_serializing_if = "is_false")]
    #[ts(optional, as = "Option<bool>")]
    pub is_agent_pane: bool,
    /// True if a turn is currently in flight (message sent, no terminating
    /// `"result"` event observed yet). For `PersistentSubprocessController`
    /// this is the only signal that distinguishes "actively generating a
    /// turn" from "process alive, idle between turns" — `shellprocstatus`
    /// stays `"running"` for the whole process lifetime either way. Backed
    /// by `TurnActivityTracker.active_turn` (see `blockcontroller/health.rs`).
    /// Frontend seeds `TurnPhase` from this at mount instead of always
    /// defaulting to `Idle` — see
    /// docs/specs/REPORT_AGENT_PANE_STATE_RECONCILIATION_2026_07_07.md
    /// Finding 1.
    #[serde(default, skip_serializing_if = "is_false")]
    #[ts(optional, as = "Option<bool>")]
    pub turn_active: bool,
}

// ---- Controller trait ----

/// How a [`Controller::shutdown`] ended. Logged per closed agent
/// (spec §9.8) — a provider that is often `Killed` needs a better shutdown or
/// a longer grace period.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopOutcome {
    /// No process was running (lazy controller never spawned, or already gone).
    NotRunning,
    /// Stopped the immediate way (default impl) — no wait, no verdict.
    Stopped,
    /// The process exited on its own before the deadline.
    Exited,
    /// The process was still alive at the deadline and was killed.
    Killed,
}

impl StopOutcome {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::NotRunning => "not_running",
            Self::Stopped => "stopped",
            Self::Exited => "exited",
            Self::Killed => "killed",
        }
    }
}

pub type ShutdownFuture = std::pin::Pin<Box<dyn std::future::Future<Output = StopOutcome> + Send>>;
pub type TypedFuture = std::pin::Pin<Box<dyn std::future::Future<Output = Vec<String>> + Send>>;

/// Grace period for closing agents: one deadline per close, shared by every
/// agent it stops (spec §9.2). Matches the kill task's long-standing 5s.
pub const SHUTDOWN_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

/// Trait for block controllers. Each block type has its own implementation.
/// Port of Go's `blockcontroller.Controller` interface.
pub trait Controller: Send + Sync {
    /// Start the controller. May spawn background tasks.
    /// `force` restarts even if already running.
    fn start(
        &self,
        block_meta: MetaMapType,
        rt_opts: Option<serde_json::Value>,
        force: bool,
    ) -> Result<(), String>;

    /// Stop the controller.
    /// `graceful` waits for process to exit; `new_status` is the target state.
    fn stop(&self, graceful: bool, new_status: &str) -> Result<(), String>;

    /// A person stopped the agent: `tell` gets the job runs whose message it holds, then those still waiting end as
    /// stopped. Before the stop itself.
    fn end_waiting_jobs(&self, _tell: &dyn Fn(&[String])) {}

    /// Somebody is stopping the agent: what the turn in flight was started with is not to be started again. Called before
    /// [`Self::stop`]. Not for a stop AgentMux makes by itself, a replace or a close.
    fn end_turn_for_stop(&self) {}

    /// Stop this controller because it's being REPLACED by a new one for
    /// the same block (session restart / resync's `needs_replace` path),
    /// NOT because the block itself is being closed. Must terminate this
    /// controller's own CLI process so it doesn't linger, but — unlike
    /// `stop()` — must NOT reach any declared-background descendant the
    /// process may have spawned (e.g. a `task dev` instance launched via
    /// `run_in_background: true`); those must survive the replace. See
    /// docs/specs/SPEC_BACKGROUND_TASK_TEARDOWN_SURVIVAL_2026_08_20.md.
    ///
    /// Default delegates to `stop()` — correct for any controller type
    /// with no subprocess tree of its own to be careful about (nothing to
    /// preserve, so the two calls are equivalent). Only `ShellController`
    /// overrides this today.
    fn stop_for_replace(&self, new_status: &str) -> Result<(), String> {
        self.stop(true, new_status)
    }

    /// Take out of this controller's queue the messages the person typed that no turn has run, as they typed them
    /// ([`waiting_typed`]). Shut down puts them back in the message box, as the queue goes with the controller.
    fn take_waiting_typed(&self) -> Vec<String> {
        Vec::new()
    }

    /// Ask again after [`Self::shutdown`]: what the person typed that the process had been given and never began with, which
    /// can be told only once it is gone. Typed before anything that waited in the queue.
    fn take_typed_left_by_process(&self) -> TypedFuture {
        Box::pin(std::future::ready(Vec::new()))
    }

    /// Take out the messages of others that no turn has run, in the order they came ([`waiting_others`]). Move here carries
    /// them to the pane the agent goes to.
    fn take_waiting_others(&self) -> Vec<waiting_others::WaitingOther> {
        Vec::new()
    }

    /// Stop gracefully because the block is being CLOSED: end any turn in
    /// progress, ask the process to exit, force-kill at `deadline`. The
    /// returned future resolves once the process has actually exited (or
    /// there was none). Does NOT drop the block's process tracker — the
    /// caller does that after this resolves, so nothing the agent started
    /// outlives it. See
    /// docs/specs/SPEC_AGENT_PANE_CLOSE_GRACEFUL_SHUTDOWN_2026_09_18.md §9.3.
    ///
    /// Default: today's immediate stop. Right for controllers with no agent
    /// session worth ending cleanly (shells, cmd, per-turn subprocess) and for
    /// providers whose exit behaviour hasn't been measured yet (ACP,
    /// app-server — §9.3 requires that before they get a graceful path).
    fn shutdown(&self, _deadline: std::time::Instant) -> ShutdownFuture {
        let _ = self.stop(true, STATUS_DONE);
        Box::pin(async { StopOutcome::Stopped })
    }

    /// [`Self::shutdown`] for a pane whose window closes and is kept (it reopens later, or with its workspace): what the pane
    /// holds elsewhere, a session on another computer, is left running for it. Default: the same as a close.
    fn shutdown_keeping(&self, deadline: std::time::Instant) -> ShutdownFuture {
        self.shutdown(deadline)
    }

    /// Get the current runtime status.
    fn get_runtime_status(&self) -> BlockControllerRuntimeStatus;

    /// Send input (terminal data, signal, or resize) to the controller.
    /// `seq` is the per-TermViewModel monotonic counter; `None` means fire-and-forget (no ordering).
    fn send_input(&self, input: BlockInputUnion, seq: Option<u64>) -> Result<(), String>;

    /// End the turn in progress the way the harness itself is asked to, leaving its process and session up. The default is
    /// the Stop button's: `send_input(SIGINT)`, which kills the process (the session resumes at the next message).
    fn interrupt_turn(&self) -> Result<(), String> {
        self.send_input(BlockInputUnion::signal("SIGINT"), None)
    }

    /// A job's time limit, cap or replacement ends the turn of its run `run_id`. Not a person's Stop.
    fn interrupt_for_job(&self, _run_id: &str) -> Result<(), String> {
        self.send_input(BlockInputUnion::signal("SIGINT"), None)
    }

    /// [`Self::interrupt_turn`], for a turn the Supervisor found stuck: a controller that records why it ended the turn says
    /// so as the Supervisor's, and answers `Err` when no turn is in flight.
    fn interrupt_stuck_turn(&self) -> Result<(), String> {
        self.interrupt_turn()
    }

    /// Ask the harness to end the turn in progress and keep its session, as the protocol offers it (ACP's `session/cancel`).
    /// `Err` for a controller that has no such request; the turn then ends only by itself or by [`Self::interrupt_turn`].
    fn cancel_turn(&self) -> Result<(), String> {
        Err("this controller cannot be asked to cancel a turn".to_string())
    }

    /// Get the controller type (e.g., "shell", "cmd").
    fn controller_type(&self) -> &str;

    /// Get the block ID.
    #[allow(dead_code)]
    fn block_id(&self) -> &str;

    /// This block's own live, spawn-time-captured jekt/muxbus identity, if
    /// it has one — an independent source of truth for the recipient-
    /// identity check in `ReactiveHandler::inject_message_inner`, deliberately
    /// NOT derived from `ReactiveHandler`'s own `name_to_blocks`/`agent_info`
    /// maps (checking a registry against itself would be a tautology and
    /// catch nothing). Default `None` for controller types that aren't
    /// jekt-addressable at all (e.g. plain terminals) — only `ShellController`
    /// and `PersistentSubprocessController` currently override this, mirroring
    /// the two paths that already resolve a jekt-registration identity at
    /// spawn time (`resolve_agent_id_for_jekt`, `muxbus_agent_id_from_env`).
    fn agent_id(&self) -> Option<String> {
        None
    }

    /// What started this agent's current turn (SPEC_AGENT_SELF_QUIT §6.3), if
    /// the controller tracks it. `None` = unknown, which never counts as the
    /// user — the safe answer for controllers that can't tell (ACP, App
    /// Server, subprocess: both origins reach them through one method).
    fn turn_provenance(&self) -> Option<health::TurnProvenance> {
        None
    }

    /// This controller's turn tracker, for the turn ledger's bookkeeping from
    /// outside the controller (a held message's join hint). `None` for
    /// controllers that track no turns.
    fn turn_tracker(&self) -> Option<std::sync::Arc<health::TurnActivityTracker>> {
        None
    }

    /// When this agent last wrote output (unix ms), for the watchdog's idle
    /// limit. Read from the turn tracker, which the persistent, subprocess,
    /// ACP, MSP and App Server controllers stamp from their stdout or protocol
    /// frames; `None` for controllers that don't. The shell controller reports
    /// its PTY output itself (`ShellController::last_output_secs_ago`).
    fn last_output_ms(&self) -> Option<i64> {
        self.turn_tracker().and_then(|t| t.last_output_ms())
    }

    /// Whether this agent holds a request parked for the user's answer (an
    /// AskUserQuestion, a tool permission or an approval). srv's own record,
    /// so it holds whether or not any window shows the pane; the watchdog
    /// never counts that wait as idle. The persistent and App Server
    /// controllers park such requests. ACP and MSP answer theirs at once
    /// (`acp::reply_to_agent_request`, `msp_protocol`), so they never wait.
    fn awaiting_user_reply(&self) -> bool {
        false
    }

    /// What waits in this agent, as a paired device is told it
    /// (SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §2): the request parked for the
    /// user's answer, by id and kind, and how many of the person's messages wait to be sent. Never their text: a
    /// queued message is the person's draft until it is sent.
    fn pending_for_devices(&self) -> PendingFacts {
        PendingFacts::default()
    }

    /// Refresh this block's own captured jekt/muxbus identity (see
    /// [`agent_id`](Controller::agent_id)'s doc comment). Called whenever
    /// `ReactiveHandler::register_agent`/`register_agent_with_nonce`
    /// (re-)registers THIS block's block_id under a (possibly different)
    /// agent_id, so the two independently-written copies never drift apart
    /// (#2697: `agent_id()` was captured once at spawn and never
    /// refreshed, while the registry's name bindings get re-keyed on every
    /// `register_agent` call — e.g. `handle_reactive_register`'s
    /// frontend-initiated HTTP path — causing a legitimately renamed or
    /// reconfigured agent's own messages to be falsely rejected as an
    /// identity mismatch). Default no-op for controller types that don't
    /// override [`agent_id`](Controller::agent_id) either.
    fn set_agent_id(&self, _id: Option<String>) {}

    /// This block's STABLE jekt identity — `AGENTMUX_AGENT_ID` as captured
    /// once at spawn, never refreshed. Distinct from [`agent_id`](Controller::agent_id),
    /// which tracks the LIVE, renameable display name and is deliberately
    /// refreshed every turn (see that method's doc comment on #2697).
    /// AGENTMUX_AGENT_ID is embedded verbatim in PR-body tags specifically
    /// because it does NOT change if the agent is later renamed — but
    /// `ReactiveHandler`'s registry only tracks one key per block, and
    /// every turn's `agent_id()` refresh evicts whatever this block was
    /// previously registered under. `ReactiveHandler::inject_message_inner`'s
    /// recipient-identity check (#2695) uses this alongside `agent_id()` so
    /// a jekt addressed to the stable ID is validated correctly even after
    /// the primary registry key has moved on to the live display name. See
    /// `INCIDENT_2026_09_09_JEKT_STABLE_ID_ALIAS.md`. Default `None`,
    /// mirroring `agent_id`'s default — only `PersistentSubprocessController`
    /// currently overrides this.
    fn stable_agent_id(&self) -> Option<String> {
        None
    }
    /// Identity M2: this block's UID (`db_agents.id`) as carried in its
    /// spawn env (`AGENTMUX_AGENT_UID`, set by `build_persistent_spawn_env`
    /// since M1a), captured once at spawn like [`stable_agent_id`]. Backs the
    /// registry's UID confirmer: consulted only for targets that resolved by
    /// UID, and `None` — a registered-but-not-yet-spawned controller, or a
    /// block with no row — is "unverifiable", not a mismatch. Default
    /// `None`; only `PersistentSubprocessController` overrides this.
    fn stable_agent_uid(&self) -> Option<String> {
        None
    }

    /// Downcast support for concrete controller types.
    fn as_any(&self) -> &dyn Any;
}

/// What [`Controller::pending_for_devices`] reports.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct PendingFacts {
    /// The request waiting for the user's answer, if any (the first by id when there are several).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open: Option<PendingRequest>,
    /// How many of the person's messages wait to be sent to the agent.
    pub queued: usize,
}

/// A request parked for the user's answer: its id as the transcript names it (the tool use, or the App Server's
/// item), and its kind: `question` (a question for the person) or `approval` (a tool or command to allow).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct PendingRequest {
    pub id: String,
    pub kind: &'static str,
}

// ---- Global controller registry ----

/// Thread-safe global controller registry.
/// Maps block_id → Arc<dyn Controller>.
static CONTROLLER_REGISTRY: std::sync::LazyLock<RwLock<HashMap<String, Arc<dyn Controller>>>> =
    std::sync::LazyLock::new(|| RwLock::new(HashMap::new()));

/// Get a controller by block ID.
pub fn get_controller(block_id: &str) -> Option<Arc<dyn Controller>> {
    CONTROLLER_REGISTRY.read().unwrap().get(block_id).cloned()
}

/// Register a controller, stopping any previous one for the same block.
pub fn register_controller(block_id: &str, controller: Arc<dyn Controller>) {
    let mut registry = CONTROLLER_REGISTRY.write().unwrap();
    if let Some(old) = registry.remove(block_id) {
        // Stop the old controller before replacing
        let _ = old.stop(true, STATUS_DONE);
    }
    registry.insert(block_id.to_string(), controller);
    drop(registry);
    notify_tracked_blocks_changed();
    crate::backend::reactive::start_wait::end(block_id);
    // What was held for this agent while its pane had no controller can go now.
    crate::backend::reactive::controller_wait::controller_registered();
}

/// Announce a `CONTROLLER_REGISTRY` membership change to the Process Broker,
/// if one is running (never set in most unit tests). See
/// `ProcessBroker::emit_tracked_blocks_changed`'s doc comment for why this
/// exists: `agent.tracked-blocks` reads this registry directly, but nothing
/// used to tell a subscriber when a write here changed what that read would
/// return — Swarm's client-side list depended on two unrelated, independently-
/// timed events instead, and went stale whenever neither happened to fire for
/// a given block. See docs/reports/REPORT_SWARM_MOUNT_DEPENDENT_TRACKING_GAP_2026_09_15.md.
fn notify_tracked_blocks_changed() {
    if let Some(broker) = crate::broker::process::global() {
        broker.emit_tracked_blocks_changed();
    }
}

/// Remove a controller from `CONTROLLER_REGISTRY` only — does NOT touch the
/// process tracker or the Process Broker's cached status, unlike
/// `delete_controller` below. For `resync_controller`'s replace path
/// (session restart), where a NEW controller for the same block is about
/// to be registered right after this call: `AgentProcessRegistry::
/// ensure_tracker` is idempotent by design ("the job survives controller
/// re-creation" — its own doc comment), so leaving the tracker alone here
/// means any declared-background descendant (e.g. `task dev`) the old
/// controller's process spawned stays alive and gets reattached to the new
/// controller's own `track_spawned` call, instead of dying with the old
/// one. The caller is responsible for actually terminating the OLD
/// controller's own process first (via `stop_for_replace`, not `stop`) —
/// this function only ever touches the registry map. See
/// docs/specs/SPEC_BACKGROUND_TASK_TEARDOWN_SURVIVAL_2026_08_20.md.
fn remove_controller_entry_only(block_id: &str) {
    CONTROLLER_REGISTRY.write().unwrap().remove(block_id);
}

/// Blocks whose pane is being closed. Between stopping a block's
/// controller and deleting its record, a `resync_controller` (frontend
/// ControllerResync, `agent.open`, ...) would otherwise find the block
/// still present and spawn a fresh process for it — an orphan the close
/// never sees. See docs/specs/SPEC_AGENT_PANE_CLOSE_GRACEFUL_SHUTDOWN_2026_09_18.md
/// §4.2 step 1.
///
/// Each entry also carries a completion signal (`true` once the block's
/// process has exited), so a reopen racing the close can wait for the old
/// process instead of starting a second `--resume` on the same session
/// (spec §9.6).
static CLOSING_BLOCKS: std::sync::LazyLock<RwLock<HashMap<String, tokio::sync::watch::Sender<bool>>>> =
    std::sync::LazyLock::new(|| RwLock::new(HashMap::new()));

/// Refuse to (re)spawn a controller for `block_id` until [`unmark_closing`].
pub fn mark_closing(block_id: &str) {
    CLOSING_BLOCKS
        .write()
        .unwrap()
        .entry(block_id.to_string())
        .or_insert_with(|| tokio::sync::watch::channel(false).0);
}

/// Signal that a closing block's process has exited. The block stays marked
/// closing (no respawn) until [`unmark_closing`].
pub fn mark_closing_stopped(block_id: &str) {
    if let Some(tx) = CLOSING_BLOCKS.read().unwrap().get(block_id) {
        tx.send_replace(true);
    }
}

/// Lift [`mark_closing`]. Called once the block's record is gone (or the
/// close failed and the block stays). Wakes anyone still waiting.
pub fn unmark_closing(block_id: &str) {
    if let Some(tx) = CLOSING_BLOCKS.write().unwrap().remove(block_id) {
        tx.send_replace(true);
    }
}

pub fn is_closing(block_id: &str) -> bool {
    CLOSING_BLOCKS.read().unwrap().contains_key(block_id)
}

/// Blocks mid-close whose process has not exited yet. Their controllers have
/// already left `CONTROLLER_REGISTRY`, so a registry scan can't see them.
pub fn closing_blocks_still_running() -> Vec<String> {
    CLOSING_BLOCKS
        .read()
        .unwrap()
        .iter()
        .filter(|(_, stopped)| !*stopped.borrow())
        .map(|(id, _)| id.clone())
        .collect()
}

/// Wait until a closing block's process has exited, or `timeout`. Returns
/// immediately for a block that isn't closing.
pub async fn wait_closing_stopped(block_id: &str, timeout: std::time::Duration) {
    let rx = CLOSING_BLOCKS.read().unwrap().get(block_id).map(|tx| tx.subscribe());
    if let Some(mut rx) = rx {
        let _ = tokio::time::timeout(timeout, rx.wait_for(|stopped| *stopped)).await;
    }
}

/// Unregister (delete) a controller by block ID, stopping it first.
/// Removes from the registry before calling stop() so no new callers can reach it.
pub fn delete_controller(block_id: &str) {
    let ctrl = take_controller(block_id);
    if let Some(ctrl) = ctrl {
        let _ = ctrl.stop(true, STATUS_DONE);
    }
    release_block_processes(block_id);
    term_size::forget(block_id);
    launch_note::forget(block_id);
    // Messages a replaced subprocess controller left for a replacement that will not come.
    subprocess::forget_left_for_replacement(block_id);
}

/// Remove a controller from `CONTROLLER_REGISTRY` and hand it back, without
/// stopping it — for the graceful close, which awaits
/// [`Controller::shutdown`] and only then calls [`release_block_processes`].
/// Once removed, no new input reaches it.
pub fn take_controller(block_id: &str) -> Option<Arc<dyn Controller>> {
    CONTROLLER_REGISTRY.write().unwrap().remove(block_id)
}

/// Drop the block's process tracker (killing anything left in its tree) and
/// its Process Broker entry. The second half of [`delete_controller`]; a
/// graceful close calls it only after the process has exited.
pub fn release_block_processes(block_id: &str) {
    // Drop the process tracker for this block: the Windows job's
    // `KILL_ON_JOB_CLOSE`, the Linux cgroup tracker's `Drop` (`cgroup.kill`)
    // and the `ScanTracker`'s `Drop` (its tagged tree, best effort: macOS,
    // Linux without delegation) end the whole descendant tree. Nothing on the
    // stub (Unix terminals). No-op if the tracker global isn't initialized.
    if let Some(registry) = crate::backend::process_tracker::registry::global() {
        registry.remove(block_id);
    }
    // Drop the Process Broker's cached status for this block, so a closed
    // pane's stale entry doesn't linger unreachable (get_all_controllers()
    // already won't list it — see ProcessBroker::forget's doc comment).
    if let Some(broker) = crate::broker::process::global() {
        broker.forget(block_id);
        broker.emit_tracked_blocks_changed();
    }
    // Identity M4a: the block's "spawned with a token" record goes with it.
    crate::backend::identity_spawn::forget_block(block_id);
    // And its latest rate-limit report (`agents::limit_reset`).
    crate::agents::limit_reset::forget(block_id);
    crate::backend::context_reading::forget(block_id);
    crate::backend::agent_runtime_latest::forget(block_id);
}

// ---- Close-on-exit handler (SPEC_TERM_EXIT_RESPAWN_LOOP_2026_09_15.md §10) ----

/// `shell/lifecycle.rs`'s PTY wait/cleanup task needs to actually CLOSE a
/// pane (delete its block, prune it from the owning tab's layout tree, and
/// notify any connected frontend) when the shell inside it exits — but that
/// task lives deep in `backend::blockcontroller`, which has no `AppState`
/// handle (only the individual `Store`/`EventBus`/`Broker` pieces
/// `ShellController` was constructed with). The actual close logic
/// (`crate::sagas::delete_block::run`) needs the full `AppState` — its
/// reducer state, saga-id allocator, and saga log, not just those three
/// pieces. Rather than threading `AppState` through every
/// `ShellController::new`/`resync_controller` call site (a much larger,
/// architecture-inverting change), this mirrors the exact shape
/// `crate::broker::process::set_global`/`global` already use for the
/// identical class of problem (`broker::process`'s `AppState`-derived
/// `ProcessBroker` also needs to be reachable from deep in `blockcontroller`
/// without a direct dependency): a process-wide callback slot, set once at
/// boot from `bootstrap::install_close_on_exit_handler` (which has
/// `AppState` in scope) and read from `shell/lifecycle.rs`.
type CloseOnExitFn = Arc<dyn Fn(String, String) + Send + Sync>;

static CLOSE_ON_EXIT_HANDLER: std::sync::OnceLock<CloseOnExitFn> = std::sync::OnceLock::new();

/// Install the close-on-exit callback. Called exactly once, from
/// `bootstrap::install_close_on_exit_handler` right after `AppState` is
/// built in `main.rs` — see that function's doc comment for what the
/// callback actually does. A second call is a no-op (`OnceLock::set`
/// silently returns `Err` on an already-initialized cell, which this
/// discards — matching `broker::process::set_global`'s identical
/// fire-and-forget style; there is exactly one legitimate caller).
pub fn set_close_on_exit_handler(f: CloseOnExitFn) {
    let _ = CLOSE_ON_EXIT_HANDLER.set(f);
}

/// Trigger the installed close-on-exit handler for `(tab_id, block_id)`, if
/// one has been installed. Fire-and-forget: the handler owns spawning
/// whatever async work it needs (the saga call is `async`; this function
/// itself is not). A missing handler (astronomically early in boot, before
/// `main.rs` finishes wiring `AppState` — no real caller can reach this
/// before then, since nothing spawns a PTY that early) just skips closing;
/// the pane sits inert the same way it did before this feature existed, not
/// a hard failure.
pub(crate) fn close_on_exit(tab_id: String, block_id: String) {
    match CLOSE_ON_EXIT_HANDLER.get() {
        Some(f) => f(tab_id, block_id),
        None => {
            tracing::warn!(
                block_id = %block_id,
                "close_on_exit: handler not installed yet, skipping pane close"
            );
        }
    }
}

/// Get all controllers (snapshot).
pub fn get_all_controllers() -> HashMap<String, Arc<dyn Controller>> {
    CONTROLLER_REGISTRY.read().unwrap().clone()
}

// ---- Public API functions ----

/// Get the runtime status for a block's controller.
/// Returns None if no controller is registered.
pub fn get_block_controller_status(block_id: &str) -> Option<BlockControllerRuntimeStatus> {
    get_controller(block_id).map(|c| c.get_runtime_status())
}

/// Stop a block's controller gracefully.
#[allow(dead_code)]
pub fn stop_block_controller(block_id: &str) -> Result<(), String> {
    match get_controller(block_id) {
        Some(ctrl) => ctrl.stop(true, STATUS_DONE),
        None => Ok(()), // No controller = already stopped
    }
}

/// Send input to a block's controller.
pub fn send_input(block_id: &str, input: BlockInputUnion, seq: Option<u64>) -> Result<(), String> {
    let resize = input
        .term_size
        .as_ref()
        .filter(|ts| ts.rows > 0 && ts.cols > 0)
        .map(|ts| (ts.rows.min(u16::MAX as i64) as u16, ts.cols.min(u16::MAX as i64) as u16));
    match get_controller(block_id) {
        Some(ctrl) => {
            ctrl.send_input(input, seq)?;
            // The size a paired device watching the terminal renders at.
            if let Some((rows, cols)) = resize {
                term_size::record(block_id, rows, cols);
            }
            Ok(())
        }
        None => Err(format!("no controller for block {block_id}")),
    }
}

/// What an automated send to a persistent agent did with one message.
///
/// A live process gets it at once, mid-turn or not; it is queued only while
/// the process cannot take a write (starting up, restarting, stopping).
/// Spec: `docs/specs/SPEC_JEKT_IMMEDIATE_DELIVERY_2026_09_28.md` §2.1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendOutcome {
    /// Written to the agent's input now.
    Sent,
    /// Queued because the agent's process is starting up, restarting or
    /// stopping (or behind older messages queued for that reason); written as
    /// soon as the process can take it.
    Deferred,
}

/// How a controller-aware agent message was delivered.
#[derive(Debug)]
pub enum AgentDelivery {
    /// Accepted on the controller's structured input channel — a persistent
    /// stream-json stdin line or an ACP `session/prompt` — and written now. No
    /// PTY keystrokes are needed.
    Structured,
    /// Accepted like [`AgentDelivery::Structured`], but queued because the
    /// agent's process is starting up, restarting or stopping; written as soon
    /// as it can take it. The controller has taken responsibility for it; the
    /// agent has not seen it yet.
    StructuredDeferred,
    /// The controller is PTY/terminal-based (shell/term) or otherwise has no
    /// structured input channel. The caller should fall back to keystroke
    /// injection.
    Pty,
}

/// Deliver an inter-agent / muxbus message to a running agent the way its controller
/// expects.
///
/// Callers of this function are automated senders by definition — muxbus, the
/// reactive/jekt handler, MCP `SendMessage`, the messaging bridges. The message
/// reaches the agent at once, whatever it is doing: the agent gets it as soon
/// as it can act on it (`docs/specs/SPEC_JEKT_IMMEDIATE_DELIVERY_2026_09_28.md`
/// §2.1). The human operator's own input does not come through here — it goes
/// via the `agentinput` RPC.
///
/// - **Persistent** (stream-json) agents have no PTY: the message is written as a
///   `{type:"user",…}` line on the live stdin, mid-turn included. It is queued
///   only while the process is starting up, restarting or stopping.
/// - **ACP** agents receive the message as a `session/prompt` (the ACP controller's
///   `send_input` already wraps raw input that way). They take one prompt at a time, so a message
///   that arrives mid-turn is queued and sent when the turn ends ([`AgentDelivery::StructuredDeferred`]).
/// - **App Server** (Codex) agents have no PTY either: the message is queued/dispatched
///   as a `turn/start` request via [`app_server_controller::AppServerController::send_message`].
/// - Everything else (shell/term PTY agents, one-shot subprocess agents) is reported
///   as [`AgentDelivery::Pty`] so the caller uses keystroke injection — preserving
///   today's behavior.
///
/// This is the controller-aware delivery primitive muxbus Tier-1 needs: PTY
/// keystrokes silently fail to reach a persistent stream-json agent (it rejects raw
/// input). Spec: docs/specs/SPEC_AGENT_CONTROL_PROTOCOL_2026_06_15.md §6 (Phase 3).
#[cfg(test)]
pub fn deliver_agent_message(block_id: &str, message: &str) -> Result<AgentDelivery, String> {
    deliver_agent_message_from(block_id, message, None, MessageOrigin::system(), &[], None)
}

/// [`deliver_agent_message`], saying who the input is from (turn provenance,
/// SPEC_AGENT_SELF_QUIT §6.3). Only the persistent controller records it
/// (see `send_user_message_outcome_from`); ACP and App Server turns carry no
/// turn provenance, but both store `from` with the message in the transcript.
///
/// `from` says where the message came from, for the record of it
/// (`message_origin`): a producer that doesn't say doesn't compile.
///
/// `expires_at_ms` is the sender's expiry (`InjectionRequest::expires_at_ms`,
/// issue #3894): only the persistent controller's deferred queue uses it — a
/// message queued while its process was starting, restarting or stopping is
/// dropped at write time once the expiry has passed. Every other controller
/// delivers at once, so it ignores it.
pub fn deliver_agent_message_from(
    block_id: &str,
    message: &str,
    origin: Option<health::TurnInput>,
    from: MessageOrigin,
    inline: &[serde_json::Value],
    expires_at_ms: Option<i64>,
) -> Result<AgentDelivery, String> {
    let ctrl =
        get_controller(block_id).ok_or_else(|| format!("no controller for block {block_id}"))?;
    // The person's own words carry the mark only srv writes; every other origin has its marker in the text already.
    let marked = from.as_harness_text(message, crate::backend::message_origin::HarnessCommands::for_controller(ctrl.as_ref(), ""));
    let names = [ctrl.agent_id(), ctrl.stable_agent_id()];
    let names: Vec<&str> = names.iter().flatten().map(String::as_str).collect();
    crate::backend::jekt_quotes::note_person_input(&from, &names, message, &marked);
    let message = marked;
    // srv's held `[AgentMux]` notes go with this message; they are held
    // again if it doesn't go, or goes as keystrokes.
    let (message, held) = crate::backend::reactive::held_notes::attach(block_id, &message);

    if let Some(persistent_ctrl) = ctrl
        .as_any()
        .downcast_ref::<persistent::PersistentSubprocessController>()
    {
        let record = RecordOrigin { origin: from, notes: held.note_texts(), resend: false, unshown: false };
        let outcome = persistent_ctrl.send_user_message_with_images_from(message, origin, inline.to_vec(), record, expires_at_ms, held.keyed_notes())?;
        return Ok(match outcome {
            SendOutcome::Sent => {
                held.delivered();
                AgentDelivery::Structured
            }
            SendOutcome::Deferred => {
                held.queued();
                AgentDelivery::StructuredDeferred
            }
        });
    }

    if let Some(agent) = session_agent::session_agent(ctrl.as_ref()) {
        let outcome = agent.send_message(message, None, Some(&RecordOrigin { origin: from, notes: held.note_texts(), resend: false, unshown: false }))?;
        // A session agent says when it has written the words (`held_notes::written_in`).
        held.queued();
        return Ok(match outcome {
            SendOutcome::Sent => AgentDelivery::Structured,
            SendOutcome::Deferred => AgentDelivery::StructuredDeferred,
        });
    }

    if let Some(app_server_ctrl) = ctrl
        .as_any()
        .downcast_ref::<app_server_controller::AppServerController>()
    {
        app_server_ctrl.send_message_from(message, Vec::new(), false, Some(&RecordOrigin { origin: from, notes: held.note_texts(), resend: false, unshown: false }))?;
        held.queued();
        return Ok(AgentDelivery::Structured);
    }

    Ok(AgentDelivery::Pty)
}

/// srv's own note `text` for the agent in `block_id`, about the work at hand:
/// into its running turn where the controller can join one atomically (a
/// persistent agent: `PersistentSubprocessController::note_into_turn_or_hold`),
/// else held under `key` for its next turn. It never starts a turn; the other
/// controllers can only queue a message as a turn of its own, so theirs is
/// always held. Returns whether it joined a turn.
pub fn system_note_into_turn_or_hold(block_id: &str, key: &str, text: &str) -> bool {
    let text = crate::backend::reactive::sanitize::with_system_note_marker(text);
    let text = text.as_ref();
    if let Some(ctrl) = get_controller(block_id) {
        if let Some(p) = ctrl.as_any().downcast_ref::<persistent::PersistentSubprocessController>() {
            return p.note_into_turn_or_hold(key, text);
        }
    }
    crate::backend::reactive::held_notes::hold(block_id, key, text);
    false
}

/// The one line a pane gets when the conversation it was to resume turned out not to be there.
pub(crate) fn tell_conversation_gone(block_id: &str) {
    let text = "[AgentMux] The conversation this pane was in could not be loaded, so this is a new session. The pane still shows it. Read your history and your Personal Memory before you go on.";
    system_note_into_turn_or_hold(block_id, "account:conversation", text);
}

/// Is this forced replace merely a runtime-config change (model / effort /
/// permission) on a controller that stays persistent — i.e. the one case that
/// may be deferred to the end of an in-flight turn rather than killing it?
///
/// Requires the type to be persistent on BOTH sides. Checking only the
/// existing side was a real bug (reagent P2 on PR #2858): the container-agent
/// override in `resync_controller` rewrites the target persistent ->
/// subprocess, so a forced resync landing mid-turn on such a block would defer
/// and silently keep the persistent controller — precisely the
/// incompatibility that override exists to correct.
///
/// A genuine type change must replace immediately, mid-turn or not; losing an
/// in-flight turn is the lesser harm against running a container agent on a
/// controller that cannot do per-turn `docker exec` at all.
fn is_runtime_config_only_replace(existing_type: &str, target_type: &str, force: bool) -> bool {
    force
        && existing_type == BLOCK_CONTROLLER_PERSISTENT
        && target_type == BLOCK_CONTROLLER_PERSISTENT
}

/// A controller is about to (re)start an agent: what an upgrade left behind of its files outside the folder is
/// written again, then its bound skills, so a skill bound after its first launch is on disk when the CLI reads its project.
fn refresh_agent_skill_files(meta: &MetaMapType, mstore: &Option<Arc<Store>>, id_store: &Option<Arc<Store>>, identity_store: &Option<Arc<Store>>) {
    crate::backend::agent_outside_files::before_a_start(meta);
    if let (Some(m), Some(i)) = (mstore, identity_store) {
        crate::backend::agent_skill_files::refresh_for_block(meta, m, id_store.as_ref().unwrap_or(m), i);
    }
}

/// Resync a block's controller — the main entry point for starting/restarting blocks.
/// Port of Go's `ResyncController`.
///
/// Logic, for the `block` passed in:
/// 1. Determine controller type from meta["controller"]
/// 2. If the existing controller needs replacing (type changed, conn changed, force), stop it
/// 3. Create a new controller if needed
/// 4. Start it if status is init, or done when `respawn_if_done` allows (below)
///
/// `force`: `true` replaces the existing controller, `Force::IfEnded` only one whose process
/// has ended by the time it is this call's turn.
///
/// An agent somebody stopped stays stopped: unless a start is asked for (any `force` but `false`), a block that records
/// such a stop (`core::stopped_on_purpose`) gets its controller registered as a stop leaves one, with no process, so a pane
/// shown again (a window reload, a restart, an upgrade) does not run it. A message or a start then does, in the same session.
///
/// `respawn_if_done`: when the existing controller's status is
/// `STATUS_DONE` (its process already exited), should this call revive it
/// via `ctrl.start()` (the historical, unconditional behavior — pass
/// `true`), or leave it dead and return `Err(RESYNC_ERR_ALREADY_EXITED)`
/// instead (pass `false`)? `true` is correct for crash/backend-restart
/// recovery (the WS `ControllerResyncCommand` path, `TermResyncHandler` —
/// see its own doc comment for why a dead PTY must come back transparently
/// there). `false` is for a caller that needs to tell "this exited on
/// purpose" apart from "this needs reviving" using the SAME status read
/// `resync_controller` itself makes, rather than checking status in the
/// caller first and racing a StatusDone transition landing between that
/// check and this call — `try_attach_to_existing_shell`
/// (`server/mod.rs`, PtyShellCreate's pane-shell-reuse path) is the one
/// caller that needs this; see
/// `docs/specs/SPEC_TERM_EXIT_RESPAWN_LOOP_2026_09_15.md` §7.
pub fn resync_controller(
    block: &Block,
    tab_id: &str,
    rt_opts: Option<serde_json::Value>,
    force: impl Into<resync_steps::Force>,
    respawn_if_done: bool,
    broker: Option<Arc<Broker>>,
    event_bus: Option<Arc<EventBus>>,
    mstore: Option<Arc<Store>>,
    filestore: Option<Arc<FileStore>>,
    // `id_store`/`identity_store`: the Layer 3 identity/credential spawn
    // gate's dependencies (`identity::resolver::inject_identity_env`, per
    // `SPEC_ACCOUNT_DELETE_DEAUTH_LAYERS_2_4_2026_07_14.md`). Only consulted
    // by `PersistentSubprocessController::start()`'s eager-resume path
    // (`SPEC_PERSISTENT_CONTROLLER_EAGER_RESUME_ON_RECONNECT_2026_09_20.md`)
    // — every other controller type ignores them. `None` here does not
    // disable the gate for a LIVE message send (that path, `agent_handlers::
    // input`, has its own direct access to these stores) — it only means a
    // controller CONSTRUCTED via this call can't eager-resume at all, and
    // falls back to today's lazy "wait for the first message" behavior even
    // when `agent:sessionid` is present. That fallback is the deliberately
    // safe default: spawning an eager resume WITHOUT the gate would spawn a
    // possibly-deauthed agent on whatever ambient credential is lying
    // around, silently reintroducing the exact vulnerability class that gate
    // was built to close. See `PersistentSubprocessController::start()`'s
    // own doc comment.
    id_store: Option<Arc<Store>>,
    identity_store: Option<Arc<Store>>,
    registry: Option<Arc<crate::registry::Registry>>,
    boot_id: Arc<str>,
    auth_key: &str,
    // The live, file-watched config (`AppState::config_watcher`). Only the
    // shell/cmd controller reads it, for the global `cmd:env` defaults its
    // interactive-shell spawn applies. `None` (tests) means no global
    // defaults.
    config: Option<Arc<crate::backend::wconfig::ConfigState>>,
) -> Result<(), String> {
    let block_id = &block.oid;

    // Get controller type from block meta
    let controller_type = super::obj::meta_get_string(&block.meta, META_KEY_CONTROLLER, "");

    if controller_type.is_empty() {
        // No controller type = web/static block, nothing to manage
        return Ok(());
    }

    // One resync of this block at a time: see resync_lock.rs. Closing is checked after waiting for it: a
    // resync that waited can resume once the pane's teardown has run, and must not start a controller then.
    let _one_resync = resync_lock::ResyncGuard::acquire(block_id);

    if is_closing(block_id) {
        return Err(format!("resync_controller: block {block_id} is closing"));
    }
    let asked: resync_steps::Force = force.into();
    let force = asked.applies_to(block_id);

    refuse_removed_harness(&block.meta)?;
    refuse_sealed_env(block_id, &block.meta)?;

    let controller_type = resync_steps::effective_controller_type(block, controller_type)?;

    tracing::info!(
        block_id = %block_id,
        controller_type = %controller_type,
        mstore_present = mstore.is_some(),
        event_bus_present = event_bus.is_some(),
        force,
        "[dnd-debug] resync_controller entry"
    );

    let ctx = resync_steps::ResyncCtx {
        block,
        leave_stopped: resync_steps::leaves_stopped(block, &controller_type, asked),
        tab_id,
        rt_opts,
        force,
        respawn_if_done,
        broker,
        event_bus,
        mstore,
        filestore,
        id_store,
        identity_store,
        registry,
        boot_id,
        auth_key,
        config,
    };
    ctx.run(&controller_type, asked)
}

/// Publish a controller status event via MPS broker. The sole publish point
/// for `controllerstatus`, used by every controller type (persistent CLI,
/// subprocess CLI, ACP agents, plain shell/PTY panes — 13 call sites).
///
/// `persist: 1` so a reconnecting subscriber (WS reconnect, srv restart)
/// replays the last known status instead of seeing nothing until the next
/// live event — mirrors `EVENT_AGENT_FAILURE`'s identical `persist: 1` in
/// `subprocess/host_spawn.rs`. Closes the "missed the one turn-end push,
/// stuck showing Working forever" gap for the reconnect case; see
/// REPORT_LOGIN_PERSIST_FAILURE_AND_STUCK_WORKING_2026_07_27.md §3/§4 item 5.
/// (A same-connection pane remount, which doesn't clear the broker's
/// per-route replay tracking, isn't covered by persist alone — see the
/// focus-triggered reconcile in `agent-view.tsx` for that case.)
pub fn publish_controller_status(
    broker: &super::mps::Broker,
    status: &BlockControllerRuntimeStatus,
) {
    broker.publish_event::<super::mps_events::ControllerStatus>(status, vec![format!("block:{}", status.blockid)], 1);
}

impl BlockControllerRuntimeStatus {
    /// This status with the process's spawn time (`TurnActivityTracker::spawned_at_ms`).
    pub(crate) fn spawned_at(mut self, spawn_ts_ms: Option<i64>) -> Self {
        self.spawn_ts_ms = spawn_ts_ms;
        self
    }
}

/// The status an agent-CLI controller reports: a local agent pane with no PID
/// or program name, so only these five fields vary between sites. Its own
/// snapshot adds the spawn time ([`BlockControllerRuntimeStatus::spawned_at`]).
pub(crate) fn agent_runtime_status(
    block_id: &str,
    version: i32,
    proc_status: &str,
    exit_code: i32,
    turn_active: bool,
) -> BlockControllerRuntimeStatus {
    BlockControllerRuntimeStatus {
        durable: false,
        blockid: block_id.to_string(),
        version,
        shellprocstatus: proc_status.to_string(),
        shellprocconnname: "local".to_string(),
        shellprocexitcode: exit_code,
        shellprocpid: None,
        shellprocname: String::new(),
        spawn_ts_ms: None,
        is_agent_pane: true,
        turn_active,
    }
}

/// The `agent-message-accepted` event's payload (`mps_events::AgentMessageAccepted`).
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct MessageAcceptedEvent {
    pub block_id: String,
    pub message_id: String,
}

/// Publish `agent-message-accepted` for `message_id` on `block:<id>`, telling
/// the frontend to promote that pending entry from queued to in-document.
pub(crate) fn publish_message_accepted(broker: &super::mps::Broker, block_id: &str, message_id: &str) {
    message_states::note_accepted(message_id);
    let payload = MessageAcceptedEvent { block_id: block_id.to_string(), message_id: message_id.to_string() };
    broker.publish_event::<super::mps_events::AgentMessageAccepted>(&payload, vec![format!("block:{}", block_id)], 0);
}

/// The `agent-message-queued` event's payload (`mps_events::AgentMessageQueued`).
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct MessageQueuedEvent {
    pub block_id: String,
    pub message_id: String,
    /// Messages already queued in front of this one, not counting the process that is still running.
    #[ts(type = "number")]
    pub ahead: usize,
}

/// Publish `agent-message-queued` for `message_id` on `block:<id>`: the agent's process is still alive, so the message
/// waits for it, behind `ahead` others.
pub fn publish_message_queued(broker: &super::mps::Broker, block_id: &str, message_id: &str, ahead: usize) {
    message_states::note_queued(message_id);
    let payload = MessageQueuedEvent { block_id: block_id.to_string(), message_id: message_id.to_string(), ahead };
    broker.publish_event::<super::mps_events::AgentMessageQueued>(&payload, vec![format!("block:{}", block_id)], 0);
}

/// Take back the message the person typed as `message_id` if it still waits in the queue behind `block_id`'s running
/// process (`agentwithdraw`). `false` is "too late": it is already being delivered, it is not the person's, or this agent
/// has no such queue (an agent whose process takes a message at once has nothing to take back from).
pub fn withdraw_queued_message(block_id: &str, message_id: &str) -> bool {
    get_controller(block_id)
        .and_then(|ctrl| ctrl.as_any().downcast_ref::<subprocess::SubprocessController>().map(|c| c.withdraw_queued(message_id)))
        .unwrap_or(false)
}

#[cfg(test)]
mod cmd_env_tests {
    use super::{cmd_env_of, MetaMapType, META_KEY_CMD_ENV};

    #[test]
    fn pane_notes_use_mid_grey_not_dim() {
        let note = String::from_utf8(super::pane_note("Disconnected; reconnecting")).unwrap();
        assert_eq!(note, "\r\n\x1b[38;2;128;128;128m[Disconnected; reconnecting]\x1b[0m\r\n");
        let trimmed = String::from_utf8(super::shell::term_cap::TRIMMED_NOTICE.to_vec()).unwrap();
        assert!(trimmed.contains("\x1b[38;2;128;128;128m[") && !trimmed.contains("\x1b[2m"));
    }


    #[test]
    fn a_pane_environment_value_the_key_could_not_open_stops_the_launch_and_never_reaches_a_process() {
        let sealed = format!("{}00ff", crate::backend::storage::block_env_seal::PREFIX);
        let mut meta = MetaMapType::new();
        meta.insert(META_KEY_CMD_ENV.to_string(), serde_json::json!({"K": "v", "TOKEN": sealed}));
        let err = super::refuse_sealed_env("blk-9", &meta).unwrap_err();
        assert!(err.contains("blk-9") && err.contains("TOKEN") && err.contains("Vault key"), "{err}");
        let env = cmd_env_of(&meta);
        assert_eq!(env.get("K").map(String::as_str), Some("v"));
        assert!(!env.contains_key("TOKEN"), "no ciphertext is handed to a process");

        meta.insert(META_KEY_CMD_ENV.to_string(), serde_json::json!(format!("{{\"TOKEN\":\"{sealed}\"}}")));
        assert!(super::refuse_sealed_env("blk-9", &meta).is_err(), "the JSON-string form too");

        meta.insert(META_KEY_CMD_ENV.to_string(), serde_json::json!({"K": "v"}));
        assert!(super::refuse_sealed_env("blk-9", &meta).is_ok());
        assert!(super::refuse_sealed_env("blk-9", &MetaMapType::new()).is_ok());
    }

    #[test]
    fn cmd_env_reads_the_object_form_and_the_json_string_form() {
        let mut meta = MetaMapType::new();
        meta.insert(META_KEY_CMD_ENV.to_string(), serde_json::json!({"K": "v", "N": 1}));
        let env = cmd_env_of(&meta);
        assert_eq!(env.get("K").map(String::as_str), Some("v"));
        assert!(!env.contains_key("N"), "non-string values are skipped");

        meta.insert(META_KEY_CMD_ENV.to_string(), serde_json::json!("{\"K\":\"w\"}"));
        assert_eq!(cmd_env_of(&meta).get("K").map(String::as_str), Some("w"));

        meta.insert(META_KEY_CMD_ENV.to_string(), serde_json::json!(["not", "a", "map"]));
        assert!(cmd_env_of(&meta).is_empty());
        assert!(cmd_env_of(&MetaMapType::new()).is_empty());
    }

    #[test]
    fn agent_id_from_env_prefers_the_canonical_key_and_skips_blanks() {
        use super::agent_id_from_env;
        let id = |pairs: &[(&'static str, &'static str)]| {
            let pairs = pairs.to_vec();
            agent_id_from_env(move |k| pairs.iter().find(|(key, _)| *key == k).map(|(_, v)| *v))
        };
        assert_eq!(id(&[("AGENTMUX_AGENT_ID", " new "), ("WAVEMUX_AGENT_ID", "old")]).as_deref(), Some("new"));
        assert_eq!(id(&[("AGENTMUX_AGENT_ID", "  "), ("WAVEMUX_AGENT_ID", "old")]).as_deref(), Some("old"));
        assert_eq!(id(&[("WAVEMUX_AGENT_ID", "")]), None);
        assert_eq!(id(&[]), None);
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod container_pane_controller_tests;
#[cfg(test)]
mod folder_rule_tests;
#[cfg(test)]
mod tmux_pane_tests;
