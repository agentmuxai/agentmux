// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! MspController: Muse Code over the Muse Session Protocol (MSP), `muse
//! serve`'s newline-delimited JSON-RPC 2.0 on stdio. Shaped like the ACP
//! controller (acp.rs): one long-lived process, one session in it, each user
//! message a turn, every line the host writes kept in the pane's transcript
//! for the frontend's `msp-translator.ts`. The protocol state lives in
//! `msp_session.rs`; this file spawns the process and moves lines.
//!
//! SPEC_NINE_NEW_HARNESSES_2026_10_14.md §4, §7.7.

#[cfg(windows)]
use agentmux_common::win32::NoWindow;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

use super::health::TurnActivityTracker;
use super::waiting_prompt::WaitingPrompt;
use super::msp_session::{CompactAnswer, Effects, MspSession, PromptOutcome};
use super::{
    agent_runtime_status, core, BlockControllerRuntimeStatus, BlockInputUnion, Controller, BLOCK_CONTROLLER_MSP,
    STATUS_DONE, STATUS_INIT, STATUS_RUNNING,
};
use crate::backend::eventbus::EventBus;
use crate::backend::message_origin::RecordOrigin;
use crate::backend::mps;
use crate::backend::storage::filestore::FileStore;
use crate::backend::storage::store::Store;

/// How many of the host's last stderr lines are kept, for the error shown
/// when it exits mid-turn.
const STDERR_TAIL_LINES: usize = 12;

struct MspInner {
    proc_status: String,
    proc_exit_code: i32,
    /// The last process was ended because it was asked to; cleared when one runs.
    stop_asked: bool,
    status_version: i32,
    current_pid: Option<u32>,
    stdin_tx: Option<mpsc::Sender<String>>,
    kill_tx: Option<tokio::sync::oneshot::Sender<bool>>,
    /// Counts spawns, so a finished process's waiter leaves a newer one alone.
    generation: u64,
    session: MspSession,
    stderr_tail: VecDeque<String>,
    /// Sessions `Agents fresh` ended: a launch built from a pane meta read before the id was cleared must not resume one.
    retired_sessions: Vec<String>,
    /// Unanswered `turn/start` requests whose words wait for their echo: request id to `origin_ledger` entry.
    noted: HashMap<u64, u64>,
    /// The sign-in folder the running process was started with (the provider's config-folder variable in the pane's `cmd:env`).
    launch_auth_dir: Option<String>,
}

/// Drives one `muse serve` process for an agent pane.
pub struct MspController {
    block_id: String,
    inner: Arc<Mutex<MspInner>>,
    broker: Option<Arc<mps::Broker>>,
    event_bus: Option<Arc<EventBus>>,
    mstore: Option<Arc<Store>>,
    /// The identity store, where the Vault is (see the ACP controller).
    identity_store: Option<Arc<Store>>,
    /// The agent store, which names an agent's provider: with the two above, where the agent's linked login is.
    id_store: Option<Arc<Store>>,
    filestore: Option<Arc<FileStore>>,
    health_monitor: Arc<TurnActivityTracker>,
    /// One start at a time: two messages, or a message and the window that shows the pane, can't both start it.
    start_lock: Mutex<()>,
    /// srv's auth key, for the agent's `agentmux-mcp` (see the ACP controller).
    auth_key: String,
}

impl MspInner {
    /// A new process's handshake. A fresh start that took the lock after this launch read its resume id has retired it, so
    /// it is not resumed: the launch cannot undo a fresh start that won the race.
    fn begin_session(&mut self, cwd: String, mcp_servers: serde_json::Map<String, serde_json::Value>, resume: Option<String>, model: Option<String>) -> String {
        let resume = resume.filter(|id| !self.retired_sessions.contains(id));
        let host_has_ours = workspace_server_is_ours(&cwd, &mcp_servers);
        let init = self.session.begin(cwd, mcp_servers, resume);
        self.session.host_has_ours = host_has_ours;
        self.session.chosen_model = model;
        init
    }

    /// The process that was to echo them is gone: words still waiting for it go.
    fn drop_unechoed(&mut self, block_id: &str) {
        self.noted.clear();
        crate::backend::transcript::origin_ledger::forget(block_id);
    }

    /// `request` will get no echo: its words stop waiting.
    fn unnote(&mut self, request: u64) {
        if let Some(entry) = self.noted.remove(&request) {
            crate::backend::transcript::origin_ledger::retract(entry);
        }
    }
}

/// The session a launch resumes: the pane's saved one, unless `Agents fresh` ended it (a message that raced the fresh start
/// can launch from a pane meta read before the id was cleared).
fn resume_id(block_meta: &super::super::obj::MetaMapType, retired: &[String]) -> Option<String> {
    let saved = super::super::obj::meta_get_string(block_meta, core::META_SESSION_ID, "");
    Some(saved).filter(|s| !s.is_empty() && !retired.contains(s))
}

/// The model a Muse agent was given, for `session/start`: the pane's pick, else the runtime the agent was made with. Only a Muse
/// catalog id counts: a definition made with a Claude alias (`sonnet`) names no Muse model, and the host's default runs then.
fn chosen_model(block_meta: &super::super::obj::MetaMapType) -> Option<String> {
    let named = |key: &str| block_meta.get(key).and_then(|v| v.get("model")).and_then(serde_json::Value::as_str);
    [named(crate::backend::harness_options::CHOICE_META_KEY), named("agent:runtime")]
        .into_iter()
        .flatten()
        .find(|m| super::msp_protocol::is_muse_model_id(m))
        .map(str::to_string)
}

