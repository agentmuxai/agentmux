// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! AcpController: manages agent CLIs that speak the Agent Client Protocol (ACP).
//!
//! ACP is a JSON-RPC 2.0 protocol over stdin/stdout — the "LSP for AI agents."
//! Instead of custom per-provider output parsing, ACP provides a standardized
//! protocol for session management, prompting, and streaming events.
//!
//! Lifecycle:
//!   1. Spawn the ACP agent process (e.g., `gemini --acp`, `openclaw acp`)
//!   2. Send `initialize` request, receive capabilities
//!   3. Send `initialized` notification
//!   4. Create a session via `session/create`
//!   5. For each user turn: send `session/prompt`, stream `session/update` notifications
//!   6. On close: send `shutdown` + `exit`
//!
//! I/O model (similar to PersistentSubprocessController):
//!   - stdin_writer: sends JSON-RPC requests/notifications to agent
//!   - stdout_reader: reads JSON-RPC responses/notifications, persists + broadcasts
//!   - process_waiter: monitors process lifecycle
//!
//! See: https://github.com/agentclientprotocol/agent-client-protocol

use crate::backend::message_origin::RecordOrigin;
#[cfg(windows)]
use agentmux_common::win32::NoWindow;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

use super::{
    agent_runtime_status, BlockControllerRuntimeStatus, BlockInputUnion, Controller, SendOutcome, STATUS_DONE,
    STATUS_INIT, STATUS_RUNNING,
};
use super::core;
use super::waiting_prompt::WaitingPrompt;
use super::meta_string_map;
use super::health::TurnActivityTracker;
use crate::backend::eventbus::EventBus;
use crate::backend::storage::filestore::FileStore;
use crate::backend::storage::store::Store;
use crate::backend::mps;

/// MPS file subject name for ACP output.
pub const ACP_OUTPUT_SUBJECT: &str = "output";

pub const BLOCK_CONTROLLER_ACP: &str = "acp";

/// Written to the output after an error that ended the turn (no prompt left
/// running, or the session couldn't open). The translator ends a turn on a
/// `stopReason`; it can't tell from an error alone, which may answer only a
/// mid-turn steering prompt while the first one still runs.
const TURN_ENDED_BY_ERROR: &str = r#"{"jsonrpc":"2.0","result":{"stopReason":"error"}}"#;
/// Written after an error answering a prompt AgentMux itself cancelled
/// (`srv_cancelled_prompts`): ends the turn and open tool calls without marking
/// it failed.
const TURN_ENDED_BY_CANCEL: &str = r#"{"jsonrpc":"2.0","result":{"stopReason":"cancelled"}}"#;
/// Closes a failed attempt's text run and open tool calls in the transcript without ending the pane's turn or
/// marking it failed (used when a queued next prompt is already in flight).
const ATTEMPT_ENDED_BY_ERROR: &str = r#"{"jsonrpc":"2.0","result":{"stopReason":"attempt_error"}}"#;
/// Same as [`ATTEMPT_ENDED_BY_ERROR`], for a busy-retry wait: also lets the pane settle back to Idle during the wait
/// after the error text flushes, without marking the turn failed.
const ATTEMPT_RETRYING: &str = r#"{"jsonrpc":"2.0","result":{"stopReason":"retrying"}}"#;
/// Closes a non-turn JSON-RPC error (e.g. a refused `session/set_config_option` on an idle pane) so the error text
/// flushes and the pane settles back to Idle without marking a turn failed.
const NON_TURN_ERROR_END: &str = r#"{"jsonrpc":"2.0","result":{"stopReason":"notice"}}"#;

// ---- ACP v1 messages (SPEC_ACP_CLIENT_CONFORMANCE_2026_10_07.md) ----
// Checked against @agentclientprotocol/sdk 0.26.0 (`PROTOCOL_VERSION = 1`).

/// `initialize`: the protocol version and what this client can do. AgentMux
/// offers no file system or terminal to the agent; it runs its own tools.
fn initialize_params() -> serde_json::Value {
    serde_json::json!({
        "protocolVersion": 1,
        "clientCapabilities": {
            "fs": { "readTextFile": false, "writeTextFile": false },
            "terminal": false,
        },
        "clientInfo": { "name": "AgentMux", "version": env!("CARGO_PKG_VERSION") },
    })
}

/// How an agent takes an earlier session back, from its `initialize` answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SessionRestore {
    /// Neither: every start is a new session.
    No,
    /// `session/load` (`agentCapabilities.loadSession`): the agent replays the conversation first.
    Load,
    /// `session/resume` (`agentCapabilities.sessionCapabilities.resume`, dsh): the conversation comes back
    /// with no replay.
    Resume,
}

impl SessionRestore {
    /// The way an agent that said `can_load` and/or `can_resume` takes a session back. A replay is
    /// preferred when both are offered, as before `session/resume` was supported.
    pub(super) fn of(can_load: bool, can_resume: bool) -> Self {
        if can_load {
            Self::Load
        } else if can_resume {
            Self::Resume
        } else {
            Self::No
        }
    }
}

/// `session/new`, or `session/load` / `session/resume` of `resume` when the agent can take one back,
/// with the agent's MCP servers (`acp_mcp`).
fn session_request(
    resume: Option<&str>,
    restore: SessionRestore,
    cwd: &str,
    mcp_servers: &[serde_json::Value],
) -> (&'static str, serde_json::Value) {
    let method = match restore {
        SessionRestore::Load => "session/load",
        SessionRestore::Resume => "session/resume",
        SessionRestore::No => "session/new",
    };
    match resume.filter(|_| restore != SessionRestore::No) {
        Some(sid) => (method, serde_json::json!({ "sessionId": sid, "cwd": cwd, "mcpServers": mcp_servers })),
        None => ("session/new", serde_json::json!({ "cwd": cwd, "mcpServers": mcp_servers })),
    }
}

/// Whether a line from the agent is part of a `session/load` replay: the
/// agent streams the earlier conversation as `session/update`s before it
/// answers the load, and the load's own answer is not one of them.
fn is_session_replay(loading: bool, is_session_response: bool) -> bool {
    loading && !is_session_response
}

/// The absolute directory ACP's `session/new` and `session/load` take as
/// `cwd`: the pane's working directory (`~` expanded; a relative one resolved
/// against the server's, as `Command::current_dir` resolves it), else the
/// directory the agent process itself starts in.
pub fn session_cwd(working_dir: &str) -> String {
    let here = std::env::current_dir().unwrap_or_default();
    let dir = if working_dir.is_empty() {
        here.clone()
    } else {
        let expanded = std::path::PathBuf::from(super::core::expand_home_dir(working_dir));
        if expanded.is_absolute() { expanded } else { here.join(expanded) }
    };
    dir.to_string_lossy().into_owned()
}

/// `session/prompt` params: the prompt is an array of content blocks.
fn prompt_params(session_id: &str, text: &str) -> serde_json::Value {
    serde_json::json!({
        "sessionId": session_id,
        "prompt": [{ "type": "text", "text": text }],
    })
}

/// The reply to a request the agent sends us, if `json` is one (it has both
/// `method` and `id`). AgentMux approves tool use by default, as it does for
/// every harness: the first `allow_always` option, else `allow_once`, else
/// cancelled. Anything else (`fs/*`, `terminal/*`, which this client does not
/// offer) gets "method not found", so the agent never waits on us.
fn reply_to_agent_request(json: &serde_json::Value) -> Option<serde_json::Value> {
    let method = json.get("method")?.as_str()?;
    // A request carries an `id`, which ACP lets be null and requires us to
    // echo; a notification has none.
    let id = json.get("id")?.clone();
    if method == "session/request_permission" {
        let options = json
            .pointer("/params/options")
            .and_then(|o| o.as_array())
            .cloned()
            .unwrap_or_default();
        let pick = |kind: &str| {
            options
                .iter()
                .find(|o| o.get("kind").and_then(|k| k.as_str()) == Some(kind))
                .and_then(|o| o.get("optionId").cloned())
        };
        let outcome = match pick("allow_always").or_else(|| pick("allow_once")) {
            Some(option_id) => serde_json::json!({ "outcome": "selected", "optionId": option_id }),
            None => serde_json::json!({ "outcome": "cancelled" }),
        };
        return Some(serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": { "outcome": outcome } }));
    }
    Some(serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": -32601, "message": format!("AgentMux does not offer {method}") },
    }))
}

