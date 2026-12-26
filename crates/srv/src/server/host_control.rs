// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! What a headless server's registered external host asks of srv besides
//! vouching for a connection: whether the workspace is in use, a graceful shutdown, and the notice that it
//! is going to stop.
//!
//! These are host routes, never RPCs: an RPC is a command an agent can call, and these must not be. Every
//! agent on the machine holds the instance key, so the key does not open them. Each call is signed by the
//! registered host (`external_host::Host::check_call`), for this workspace, over its operation and
//! arguments, and answers 404 when no host is registered, so a desktop or a plain headless srv has none of
//! these routes.
//!
//! - `POST /api/v1/host/activity`: `{ busy, agentsWorking, lastOutputAt, holdCeilingMs, heldBy, keepRunning }`;
//!   `keepRunning` is the last thing an agent asked for (`app_api::workspace_stop`), for the host to honour or not.
//!   Recent output, an in-flight turn, a running command, and what an agent left running in the background count
//!   as busy; silent work is bounded by the four-hour ceiling so a stuck pane cannot keep a workspace up for ever.
//! - `POST /api/v1/host/shutdown`: srv's own graceful teardown (the one SIGTERM runs: interrupt turns, save
//!   final state) and the answer when it is done, within the deadline given.
//! - `POST /api/v1/host/notice`: the stop time and why, as the fixed reason ids `person`, `timer`, `credit`
//!   and `cap`, never text: srv builds the phrase the page and the agents are shown, so nothing a person or an
//!   agent wrote can cross. `stopAt` and `reason` both null cancel it.

use std::sync::Mutex;
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::json;

use super::external_host::{host, Refusal};
use super::AppState;
use crate::backend::background_set;
use crate::backend::blockcontroller::{get_all_controllers, shell::ShellController, STATUS_RUNNING};
use crate::backend::shutdown_events::WorkspaceStopView;

/// A turn or a pane process with recent output counts as working for this long.
pub(crate) const ACTIVE_WINDOW_MS: i64 = 10 * 60 * 1000;
/// The maximum age of silent work that may keep an external workspace alive.
pub(crate) const HOLD_CEILING_MS: i64 = 4 * 60 * 60 * 1000;
/// The longest graceful shutdown a caller may ask for.
const MAX_DEADLINE_SECS: u64 = 120;
/// The furthest ahead a stop may be set.
const MAX_AHEAD_MS: u64 = 7 * 24 * 60 * 60 * 1000;
/// How far in the past a stop time may be before it is refused (clock skew between host and srv).
const SKEW_MS: u64 = 60 * 1000;
/// The held-note key: a newer stop notice replaces an older one still waiting for an agent's next turn.
const NOTE_KEY: &str = "workspace-stop";
/// The last reminder to the agents, this long before the stop.
const REMIND_BEFORE_MS: u64 = 60 * 1000;

fn current_ms() -> u64 {
    agentmux_common::time::now_ms_u64()
}

fn refused((status, error): Refusal) -> Response {
    (status, Json(json!({ "ok": false, "error": error }))).into_response()
}

/// What one pane's controller says, for the activity answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Seen {
    pub turn_active: bool,
    pub last_output_ms: Option<i64>,
    pub turn_started_ms: Option<i64>,
    pub command_started_ms: Option<i64>,
    /// When the newest thing the pane's agent left running in the background started (`newest_start`).
    pub background_started_ms: Option<i64>,
}