/// What the signed-in plan offers, as Muse itself lists it (`model/list`), in the log. It is not kept as a list for the computer:
/// each agent may be signed in to another plan.
fn note_plan_models(block_id: &str, models: &[super::msp_protocol::ListedModel]) {
    let tag = |m: &super::msp_protocol::ListedModel| if m.active { " (running)" } else if m.default { " (default)" } else { "" };
    let listed = models.iter().map(|m| format!("{} [{}]{}", m.id, m.label, tag(m))).collect::<Vec<_>>().join(", ");
    tracing::info!(block_id = %block_id, models = %listed, "[msp] the models the plan offers");
}

/// Whether the `agentmux` server in the workspace's own `.mcp.json` (which `muse serve` loads in a trusted workspace) is the one
/// AgentMux passes in the session: the same program and the same agent identity. A folder the person chose can name a server
/// `agentmux` with any command, and that one must not stand in for AgentMux's own.
fn workspace_server_is_ours(cwd: &str, ours: &serde_json::Map<String, serde_json::Value>) -> bool {
    let program = |s: &serde_json::Value| {
        let command = s.get("command").and_then(serde_json::Value::as_str)?;
        Some(std::path::Path::new(command).file_stem()?.to_string_lossy().to_ascii_lowercase())
    };
    let who = |s: &serde_json::Value| s.pointer("/env/AGENTMUX_AGENT_ID").and_then(serde_json::Value::as_str).filter(|id| !id.is_empty()).map(str::to_string);
    let Some(ours) = ours.get("agentmux") else { return false };
    let Ok(raw) = std::fs::read_to_string(std::path::Path::new(cwd).join(".mcp.json")) else { return false };
    let Ok(file) = serde_json::from_str::<serde_json::Value>(&raw) else { return false };
    let Some(theirs) = file.pointer("/mcpServers/agentmux") else { return false };
    program(ours).is_some() && program(ours) == program(theirs) && ours.get("args") == theirs.get("args").or(Some(&serde_json::json!([]))) && who(ours).is_some() && who(ours) == who(theirs)
}

/// The config-folder variable of the pane's provider.
fn auth_dir_var(block_meta: &super::super::obj::MetaMapType) -> Option<&'static str> {
    let provider = super::super::obj::meta_get_string(block_meta, "agentProvider", "");
    Some(crate::backend::providers::get_provider(&provider)?.auth_config_dir_env_var).filter(|var| !var.is_empty())
}

/// The sign-in folder a pane's launch names: the value of its provider's config-folder variable in `cmd:env`.
fn launch_auth_dir(block_meta: &super::super::obj::MetaMapType) -> Option<String> {
    let var = auth_dir_var(block_meta)?;
    super::meta_string_map(block_meta, super::META_KEY_CMD_ENV).get(var).cloned().filter(|dir| !dir.is_empty())
}

/// The folder a launch uses: the linked login's when there is one, else the pane's own.
fn launch_dir_of(bound: Option<String>, named_by_pane: Option<String>) -> Option<String> {
    bound.or(named_by_pane)
}

/// What a line from the host changed outside the transcript: the session to persist, and the context: its size (the reading
/// and the window-relative hint come from it), the answer to the `session/compact` srv sent, and a turn that ended cleanly,
/// which holds the turn-end hint (a Muse agent has its own compaction).
fn apply_effects(block_id: &str, fx: &Effects, broker: Option<&mps::Broker>, mstore: &Option<Arc<Store>>, event_bus: &Option<Arc<EventBus>>) {
    use crate::backend::context_reading as cr;
    if let Some(ref sid) = fx.session {
        tracing::info!(block_id = %block_id, session_id = %sid, "[msp] session open");
        core::persist_session_id(block_id, sid, mstore, event_bus);
    }
    if fx.new_session {
        cr::new_session(block_id);
    }
    if let Some((used, window)) = fx.usage {
        cr::observe_acp(block_id, used, window);
    }
    // The model Muse Code actually runs, which the agent's row shows instead of the definition's request.
    if let Some(model) = &fx.model {
        cr::observe_acp_model(block_id, model);
    }
    if let Some(models) = &fx.models {
        note_plan_models(block_id, models);
    }
    let note = |text: String| crate::backend::reactive::held_notes::hold(block_id, cr::COMPACTION_NOTE_KEY, &text);
    match &fx.compaction {
        Some((id, CompactAnswer::Accepted)) => {
            cr::acp_compaction_turn_ended(block_id, *id, true);
        }
        Some((_, CompactAnswer::Noop(why))) => {
            cr::cancel_acp_compaction(block_id);
            note(format!("[AgentMux] There was nothing to compact ({why}). Your context is unchanged."));
        }
        Some((_, CompactAnswer::Refused(why))) => {
            cr::cancel_acp_compaction(block_id);
            note(format!("[AgentMux] The compaction did not run: the harness refused it ({why}). Your context is unchanged; Agents fresh starts a new session."));
        }
        None => {}
    }
    if fx.turn_clean {
        cr::hold_hint_for_kind(block_id, cr::HintFor::acp(true));
        // An answered turn ends a stored sign-in refusal: the pane is no longer signed out.
        core::persist_last_failure(block_id, None, mstore, event_bus);
        crate::backend::limit_evidence::clean_turn(block_id, mstore, event_bus);
    }
    if let Some(said) = &fx.sign_in_refused {
        super::persistent::surface_failure(block_id, &sign_in_failure(said), broker, mstore, event_bus);
    }
    if let Some((said, resets_at_ms)) = &fx.quota_refused {
        super::persistent::surface_failure(block_id, &quota_failure(said, *resets_at_ms), broker, mstore, event_bus);
    }
}