/// Remove `resolved_id` from the set of outstanding (sent, not yet
/// resolved) prompts and report whether the set is now EMPTY — i.e.
/// whether every prompt sent so far has now been resolved, by either a
/// real `stopReason` completion or a JSON-RPC `error` rejection, meaning
/// the turn has genuinely ended. Extracted as a pure function over a
/// plain `HashSet` so this exact logic is directly unit-testable; call
/// sites wrap it with the shared mutex around the real
/// `outstanding_prompt_ids`.
///
/// Tracking every outstanding prompt — not just "the latest" — is what
/// makes response ORDERING irrelevant: "is the turn over" only ever asks
/// "is anything still outstanding," never "was this the most recent
/// one." codex P2 on PR #2338 (thirtieth re-review) — superseded the
/// twenty-seventh through twenty-ninth re-reviews' single latest/
/// previous-id tracking (`is_latest_prompt_completion` +
/// `rollback_latest_prompt_id_if_unchanged`, both removed), which could
/// permanently strand `turn_active` at `true`: a steering prompt's
/// rejection arriving AFTER the earlier prompt's completion had already
/// been consumed (and discarded as "not the latest") rolled
/// `latest_prompt_id` back to a prompt whose own completion would never
/// arrive again — nothing left to ever satisfy the match.
fn resolve_prompt_and_check_idle(outstanding: &mut HashSet<u64>, resolved_id: u64) -> bool {
    outstanding.remove(&resolved_id);
    outstanding.is_empty()
}

/// A first prompt held because the model the pane asked for is a local one and the harness would run a hosted model
/// instead. Someone who picked a local model chose not to send their code to a hosted provider, so srv sends nothing
/// until they answer (#49491).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PendingModelChoice {
    /// The model asked for, a local one, as the pane asked for it.
    pub(crate) asked: String,
    /// The hosted model the harness would run instead, as the harness's own menu names it.
    pub(crate) hosted: String,
}

/// Inner state protected by mutex.
struct AcpInner {
    proc_status: String,
    proc_exit_code: i32,
    /// The last process was ended because it was asked to; cleared when one runs.
    stop_asked: bool,
    status_version: i32,
    session_id: Option<String>,
    current_pid: Option<u32>,
    stdin_tx: Option<mpsc::Sender<String>>,
    kill_tx: Option<tokio::sync::oneshot::Sender<bool>>,
    /// First user prompt, deferred until session/create completes.
    pending_prompt: Option<WaitingPrompt>,
    /// Whether `pending_prompt` holds a message whose send failed after a reservation was taken for it
    /// (`write_prompt`): a resubmission of the same words is a retry of that message, and the queued copy
    /// is dropped at the join instead of sent twice. Any other queued prompt is the person's own message,
    /// and an identical later message is a second message, not a retry.
    pending_failed_write: bool,
    /// The text of the last prompt sent (not `/compact`): what srv sends again when the provider says it is busy (`acp_busy`).
    last_prompt: Option<String>,
    /// The busy turn waiting to be sent again (`acp_busy`): the ticket its timer must still find here.
    busy_retry: Option<u64>,
    /// The person dropped that wait: the next busy turn starts its ladder over.
    busy_retry_dropped: bool,
    /// A first prompt held for the person to accept the hosted model the harness runs instead of the local one asked
    /// for: `flush_pending_prompt` sends nothing while it is set (#49491).
    pending_model_choice: Option<PendingModelChoice>,
    /// The commands the agent announced after `session/new` (`available_commands_update`), by name; `None` until it has.
    /// An agent offers compaction when `compact` is among them.
    announced_commands: Option<Vec<AnnouncedCommand>>,
    /// ACP v1 handshake: the `initialize` request, whose result decides
    /// between `session/new` and `session/load`.
    init_request_id: Option<u64>,
    /// The `authenticate` request in flight (an agent that signs in with Application Default Credentials), and the session
    /// request it holds back until the agent has answered it.
    authenticate_request_id: Option<u64>,
    after_authenticate: Option<((&'static str, serde_json::Value), Option<String>)>,
    /// The `session/new` or `session/load` request in flight.
    session_request_id: Option<u64>,
    /// The session being loaded: its result carries no id of its own.
    loading_session: Option<String>,
    /// `session/new` was refused (pi: "Authentication required"): no session
    /// will open until the agent restarts.
    session_failed: bool,
    /// Counts spawns. A process's waiter cleans up the shared state only
    /// while its generation is current, so one that finishes after a restart
    /// can't disconnect the new process.
    generation: u64,
    /// The pane's previous session (`agent:sessionid`), offered to
    /// `session/load` when the agent supports it.
    resume_session_id: Option<String>,
    /// The session's working directory.
    session_cwd: String,
    /// The `.mcp.json` the launch wrote in that directory, read at start.
    mcp_json: Option<String>,
    /// Its servers in ACP's shape, for what `initialize` said the agent takes.
    mcp_servers: Vec<serde_json::Value>,
    /// The agent's `cmd:env`, which `.mcp.json`'s `${VAR}` placeholders expand from
    /// (then srv's own environment, which the agent inherits).
    mcp_env: HashMap<String, String>,
    /// The token endpoint of an Antigravity agent on a Vertex service account (`agy_vertex`): it serves while the
    /// agent's process lives, and ends when the agent stops or starts again.
    agy_vertex: Option<crate::backend::agy_vertex::Running>,
    /// The Google Cloud project this launch bills on Vertex, by any route (`vertex_route`): its turns are booked under
    /// that project's cap.
    vertex_project: Option<String>,
    /// The harness runs in the agent's container: its MCP servers keep the command names the image knows, and none
    /// of this machine's environment expands into them.
    in_container: bool,
    /// Holds that container's update gate while a turn runs.
    turn_gate: Option<container_start::ContainerTurnGate>,
    /// The model and effort selects the harness last reported (`harness_options`): what a switch is addressed to.
    harness: crate::backend::harness_options::Options,
    /// Switches of a setting sent to the harness and not yet answered, by request id: the answer ends the wait.
    option_switches: HashMap<u64, (tokio::sync::oneshot::Sender<Result<(), String>>, Option<String>)>,
    /// Conservative local Vertex reservations, keyed by ACP prompt id.
    vertex_reservations: HashMap<u64, u64>,
    /// What the running turn has used so far, from the last `usage_update` (agy reports it there as the turn goes), so a turn
    /// that is stopped before it answers settles with it and not with its estimate.
    vertex_last_usage: Option<crate::backend::agy_vertex::usage::TurnUsage>,
    /// Where a Vertex launch's harness writes its logs (`agy_vertex::refused`).
    agy_log_dir: Option<std::path::PathBuf>,
}

/// Book `reservation` for prompt `prompt_id`. When no other prompt is open this one starts a new turn, so what the last turn
/// reported is cleared: a `usage_update` that landed after that turn's answer must not be taken for this one's. A queued prompt
/// behind a running turn leaves the running turn's numbers alone.
fn register_vertex_reservation(inner: &mut AcpInner, prompt_id: u64, reservation: u64) {
    if inner.vertex_reservations.is_empty() {
        inner.vertex_last_usage = None;
    }
    inner.vertex_reservations.insert(prompt_id, reservation);
}

/// The booking the answer to `id` resolves, and with it the turn's last usage. An answer to anything else (a refused
/// model or effort switch) resolves no booking, and the running turn keeps its numbers.
fn take_resolved_booking(inner: &mut AcpInner, id: u64) -> (Option<u64>, Option<crate::backend::agy_vertex::usage::TurnUsage>) {
    let reservation = inner.vertex_reservations.remove(&id);
    let usage = reservation.and_then(|_| inner.vertex_last_usage.take());
    (reservation, usage)
}

/// What [`stopped_unanswered`] reads once the lock is let go: the harness's logs and process, when the one turn open
/// (of `open`) has reported no usage. With more than one open the log can't say which was refused. A container's logs are
/// not on this disk, so its booking stays.
fn refusal_check(inner: &AcpInner, open: usize, usage: Option<&crate::backend::agy_vertex::usage::TurnUsage>) -> Option<(std::path::PathBuf, u32)> {
    if open != 1 || usage.is_some() || inner.in_container {
        return None;
    }
    inner.agy_log_dir.clone().zip(inner.current_pid)
}

/// Whether the turn that is being stopped got nothing but 429s, so its booking is given back.
fn stopped_unanswered(check: Option<(std::path::PathBuf, u32)>) -> bool {
    check.is_some_and(|(logs, pid)| crate::backend::agy_vertex::refused::only_refused(&logs, pid))
}

fn reserve_vertex_prompt(inner: &AcpInner, block_id: &str, prompt: &str) -> Result<Option<u64>, String> {
    let Some(project) = inner.vertex_project.as_deref() else {
        return Ok(None);
    };
    let reading = crate::backend::context_reading::get(block_id);
    let model = reading
        .as_ref()
        .and_then(|r| r.model.as_deref())
        .or(inner.harness.model.as_ref().map(|model| model.current.as_str()))
        .unwrap_or(crate::backend::agy_vertex::spend::GEMINI_4_ARGON);
    let context_tokens = reading.as_ref().and_then(|r| r.tokens);
    let first_prompt = reading.as_ref().is_none_or(|r| r.calls_since_compaction == 0);
    let prompt_tokens = prompt.len().saturating_add(3) as u64 / 4;
    crate::backend::agy_vertex::spend::reserve_prompt(
        project,
        model,
        prompt_tokens,
        context_tokens,
        first_prompt,
    )
    .inspect_err(|_| crate::backend::agy_vertex::offer_confirmation(project, inner.agy_vertex.as_ref()))
    .map(Some)
}

/// Refuses, and offers in Settings, a launch whose billed project its owner has not confirmed.
fn check_confirmed(inner: &AcpInner) -> Result<(), String> {
    let Some(project) = inner.vertex_project.as_deref() else {
        return Ok(());
    };
    crate::backend::agy_vertex::offer_confirmation(project, inner.agy_vertex.as_ref());
    crate::backend::agy_vertex::spend::confirmation_error(project).map_or(Ok(()), Err)
}

/// Refuses a message that would have to wait when it may not: one from another person is not kept waiting.
fn kept(may_wait: bool) -> Result<(), String> {
    let refusal = "the agent can't take a message right now, and one from another person is not kept waiting: send it again later";
    may_wait.then_some(()).ok_or_else(|| refusal.to_string())
}

/// What `submit_input` says to a slash command that arrives while a turn is running: a harness takes `/compact` only
/// between turns, and queued behind other text it would no longer be a command. The caller waits for the turn's end.
pub const TURN_RUNNING: &str = "a turn is running";
/// What `submit` answers with no process running. Nothing is kept: the caller still has the message, and starts the agent
/// with it (`agent_route`).
pub const NOT_RUNNING: &str = "ACP process not running";
/// Why `/compact` is refused before the session opens: it is not queued, and a retry a moment later may find it open.
pub const SESSION_NOT_OPEN: &str = "the agent's session is not open yet";

/// Whether `text` is AgentMux's own `/compact` (with or without a focus).
pub(crate) fn is_compact_command(text: &str) -> bool {
    text.trim() == "/compact" || text.starts_with("/compact ")
}

/// A command the agent announced (`available_commands_update`): its name without a leading slash, and whether it takes
/// text after it (the announcement carries an `input` hint).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct AnnouncedCommand {
    pub(super) name: String,
    pub(super) takes_input: bool,
}

impl AcpInner {
    /// A launch's Vertex route: its token endpoint, the project it bills, and where its harness writes its logs.
    fn set_vertex(&mut self, vertex: Option<crate::backend::agy_vertex::Running>, project: Option<String>, args: &[String]) {
        self.agy_log_dir = project.as_ref().and_then(|_| crate::backend::agy_vertex::refused::log_dir(args));
        self.agy_vertex = vertex;
        self.vertex_project = project;
    }

