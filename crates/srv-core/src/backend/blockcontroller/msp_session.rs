// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The MSP client's state: the handshake, the session, which turns are still
//! running, and what each line from `muse serve` asks of the controller. No
//! I/O, so the controller's whole reaction to a line is testable without a
//! process (`MspController` in msp.rs does the I/O).
//!
//! Handshake: `initialize` → `initialized` → `session/start` (or
//! `session/resume` of the pane's previous session, falling back to a new
//! one). A turn is a `turn/start` command whose ack names its turn; the turn
//! ends with the `turn/completed` notification.

use std::collections::HashSet;

use serde_json::{Map, Value};

use super::msp_protocol as proto;
use super::waiting_prompt::WaitingPrompt;
use crate::backend::message_origin::RecordOrigin;

/// What one line from the host asks of the controller.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Effects {
    /// The turn that just ended did so in an error.
    pub turn_failed: bool,
    /// Lines to write to the host's stdin, in order.
    pub send: Vec<String>,
    /// Keep the line out of the transcript: an error the client recovered
    /// from, or the answer to a command the pane didn't send.
    pub hide: bool,
    /// Lines to write to the transcript after this one.
    pub append: Vec<String>,
    /// A session the controller now drives, to persist as `agent:sessionid`.
    pub session: Option<String>,
    /// That session is a new conversation, not one taken back.
    pub new_session: bool,
    /// The turn started (`true`) or every turn ended (`false`).
    pub turn_active: Option<bool>,
    /// Every turn ended, the last one completed and not failed or cancelled.
    pub turn_clean: bool,
    /// What the session's context holds now (`session/contextUsage`): the tokens used and the window, when it has one.
    pub usage: Option<(u64, Option<u64>)>,
    /// The model the session runs, as the host names it (`session/modelChanged`, and the model of each `session/tokenUsage`).
    pub model: Option<String>,
    /// The host's answer to a `session/compact` srv sent, by the request's id.
    pub compaction: Option<(u64, CompactAnswer)>,
    /// The models the plan offers (`model/list`, asked each time a session opens).
    pub models: Option<Vec<proto::ListedModel>>,
    /// A turn ended `authRequired`: the host's own words for it. The pane is signed out, whatever else says it is not.
    pub sign_in_refused: Option<String>,
    /// A turn failed on the plan's quota (the host's `quota` object on its error): the host's words and when the window
    /// resets (unix ms). The account is out of quota, not signed out.
    pub quota_refused: Option<(String, Option<u64>)>,
    /// A `turn/start` among `send` carries waiting words of one known source.
    pub expect: Option<Expect>,
    /// The words that had waited, whoever they are from, and the place in `send` of the `turn/start` that carries them.
    pub waited: Option<(usize, WaitingPrompt)>,
    /// The host answered a `turn/start`: the request's id, and whether it refused it.
    pub turn_answered: Option<(u64, bool)>,
}

/// Waiting words to note before the line that sends them is written (`origin_ledger`).
#[derive(Debug, PartialEq)]
pub(super) struct Expect {
    pub text: String,
    pub source: RecordOrigin,
    /// The `turn/start` that carries them, and its place in `Effects::send`.
    pub request: u64,
    pub line: usize,
}

/// The host's answer to `session/compact`. A compaction that was admitted runs on its own and says what it left in the
/// next `session/contextUsage`.
#[derive(Debug, PartialEq)]
pub(super) enum CompactAnswer {
    Accepted,
    /// Nothing to compact (`no_compactable_history`, ...): a success, with the host's reason.
    Noop(String),
    /// Refused (`compaction_unavailable` for a provider that has none, ...): the host's reason.
    Refused(String),
}