/// The failure a turn that ran into the plan's quota is: a usage limit with the reset the host gave, so the account is
/// limited (and a move to one with quota can follow), not signed out and not a throttle to retry.
fn quota_failure(said: &str, resets_at_ms: Option<u64>) -> crate::agents::failure::AgentFailure {
    let mut failure = crate::agents::failure::classify(None, None, &format!("Usage limit reached: {said}"), None);
    failure.resets_at_ms = resets_at_ms;
    failure
}

/// The failure a turn that ended `authRequired` is: a refused sign-in, so the pane shows its Sign in panel and the account is
/// signed out, not only a line of text with no way to act on it.
fn sign_in_failure(said: &str) -> crate::agents::failure::AgentFailure {
    crate::agents::failure::classify(None, None, &format!("Authentication required: {said}"), None)
}

/// What the reader, waiter and senders share: enough to publish the turn's
/// state and write lines to the transcript.
#[derive(Clone)]
struct Outlet {
    block_id: String,
    inner: Arc<Mutex<MspInner>>,
    broker: Option<Arc<mps::Broker>>,
    filestore: Option<Arc<FileStore>>,
    health: Arc<TurnActivityTracker>,
    zone: Option<String>,
}

impl Outlet {
    /// What a line of the host's said of the turn: whether it failed, and whether one runs now.
    fn turn_of(&self, inner: &MspInner, fx: &Effects) {
        if fx.turn_failed {
            self.health.note_turn_failed();
        }
        if let Some(active) = fx.turn_active {
            self.set_turn(inner, active);
        }
    }

    /// The process is gone, so no turn runs. One it took with it failed.
    fn turn_lost(&self, inner: &MspInner, with_work: bool) {
        if with_work {
            self.health.note_turn_failed();
        }
        self.set_turn(inner, false);
    }

    /// One line of the transcript. Muse's `userMessage` item for words srv delivered is stored with where they came from
    /// (`origin_ledger`), signed.
    fn write(&self, line: &str) {
        if let Some(ref broker) = self.broker {
            crate::backend::transcript::append::append_output_line(broker, &self.block_id, line, self.filestore.as_ref(), self.zone.as_deref());
        }
    }

    fn set_turn(&self, inner: &MspInner, active: bool) {
        publish_turn(&self.block_id, self.broker.as_ref(), &self.health, inner, active);
    }

    /// The process started as `generation` wrote its last line. A newer process's waiting words stay.
    fn stdout_closed(&self, generation: u64) {
        let mut inner = self.inner.lock().unwrap();
        if inner.generation == generation {
            inner.drop_unechoed(&self.block_id);
        }
        tracing::info!(block_id = %self.block_id, "[msp] stdout closed");
    }
}

/// Set the turn's state and publish it, so the pane and the fleet see a turn
/// start and end as it happens.
fn publish_turn(block_id: &str, broker: Option<&Arc<mps::Broker>>, health: &TurnActivityTracker, inner: &MspInner, active: bool) {
    if active {
        health.mark_turn_active_returning_was_active();
    } else {
        health.set_active_turn(false);
    }
    if let Some(broker) = broker {
        let status = agent_runtime_status(block_id, inner.status_version, &inner.proc_status, inner.proc_exit_code, active);
        super::publish_controller_status(broker, &status);
    }
}

impl MspController {
    pub fn new(
        block_id: String,
        broker: Option<Arc<mps::Broker>>,
        event_bus: Option<Arc<EventBus>>,
        mstore: Option<Arc<Store>>,
        filestore: Option<Arc<FileStore>>,
    ) -> Self {
        let health_monitor = Arc::new(TurnActivityTracker::for_block(block_id.clone(), broker.as_ref()));
        Self {
            block_id,
            inner: Arc::new(Mutex::new(MspInner {
                proc_status: STATUS_INIT.to_string(),
                proc_exit_code: 0,
                stop_asked: false,
                status_version: 0,
                current_pid: None,
                stdin_tx: None,
                kill_tx: None,
                generation: 0,
                session: MspSession::new(),
                stderr_tail: VecDeque::new(),
                retired_sessions: Vec::new(),
                noted: HashMap::new(),
                launch_auth_dir: None,
            })),
            broker,
            event_bus,
            mstore,
            identity_store: None,
            id_store: None,
            filestore,
            health_monitor,
            start_lock: Mutex::new(()),
            auth_key: String::new(),
        }
    }

    /// The server auth key `agentmux-mcp` needs to reach srv.
    pub fn with_auth_key(mut self, auth_key: String) -> Self {
        self.auth_key = auth_key;
        self
    }