    /// `message` waits in the queue (`pending_prompt`) behind what is already there. A command is refused, not queued:
    /// what waits is joined into one prompt, and the person's `/compact` carries no mark. Decided here, under the lock
    /// the message is queued with, so the process or a model choice cannot change between the two.
    fn queue(&mut self, message: WaitingPrompt) -> Result<(), String> {
        if is_compact_command(&message) {
            return Err(SESSION_NOT_OPEN.to_string());
        }
        message.queued();
        self.pending_prompt = Some(self.joined_with_queue(message));
        Ok(())
    }

    /// Queue `message` and answer true while a local→hosted model choice is held: nothing is sent until the person
    /// picks (#49491).
    fn hold_for_model_choice(&mut self, message: &WaitingPrompt) -> Result<bool, String> {
        if self.pending_model_choice.is_none() {
            return Ok(false);
        }
        self.queue(message.clone())?;
        Ok(true)
    }

    /// [`Self::joined_with_queue`] for a prompt about to be sent: the text is kept as the last prompt, for the turn to be sent
    /// again when the provider says it is busy (`acp_busy`).
    fn joined_to_send(&mut self, mut message: WaitingPrompt) -> WaitingPrompt {
        // A retry of a message whose send failed and was queued (reported deferred, not sent) takes the
        // queued copy as the text: joining would send the same words twice in one prompt. A prompt queued
        // any other way is the person's own message; identical words then are a second message.
        if self.pending_failed_write && self.pending_prompt.as_deref() == Some(&*message) {
            // The queued one is what goes: it has the disk copy, which is written only when the send succeeds. A retry
            // with a copy of its own holds the same words itself.
            match self.pending_prompt.take() {
                Some(queued) if !message.is_kept() => message = queued,
                queued => queued.iter().for_each(WaitingPrompt::written),
            }
        }
        let text = self.joined_with_queue(message);
        self.last_prompt = Some(text.to_string());
        text
    }

    /// What `take` takes out of the queue.
    fn take_waiting<W>(&mut self, take: impl Fn(&mut Option<WaitingPrompt>) -> Vec<W>) -> Vec<W> {
        let taken = take(&mut self.pending_prompt);
        self.pending_failed_write &= self.pending_prompt.is_some();
        taken
    }

    fn peek_joined_with_queue(&self, message: &str) -> String {
        match self.pending_prompt.as_deref() {
            // A retry of a failed-send message already queued goes as the one copy, not two.
            Some(earlier) if self.pending_failed_write && earlier == message => earlier.to_string(),
            Some(earlier) => format!("{earlier}\n\n{message}"),
            None => message.to_string(),
        }
    }

    /// The queue, if any, followed by `message`, taken as one text.
    fn joined_with_queue(&mut self, message: WaitingPrompt) -> WaitingPrompt {
        // Whatever was queued is being taken into a send or a new queueing now: it is no longer the
        // untouched failed-send copy a retry may dedup against.
        self.pending_failed_write = false;
        WaitingPrompt::drop_over(&mut self.pending_prompt);
        message.behind(self.pending_prompt.take())
    }
}

/// AcpController manages an ACP-speaking agent process.
pub struct AcpController {
    #[allow(dead_code)]
    tab_id: String,
    block_id: String,
    inner: Arc<Mutex<AcpInner>>,
    broker: Option<Arc<mps::Broker>>,
    event_bus: Option<Arc<EventBus>>,
    mstore: Option<Arc<Store>>,
    /// The identity store, where the Vault is: for the `vault:` keys in the agent's own environment.
    identity_store: Option<Arc<Store>>,
    /// The agent store, which names an agent's provider; `mstore` stands in without it.
    id_store: Option<Arc<Store>>,
    filestore: Option<Arc<FileStore>>,
    health_monitor: Arc<TurnActivityTracker>,
    /// Monotonically increasing JSON-RPC request ID.
    next_rpc_id: Arc<AtomicU64>,
    /// Every `session/prompt` request id that has been SENT but not yet
    /// RESOLVED (by either a real `stopReason` completion or a JSON-RPC
    /// `error` rejection). The turn is genuinely over only once this set
    /// is empty — see `resolve_prompt_and_check_idle`'s doc comment for
    /// why tracking the full set (not just "the latest" id) is necessary:
    /// steering can leave multiple prompts outstanding at once, and
    /// responses/rejections can arrive in any order relative to each
    /// other and relative to new sends (independent stdin-writer and
    /// stdout-reader tasks, no ordering guarantee between them). codex P2
    /// on PR #2338 (twenty-seventh through thirtieth re-reviews).
    outstanding_prompt_ids: Arc<Mutex<HashSet<u64>>>,
    /// The outstanding prompt ids srv itself asked to cancel (`session/cancel` from the loop guard or a
    /// restart): their answer's `stopReason: "cancelled"` is srv's doing, not the harness aborting
    /// mid-task, so it is not recorded as a cancelled turn (and not resumed).
    srv_cancelled_prompts: Arc<Mutex<HashSet<u64>>>,
    /// Serializes `start` (a resync's and a message delivery's alike), so two that find the agent
    /// stopped can't both start it.
    start_lock: Mutex<()>,
    /// srv's auth key, for the agent's `agentmux-mcp` (`with_auth_key`):
    /// srv removes it from its own environment at startup, so nothing else
    /// would pass it on. Empty in tests.
    auth_key: String,
}

impl AcpController {
    /// The server auth key `agentmux-mcp` needs to reach srv (the same key
    /// `build_persistent_spawn_env` gives Claude's).
    pub fn with_auth_key(mut self, auth_key: String) -> Self {
        self.auth_key = auth_key;
        self
    }