/// When the newest of a pane's background work started. One with no known start holds nothing: the ceiling could
/// never end it. A process tree counts only in an agent's pane (`agents_pane`): a terminal's root is a shell, so a
/// program a person left open there (an editor, a pager) is a tree too, and is not an agent's background job. A
/// declared background shell is an agent's wherever it is.
pub(crate) fn newest_start(items: &[background_set::Item], agents_pane: bool) -> Option<i64> {
    items
        .iter()
        .filter(|i| i.started_at_ms > 0 && (agents_pane || i.kind == background_set::Kind::Shell))
        .map(|i| i.started_at_ms as i64)
        .max()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Activity {
    pub busy: bool,
    pub agents_working: usize,
    pub last_output_at: Option<i64>,
    pub held_by: Vec<&'static str>,
}

/// The workspace's activity from its running panes. Recent output keeps a pane busy for `ACTIVE_WINDOW_MS`.
/// An in-flight turn with no output yet and a running command are held for `HOLD_CEILING_MS`, measured from
/// the later of their start and last output. An in-flight turn whose output went stale still observes the
/// existing ten-minute stuck-turn guard. Background work is held for `HOLD_CEILING_MS` from the newest start.
pub(crate) fn summarize(running: &[Seen], now_ms: i64) -> Activity {
    let recent = |s: &Seen| s.last_output_ms.is_some_and(|t| now_ms - t <= ACTIVE_WINDOW_MS);
    let within_ceiling = |started: Option<i64>, last_output: Option<i64>| {
        started
            .into_iter()
            .chain(last_output)
            .max()
            .is_some_and(|t| now_ms.saturating_sub(t) <= HOLD_CEILING_MS)
    };
    let turn_counts = |s: &Seen| {
        s.turn_active
            && (recent(s)
                || s.turn_started_ms.is_some_and(|started| {
                    now_ms.saturating_sub(started) <= HOLD_CEILING_MS
                        && s.last_output_ms.is_none_or(|output| output < started)
                }))
    };
    let command_counts = |s: &Seen| {
        s.command_started_ms.is_some()
            && within_ceiling(s.command_started_ms, s.last_output_ms)
    };
    let background_counts = |s: &Seen| s.background_started_ms.is_some_and(|t| now_ms.saturating_sub(t) <= HOLD_CEILING_MS);
    let agents_working = running.iter().filter(|s| turn_counts(s)).count();
    let mut held_by = Vec::new();
    if running.iter().any(turn_counts) {
        held_by.push("turn");
    }
    if running.iter().any(command_counts) {
        held_by.push("command");
    }
    if running.iter().any(background_counts) {
        held_by.push("background work");
    }
    if running.iter().any(recent) {
        held_by.push("recent output");
    }
    Activity {
        busy: !held_by.is_empty(),
        agents_working,
        last_output_at: running.iter().filter_map(|s| s.last_output_ms).max(),
        held_by,
    }
}

fn running_panes(now_ms: i64) -> Vec<Seen> {
    let registry = crate::backend::process_tracker::registry::global();
    get_all_controllers()
        .iter()
        .filter_map(|(block_id, ctrl)| {
            let agents_pane = registry.as_ref().is_some_and(|r| r.is_agent_block(block_id));
            let background_started_ms = newest_start(&background_set::for_block(block_id, now_ms as u64), agents_pane);
            let status = ctrl.get_runtime_status();
            if status.shellprocstatus != STATUS_RUNNING {
                // Nothing of the pane's own runs, but what its agent left in the background may.
                return background_started_ms.map(|started| Seen {
                    turn_active: false,
                    last_output_ms: None,
                    turn_started_ms: None,
                    command_started_ms: None,
                    background_started_ms: Some(started),
                });
            }
            let last_output_ms = match ctrl.as_any().downcast_ref::<ShellController>() {
                Some(shell) => shell.last_output_secs_ago().map(|secs| now_ms - secs as i64 * 1000),
                None => ctrl.last_output_ms(),
            };
            let turn_started_ms = ctrl
                .turn_tracker()
                .and_then(|tracker| tracker.pass_started_ms());
            let command_started_ms = (ctrl.controller_type() == crate::backend::blockcontroller::BLOCK_CONTROLLER_CMD)
                .then_some(status.spawn_ts_ms)
                .flatten();
            Some(Seen { turn_active: status.turn_active, last_output_ms, turn_started_ms, command_started_ms, background_started_ms })
        })
        .collect()
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ActivityRequest {
    v: u32,
    workspace: String,
    issued_at: u64,
    sig: String,
}

/// `POST /api/v1/host/activity`.
pub(crate) async fn handle_activity(Json(req): Json<ActivityRequest>) -> Response {
    let Some(host) = host() else { return not_registered() };
    if req.v != 1 {
        return refused((StatusCode::BAD_REQUEST, "unsupported version"));
    }
    if let Err(r) = host.check_call("activity", &req.workspace, req.issued_at, "", &req.sig, agentmux_common::time::now_secs_u64()) {
        return refused(r);
    }
    let now = current_ms() as i64;
    // Off the async thread: each pane's background work is read from its process tracker and the store.
    let Ok(panes) = tokio::task::spawn_blocking(move || running_panes(now)).await else {
        // No answer is better than "idle": the host keeps what it last heard.
        return refused((StatusCode::INTERNAL_SERVER_ERROR, "the activity could not be read"));
    };
    let a = summarize(&panes, now);
    let keep = current().1.map(|k| json!({ "minutes": k.minutes, "by": k.by, "atMs": k.at_ms }));
    Json(json!({
        "ok": true,
        "busy": a.busy,
        "agentsWorking": a.agents_working,
        "lastOutputAt": a.last_output_at,
        "holdCeilingMs": HOLD_CEILING_MS,
        "heldBy": a.held_by,
        "keepRunning": keep
    })).into_response()
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ShutdownRequest {
    v: u32,
    workspace: String,
    issued_at: u64,
    deadline_seconds: u64,
    sig: String,
}

/// `POST /api/v1/host/shutdown`: srv's graceful teardown, and the answer once it is done (`done: false` when the
/// deadline came first, with the teardown still running). Calling it again is harmless: what is closed is gone.
pub(crate) async fn handle_shutdown(State(state): State<AppState>, Json(req): Json<ShutdownRequest>) -> Response {
    let Some(host) = host() else { return not_registered() };
    if req.v != 1 || !(1..=MAX_DEADLINE_SECS).contains(&req.deadline_seconds) {
        return refused((StatusCode::BAD_REQUEST, "a field is not valid"));
    }
    let args = req.deadline_seconds.to_string();
    if let Err(r) = host.check_call("shutdown", &req.workspace, req.issued_at, &args, &req.sig, agentmux_common::time::now_secs_u64()) {
        return refused(r);
    }
    tracing::info!(deadline_seconds = req.deadline_seconds, "the external host asked for a graceful shutdown");
    // The teardown runs in a task of its own, so a deadline that passes first leaves it running (dropping the future
    // would cancel it at its next await and lose the state it has yet to record): only the wait for it is cut short.
    let mut teardown = tokio::spawn({
        let state = state.clone();
        async move { crate::sagas::agent_teardown::app_exit(&state).await }
    });
    match tokio::time::timeout(Duration::from_secs(req.deadline_seconds), &mut teardown).await {
        Ok(Ok(closed)) => Json(json!({ "ok": true, "done": true, "closed": closed })).into_response(),
        Ok(Err(e)) => {
            tracing::warn!("the graceful shutdown task ended abnormally: {e}");
            refused((StatusCode::INTERNAL_SERVER_ERROR, "the shutdown did not complete"))
        }
        Err(_) => Json(json!({ "ok": true, "done": false })).into_response(),
    }
}

/// Why a workspace is going to stop: the only reasons srv will say, as ids.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reason {
    Person,
    Timer { idle_minutes: u32 },
    Work { idle_minutes: u32 },
    Credit,
    Cap,
}

impl Reason {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Reason::Person => "person",
            Reason::Timer { .. } => "timer",
            Reason::Work { .. } => "work",
            Reason::Credit => "credit",
            Reason::Cap => "cap",
        }
    }

    /// The reason as a person and an agent are told it.
    pub(crate) fn phrase(self) -> String {
        match self {
            Reason::Person => "you asked".to_string(),
            Reason::Timer { idle_minutes } => format!("nothing has happened for {idle_minutes} minutes"),
            Reason::Work { idle_minutes } => format!(
                "Work is still running, so this workspace is staying up. It will stop {idle_minutes} minutes after the work ends, or after 4 hours of the same work."
            ),
            Reason::Credit => "your credit ran out".to_string(),
            Reason::Cap => "a daily cap was reached".to_string(),
        }
    }
}