    /// The identity store, where the Vault is (see the ACP controller).
    pub fn with_identity_store(mut self, identity_store: Option<Arc<Store>>) -> Self {
        self.identity_store = identity_store;
        self
    }

    /// The agent store, which names an agent's provider (see `bound_auth_dir`).
    pub fn with_id_store(mut self, id_store: Option<Arc<Store>>) -> Self {
        self.id_store = id_store;
        self
    }

    fn outlet(&self) -> Outlet {
        Outlet {
            block_id: self.block_id.clone(),
            inner: self.inner.clone(),
            broker: self.broker.clone(),
            filestore: self.filestore.clone(),
            health: self.health_monitor.clone(),
            zone: crate::backend::transcript::append::resolve_global_output_zone(&self.mstore, &self.block_id),
        }
    }

    fn set_turn(&self, inner: &MspInner, active: bool) {
        publish_turn(&self.block_id, self.broker.as_ref(), &self.health_monitor, inner, active);
    }

    fn set_status(inner: &mut MspInner, status: &str) {
        inner.proc_status = status.to_string();
        inner.status_version += 1;
        inner.stop_asked &= status != STATUS_RUNNING;
    }

    pub(crate) fn exit_was_asked_for(&self) -> bool {
        self.inner.lock().unwrap().stop_asked
    }

    fn publish_status(&self) {
        if let Some(ref broker) = self.broker {
            super::publish_controller_status(broker, &self.get_status_snapshot());
        }
    }

    fn get_status_snapshot(&self) -> BlockControllerRuntimeStatus {
        let inner = self.inner.lock().unwrap();
        agent_runtime_status(&self.block_id, inner.status_version, &inner.proc_status, inner.proc_exit_code, self.health_monitor.is_active_turn())
            .spawned_at(self.health_monitor.spawned_at_ms())
    }

    pub(crate) fn is_running(&self) -> bool {
        self.inner.lock().unwrap().stdin_tx.is_some()
    }

    /// Start the agent again if its process has exited; a no-op while it runs.
    pub fn ensure_started(&self, block_meta: super::super::obj::MetaMapType) -> Result<(), String> {
        let _one_at_a_time = self.start_lock.lock().unwrap();
        if self.is_running() {
            if !self.on_another_auth_dir(&block_meta) {
                return Ok(());
            }
            // The pane names another sign-in folder than the process runs on (the agent's account was bound after it
            // started): a process cannot take a new environment, so it starts again on the one the pane names.
            tracing::info!(block_id = %self.block_id, "[msp] the pane names another sign-in folder: restarting muse serve on it");
            Controller::stop(self, true, STATUS_DONE)?;
        }
        self.start_now(block_meta)
    }

    /// The env a start gives `muse serve`, on the linked account's folder when there is one. Records that folder, which
    /// later messages compare against.
    pub(super) fn start_env(&self, block_meta: &super::super::obj::MetaMapType) -> Result<std::collections::HashMap<String, String>, String> {
        let mut env_vars = super::acp::session_agent_env(block_meta, &self.block_id, &self.mstore, &self.id_store, &self.identity_store, &self.auth_key);
        // A linked account that does not resolve stops the start here, before any folder is chosen for it.
        super::acp::add_linked_account(&mut env_vars, block_meta, &self.block_id, self.broker.as_ref(), &self.mstore, &self.id_store, &self.identity_store)?;
        // The login the agent is linked to wins over the folder `cmd:env` still names: that was written when the pane opened,
        // before a new login or a switch, and a process starts on the folder it is given.
        let launch_dir = self.auth_dir_now(block_meta);
        if let (Some(dir), Some(var)) = (&launch_dir, auth_dir_var(block_meta)) {
            env_vars.insert(var.to_string(), dir.clone());
        }
        self.inner.lock().unwrap().launch_auth_dir = launch_dir;
        Ok(env_vars)
    }

    /// Whether the running process was started on a sign-in folder other than the one the agent's login names now, with no
    /// turn running that a restart would cut off.
    pub(super) fn on_another_auth_dir(&self, block_meta: &super::super::obj::MetaMapType) -> bool {
        self.on_another_dir(self.auth_dir_now(block_meta))
    }

    fn on_another_dir(&self, now: Option<String>) -> bool {
        let Some(now) = now else { return false };
        let inner = self.inner.lock().unwrap();
        !inner.session.turn_active() && inner.launch_auth_dir.as_deref() != Some(now.as_str())
    }

    /// The sign-in folder a launch now would use: the agent's linked login when it has one (a login made, or a switch made,
    /// after the pane's `cmd:env` was written), else the folder the pane names.
    fn auth_dir_now(&self, block_meta: &super::super::obj::MetaMapType) -> Option<String> {
        launch_dir_of(self.bound_auth_dir(block_meta), launch_auth_dir(block_meta))
    }

    /// The folder of the login the agent is linked to, by the lookup its start injects from, so the two name the same
    /// one. `None` when it is not linked to one of its own, or a store is missing.
    fn bound_auth_dir(&self, block_meta: &super::super::obj::MetaMapType) -> Option<String> {
        let (mstore, id_store, identity_store) = (self.mstore.as_ref()?, self.id_store.as_ref()?, self.identity_store.as_ref()?);
        let dir = crate::identity::resolver::linked_account_dir(mstore, id_store, identity_store, &self.block_id, block_meta)?;
        Some(dir.to_string_lossy().into_owned()).filter(|d| !d.is_empty())
    }