/// The MSP client of one `muse serve` process.
pub(super) struct MspSession {
    next_id: u64,
    cwd: String,
    mcp_servers: Map<String, Value>,
    /// The session to resume instead of starting one.
    resume: Option<String>,
    init_id: Option<u64>,
    /// The `session/start` or `session/resume` in flight, and whether it is a
    /// resume.
    session_req: Option<(u64, bool)>,
    session_id: Option<String>,
    /// The session couldn't open: nothing runs until the agent restarts.
    failed: bool,
    /// Messages sent before the session opened.
    pub(super) pending: Option<WaitingPrompt>,
    /// Messages with a disk copy that a stop kept: the next process takes them.
    pub(super) held: Option<WaitingPrompt>,
    /// `turn/start`s sent and not answered yet.
    turn_requests: HashSet<u64>,
    /// Turns the host started (or queued) that haven't completed.
    open_turns: HashSet<String>,
    /// Turns that completed while a `turn/start` was unanswered: its late ack
    /// may name one, which must not count as running again.
    ended_turns: HashSet<String>,
    /// The last turn to complete did so cleanly, and no turn has started since: said when every turn is over, which can be
    /// after its `turn/completed` when the `turn/start` ack comes late.
    last_turn_clean: bool,
    /// `session/compact` requests sent and not answered yet.
    compact_requests: HashSet<u64>,
    /// Commands srv sent on its own (decisions, cancels, interrupts): an
    /// error answering one is logged, not shown.
    quiet: HashSet<u64>,
    /// Approvals already decided, by approval and stage.
    decided: HashSet<String>,
    /// The `agentmux` server in the workspace's own `.mcp.json`, which the host loads, is the one AgentMux passes (the same command
    /// and agent identity), so a session refused for the clash of their names may be asked for again without ours.
    pub(super) host_has_ours: bool,
    /// The model the agent was given (a Muse catalog id), asked for in `session/start` and set again on a resumed session; the
    /// host's own default when none. Set by the controller after `begin`.
    pub(super) chosen_model: Option<String>,
    /// The model the `session/start` in flight asked for: a model given while it is in flight is set once the session opens.
    asked_model: Option<String>,
    /// The `model/list` in flight.
    model_list_req: Option<u64>,
}

impl MspSession {
    pub(super) fn new() -> Self {
        Self {
            next_id: 1,
            cwd: String::new(),
            mcp_servers: Map::new(),
            resume: None,
            init_id: None,
            session_req: None,
            session_id: None,
            failed: false,
            pending: None,
            held: None,
            turn_requests: HashSet::new(),
            open_turns: HashSet::new(),
            ended_turns: HashSet::new(),
            last_turn_clean: false,
            compact_requests: HashSet::new(),
            quiet: HashSet::new(),
            decided: HashSet::new(),
            host_has_ours: false,
            chosen_model: None,
            asked_model: None,
            model_list_req: None,
        }
    }

    fn id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// A new process: the handshake starts over, in `cwd`, with these MCP
    /// servers, resuming `resume` when given. A message still waiting for a
    /// session waits for the new one. Returns the `initialize` request.
    pub(super) fn begin(&mut self, cwd: String, mcp_servers: Map<String, Value>, resume: Option<String>) -> String {
        let (pending, held) = (self.pending.take(), self.held.take());
        *self = Self { next_id: self.next_id, ..Self::new() };
        self.pending = match pending {
            Some(later) => Some(later.behind(held)),
            None => held,
        };
        self.cwd = cwd;
        self.mcp_servers = mcp_servers;
        self.resume = resume;
        let id = self.id();
        self.init_id = Some(id);
        proto::request(id, "initialize", proto::initialize_params())
    }

    pub(super) fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    /// The session is over for good (`Agents fresh`): the id that was open, or the one still waiting to be resumed (after an
    /// idle `session/closed`, or while a `session/resume` is in flight), comes back, and nothing is left to resume.
    pub(super) fn forget_session(&mut self) -> Option<String> {
        let resume = self.resume.take();
        self.session_id.take().or(resume)
    }

    /// A turn is running, or a message waits to start one.
    pub(super) fn turn_active(&self) -> bool {
        !self.turn_requests.is_empty() || !self.open_turns.is_empty() || self.pending.is_some()
    }

    /// The waiting messages that still count: what is over (stopped, expired, given up) is left out. When that was all of
    /// them, `fx` says that no turn runs.
    fn take_runnable(&mut self, fx: &mut Effects) -> Option<WaitingPrompt> {
        let waited = self.pending.is_some();
        WaitingPrompt::drop_over(&mut self.pending);
        let runnable = self.pending.take();
        if waited && runnable.is_none() && !self.turn_active() {
            fx.turn_active = Some(false);
        }
        runnable
    }

    /// `waited` was taken for a session that is gone before it could be written: it waits again, ahead of the rest.
    pub(super) fn put_back(&mut self, waited: WaitingPrompt) {
        self.pending = Some(match self.pending.take() {
            Some(later) => later.behind(Some(waited)),
            None => waited,
        });
    }