/// A notice as srv holds it: the stop time and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stop {
    pub at_ms: u64,
    pub reason: Reason,
}

/// What the host sent, checked: a stop, or its cancelling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Notice {
    Set(Stop),
    Clear,
}

/// The notice in a request, or why it is refused. A stop needs both a time and a reason id; neither cancels.
/// A work hold has no stop time; `idleMinutes` goes with `timer` and `work`.
pub(crate) fn parse_notice(stop_at: Option<u64>, reason: Option<&str>, idle_minutes: Option<u32>, now_ms: u64) -> Result<Notice, &'static str> {
    if reason == Some("work") {
        if stop_at.is_some() {
            return Err("a hold has no stop time");
        }
        return match idle_minutes {
            Some(m) if (1..=1440).contains(&m) => Ok(Notice::Set(Stop { at_ms: 0, reason: Reason::Work { idle_minutes: m } })),
            _ => Err("a work hold needs idleMinutes between 1 and 1440"),
        };
    }
    let (Some(at_ms), Some(reason)) = (stop_at, reason) else {
        return match (stop_at, reason, idle_minutes) {
            (None, None, None) => Ok(Notice::Clear),
            _ => Err("a stop needs both a time and a reason"),
        };
    };
    if at_ms.saturating_add(SKEW_MS) < now_ms || at_ms > now_ms.saturating_add(MAX_AHEAD_MS) {
        return Err("the stop time is not within a week ahead");
    }
    let reason = match (reason, idle_minutes) {
        ("timer", Some(m)) if (1..=1440).contains(&m) => Reason::Timer { idle_minutes: m },
        ("timer", _) => return Err("a timer stop needs idleMinutes between 1 and 1440"),
        (_, Some(_)) => return Err("idleMinutes goes only with a timer stop or work hold"),
        ("person", None) => Reason::Person,
        ("credit", None) => Reason::Credit,
        ("cap", None) => Reason::Cap,
        _ => return Err("the reason is not one of person, timer, credit, cap, work"),
    };
    Ok(Notice::Set(Stop { at_ms, reason }))
}