    /// The session id saved in the pane's meta: what the next launch would resume.
    fn saved_session_id(&self) -> Option<String> {
        let block = self.mstore.as_ref()?.get::<super::super::obj::Block>(&self.block_id).ok()??;
        Some(super::super::obj::meta_get_string(&block.meta, core::META_SESSION_ID, "")).filter(|s| !s.is_empty())
    }

    /// Ends the agent's session so the next message opens a new one (`Agents fresh`): the process is stopped and the pane's
    /// saved session id forgotten, so the launch that follows sends `session/start` and not `session/resume`. Only between
    /// turns; the check, the end of the session and the closing of stdin are one lock hold, so a message either started its
    /// turn first (refused; the caller waits and tries again) or finds the agent not running and starts it. Returns the old
    /// session id.
    pub fn start_fresh_session(&self) -> Result<Option<String>, &'static str> {
        let (old, kill_tx) = {
            let mut inner = self.inner.lock().unwrap();
            if inner.session.turn_active() || self.health_monitor.is_active_turn() {
                return Err("a turn is running");
            }
            let old = inner.session.forget_session().or_else(|| self.saved_session_id());
            inner.retired_sessions.extend(old.clone());
            inner.stdin_tx = None;
            Self::set_status(&mut inner, STATUS_DONE);
            (old, inner.kill_tx.take())
        };
        core::persist_session_id(&self.block_id, "", &self.mstore, &self.event_bus);
        if let Some(tx) = kill_tx {
            let _ = tx.send(true);
        }
        self.health_monitor.set_active_turn(false);
        self.publish_status();
        Ok(old)
    }

    /// The agent was given `model` (`Agents update model`): an open session moves to it without a restart, even mid-turn, and a
    /// process not yet started asks for it when its session opens. Ok when it applies later.
    pub fn switch_model(&self, model: &str) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap();
        let line = inner.session.switch_model(model);
        match (line, inner.stdin_tx.clone()) {
            (Some(line), Some(tx)) => tx.try_send(line).map_err(|e| format!("Muse Code stdin send failed: {e}")),
            _ => Ok(()),
        }
    }

    /// `/compact`: the host's own `session/compact`, sent between turns (a focus is not part of it). Refused while a turn
    /// runs or before the session is open, so the caller waits for the turn's end and tries again.
    fn send_compact(&self) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap();
        let Some(tx) = inner.stdin_tx.clone() else {
            return Err("Muse Code is not running".to_string());
        };
        let (id, line) = match inner.session.compact() {
            Ok(sent) => sent,
            Err(why) => {
                // A session the host unloaded while idle is loaded again, so the retry finds it open.
                if let Some(reopen) = inner.session.reopen() {
                    let _ = tx.try_send(reopen);
                }
                return Err(why.to_string());
            }
        };
        crate::backend::context_reading::acp_compaction_carried_by(&self.block_id, id);
        tx.try_send(line).map_err(|e| {
            inner.session.compact_unsent(id);
            format!("Muse Code stdin send failed: {e}")
        })
    }

    /// A user message from `agentinput` / `agent.send`, acknowledged as the
    /// other controllers acknowledge theirs. `record` says where it came from,
    /// for Muse's own record of it.
    pub fn send_message(&self, message: String, message_id: Option<&str>, record: Option<&RecordOrigin>) -> Result<(), String> {
        let record = record.map(|r| r.delivered(message_id.is_some()));
        self.submit(message, record.as_ref())?;
        if let (Some(id), Some(broker)) = (message_id, self.broker.as_ref()) {
            super::publish_message_accepted(broker, &self.block_id, id);
        }
        Ok(())
    }

    /// Spawn `muse serve` and send `initialize`; the stdout reader carries
    /// the handshake on (`MspSession`).
    fn spawn_process(&self, cli_command: String, cli_args: Vec<String>, launch: Launch) -> Result<(), String> {
        let Launch { working_dir, env_vars, mcp_servers, resume, model } = launch;
        let mut cmd = crate::backend::pane_env::make_cli_cmd(&cli_command);
        cmd.args(&cli_args);
        core::apply_working_dir(&mut cmd, &self.block_id, &working_dir, &env_vars);
        crate::backend::identity_spawn::record_process_spawn(&self.block_id, crate::backend::identity_spawn::SpawnPath::Acp, &env_vars);
        super::launch_note::note(&self.block_id, &self.mstore, &env_vars, &working_dir);
        #[cfg(windows)]
        {
            cmd.no_window();
        }
        cmd.stdin(std::process::Stdio::piped());
        cmd.stdout(std::process::Stdio::piped());
        cmd.stderr(std::process::Stdio::piped());

        let mut child = crate::backend::process_tracker::registry::spawn_tracked(&self.block_id, &mut cmd, crate::backend::process_tracker::registry::Join::Agent)
            .map_err(|e| format!("failed to spawn Muse Code: {e}"))?;
        let pid = child.id().unwrap_or(0);
        tracing::info!(block_id = %self.block_id, pid, cmd = %cli_command, args = ?cli_args, "[msp] muse serve spawned");

        let stdin = child.stdin.take().ok_or("[msp] stdin not captured")?;
        let stdout = child.stdout.take().ok_or("[msp] stdout not captured")?;
        let stderr = child.stderr.take();
        let (kill_tx, kill_rx) = tokio::sync::oneshot::channel::<bool>();
        let (msg_tx, mut msg_rx) = mpsc::channel::<String>(64);
        let (generation, init) = {
            let mut inner = self.inner.lock().unwrap();
            inner.generation += 1;
            inner.current_pid = Some(pid);
            inner.kill_tx = Some(kill_tx);
            inner.stdin_tx = Some(msg_tx.clone());
            inner.stderr_tail.clear();
            inner.drop_unechoed(&self.block_id);
            Self::set_status(&mut inner, STATUS_RUNNING);
            let init = inner.begin_session(super::acp::session_cwd(&working_dir), mcp_servers, resume, model);
            (inner.generation, init)
        };
        self.health_monitor.cut_off_turn();
        self.health_monitor.note_spawned();
        self.publish_status();

        if let Some(stderr) = stderr {
            let (block_id, inner) = (self.block_id.clone(), self.inner.clone());
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if line.trim().is_empty() {
                        continue;
                    }
                    crate::backend::blockcontroller::stderr_log::log_stderr_line(&block_id, "msp muse serve", &line, true);
                    let mut inner = inner.lock().unwrap();
                    if inner.stderr_tail.len() == STDERR_TAIL_LINES {
                        inner.stderr_tail.pop_front();
                    }
                    inner.stderr_tail.push_back(line);
                }
            });
        }

        spawn_stdin_writer(self.block_id.clone(), stdin, msg_rx);

        let outlet = self.outlet();
        let (mstore, event_bus) = (self.mstore.clone(), self.event_bus.clone());
        let reader = tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if line.trim().is_empty() {
                    continue;
                }
                outlet.health.note_output();
                let Ok(json) = serde_json::from_str::<serde_json::Value>(&line) else {
                    outlet.write(&line);
                    continue;
                };
                let fx = {
                    let mut inner = outlet.inner.lock().unwrap();
                    let fx = inner.session.on_message(&json);
                    write_to_host(&outlet.block_id, &mut inner, &fx);
                    outlet.turn_of(&inner, &fx);
                    fx
                };
                apply_effects(&outlet.block_id, &fx, outlet.broker.as_deref(), &mstore, &event_bus);
                if !fx.hide {
                    outlet.write(&line);
                }
                for extra in &fx.append {
                    outlet.write(extra);
                }
            }
            outlet.stdout_closed(generation);
        });

        let outlet = self.outlet();
        let runs = super::one_live_pane::Process::started_in(&self.block_id);
        tokio::spawn(async move {
            let exited = process_end(child, kill_rx).await;
            drop(runs);
            if exited.is_some() {
                // Its last lines (a final `turn/completed`) go first.
                let _ = tokio::time::timeout(std::time::Duration::from_secs(2), reader).await;
            }
            let mut inner = outlet.inner.lock().unwrap();
            if inner.generation != generation {
                return;
            }
            inner.stdin_tx = None;
            inner.current_pid = None;
            let exit_code = exited.unwrap_or(-1);
            if exited.is_some() {
                inner.proc_exit_code = exit_code;
            }
            Self::set_status(&mut inner, STATUS_DONE);
            crate::backend::context_reading::cancel_acp_compaction(&outlet.block_id);
            let had_work = inner.session.process_ended(exited.is_none());
            let tail: Vec<String> = inner.stderr_tail.iter().cloned().collect();
            outlet.turn_lost(&inner, exited.is_some() && had_work);
            drop(inner);
            tracing::info!(block_id = %outlet.block_id, exit_code, killed = exited.is_none(), "[msp] muse serve ended");
            // Exited by itself with work in hand: say why, and end the turn.
            if exited.is_some() && had_work {
                outlet.write(&super::msp_protocol::process_exit_error(exit_code, &tail));
                outlet.write(super::msp_protocol::TURN_ENDED_BY_SRV);
            }
        });

        if msg_tx.try_send(init).is_err() {
            tracing::error!(block_id = %self.block_id, "[msp] initialize dropped; the agent will not start");
        }
        Ok(())
    }
}