    /// The identity store, where the Vault is, so a `vault:<id>` key in the agent's own environment
    /// is put in at launch (`spawn_env::vault_refs`).
    pub fn with_identity_store(mut self, identity_store: Option<Arc<Store>>) -> Self {
        self.identity_store = identity_store;
        self
    }

    pub fn with_id_store(mut self, id_store: Option<Arc<Store>>) -> Self {
        self.id_store = id_store;
        self
    }

    pub fn new(
        tab_id: String,
        block_id: String,
        broker: Option<Arc<mps::Broker>>,
        event_bus: Option<Arc<EventBus>>,
        mstore: Option<Arc<Store>>,
        filestore: Option<Arc<FileStore>>,
    ) -> Self {
        crate::backend::agy_vertex::spend::install_store(mstore.clone());
        let health_monitor = Arc::new(TurnActivityTracker::for_block(block_id.clone(), broker.as_ref()));
        Self {
            tab_id,
            block_id,
            inner: Arc::new(Mutex::new(AcpInner {
                proc_status: STATUS_INIT.to_string(),
                proc_exit_code: 0,
                stop_asked: false,
                status_version: 0,
                session_id: None,
                current_pid: None,
                stdin_tx: None,
                kill_tx: None,
                pending_prompt: None,
                pending_failed_write: false,
                last_prompt: None,
                busy_retry: None,
                busy_retry_dropped: false,
                pending_model_choice: None,
                announced_commands: None,
                init_request_id: None,
                authenticate_request_id: None,
                after_authenticate: None,
                session_request_id: None,
                loading_session: None,
                session_failed: false,
                generation: 0,
                resume_session_id: None,
                session_cwd: String::new(),
                mcp_json: None,
                mcp_servers: Vec::new(),
                mcp_env: HashMap::new(),
                agy_vertex: None,
                vertex_project: None,
                in_container: false,
                turn_gate: None,
                harness: Default::default(),
                option_switches: HashMap::new(),
                vertex_reservations: HashMap::new(),
                vertex_last_usage: None,
                agy_log_dir: None,
            })),
            broker,
            event_bus,
            mstore,
            identity_store: None,
            id_store: None,
            filestore,
            health_monitor,
            next_rpc_id: Arc::new(AtomicU64::new(1)),
            outstanding_prompt_ids: Arc::new(Mutex::new(HashSet::new())),
            srv_cancelled_prompts: Arc::new(Mutex::new(HashSet::new())),
            start_lock: Mutex::new(()),
            auth_key: String::new(),
        }
    }

    fn next_id(&self) -> u64 {
        self.next_rpc_id.fetch_add(1, Ordering::Relaxed)
    }

    fn set_status(inner: &mut AcpInner, status: &str) {
        inner.proc_status = status.to_string();
        inner.status_version += 1;
        inner.stop_asked &= status != STATUS_RUNNING;
    }

    /// Tells the process it is ending, before it is killed. ACP has no `shutdown` request (that is LSP's): a harness answers
    /// it "Method not found", and the pane keeps that line and shows it as an error at the next open (Hermes does). The
    /// `exit` notification has no answer. The harness may leave as soon as it reads it, so the turn it cuts off and the
    /// stop that was asked for are on record first.
    fn tell_harness_it_is_ending(&self) {
        self.health_monitor.note_turn_cut_off();
        let mut inner = self.inner.lock().unwrap();
        inner.stop_asked |= inner.kill_tx.is_some();
        if let Some(ref tx) = inner.stdin_tx {
            if tx.try_send(self.make_notification("exit", serde_json::json!({}))).is_err() {
                tracing::debug!(block_id = %self.block_id, "[acp] exit notice dropped — process likely already gone");
            }
        }
    }

    pub(crate) fn exit_was_asked_for(&self) -> bool {
        self.inner.lock().unwrap().stop_asked
    }

    fn get_status_snapshot(&self) -> BlockControllerRuntimeStatus {
        let inner = self.inner.lock().unwrap();
        agent_runtime_status(
            &self.block_id,
            inner.status_version,
            &inner.proc_status,
            inner.proc_exit_code,
            self.health_monitor.is_active_turn(),
        )
        .spawned_at(self.health_monitor.spawned_at_ms())
    }

    fn publish_status(&self) {
        if let Some(ref broker) = self.broker {
            let status = self.get_status_snapshot();
            super::publish_controller_status(broker, &status);
        }
    }

    pub(crate) fn is_running(&self) -> bool {
        let inner = self.inner.lock().unwrap();
        inner.stdin_tx.is_some()
    }

    /// Ends the agent's session so the next message opens a new one (`Agents fresh`): the process is stopped and the
    /// pane's saved session id forgotten, so the launch that follows sends `session/new` and not `session/resume`.
    /// Only between turns. Returns the old session id.
    pub fn start_fresh_session(&self) -> Result<Option<String>, &'static str> {
        let old = {
            let mut inner = self.inner.lock().unwrap();
            if self.health_monitor.is_active_turn() {
                return Err("a turn is running");
            }
            inner.resume_session_id = None;
            inner.session_id.take()
        };
        core::persist_session_id(&self.block_id, "", &self.mstore, &self.event_bus);
        self.stop(true, STATUS_DONE).map_err(|_| "the agent's process could not be stopped")?;
        Ok(old)
    }

    /// Build a JSON-RPC 2.0 notification (no id field).
    fn make_notification(&self, method: &str, params: serde_json::Value) -> String {
        serde_json::json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        }).to_string()
    }

    /// Spawn the ACP agent process and perform the initialize handshake.
    fn spawn_process(&self, cli_command: String, cli_args: Vec<String>, working_dir: String, env_vars: HashMap<String, String>) -> Result<(), String> {
        let (mut child, pid) = self.launch_child(&cli_command, &cli_args, &working_dir, &env_vars)?;

        let (kill_tx, kill_rx) = tokio::sync::oneshot::channel::<bool>();
        let stdin = child.stdin.take()
            .ok_or_else(|| format!("[acp] stdin not captured for block {}", self.block_id))?;
        let stdout = child.stdout.take()
            .ok_or_else(|| format!("[acp] stdout not captured for block {}", self.block_id))?;
        let stderr = child.stderr.take();

        if let Some(stderr_pipe) = stderr {
            self.spawn_stderr_drain(stderr_pipe);
        }
        let msg_rx = self.register_running(pid, kill_tx);
        self.spawn_stdin_writer(stdin, msg_rx);
        let stdout_reader = self.spawn_stdout_reader(stdout);
        self.spawn_process_waiter(spawn_steps::AcpProcess::Host(child), stdout_reader, kill_rx);
        self.send_initialize(&working_dir);

        Ok(())
    }
}