/// What to do with a notice, given the one held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plan {
    /// The same as held (or nothing to cancel): nothing is said again.
    Nothing,
    Announce(Stop),
    Cancel,
}

pub(crate) fn plan(held: Option<Stop>, notice: Notice) -> Plan {
    match (held, notice) {
        (Some(h), Notice::Set(s)) if h == s => Plan::Nothing,
        (_, Notice::Set(s)) => Plan::Announce(s),
        (Some(_), Notice::Clear) => Plan::Cancel,
        (None, Notice::Clear) => Plan::Nothing,
    }
}

/// `HH:MM UTC` of a unix-ms time.
pub(crate) fn clock(at_ms: u64) -> String {
    let secs = at_ms / 1000;
    format!("{:02}:{:02} UTC", (secs / 3600) % 24, (secs / 60) % 60)
}

/// The note every agent is given when a stop is set.
pub(crate) fn stop_note(stop: Stop) -> String {
    format!("This workspace stops at {} because {}. Your conversation is saved.", clock(stop.at_ms), stop.reason.phrase())
}

/// The last reminder, sent a minute before.
pub(crate) fn remind_note(stop: Stop) -> String {
    format!("This workspace stops in about a minute, at {}, because {}. Your conversation is saved.", clock(stop.at_ms), stop.reason.phrase())
}