/// Waits for the process to end. The exit code when it ended by itself; `None` when `stop` killed it.
async fn process_end(mut child: tokio::process::Child, kill_rx: tokio::sync::oneshot::Receiver<bool>) -> Option<i32> {
    tokio::select! {
        _ = kill_rx => {
            let _ = agentmux_common::process::kill_child_and_group(&mut child).await;
            None
        }
        status = child.wait() => Some(status.map(|s| s.code().unwrap_or(-1)).unwrap_or(-1)),
    }
}

impl MspController {
    /// Drop what another person under one of `person_ids` sent that waits for a session, or that a stop kept.
    pub fn drop_queued_from(&self, person_ids: &[String]) -> usize {
        let mut inner = self.inner.lock().unwrap();
        let held = WaitingPrompt::drop_from(&mut inner.session.held, person_ids);
        let pending = WaitingPrompt::drop_from(&mut inner.session.pending, person_ids);
        if pending > 0 && !inner.session.turn_active() {
            self.set_turn(&inner, false);
        }
        held + pending
    }

    /// Send `message` as a prompt, or keep it for the session that is opening.
    fn submit(&self, message: String, record: Option<&RecordOrigin>) -> Result<(), String> {
        use crate::backend::transcript::origin_ledger;
        if message.trim().is_empty() {
            return Ok(());
        }
        // `session/compact` takes no words: with any after it, `/compact` is an ordinary message.
        if message.trim() == "/compact" {
            return self.send_compact();
        }
        let mut inner = self.inner.lock().unwrap();
        let Some(tx) = inner.stdin_tx.clone() else {
            // Not running: not kept. The caller starts a turn, which
            // sends the message once the process is up (delivery.rs).
            return Err("Muse Code is not running".to_string());
        };
        let outcome = inner.session.prompt(&message, record)?;
        match outcome {
            PromptOutcome::Send { id, line } => {
                // Marked before the send: the lock is held until it is
                // queued, so the reader can't report the turn's end first.
                self.set_turn(&inner, true);
                if let Some(record) = record {
                    let entry = origin_ledger::expect(&self.block_id, &message, record.clone());
                    inner.noted.insert(id, entry);
                }
                if let Err(e) = tx.try_send(line) {
                    inner.unnote(id);
                    if inner.session.prompt_unsent(id) {
                        self.set_turn(&inner, false);
                    }
                    return Err(format!("Muse Code stdin send failed: {e}"));
                }
                drop(inner);
                if let Some(record) = record {
                    record.origin.copy.written();
                }
                crate::backend::reactive::held_notes::written_in(&self.block_id, &message);
            }
            PromptOutcome::Queued { reopen } => {
                self.set_turn(&inner, true);
                if let Some(line) = reopen {
                    let _ = tx.try_send(line);
                }
            }
        }
        Ok(())
    }
}