    /// Work the process was doing when it exited: a turn, or a message
    /// waiting for a session. Forgets it; the caller tells the pane. A `stopped`
    /// process leaves the waiting messages that have a disk copy for the next one.
    pub(super) fn process_ended(&mut self, stopped: bool) -> bool {
        let had_work = self.turn_active();
        let pending = self.pending.take();
        if stopped {
            self.held = WaitingPrompt::with_disk_copy(pending);
        }
        self.turn_requests.clear();
        self.open_turns.clear();
        self.ended_turns.clear();
        self.compact_requests.clear();
        self.session_id = None;
        had_work
    }

    fn session_request(&mut self, resume: bool) -> String {
        let id = self.id();
        self.session_req = Some((id, resume));
        let resume_id = if resume { self.resume.clone() } else { None };
        self.asked_model = if resume { None } else { self.chosen_model.clone() };
        let (method, params) = proto::session_request(resume_id.as_deref(), &self.cwd, &self.mcp_servers, self.chosen_model.as_deref());
        proto::request(id, method, params)
    }

    fn turn_start(&mut self, session_id: &str, text: &str) -> (u64, String) {
        let id = self.id();
        self.turn_requests.insert(id);
        (id, proto::request(id, "turn/start", proto::turn_start_params(session_id, text)))
    }

    /// The user's message, `from` saying where it came from. `Ok(Some((id, line)))`:
    /// send it (the turn is now active). `Ok(None)`: it waits for the session,
    /// which a closed session is reopened for (the returned line). `Err`: the
    /// session can't open.
    pub(super) fn prompt(&mut self, text: &str, from: Option<&RecordOrigin>) -> Result<PromptOutcome, String> {
        if let Some(sid) = self.session_id.clone() {
            let (id, line) = self.turn_start(&sid, text);
            return Ok(PromptOutcome::Send { id, line });
        }
        if self.failed {
            return Err("Muse Code couldn't open a session (see the error above). Fix that, then restart the agent.".to_string());
        }
        let waiting = WaitingPrompt::new(text.to_string(), from.cloned());
        waiting.queued();
        self.pending = Some(waiting.behind(self.pending.take()));
        Ok(PromptOutcome::Queued { reopen: self.reopen() })
    }

    /// The `session/resume` that loads the session again after the host unloaded it while idle (`session/closed`), unless it
    /// is being opened already.
    pub(super) fn reopen(&mut self) -> Option<String> {
        (self.init_id.is_none() && self.session_req.is_none() && self.resume.is_some()).then(|| self.session_request(true))
    }