/// A meta value that is a string array, or a JSON string encoding one.
pub(super) fn meta_string_list(meta: &super::super::obj::MetaMapType, key: &str) -> Vec<String> {
    match meta.get(key) {
        Some(serde_json::Value::Array(values)) => values
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        Some(serde_json::Value::String(s)) => serde_json::from_str(s).unwrap_or_default(),
        _ => Vec::new(),
    }
}


impl AcpController {
    /// A new process takes over the controller: the generation moves on, and
    /// the prompts the previous process never answered are forgotten. Its
    /// waiter, which sees the new generation, no longer clears them; left
    /// there they would keep the turn active for good.
    fn begin_process(&self) -> u64 {
        self.outstanding_prompt_ids.lock().unwrap().clear();
        self.srv_cancelled_prompts.lock().unwrap().clear();
        self.health_monitor.cut_off_turn();
        let generation = {
            let mut inner = self.inner.lock().unwrap();
            inner.pending_model_choice = None;
            // Set again by a start that is in a container.
            inner.turn_gate = None;
            inner.generation += 1;
            inner.generation
        };
        // A choice left on the pane by the previous process is not one this one is waiting on.
        self.write_model_choice(None);
        generation
    }

    /// Start the agent again if its process has exited, from the pane's
    /// meta; a no-op when it is running (`Controller::start` takes the one-start-at-a-time lock and checks).
    pub fn ensure_started(&self, block_meta: super::super::obj::MetaMapType) -> Result<(), String> {
        Controller::start(self, block_meta, None, false)
    }

    /// A user message from `agentinput` / `agent.send` (`run_agent_turn`):
    /// sent as `session/prompt`, then acknowledged the way the other
    /// controllers acknowledge theirs, so the pane stops showing it as pending.
    pub fn send_message(&self, message: String, message_id: Option<&str>) -> Result<SendOutcome, String> {
        self.send_message_from(message, message_id, None)
    }

    /// [`send_message`](Self::send_message), saying where the message came from. ACP puts the user's
    /// words in no frame of its own, so srv stores them as a user record with that origin
    /// (`prompt_record`) once the agent has them; with no `record` nothing is stored.
    pub fn send_message_from(&self, message: String, message_id: Option<&str>, record: Option<&RecordOrigin>) -> Result<SendOutcome, String> {
        let words = record.map(|_| message.clone());
        // Another person's message is not kept waiting for a turn or a session: `drop_queued_from` does not look here if they
        // are removed.
        let may_wait = !record.is_some_and(RecordOrigin::from_other_person);
        let outcome = self.submit(BlockInputUnion::data(message.into_bytes()), record, may_wait)?;
        if let (Some(id), Some(broker)) = (message_id, self.broker.as_ref()) {
            super::publish_message_accepted(broker, &self.block_id, id);
        }
        if let Some(words) = words {
            let records = super::prompt_record::PromptRecords { broker: self.broker.clone(), filestore: self.filestore.clone(), mstore: self.mstore.clone() };
            records.write(&self.block_id, &words, message_id.is_some(), record);
        }
        Ok(outcome)
    }

    /// [`Controller::send_input`], saying whether the agent has the message or it waits: for the pane to
    /// start (`Deferred`: no session yet) or for the turn in flight to end.
    fn submit_input(&self, input: BlockInputUnion) -> Result<SendOutcome, String> {
        self.submit(input, None, true)
    }

    /// [`Self::submit_input`]; with `may_wait` false a message that would have to wait is refused instead.
    fn submit(&self, input: BlockInputUnion, record: Option<&RecordOrigin>, may_wait: bool) -> Result<SendOutcome, String> {
        let mut outcome = SendOutcome::Sent;
        if let Some(data) = input.input_data {
            // Raw input from the frontend — treat as a user message.
            // The frontend sends the user prompt as UTF-8 bytes.
            let message = WaitingPrompt::new(String::from_utf8_lossy(&data).to_string(), record.cloned());
            if message.trim().is_empty() {
                return Ok(SendOutcome::Sent);
            }

            if !self.is_running() {
                // Not kept: a copy queued here went out beside the one the caller sends once the process is up.
                return Err(NOT_RUNNING.to_string());
            }

            // The turn is reserved in the same lock hold that reads the session id, so `start_fresh_session`, which
            // checks for an idle turn under this lock, either sees the turn as active and refuses, or runs first and
            // leaves no session here, so the message below waits for the next launch (#47458).
            let (session_id, prompt_id, message, dropped_retry) = {
                let mut inner = self.inner.lock().unwrap();
                match inner.session_id.clone() {
                    Some(sid) => {
                        if inner.pending_model_choice.is_some() {
                            kept(may_wait)?;
                        }
                        if inner.hold_for_model_choice(&message)? {
                            return Ok(SendOutcome::Deferred);
                        }
                        // A turn in flight: an ACP agent takes one prompt at a time, so the message waits for the
                        // turn's end (`flush_queued_prompt`); the outstanding set is locked so it cannot end in between.
                        {
                            let mut outstanding = self.outstanding_prompt_ids.lock().unwrap();
                            if !outstanding.is_empty() && !self.replace_unanswered(&inner, &mut outstanding) {
                                if is_compact_command(&message) {
                                    return Err(TURN_RUNNING.to_string());
                                }
                                kept(may_wait)?;
                                inner.queue(message)?;
                                return Ok(SendOutcome::Deferred);
                            }
                        }
                        // The request is built here: the id must be captured so it can be tracked as outstanding
                        // (see outstanding_prompt_ids's doc comment). Inserted before the turn is marked active
                        // and before the enqueue below, so the prompt's answer always finds both.
                        let prompt_id = self.next_id();
                        self.outstanding_prompt_ids.lock().unwrap().insert(prompt_id);
                        // Atomic read-and-write (as persistent/input.rs's guard), and before the stdin enqueue: a fast
                        // agent can have the reader publish its `stopReason` before this thread would reach the mark (#2338).
                        self.health_monitor.mark_turn_active_returning_was_active();
                        inner.hold_turn_gate();
                        let prompt = inner.peek_joined_with_queue(&message);
                        if let Err(error) = self.reserve_prompt(&mut inner, prompt_id, &prompt) {
                            return self.reject_prompt(inner, prompt_id, message, error);
                        }
                        // What waited for a turn that has since ended goes ahead of this message in one prompt.
                        // `/compact` goes alone, as a command.
                        let message = if is_compact_command(&message) { inner.last_prompt = None; self.carries_compaction(prompt_id); message } else { inner.joined_to_send(message) };
                        let dropped_retry = inner.busy_retry.take().is_some();
                        if dropped_retry { inner.busy_retry_dropped = true; }
                        (sid, prompt_id, message, dropped_retry)
                    }
                    None if inner.session_failed => {
                        return Err("The agent couldn't open a session (see the error above). Fix that, then restart the agent.".to_string());
                    }
                    None if is_compact_command(&message) => {
                        return Err(SESSION_NOT_OPEN.to_string());
                    }
                    None => {
                        // The handshake hasn't opened the session yet (the
                        // startup message is sent right after launch): queue
                        // it; the stdout reader sends it once the session
                        // exists. Sent with no session id, the agent would
                        // reject it and the message would be lost.
                        // An agent on Vertex whose billing guardrails are not confirmed would be refused when the queue
                        // flushes, after the sender was told "delivered": it is told now.
                        check_confirmed(&inner)?;
                        kept(may_wait)?;
                        inner.queue(message)?;
                        return Ok(SendOutcome::Deferred);
                    }
                }
            };
            let send_result = self.send_prompt(&session_id, prompt_id, message);
            if dropped_retry { crate::backend::agent_api_retry::clear_srv_retry(self.broker.as_deref(), &self.block_id); }
            outcome = send_result?;
        }

        if let Some(sig) = input.sig_name {
            if sig == "SIGINT" && self.drop_waiting_retry() {
                return Ok(SendOutcome::Sent);
            }
            if sig == "SIGTERM" || sig == "SIGINT" {
                return self.stop(true, STATUS_DONE).map(|()| SendOutcome::Sent);
            }
        }

        Ok(outcome)
    }