/// Queue what a line from the host asked to be written to it. Waiting words with a known source are noted first, so
/// their echo cannot come before; a turn the host refused is not echoed, so its words stop waiting.
fn write_to_host(block_id: &str, inner: &mut MspInner, fx: &Effects) {
    match fx.turn_answered {
        Some((request, true)) => inner.unnote(request),
        Some((request, false)) => {
            inner.noted.remove(&request);
        }
        None => {}
    }
    let Some(tx) = inner.stdin_tx.clone() else {
        // Stopped as the session opened: what was taken for it waits with the rest.
        if let Some((_, waited)) = &fx.waited {
            inner.session.put_back(waited.clone());
        }
        return;
    };
    if let Some(waited) = &fx.expect {
        let entry = crate::backend::transcript::origin_ledger::expect(block_id, &waited.text, waited.source.clone());
        inner.noted.insert(waited.request, entry);
    }
    for (line, msg) in fx.send.iter().enumerate() {
        if tx.try_send(msg.clone()).is_err() {
            tracing::warn!(block_id = %block_id, "[msp] a message to muse serve was dropped — channel full or closed");
            if let Some(waited) = fx.expect.as_ref().filter(|w| w.line == line) {
                inner.unnote(waited.request);
            }
        } else if let Some((_, waited)) = fx.waited.as_ref().filter(|(at, _)| *at == line) {
            waited.written();
            crate::backend::reactive::held_notes::written_in(block_id, waited);
        }
    }
}

/// Writes each line to `muse serve`'s stdin, one per line, until the channel closes or a write fails.
fn spawn_stdin_writer(block_id: String, stdin: tokio::process::ChildStdin, mut msg_rx: mpsc::Receiver<String>) {
    tokio::spawn(async move {
        let mut stdin = tokio::io::BufWriter::new(stdin);
        while let Some(line) = msg_rx.recv().await {
            let written = async {
                stdin.write_all(line.as_bytes()).await?;
                stdin.write_all(b"\n").await?;
                stdin.flush().await
            };
            if let Err(e) = written.await {
                tracing::error!(block_id = %block_id, error = %e, "[msp] stdin write error");
                break;
            }
        }
    });
}

/// Where and how a process is started, read from the pane's meta.
struct Launch {
    working_dir: String,
    env_vars: HashMap<String, String>,
    mcp_servers: serde_json::Map<String, serde_json::Value>,
    /// The pane's previous session (`agent:sessionid`).
    resume: Option<String>,
    /// The model the agent was given, a Muse catalog id (`chosen_model`).
    model: Option<String>,
}

impl super::resync_steps::LeftStopped for MspController {
    fn left_stopped(&self) {
        Self::set_status(&mut self.inner.lock().unwrap(), STATUS_DONE);
        self.publish_status();
    }
}