    /// `session/compact` for the open session: the request's id and line. `Err` while a turn runs or before the session is
    /// open, because the host compacts the context a turn is using.
    pub(super) fn compact(&mut self) -> Result<(u64, String), &'static str> {
        let Some(sid) = self.session_id.clone() else { return Err(super::acp::SESSION_NOT_OPEN) };
        if self.turn_active() {
            return Err(super::acp::TURN_RUNNING);
        }
        let id = self.id();
        self.compact_requests.insert(id);
        Ok((id, proto::request(id, "session/compact", proto::compact_params(&sid))))
    }

    /// A `session/compact` that never reached the host: forgotten.
    pub(super) fn compact_unsent(&mut self, id: u64) {
        self.compact_requests.remove(&id);
    }

    /// A `turn/start` that never reached the host: forgotten. True when no
    /// turn is left running.
    pub(super) fn prompt_unsent(&mut self, id: u64) -> bool {
        self.turn_requests.remove(&id);
        !self.turn_active()
    }

    /// `turn/interrupt` for the running turn, when there is one to stop.
    pub(super) fn interrupt(&mut self) -> Option<String> {
        let sid = self.session_id.clone()?;
        if self.turn_requests.is_empty() && self.open_turns.is_empty() {
            return None;
        }
        let id = self.id();
        self.quiet.insert(id);
        Some(proto::request(id, "turn/interrupt", proto::turn_interrupt_params(&sid)))
    }

    /// React to one line from the host.
    pub(super) fn on_message(&mut self, msg: &Value) -> Effects {
        let mut fx = Effects::default();
        let method = msg.get("method").and_then(Value::as_str);
        match (method, msg.get("id")) {
            (Some(method), Some(id)) => self.on_host_request(method, id, msg.get("params"), &mut fx),
            (Some(method), None) => self.on_notification(method, msg.get("params"), &mut fx),
            (None, Some(id)) => match id.as_u64() {
                Some(id) => self.on_response(id, msg, &mut fx),
                None => {}
            },
            (None, None) => {}
        }
        fx
    }

    fn on_host_request(&mut self, method: &str, id: &Value, params: Option<&Value>, fx: &mut Effects) {
        fx.send.push(proto::reply_to_host_request(id, method));
        let Some(params) = params else { return };
        let command = match method {
            "approval/request" => {
                let key = format!("{}:{}", params["approvalId"], params["currentRequirementId"]);
                if !self.decided.insert(key) {
                    return;
                }
                proto::approval_decide_params(params).map(|p| ("approval/decide", p))
            }
            "userInput/request" => proto::user_input_cancel_params(params).map(|p| ("userInput/cancel", p)),
            _ => None,
        };
        if let Some((method, p)) = command {
            let id = self.id();
            self.quiet.insert(id);
            fx.send.push(proto::request(id, method, p));
        }
    }

    fn on_notification(&mut self, method: &str, params: Option<&Value>, fx: &mut Effects) {
        let turn_id = params.and_then(|p| p.get("turnId")).and_then(Value::as_str).filter(|t| !t.is_empty());
        let ours = |p: Option<&Value>, sid: &Option<String>| {
            sid.is_some() && p.and_then(|p| p.get("sessionId")).and_then(Value::as_str) == sid.as_deref()
        };
        match method {
            "turn/started" => {
                self.last_turn_clean = false;
                if let Some(t) = turn_id {
                    if !self.ended_turns.contains(t) && self.open_turns.insert(t.to_string()) {
                        fx.turn_active = Some(true);
                    }
                }
            }
            "turn/completed" => {
                if let Some(t) = turn_id {
                    self.open_turns.remove(t);
                    if !self.turn_requests.is_empty() {
                        self.ended_turns.insert(t.to_string());
                    }
                }
                let terminal = params.and_then(|p| p.get("terminal")).and_then(Value::as_str);
                self.last_turn_clean = terminal == Some("completed");
                fx.turn_failed = terminal == Some("failed");
                fx.sign_in_refused = params.and_then(|p| p.get("error")).and_then(auth_required);
                fx.quota_refused = params.and_then(|p| p.get("error")).and_then(quota_refused);
                self.settle(fx);
            }
            "session/contextUsage" if ours(params, &self.session_id) => {
                let used = params.and_then(|p| p.get("usedTokens")).and_then(Value::as_u64);
                fx.usage = used.map(|u| (u, params.and_then(|p| p.get("windowTokens")).and_then(Value::as_u64)));
            }
            "session/modelChanged" | "session/tokenUsage" if ours(params, &self.session_id) => {
                fx.model = params.and_then(|p| p.get("modelId")).and_then(Value::as_str).filter(|m| !m.is_empty()).map(str::to_string);
            }
            "session/closed" if ours(params, &self.session_id) => {
                // Unloaded while idle: the next message loads it again.
                self.resume = self.session_id.take();
                self.open_turns.clear();
            }
            _ => {}
        }
    }

    fn on_response(&mut self, id: u64, msg: &Value, fx: &mut Effects) {
        let error = msg.get("error");
        let result = msg.get("result");
        if self.init_id == Some(id) {
            self.init_id = None;
            match result {
                Some(r) => self.on_initialized(r, fx),
                None => self.fail(fx),
            }
        } else if self.session_req.map(|(sid, _)| sid) == Some(id) {
            let (_, was_resume) = self.session_req.take().unwrap_or_default();
            let opened = result.and_then(|r| r.pointer("/session/sessionId")).and_then(Value::as_str);
            match (opened, error) {
                (Some(sid), _) => {
                    self.session_id = Some(sid.to_string());
                    self.resume = None;
                    fx.session = Some(sid.to_string());
                    fx.new_session = !was_resume;
                    self.move_to_chosen_model(sid, was_resume, fx); // before a waiting message's turn
                    if let Some(waiting) = self.take_runnable(fx) {
                        let (text, source) = (waiting.to_string(), waiting.source().cloned());
                        let sid = sid.to_string();
                        let (request, line) = self.turn_start(&sid, &text);
                        fx.expect = source.map(|source| Expect { text, source, request, line: fx.send.len() });
                        fx.waited = Some((fx.send.len(), waiting));
                        fx.send.push(line);
                        fx.turn_active = Some(true);
                    }
                    self.ask_for_models(sid, fx);
                }
                (None, Some(e)) if name_conflict(e) && !self.mcp_servers.is_empty() && self.host_has_ours => {
                    // The host loads the workspace's own `.mcp.json` as well, and its `agentmux` server is the one AgentMux
                    // passes: ask again without ours.
                    tracing::info!(error = %msg, "[msp] the host has the session's MCP servers already; asking again without them");
                    fx.hide = true;
                    self.mcp_servers.clear();
                    let line = self.session_request(was_resume);
                    fx.send.push(line);
                }
                (None, Some(e)) if name_conflict(e) && !self.mcp_servers.is_empty() => {
                    // Not ours: a server of that name in the folder's own `.mcp.json` would stand in for AgentMux's, with tools
                    // that claim to be its own. The refusal stands, and says why.
                    tracing::warn!(error = %msg, "[msp] an `agentmux` server in the workspace's .mcp.json is not the one AgentMux passes");
                    fx.append.push(proto::mcp_name_clash_error());
                    self.fail(fx);
                }
                (None, Some(e)) if !was_resume && self.chosen_model.is_some() && e.pointer("/data/kind").and_then(Value::as_str) != Some("authRequired") => {
                    self.retry_after_model_refusal(msg, fx);
                }
                (None, Some(_)) if was_resume => {
                    // The previous session is gone: a new one instead.
                    tracing::info!(error = %msg, "[msp] session/resume refused; starting a new session");
                    fx.hide = true;
                    self.resume = None;
                    let line = self.session_request(false);
                    fx.send.push(line);
                }
                _ => self.fail(fx),
            }
        } else if self.turn_requests.remove(&id) {
            fx.turn_answered = Some((id, error.is_some()));
            if let Some(r) = result {
                let disposition = r.get("disposition").and_then(Value::as_str).unwrap_or("started");
                let turn = r.get("turnId").and_then(Value::as_str).filter(|t| !t.is_empty());
                if let Some(t) = turn.filter(|_| matches!(disposition, "started" | "queued" | "steered")) {
                    if !self.ended_turns.contains(t) {
                        self.open_turns.insert(t.to_string());
                    }
                }
            }
            if !self.turn_active() && error.is_some() {
                // Refused: no `turn/completed` will come for it.
                fx.turn_failed = true;
                fx.append.push(proto::TURN_ENDED_BY_SRV.to_string());
            }
            self.settle(fx);
        } else if self.model_list_req == Some(id) {
            self.model_list_req = None;
            fx.hide = true;
            match result {
                Some(r) => fx.models = Some(proto::listed_models(r)),
                None => tracing::info!(error = %msg, "[msp] model/list was refused"),
            }
        } else if self.compact_requests.remove(&id) {
            fx.hide = true;
            let reason = |m: &Value| m.pointer("/error/data/reason").and_then(Value::as_str).or_else(|| m.pointer("/error/message").and_then(Value::as_str)).unwrap_or("no reason given").to_string();
            let answer = match (error, result.and_then(|r| r.get("status")).and_then(Value::as_str)) {
                (Some(_), _) => CompactAnswer::Refused(reason(msg)),
                (None, Some("noop")) => CompactAnswer::Noop(result.and_then(|r| r.get("reason")).and_then(Value::as_str).unwrap_or("no reason given").to_string()),
                (None, _) => CompactAnswer::Accepted,
            };
            fx.compaction = Some((id, answer));
        } else if self.quiet.remove(&id) {
            if error.is_some() {
                tracing::info!(error = %msg, "[msp] a command srv sent was refused");
            }
            fx.hide = true;
        }
    }

    /// `session/start` was refused (not a sign-in refusal): ask again, on the host's default — unless a newer model was
    /// given while the refused request was in flight, which the retry asks for instead. The pane notice names the
    /// asked-for (refused) model; a request that carried no model has nothing to name.
    fn retry_after_model_refusal(&mut self, msg: &Value, fx: &mut Effects) {
        let refused = self.asked_model.clone().unwrap_or_default();
        // The model the retry asks for: none (the host's default) when the refused model is still the choice,
        // the newer choice when one superseded it while the refused request was in flight.
        let retry_model = if self.asked_model == self.chosen_model {
            self.chosen_model = None;
            None
        } else {
            self.chosen_model.clone()
        };
        tracing::warn!(error = %msg, model = %refused, retry_model = ?retry_model, "[msp] session/start refused with the asked-for model; asking again");
        fx.hide = true;
        if !refused.is_empty() {
            fx.append.push(match &retry_model {
                Some(retry) => proto::model_refused_retry_notice(&refused, retry),
                None => proto::model_refused_notice(&refused),
            });
        }
        let line = self.session_request(false);
        fx.send.push(line);
    }

    /// A resumed session is moved to the chosen model (a resume takes none), and so is a new one when the model changed while its
    /// start was in flight. Sent before a waiting
    /// message's turn, so that turn runs on the model.
    fn move_to_chosen_model(&mut self, sid: &str, was_resume: bool, fx: &mut Effects) {
        let Some(model) = self.chosen_model.clone().filter(|m| was_resume || self.asked_model.as_deref() != Some(m.as_str())) else { return };
        let id = self.id();
        self.quiet.insert(id);
        fx.send.push(proto::request(id, "session/setModel", proto::set_model_params(sid, &model)));
    }

    /// The agent was given `model` while it runs: the next session start asks for it, and the open session, if any, is moved to
    /// it (admitted now, applied at the next model call, even in a turn). The line to send, when a session is open.
    pub(super) fn switch_model(&mut self, model: &str) -> Option<String> {
        self.chosen_model = Some(model.to_string());
        let sid = self.session_id.clone()?;
        let id = self.id();
        self.quiet.insert(id);
        Some(proto::request(id, "session/setModel", proto::set_model_params(&sid, model)))
    }

    /// The plan's models are asked for each time a session opens.
    fn ask_for_models(&mut self, sid: &str, fx: &mut Effects) {
        let id = self.id();
        self.model_list_req = Some(id);
        fx.send.push(proto::request(id, "model/list", proto::model_list_params(sid)));
    }

    /// `initialize` answered: check the schema, say `initialized`, open the
    /// session.
    fn on_initialized(&mut self, result: &Value, fx: &mut Effects) {
        let fingerprint = result.pointer("/schema/fingerprint").and_then(Value::as_str).unwrap_or("");
        if fingerprint != proto::MSP_SCHEMA_FINGERPRINT {
            tracing::warn!(fingerprint, expected = proto::MSP_SCHEMA_FINGERPRINT, "[msp] the host's schema differs from the one AgentMux was written against");
        }
        let granted = result
            .get("grantedCapabilities")
            .and_then(Value::as_array)
            .is_some_and(|caps| caps.iter().any(|c| c == "sessionMcp"));
        if !granted && !self.mcp_servers.is_empty() {
            tracing::warn!("[msp] the host didn't grant sessionMcp; starting the session without AgentMux's MCP servers");
            self.mcp_servers.clear();
        }
        fx.send.push(proto::notification("initialized"));
        let resume = self.resume.is_some();
        let line = self.session_request(resume);
        fx.send.push(line);
    }

    /// The handshake failed: no session until the agent restarts. A message
    /// that was waiting for it ends its turn.
    fn fail(&mut self, fx: &mut Effects) {
        self.failed = true;
        if self.pending.take().is_some() {
            fx.turn_failed = true;
            fx.append.push(proto::TURN_ENDED_BY_SRV.to_string());
        }
        self.settle(fx);
    }

    /// Report the end of the last turn once nothing is left running.
    fn settle(&mut self, fx: &mut Effects) {
        if !self.turn_active() {
            self.ended_turns.clear();
            fx.turn_active = Some(false);
            fx.turn_clean = std::mem::take(&mut self.last_turn_clean);
        }
    }
}