    /// Stop pressed while a busy turn waits to be sent again (`acp_busy`): the wait is dropped and the harness kept
    /// running. `false` with no such wait, or once a newer prompt is in flight, so the signal does what it always did.
    fn drop_waiting_retry(&self) -> bool {
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.busy_retry.is_none() || inner.pending_prompt.is_some() || !self.outstanding_prompt_ids.lock().unwrap().is_empty() {
                return false;
            }
            inner.busy_retry = None;
            inner.busy_retry_dropped = true;
        }
        // Errs with no open session, after forgetting the prompt, which is all a waiting retry needs.
        let _ = self.cancel_turn();
        crate::backend::agent_api_retry::clear_srv_retry(self.broker.as_deref(), &self.block_id);
        true
    }

    /// Whether the prompts in flight are ones the harness has not answered at all for [`first_answer_watch::SILENT_AFTER_MS`]
    /// (the pane says "No answer yet"). A new message, the row's Retry or one the person types, then takes their place instead
    /// of waiting behind them for good: they are asked to cancel (`session/cancel`), forgotten, and a late answer to them is
    /// srv's own cancel. The pass is timed again from the new prompt.
    fn replace_unanswered(&self, inner: &AcpInner, outstanding: &mut HashSet<u64>) -> bool {
        let tracker = &self.health_monitor;
        let pane = super::first_answer_watch::Pane {
            turn_active: true,
            awaiting_user: self.awaiting_user_reply(),
            pass_started_ms: tracker.pass_started_ms(),
            last_answer_ms: tracker.last_answer_ms(),
        };
        let now_ms = agentmux_common::time::now_ms();
        if super::first_answer_watch::silent_for(now_ms, &pane, super::first_answer_watch::SILENT_AFTER_MS).is_none() {
            return false;
        }
        if let (Some(tx), Some(session_id)) = (inner.stdin_tx.as_ref(), inner.session_id.as_ref()) {
            let cancel = serde_json::json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": session_id } });
            let _ = tx.try_send(cancel.to_string());
        }
        self.srv_cancelled_prompts.lock().unwrap().extend(outstanding.iter().copied());
        outstanding.clear();
        tracker.restart_pass_clock();
        true
    }

    fn reserve_prompt(&self, inner: &mut AcpInner, prompt_id: u64, prompt: &str) -> Result<(), String> {
        let Some(reservation) = reserve_vertex_prompt(inner, &self.block_id, prompt)? else {
            return Ok(());
        };
        register_vertex_reservation(inner, prompt_id, reservation);
        Ok(())
    }

    fn reject_prompt(
        &self,
        inner: std::sync::MutexGuard<'_, AcpInner>,
        prompt_id: u64,
        _message: WaitingPrompt,
        error: String,
    ) -> Result<SendOutcome, String> {
        drop(inner);
        self.outstanding_prompt_ids.lock().unwrap().remove(&prompt_id);
        self.health_monitor.set_active_turn(false);
        self.publish_status();
        Err(error)
    }

    fn send_prompt(&self, session_id: &str, prompt_id: u64, message: WaitingPrompt) -> Result<SendOutcome, String> {
        let req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": prompt_id,
            "method": "session/prompt",
            "params": prompt_params(session_id, &message),
        }).to_string();
        self.publish_status();
        self.write_prompt(prompt_id, req, message)
    }

    /// The `/compact` written as prompt `prompt_id` is the one a compaction in progress waits for.
    fn carries_compaction(&self, prompt_id: u64) {
        crate::backend::context_reading::acp_compaction_carried_by(&self.block_id, prompt_id);
    }

    /// Write the prompt `prompt_id` to the agent's stdin. When that fails, the prompt is taken out of the
    /// outstanding set again and the turn is over unless another prompt is still in flight.
    fn write_prompt(&self, prompt_id: u64, req: String, message: WaitingPrompt) -> Result<SendOutcome, String> {
        let send_result = {
            let inner = self.inner.lock().unwrap();
            if let Some(ref tx) = inner.stdin_tx {
                tx.try_send(req)
                    .map_err(|e| format!("ACP stdin send failed: {e}"))
            } else {
                // stdin_tx can vanish between the is_running() check
                // above and this re-lock — e.g. a concurrent stop() or
                // controller resync clearing it in between. Treating
                // this as success (the old behavior) silently lost the
                // message (never actually enqueued anywhere) while
                // still marking the turn active and leaving prompt_id
                // permanently outstanding — nothing will ever resolve
                // it. Handling it identically to a try_send failure
                // reuses the existing rollback below. codex P1 on
                // PR #2338 (thirty-fourth re-review).
                Err("ACP process not running — stdin sender vanished after the initial check".to_string())
            }
        };
        if let Err(e) = send_result {
            // try_send can fail (channel full, or the stdin writer task
            // already exited because the process died) — no turn
            // actually starts for THIS prompt. Remove it from the
            // outstanding set (it was never really sent) and only
            // declare the turn over if NOTHING else is left outstanding
            // — a turn ALREADY active from an earlier successful send
            // (mid-turn steering) must not be clobbered by this failed
            // one. This single emptiness check replaces what used to be
            // two separate, easy-to-desync mechanisms: a `was_active`-
            // conditioned rollback, and a latest/previous-id
            // compare-and-swap that could still strand turn_active
            // under out-of-order responses (codex P2 on PR #2338,
            // twenty-seventh through thirtieth re-reviews).
            let now_empty = {
                let mut outstanding = self.outstanding_prompt_ids.lock().unwrap();
                outstanding.remove(&prompt_id);
                outstanding.is_empty()
            };
            if now_empty {
                self.health_monitor.set_active_turn(false);
                self.publish_status();
            }
            let mut requeued = false;
            let reservation = {
                let mut inner = self.inner.lock().unwrap();
                let reservation = inner.vertex_reservations.remove(&prompt_id);
                if reservation.is_some() {
                    inner.last_prompt = None;
                    if !is_compact_command(&message) {
                        message.queued();
                        let queued_after_send_attempt = inner.pending_prompt.take();
                        inner.pending_prompt = Some(match queued_after_send_attempt {
                            Some(queued) => queued.behind(Some(message)),
                            None => message,
                        });
                        inner.pending_failed_write = true;
                        requeued = true;
                    }
                }
                reservation
            };
            if let Some(reservation) = reservation {
                crate::backend::agy_vertex::spend::release_prompt(reservation);
            }
            if requeued {
                // The Vertex prompt is queued for a later flush, and the outcome says so (`Deferred`,
                // not `Sent`): the caller still acknowledges and records the message (`send_message_from`
                // does both on an `Ok`), the pane/MCP caller sees it waits rather than went, and the
                // flush sends it once. A retry of the same words drops the queued copy at the join
                // (`joined_to_send`), so it still goes once.
                return Ok(SendOutcome::Deferred);
            }
            return Err(e);
        }
        message.written();
        crate::backend::reactive::held_notes::written_in(&self.block_id, &message);
        Ok(SendOutcome::Sent)
    }

    /// Whether `Agents compact` can compact this agent: the harness announced a `compact` command, and `Ok(takes_input)` says
    /// whether the command takes a focus. The refusal says what to do instead.
    pub fn compaction_request(&self) -> Result<bool, &'static str> {
        let inner = self.inner.lock().unwrap();
        let found = inner.announced_commands.as_ref().and_then(|cmds| cmds.iter().find(|c| c.name == "compact"));
        found.map(|c| c.takes_input).ok_or(crate::backend::context_reading::ACP_NO_COMPACT)
    }

    /// Whether this agent offers compaction: it announced a `compact` command.
    pub fn offers_compaction(&self) -> bool {
        self.compaction_request().is_ok()
    }

    /// Moves the running session to the model (`kind` "model") or reasoning effort ("effort") `value`, as the harness itself
    /// lists it: `session/set_config_option` with the value as plain text (`session/set_model` for a model the harness lists in
    /// its older `models` block). Answers when the harness has, with its own
    /// reason when it refuses. Refused here, before anything is sent, when no session is open or the harness does not list
    /// the value, so a pick the harness never offered is told as such.
    pub async fn switch_harness_option(&self, kind: &str, value: &str) -> Result<(), String> {
        let (rx, id) = {
            let mut inner = self.inner.lock().unwrap();
            // Before the session opens the harness has listed nothing: that is a pick to apply later, not one it refused.
            let session_id = inner.session_id.clone().ok_or(SESSION_NOT_OPEN)?;
            let tx = inner.stdin_tx.clone().ok_or(SESSION_NOT_OPEN)?;
            let select = match kind {
                "model" => inner.harness.model.as_ref(),
                "effort" => inner.harness.effort.as_ref(),
                _ => return Err(format!("unknown setting: {kind}")),
            }
            .ok_or_else(|| format!("this harness lists no {kind} to switch"))?;
            let Some(value) = select.resolve_value(value) else {
                return Err(format!("the harness does not list {value} as a {kind}"));
            };
            let config_id = select.config_id.clone();
            let id = self.next_id();
            let request = crate::backend::harness_options::switch_request(id, &session_id, &config_id, &select.wire_value(&value)).to_string();
            // A model read from the `models` block is answered with no options: the answer's handler shows the new one.
            let moved_model = (kind == "model" && config_id == crate::backend::harness_options::MODELS_BLOCK_ID).then(|| value.clone());
            let (answer_tx, rx) = tokio::sync::oneshot::channel();
            inner.option_switches.insert(id, (answer_tx, moved_model));
            if tx.try_send(request).is_err() {
                inner.option_switches.remove(&id);
                return Err("the agent's input is full or closed".to_string());
            }
            (rx, id)
        };
        // A slow harness is waited for: the switch ends with its answer, or with the agent stopping (which drops
        // the sender). Giving up at a clock left the pick unknown (a late answer still applied it).
        let mut rx = rx;
        let answered = match tokio::time::timeout(std::time::Duration::from_secs(15), &mut rx).await {
            Ok(answered) => answered,
            Err(_) => {
                tracing::warn!(block_id = %self.block_id, kind, request_id = id, "[acp] the harness has not answered a switch after 15 s; still waiting for it or for the agent to stop");
                rx.await
            }
        };
        match answered {
            Ok(answer) => answer,
            Err(_) => Err("the agent stopped before it answered".to_string()),
        }
    }

    /// A running agent with an open session, for tests of the paths above it.
    #[cfg(test)]
    pub(super) fn set_session_for_test(&self, stdin: mpsc::Sender<String>, session_id: &str) {
        let mut inner = self.inner.lock().unwrap();
        inner.stdin_tx = Some(stdin);
        inner.session_id = Some(session_id.to_string());
    }

    /// The env this block's ACP process is spawned with: `cmd:env` (either
    /// shape), with the block's row UID + token carried onto it — identity
    /// M4b-2. agentmux-mcp, which ACP agents get in `session/new`
    /// (`acp_mcp`), runs as the agent's child and so carries it.
    fn spawn_env(&self, block_meta: &super::super::obj::MetaMapType) -> HashMap<String, String> {
        session_agent_env(block_meta, &self.block_id, &self.mstore, &self.id_store, &self.identity_store, &self.auth_key)
    }

    /// [`Self::spawn_env`] for a start, with the agent's linked account put over the folder the pane names.
    fn start_env(&self, block_meta: &super::super::obj::MetaMapType) -> Result<HashMap<String, String>, String> {
        let mut env_vars = self.spawn_env(block_meta);
        add_linked_account(&mut env_vars, block_meta, &self.block_id, self.broker.as_ref(), &self.mstore, &self.id_store, &self.identity_store)?;
        Ok(env_vars)
    }
}