/// The note when a stop is cancelled.
pub(crate) const CANCEL_NOTE: &str = "The workspace's stop was cancelled; it keeps running.";

/// What an agent has asked for: the stop pushed back by `minutes`, recorded as the agent that asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KeepRunning {
    pub minutes: u32,
    pub by: String,
    pub at_ms: u64,
}

/// The most an agent may ask to push a stop back at a time.
pub(crate) const MAX_KEEP_MINUTES: u32 = 240;

/// Why a keep-running request was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeepRefusal {
    Minutes,
    NoStop,
}

impl KeepRefusal {
    pub(crate) fn message(self) -> &'static str {
        match self {
            KeepRefusal::Minutes => "minutes is a whole number from 1 to 240",
            KeepRefusal::NoStop => "the workspace has no stop pending, so there is nothing to put back",
        }
    }
}

/// The notice srv holds, what an agent has asked for since, and a counter that tells a reminder task whether
/// it is still the current one.
#[derive(Debug, Default)]
pub(crate) struct Held {
    stop: Option<Stop>,
    keep: Option<KeepRunning>,
    generation: u64,
}

impl Held {
    /// Take a notice in. `None` when there was nothing to do (the same stop again, or a cancel with none held). The
    /// flags identify a work hold being cleared, or a real stop being replaced by a work hold.
    fn take(&mut self, notice: Notice) -> Option<(Plan, u64, bool, bool)> {
        let cancelled_work = matches!((self.stop, notice), (Some(Stop { reason: Reason::Work { .. }, .. }), Notice::Clear));
        let replaced_stop_with_work = matches!(
            (self.stop, notice),
            (Some(Stop { reason, .. }), Notice::Set(Stop { reason: Reason::Work { .. }, .. }))
                if !matches!(reason, Reason::Work { .. })
        );
        let what = plan(self.stop, notice);
        match what {
            Plan::Nothing => return None,
            Plan::Announce(s) => self.stop = Some(s),
            Plan::Cancel => self.stop = None,
        }
        self.keep = None;
        self.generation += 1;
        Some((what, self.generation, cancelled_work, replaced_stop_with_work))
    }

    /// An agent asks for the stop to be pushed back: only while one is pending, and by 1 to 240 minutes. srv records
    /// the request and tells the host with its next activity answer; whether to honour it is the host's.
    pub(crate) fn ask_keep_running(&mut self, minutes: u32, by: &str, at_ms: u64) -> Result<KeepRunning, KeepRefusal> {
        if !(1..=MAX_KEEP_MINUTES).contains(&minutes) {
            return Err(KeepRefusal::Minutes);
        }
        if self.stop.is_none() || self.stop.is_some_and(|s| matches!(s.reason, Reason::Work { .. })) {
            return Err(KeepRefusal::NoStop);
        }
        let keep = KeepRunning { minutes, by: by.to_string(), at_ms };
        self.keep = Some(keep.clone());
        Ok(keep)
    }
}

static HELD: Mutex<Held> = Mutex::new(Held { stop: None, keep: None, generation: 0 });

fn held() -> std::sync::MutexGuard<'static, Held> {
    HELD.lock().unwrap_or_else(|e| e.into_inner())
}

/// The stop srv holds now, and what an agent has asked for since.
pub(crate) fn current() -> (Option<Stop>, Option<KeepRunning>) {
    let h = held();
    (h.stop, h.keep.clone())
}