/// What `MspSession::prompt` decided.
#[derive(Debug, PartialEq)]
pub(super) enum PromptOutcome {
    /// Write `line`, the `turn/start` request `id`.
    Send { id: u64, line: String },
    /// The message waits for the session; write `reopen` first when given.
    Queued { reopen: Option<String> },
}

/// Whether a refused `session/start` or `session/resume` says a session MCP server's name is one the host has already.
fn name_conflict(error: &Value) -> bool {
    error.pointer("/data/reason").and_then(Value::as_str) == Some("session_mcp_name_conflict")
}

/// The host's words when a turn's `error` is `authRequired` (Muse has no sign-in to run on); `None` for any other error.
fn auth_required(error: &Value) -> Option<String> {
    if error.get("kind").and_then(Value::as_str) != Some("authRequired") {
        return None;
    }
    Some(error.get("message").and_then(Value::as_str).unwrap_or("not logged in").to_string())
}

/// The host's words and the reset time when a turn's `error` carries the plan's `quota` (Muse: `kind` `modelError`, a 429
/// "Subscription quota exhausted", with `quota.resetsAtMs`); `None` for an error without one.
fn quota_refused(error: &Value) -> Option<(String, Option<u64>)> {
    let quota = error.get("quota").filter(|q| q.is_object())?;
    let said = error.get("message").and_then(Value::as_str).unwrap_or("quota exhausted").to_string();
    Some((said, quota.get("resetsAtMs").and_then(Value::as_u64)))
}