/// Puts the pane's linked account over `env_vars`, at a session agent's start: see `inject_linked_account`.
pub(super) fn add_linked_account(
    env_vars: &mut HashMap<String, String>,
    block_meta: &super::super::obj::MetaMapType,
    block_id: &str,
    broker: Option<&Arc<mps::Broker>>,
    mstore: &Option<Arc<Store>>,
    id_store: &Option<Arc<Store>>,
    identity_store: &Option<Arc<Store>>,
) -> Result<(), String> {
    // A controller built without the stores (a test) has no account to look up.
    let (Some(mstore), Some(id_store), Some(identity_store)) = (mstore, id_store, identity_store) else { return Ok(()) };
    crate::identity::resolver::inject_linked_account(mstore, id_store, identity_store, broker, block_id, block_meta, env_vars)
        .map_err(|e| e.to_string())
}

/// The env a session agent's process (ACP or MSP) is spawned with: see
/// `AcpController::spawn_env`.
pub(super) fn session_agent_env(
    block_meta: &super::super::obj::MetaMapType,
    block_id: &str,
    mstore: &Option<Arc<Store>>,
    id_store: &Option<Arc<Store>>,
    identity_store: &Option<Arc<Store>>,
    auth_key: &str,
) -> HashMap<String, String> {
    let mut env_vars = meta_string_map(block_meta, super::META_KEY_CMD_ENV);
    // A `vault:<id>` key in the agent's own environment, for the variables that look like a credential.
    crate::backend::spawn_env::vault_refs::resolve_for_launch(&mut env_vars, block_meta, block_id, mstore.as_deref(), identity_store.as_deref());
    if let Some(mstore) = mstore {
        // The route the agent's own environment chose (a Gemini API key, a Google Cloud project): a launch on another one drops the
        // last route's usage limit, which would otherwise hold the agent's messages (the persistent spawn does the same).
        crate::backend::spawn_env::run_account::note_run_route(mstore, block_id, &env_vars);
        crate::backend::spawn_env::block_identity::carry_block_identity_env(mstore, block_id, &mut env_vars);
        // An agent on a model route is pointed at the gateway, over what `cmd:env` carried (as on the persistent path).
        crate::backend::model_gateway::launch::carry_for_block(mstore, id_store.as_deref().unwrap_or(mstore), block_id, &mut env_vars);
    }
    // The workspace the "Your workspace" Operator Config entry points at.
    crate::backend::spawn_env::block_identity::carry_agent_workdir_env(&mut env_vars, block_meta);
    // The agent's `agentmux-mcp` reaches srv with these, as on the
    // persistent path: reserved values, so they replace any in `cmd:env`.
    if auth_key.is_empty() {
        env_vars.remove("AGENTMUX_AUTH_KEY");
    } else {
        env_vars.insert("AGENTMUX_AUTH_KEY".to_string(), auth_key.to_string());
    }
    env_vars.insert("AGENTMUX_BLOCKID".to_string(), block_id.to_string());
    // Its own grant in the key's place, as on the persistent path.
    crate::backend::host_grant::swap_key_in(&mut env_vars, block_id);
    crate::backend::spawn_env::workspaces::record_launch_workspace(block_id, &env_vars);
    // The tool dirs ahead of the system PATH, as on the persistent path: the build-slot shims
    // live there, and an ACP agent's `cargo test` must reach them.
    crate::backend::tool_store::prepend_agent_tools_path(&mut env_vars);
    crate::backend::gh_guard::apply_gh_guard(&mut env_vars);
    crate::backend::git_program_settings::apply_for_spawn(&mut env_vars, block_meta);
    crate::backend::account_login_guard::strip_account_login(&mut env_vars);
    env_vars
}

impl super::resync_steps::LeftStopped for AcpController {
    fn left_stopped(&self) {
        Self::set_status(&mut self.inner.lock().unwrap(), STATUS_DONE);
        self.publish_status();
    }
}