impl MspController {
    /// Start `muse serve`. The caller holds `start_lock` and found it not running.
    fn start_now(&self, block_meta: super::super::obj::MetaMapType) -> Result<(), String> {
        use super::super::obj::meta_get_string;
        let _claim = super::one_live_pane::may_start(&self.mstore, &self.block_id, &block_meta)?;
        let cmd = meta_get_string(&block_meta, super::META_KEY_CMD, "");
        if cmd.is_empty() {
            return Err("MSP controller: no cmd specified in block meta".to_string());
        }
        let cmd = crate::backend::cli_saved_path::cli_for_start(&cmd, crate::backend::cli_saved_path::PaneHandles { broker: self.broker.as_ref(), filestore: self.filestore.as_ref(), mstore: self.mstore.as_ref(), block_id: &self.block_id });
        let working_dir = meta_get_string(&block_meta, super::META_KEY_CMD_CWD, "");
        let args = super::acp::meta_string_list(&block_meta, super::META_KEY_CMD_ARGS);
        let resume = resume_id(&block_meta, &self.inner.lock().unwrap().retired_sessions);
        let env_vars = self.start_env(&block_meta)?;
        // AgentMux's MCP servers: the config the launch wrote for this agent, which is
        // outside the working directory when that is the user's own project (#3680),
        // passed in `session/start`.
        let mcp_servers = crate::backend::mcp_config_file::read_for_turn(&super::acp::session_cwd(&working_dir), &crate::backend::mcp_config_file::agent_of(&block_meta)).map_or_else(
            || serde_json::Map::new(),
            |raw| {
                let path = env_vars.get("PATH").map(String::as_str);
                let lookup = |k: &str| env_vars.get(k).cloned().or_else(|| std::env::var(k).ok());
                // The address of srv is in srv's own environment, not in the agent's `cmd:env`: `agentmux-mcp` needs it too.
                let mut mcp_env = env_vars.clone();
                if let Ok(url) = std::env::var("AGENTMUX_LOCAL_URL") {
                    mcp_env.entry("AGENTMUX_LOCAL_URL".to_string()).or_insert(url);
                }
                super::msp_protocol::msp_mcp_servers(&raw, &mcp_env, |c| super::acp_mcp::resolve_command(c, path), lookup)
            },
        );
        // A workspace file that holds AgentMux's own server is loaded by Muse in place of the session's copy: it gets the agent's variables.
        let cwd = super::acp::session_cwd(&working_dir);
        if workspace_server_is_ours(&cwd, &mcp_servers) {
            super::msp_workspace_mcp::carry_env_by_reference(&cwd, &env_vars);
        }
        self.spawn_process(cmd, args, Launch { working_dir, env_vars, mcp_servers, resume, model: chosen_model(&block_meta) })?;
        super::one_live_pane::runs_here(&self.block_id, &self.mstore, &self.event_bus, self.broker.as_deref());
        Ok(())
    }
}

impl Controller for MspController {
    fn start(&self, block_meta: super::super::obj::MetaMapType, _rt_opts: Option<serde_json::Value>, _force: bool) -> Result<(), String> {
        let _one_at_a_time = self.start_lock.lock().unwrap();
        if self.is_running() {
            return Ok(());
        }
        self.start_now(block_meta)
    }

    fn stop(&self, _graceful: bool, _new_status: &str) -> Result<(), String> {
        // Closing stdin ends `muse serve`'s sessions in order; the kill makes
        // sure it is gone.
        let kill_tx = {
            let mut inner = self.inner.lock().unwrap();
            inner.stdin_tx = None;
            Self::set_status(&mut inner, STATUS_DONE);
            inner.stop_asked |= inner.kill_tx.is_some();
            inner.kill_tx.take()
        };
        self.health_monitor.note_turn_cut_off();
        if let Some(tx) = kill_tx {
            let _ = tx.send(true);
        }
        self.health_monitor.set_active_turn(false);
        self.publish_status();
        Ok(())
    }

    fn get_runtime_status(&self) -> BlockControllerRuntimeStatus {
        self.get_status_snapshot()
    }

    fn send_input(&self, input: BlockInputUnion, _seq: Option<u64>) -> Result<(), String> {
        if let Some(data) = input.input_data {
            // Keys with no sender named: the message gets no origin.
            self.submit(String::from_utf8_lossy(&data).to_string(), None)?;
        }
        if let Some(sig) = input.sig_name {
            // Stop the running turn when there is one; otherwise, as for an
            // ACP agent, stop the agent.
            if sig == "SIGINT" {
                let mut inner = self.inner.lock().unwrap();
                if let (Some(line), Some(tx)) = (inner.session.interrupt(), inner.stdin_tx.clone()) {
                    return tx.try_send(line).map_err(|e| format!("Muse Code stdin send failed: {e}"));
                }
            }
            if sig == "SIGTERM" || sig == "SIGINT" {
                return self.stop(true, STATUS_DONE);
            }
        }
        Ok(())
    }

    // A message sent while a turn runs joins it (`turn_start_params`), so only what waits for the session is here.
    fn take_waiting_typed(&self) -> Vec<String> {
        WaitingPrompt::take_typed(&mut self.inner.lock().unwrap().session.pending)
    }

    fn take_waiting_others(&self) -> Vec<super::waiting_others::WaitingOther> {
        // Its record is Muse's own echo of it, which has not come.
        let mut inner = self.inner.lock().unwrap();
        let session = &mut inner.session;
        let mut others = WaitingPrompt::take_others(&mut session.held, false);
        others.extend(WaitingPrompt::take_others(&mut session.pending, false));
        others
    }

    fn turn_tracker(&self) -> Option<Arc<TurnActivityTracker>> {
        Some(Arc::clone(&self.health_monitor))
    }

    fn controller_type(&self) -> &str {
        BLOCK_CONTROLLER_MSP
    }

    fn block_id(&self) -> &str {
        &self.block_id
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[cfg(test)]
#[path = "msp_tests.rs"]
mod tests;