/// An agent asks to push the stop back (`Held::ask_keep_running`).
pub(crate) fn ask_keep_running(minutes: u32, by: &str) -> Result<KeepRunning, KeepRefusal> {
    held().ask_keep_running(minutes, by, current_ms())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NoticeRequest {
    v: u32,
    workspace: String,
    issued_at: u64,
    stop_at: Option<u64>,
    reason: Option<String>,
    idle_minutes: Option<u32>,
    sig: String,
}

fn text_of(v: Option<impl ToString>) -> String {
    v.map_or_else(|| "-".to_string(), |x| x.to_string())
}

fn tell_agents(state: &AppState, text: &str) {
    for agent in crate::backend::reactive::get_global_handler().list_agents() {
        if let Err(e) = state.reactive_handler.hold_system_note(&agent.agent_id, NOTE_KEY, text) {
            tracing::debug!(agent = %agent.agent_id, "workspace stop note not held: {e}");
        }
    }
}

fn publish(state: &AppState, view: &WorkspaceStopView) {
    state.broker.publish_event::<crate::backend::mps_events::WorkspaceStop>(view, vec![], 1);
}

/// `POST /api/v1/host/notice`.
pub(crate) async fn handle_notice(State(state): State<AppState>, Json(req): Json<NoticeRequest>) -> Response {
    let Some(host) = host() else { return not_registered() };
    if req.v != 1 {
        return refused((StatusCode::BAD_REQUEST, "unsupported version"));
    }
    // Signed as `<stopAt>,<reason>,<idleMinutes>`, `-` for a null (a cancel is `-,-,-`).
    let args = format!("{},{},{}", text_of(req.stop_at), text_of(req.reason.as_deref()), text_of(req.idle_minutes));
    if let Err(r) = host.check_call("notice", &req.workspace, req.issued_at, &args, &req.sig, agentmux_common::time::now_secs_u64()) {
        return refused(r);
    }
    let notice = match parse_notice(req.stop_at, req.reason.as_deref(), req.idle_minutes, current_ms()) {
        Ok(n) => n,
        Err(why) => return refused((StatusCode::BAD_REQUEST, why)),
    };
    apply(&state, notice);
    Json(json!({ "ok": true })).into_response()
}

/// Hold the notice, show it, tell the agents, and remind them a minute before; or take it back.
fn apply(state: &AppState, notice: Notice) {
    let Some((what, generation, cancelled_work, replaced_stop_with_work)) = held().take(notice) else { return };
    match what {
        Plan::Announce(stop) => {
            tracing::info!(reason = stop.reason.id(), stop_at_ms = stop.at_ms, "the external host set a workspace stop");
            publish(state, &WorkspaceStopView {
                status: "pending",
                stop_at_ms: stop.at_ms as i64,
                idle_minutes: match stop.reason { Reason::Timer { idle_minutes } | Reason::Work { idle_minutes } => idle_minutes, _ => 0 },
                reason_id: stop.reason.id().to_string(),
                reason: stop.reason.phrase(),
            });
            if !matches!(stop.reason, Reason::Work { .. }) {
                tell_agents(state, &stop_note(stop));
                remind_later(state.clone(), stop, generation);
            } else if replaced_stop_with_work {
                tell_agents(state, CANCEL_NOTE);
            }
        }
        Plan::Cancel => {
            tracing::info!("the external host cancelled the workspace stop");
            publish(state, &WorkspaceStopView { status: "cleared", stop_at_ms: 0, idle_minutes: 0, reason_id: String::new(), reason: String::new() });
            if !cancelled_work {
                tell_agents(state, CANCEL_NOTE);
            }
        }
        Plan::Nothing => {}
    }
}

/// A minute before the stop, if it is still the stop that is held, the agents are reminded.
fn remind_later(state: AppState, stop: Stop, generation: u64) {
    let wait = stop.at_ms.saturating_sub(REMIND_BEFORE_MS).saturating_sub(current_ms());
    if wait == 0 {
        return;
    }
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(wait)).await;
        if held().generation == generation {
            tell_agents(&state, &remind_note(stop));
        }
    });
}

fn not_registered() -> Response {
    refused((StatusCode::NOT_FOUND, "no external host is registered"))
}

#[cfg(test)]
#[path = "host_control_tests.rs"]
mod tests;