impl Controller for AcpController {
    fn start(
        &self,
        block_meta: super::super::obj::MetaMapType,
        _rt_opts: Option<serde_json::Value>,
        _force: bool,
    ) -> Result<(), String> {
        // One start at a time, and none over a process that is running: the resync that follows a sign-in and a message that
        // finds the agent not running each start it, and the second used to start a second process for the same pane.
        let _one_at_a_time = self.start_lock.lock().unwrap();
        if self.is_running() {
            return Ok(());
        }
        let _claim = super::one_live_pane::may_start(&self.mstore, &self.block_id, &block_meta)?;
        // Extract spawn config from block metadata
        let cmd = super::super::obj::meta_get_string(&block_meta, super::META_KEY_CMD, "");
        let cwd = super::super::obj::meta_get_string(&block_meta, super::META_KEY_CMD_CWD, "");
        // A container agent's harness is the image's own: its pane names no command of this computer's.
        let in_container = crate::backend::runtime_adapter::RuntimeKind::of_block_meta(&block_meta).is_container();
        if cmd.is_empty() && !in_container {
            return Err("ACP controller: no cmd specified in block meta".to_string());
        }
        // A host harness runs the CLI this AgentMux pins, whatever the pane saved when it was opened.
        let cmd = if in_container { cmd } else { crate::backend::cli_saved_path::cli_for_start(&cmd, crate::backend::cli_saved_path::PaneHandles { broker: self.broker.as_ref(), filestore: self.filestore.as_ref(), mstore: self.mstore.as_ref(), block_id: &self.block_id }) };

        // `cmd:args` / `cmd:env` as `agent.open` stores them (an array and an
        // object) or as a JSON string — before M4b-2 only the string form was
        // read, so an `agent.open` launch lost both (spec §6.5.8).
        let args = meta_string_list(&block_meta, super::META_KEY_CMD_ARGS);
        let resume = super::super::obj::meta_get_string(&block_meta, super::core::META_SESSION_ID, "");
        {
            // A restart (the agent exited) starts a new handshake: a prompt
            // must wait for the new session, never go to the old one.
            let mut inner = self.inner.lock().unwrap();
            inner.resume_session_id = Some(resume).filter(|s| !s.is_empty());
            inner.session_id = None;
            inner.option_switches.clear();
            inner.init_request_id = None;
            inner.authenticate_request_id = None;
            inner.after_authenticate = None;
            inner.session_request_id = None;
            inner.loading_session = None;
            inner.session_failed = false;
            inner.announced_commands = None;
            inner.vertex_project = None;
        }
        crate::backend::context_reading::forget_acp_commands(&self.block_id);
        // AgentMux's MCP servers: the config the launch wrote for this agent, which is
        // outside the working directory when that is the user's own project (#3680).
        // None when there is none.
        // A container agent's harness starts them in its container: it reads what its launch wrote, not the host agents' config.
        let agent = crate::backend::mcp_config_file::agent_of(&block_meta);
        let mcp_json = if in_container {
            crate::backend::mcp_config_file::read_for_container_turn(&session_cwd(&cwd), &agent)
        } else {
            crate::backend::mcp_config_file::read_for_turn(&session_cwd(&cwd), &agent)
        };
        let provider = super::super::obj::meta_get_string(&block_meta, "agentProvider", "");
        if in_container {
            // The host's key and sign-in don't apply in the container: the last host run's note goes.
            crate::backend::run_identity::note(&self.mstore, &self.event_bus, &self.block_id, None);
            return self.start_in_container(&block_meta, &provider, &cwd, args, mcp_json);
        }
        let mut env_vars = self.start_env(&block_meta)?;
        if let Some(pi) = crate::backend::providers::pi_beside_pi_acp(&cmd) {
            env_vars.entry("PI_ACP_PI_COMMAND".to_string()).or_insert(pi);
        }
        let compact_at = super::acp_prelaunch::prepare_env_and_point(&provider, &mut env_vars, self.mstore.as_deref(), &block_meta)?;
        // A Hermes agent signed in to the Nous Portal, with no model picked, is given Hermes's own default (it sends an empty one).
        if provider == "hermes" {
            super::hermes_default_model::at_launch(&cmd, &env_vars);
        }
        let (vertex, vertex_project, signs_in_with) =
            vertex_route::at_launch(&provider, &cmd, &mut env_vars, &self.block_id, self.mstore.as_deref(), self.identity_store.clone())
                .inspect_err(|_| crate::backend::run_identity::note(&self.mstore, &self.event_bus, &self.block_id, None))?; // no address from the last run
        crate::backend::run_identity::note(&self.mstore, &self.event_bus, &self.block_id, signs_in_with.as_ref());
        let own = meta_string_map(&block_meta, super::META_KEY_CMD_ENV);
        let args = super::agy_home::launch_args(&provider, &env_vars, &own, args)?;
        super::acp_prelaunch::prepare(&provider, &env_vars, &session_cwd(&cwd), compact_at);
        super::acp_prelaunch::check_runtime(&provider, &env_vars)?;
        // DeepSeek Harness signs in with a key, not an account: the Vault's key goes into the harness's own credential
        // store before it starts, so it runs signed in without the key in the agent's environment or definition.
        if provider == "dsh" {
            let name = super::super::obj::meta_get_string(&block_meta, "agentName", "");
            crate::backend::dsh_key::at_launch(self.identity_store.as_deref(), &env_vars, &name);
        }
        {
            let mut inner = self.inner.lock().unwrap();
            inner.mcp_json = mcp_json;
            inner.mcp_env = env_vars.clone();
            inner.set_vertex(vertex, vertex_project, &args);
        }

        let started = self.spawn_process(cmd, args, cwd, env_vars);
        if started.is_err() {
            // No harness is running: no token endpoint either.
            self.inner.lock().unwrap().agy_vertex = None;
        }
        started
    }

    fn stop(&self, _graceful: bool, _new_status: &str) -> Result<(), String> {
        self.tell_harness_it_is_ending();

        // Kill the process
        let (kill_tx, vertex_reservations, vertex_usage, refusal) = {
            let mut inner = self.inner.lock().unwrap();
            inner.stdin_tx = None;
            inner.pending_model_choice = None;
            inner.agy_vertex = None;
            // A change still waiting for the harness's answer ends now: dropping it tells its caller the agent stopped.
            inner.option_switches.clear();
            let usage = inner.vertex_last_usage.take();
            inner.stop_asked |= inner.kill_tx.is_some();
            let reservations = inner.vertex_reservations.drain().map(|(_, reservation)| reservation).collect::<Vec<_>>();
            let refusal = refusal_check(&inner, reservations.len(), usage.as_ref());
            (inner.kill_tx.take(), reservations, usage, refusal)
        };
        spawn_steps::settle_vertex_reservations(vertex_reservations, vertex_usage, stopped_unanswered(refusal));
        self.write_model_choice(None);
        if let Some(tx) = kill_tx {
            let _ = tx.send(true);
        }

        {
            let mut inner = self.inner.lock().unwrap();
            Self::set_status(&mut inner, STATUS_DONE);
        }
        self.publish_status();
        Ok(())
    }

    fn get_runtime_status(&self) -> BlockControllerRuntimeStatus {
        self.get_status_snapshot()
    }

    fn send_input(&self, input: BlockInputUnion, _seq: Option<u64>) -> Result<(), String> {
        self.submit_input(input).map(|_| ())
    }

    fn turn_tracker(&self) -> Option<Arc<TurnActivityTracker>> {
        Some(Arc::clone(&self.health_monitor))
    }

    fn take_waiting_typed(&self) -> Vec<String> {
        self.inner.lock().unwrap().take_waiting(WaitingPrompt::take_typed)
    }

    fn take_waiting_others(&self) -> Vec<super::waiting_others::WaitingOther> {
        // Its record was written when it was queued (`send_message_from`).
        self.inner.lock().unwrap().take_waiting(|waiting| WaitingPrompt::take_others(waiting, true))
    }

    fn cancel_turn(&self) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap();
        // A stopped turn is not sent again after a busy wait (`acp_busy`).
        inner.last_prompt = None;
        let (Some(tx), Some(session_id)) = (inner.stdin_tx.as_ref(), inner.session_id.as_ref()) else {
            return Err("the harness has no open session to cancel".to_string());
        };
        let cancel = serde_json::json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": session_id } });
        tx.try_send(cancel.to_string()).map_err(|e| format!("session/cancel was not sent: {e}"))?;
        // srv asked for this cancel: the answers' `cancelled` is not the harness aborting mid-task.
        let outstanding = self.outstanding_prompt_ids.lock().unwrap();
        self.srv_cancelled_prompts.lock().unwrap().extend(outstanding.iter().copied());
        Ok(())
    }

    fn controller_type(&self) -> &str {
        BLOCK_CONTROLLER_ACP
    }

    fn block_id(&self) -> &str {
        &self.block_id
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[path = "acp_spawn.rs"]
pub mod spawn_steps;

#[path = "acp_container.rs"]
mod container_start;

#[path = "acp_vertex.rs"]
mod vertex_route;

#[cfg(test)]
#[path = "acp_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "acp_account_tests.rs"]
mod account_tests;

#[cfg(all(test, unix))]
#[path = "acp_killed_tests.rs"]
mod killed_tests;
