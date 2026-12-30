// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The countdown for an approved sensitive request
//! (`SPEC_SUPER_AGENT_2026_10_25.md` §5), beside `pending_shutdown`'s window for
//! stops and closes. `open` starts the clock; the person can veto it, or approve
//! it now to skip the wait. No click is needed to let it proceed: at the deadline
//! the operation runs as the super agent's approved act on behalf of the
//! requester, through the runner registered for its operation. Each operation's
//! own code path runs unchanged, so no new power is added; only who may trigger
//! it changes.
//!
//! A veto or an approve-now is the person's, and only the person's: the RPC
//! below accepts them only from the proven AgentMux window (`operator_only`),
//! never from an agent. The banner, toast and chime that tell the person arrive
//! with the next steps of the spec's §9; the events here carry what they show.
//!
//! When the countdown began and when it ends are part of the request's record,
//! sealed with the rest of it. What is kept here can only say no: an operation
//! runs if this process is still counting for it and its record says it was
//! approved. So a veto holds from the moment it is given, also when it can't be
//! written yet. Until it is written every window shows it as being recorded, and
//! nobody else hears of it: if AgentMux stopped first, the request could come back.
//!
//! A request that AgentMux asks again after a restart counts down only once a
//! window of the person's is open ([`open_when_seen`]): no answer lets it go
//! ahead, so there must be somebody who could have said no.
//!
//! The `Sensitive` routes start a countdown when the super agent approves. The
//! runners, the code that does each operation, arrive with the later steps of
//! that spec's §9; an operation with none is not approved.
#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::backend::countdown;
pub use crate::backend::prompt_events::{SensitiveClearedEvent, SensitiveView, EVENT_SENSITIVE_CLEARED, EVENT_SENSITIVE_PENDING};
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::sensitive_ops;
use crate::backend::sensitive_requests::{self as requests, End, Request, Status};
use crate::server::app_api::desktop_group::Settled;
use crate::server::AppState;
use agentmux_common::time::now_ms;

/// The person's veto or approve-now of a countdown.
pub const COMMAND_SENSITIVE_DECIDE: &str = "sensitive.decide";
/// The person saw that AgentMux can't say whether a request happened.
pub const COMMAND_SENSITIVE_SEEN: &str = "sensitive.seen";
/// A settled window stays answerable this long, then is dropped.
const KEEP_FINISHED_MS: i64 = 10 * 60 * 1000;
/// How many of each event are kept for a window that opens mid-countdown: more than the
/// countdowns that can overlap in the longest wait.
const REPLAY_EVENTS: usize = 32;

/// Data for `sensitive.decide`: the countdown's `request_id` (from `sensitive:pending`).
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandSensitiveDecideData {
    pub request_id: String,
    #[ts(type = r#""veto" | "approve_now""#)]
    pub decision: String,
}

/// How the person's decision came out: `too_late` when the countdown had begun or ended.
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SensitiveDecideResult {
    #[ts(type = r#""vetoed" | "approved_now" | "too_late""#)]
    pub outcome: String,
}

/// Data for `sensitive.seen`: the note's `request_id` (from `sensitive:unknown`).
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandSensitiveSeenData {
    pub request_id: String,
}

struct Entry {
    /// From the request's record as the countdown began. Only its status and error change.
    view: SensitiveView,
    wake: Arc<tokio::sync::Notify>,
    /// The person approved it now: run without waiting out the window.
    now: bool,
    finished_at_ms: Option<i64>,
}

static ENTRIES: LazyLock<Mutex<HashMap<String, Entry>>> = LazyLock::new(Default::default);

fn entries() -> std::sync::MutexGuard<'static, HashMap<String, Entry>> {
    ENTRIES.lock().unwrap_or_else(|e| e.into_inner())
}

/// What runs an operation when its window runs out.
pub type RunFuture = Pin<Box<dyn Future<Output = Result<(), String>> + Send>>;
pub type Runner = Arc<dyn Fn(AppState, Request) -> RunFuture + Send + Sync>;

static RUNNERS: LazyLock<Mutex<HashMap<&'static str, Runner>>> = LazyLock::new(Default::default);

/// Say what runs `op` when its window runs out.
pub fn register_runner(op: &'static str, runner: Runner) {
    RUNNERS.lock().unwrap_or_else(|e| e.into_inner()).insert(op, runner);
}

/// Say what runs `op` unless something already says: how the real runners are registered, so
/// registering them again (each connection does) never replaces one a test put there.
pub fn register_default_runner(op: &'static str, runner: Runner) {
    RUNNERS.lock().unwrap_or_else(|e| e.into_inner()).entry(op).or_insert(runner);
}

/// Take back what `register_runner` said, for a test of an operation nothing runs.
#[cfg(test)]
pub fn unregister_runner(op: &str) {
    RUNNERS.lock().unwrap_or_else(|e| e.into_inner()).remove(op);
}

/// Whether something runs `op` when its window runs out.
pub fn has_runner(op: &str) -> bool {
    runner_for(op).is_some()
}

fn runner_for(op: &str) -> Option<Runner> {
    RUNNERS.lock().unwrap_or_else(|e| e.into_inner()).get(op).cloned()
}

pub fn status(request_id: &str) -> Option<SensitiveView> {
    entries().get(request_id).map(|e| e.view.clone())
}

/// `sensitive.decide` and `sensitive.seen`: only the AgentMux window, proven, may veto a countdown, approve it now, or answer
/// for the person that they saw a note. An agent's connection is refused whatever it holds.
pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    engine.register_typed(COMMAND_SENSITIVE_SEEN, move |cmd: CommandSensitiveSeenData, ctx| async move {
        ctx.operator_only("only the person can say that they saw this")?;
        crate::backend::sensitive_restart::seen(&cmd.request_id);
        Ok(())
    });
    let state = state.clone();
    engine.register_typed(COMMAND_SENSITIVE_DECIDE, move |cmd: CommandSensitiveDecideData, ctx| {
        let state = state.clone();
        async move {
            ctx.operator_only("only the person can veto or approve a sensitive request")?;
            let outcome = match cmd.decision.as_str() {
                // On a thread of its own: the veto can wait for another program that holds the database, and what shows it in
                // the windows meanwhile has to be sent.
                "veto" => tokio::task::spawn_blocking(move || veto(&state, &cmd.request_id)).await.map_err(|e| format!("the veto stopped unexpectedly: {e}"))?,
                "approve_now" => approve_now(&cmd.request_id),
                other => return Err(format!("INVALID_ARG: decision is 'veto' or 'approve_now', not '{}'", other.chars().take(20).collect::<String>())),
            };
            Ok(SensitiveDecideResult { outcome: outcome.to_string() })
        }
    });
}

/// The countdowns still running, for a window that opens during one.
pub fn pending() -> Vec<SensitiveView> {
    entries().values().filter(|e| e.view.status == "pending").map(|e| e.view.clone()).collect()
}

/// How often a countdown that waits for a window of the person's looks for one.
const SEEN_POLL: Duration = if cfg!(test) { Duration::from_millis(10) } else { Duration::from_secs(2) };

/// [`open`], except that a request asked again after a restart waits until a window of the person's is open. `None`: it waits,
/// and its countdown begins by itself then.
pub fn open_when_seen(state: &AppState, request: &Request, window: Duration) -> Result<Option<SensitiveView>, String> {
    open_when(state, request, window, crate::server::operator_proof::window_open_now)
}

fn open_when(state: &AppState, request: &Request, window: Duration, seen: fn() -> bool) -> Result<Option<SensitiveView>, String> {
    if request.restarts == 0 || seen() {
        return open(state, &request.id, window).map(Some);
    }
    tracing::info!(request_id = %request.id, "sensitive request: asked again after a restart; its countdown waits for an AgentMux window");
    let (state, id) = (state.clone(), request.id.clone());
    tokio::spawn(async move { open_once_seen(&state, &id, window, seen).await });
    Ok(None)
}

/// Wait for a window of the person's, then start the countdown. A request that is a day old by then ends instead.
async fn open_once_seen(state: &AppState, request_id: &str, window: Duration, seen: fn() -> bool) {
    loop {
        tokio::time::sleep(SEEN_POLL).await;
        let request = match requests::registry().look(request_id) {
            Ok(Some(r)) if r.status == Status::Pending => r,
            // Withdrawn, or no longer needed.
            Ok(_) => return,
            Err(e) => {
                tracing::warn!(request_id, error = %e, "sensitive request: its record could not be read; looking again");
                continue;
            }
        };
        if now_ms() - request.created_ms >= requests::ASKED_AGAIN_FOR_MS {
            return never_seen(state, &request);
        }
        if seen() {
            // One whose countdown can't be opened has ended, and its agents were told.
            if let Err(e) = open(state, request_id, window) {
                tracing::warn!(request_id, error = %e, "sensitive request: its countdown did not start");
            }
            return;
        }
    }
}

fn never_seen(state: &AppState, request: &Request) {
    const WHY: &str = "no AgentMux window was open to show it in";
    let actor = request.decided_by.as_deref().unwrap_or("no super agent");
    audit_step(state, actor, request, "sensitive.run", false, Some(WHY), "expired");
    let what = crate::backend::reactive::sanitize::quote_in_system_note(&request.summary);
    let note = format!("[AgentMux] Your request to {what} ended and was not done: {WHY}. Ask again if you still need it.");
    let say = move |r: &Request| {
        if matches!(r.status, Status::Expired | Status::Pending) {
            report(r, Settled::Ended, &note);
        }
    };
    if let Some(r) = end_request(&request.id, Status::Expired, say.clone()) {
        say(&r);
    }
}

/// Start the countdown for the approved request `request_id`, running `window`.
/// One already counting for the request is returned as it is: the clock never restarts. When it can't start, the request ends
/// and its agents are told, so none is left approved with nobody counting for it.
pub fn open(state: &AppState, request_id: &str, window: Duration) -> Result<SensitiveView, String> {
    let request = match requests::registry().look(request_id) {
        Ok(found) => found.ok_or_else(|| format!("no request {request_id}"))?,
        Err(e) => return status(request_id).ok_or_else(|| could_not_read(request_id, e)),
    };
    if request.status != Status::Pending {
        return Err(format!("request {request_id} has not been approved"));
    }
    if let Some(existing) = status(request_id) {
        return Ok(existing);
    }
    let (now, window_ms) = (now_ms(), window.as_millis() as i64);
    let request = match requests::registry().count_down(request_id, now, now + window_ms) {
        Ok(counting) => counting,
        Err(e) => return Err(could_not_count(request, e)),
    };
    let view = {
        let mut map = entries();
        map.retain(|_, e| e.finished_at_ms.is_none_or(|t| now - t < KEEP_FINISHED_MS));
        // Opened by somebody else just now: the clock is that one's.
        if let Some(existing) = map.get(request_id) {
            return Ok(existing.view.clone());
        }
        let view = SensitiveView {
            request_id: request.id.clone(),
            op: request.op.clone(),
            summary: request.said(),
            cancel_label: sensitive_ops::spec(&request.op).map_or("Veto", |o| o.cancel).to_string(),
            now_label: sensitive_ops::spec(&request.op).map_or("Approve now", |o| o.now).to_string(),
            requester: request.requester_slug.clone(),
            approver: request.decided_by.clone(),
            deadline_ms: request.deadline_ms.unwrap_or(now + window_ms),
            opened_ms: request.opened_ms.unwrap_or(now),
            status: "pending",
            error: None,
        };
        map.insert(
            request.id.clone(),
            Entry { view: view.clone(), wake: Arc::new(tokio::sync::Notify::new()), now: false, finished_at_ms: None },
        );
        view
    };
    state.broker.publish_event::<crate::backend::mps_events::SensitivePending>(&view, vec![], REPLAY_EVENTS);
    raise_toast(state, &view);
    let asking = announce(state, &request);
    tracing::info!(request_id, op = %view.op, requester = %view.requester, "sensitive request: the person has {} s to veto it", window.as_secs());

    let wake = entries().get(request_id).map(|e| e.wake.clone());
    let (state, v) = (state.clone(), view.clone());
    // A request asked again after a restart keeps the deadline it had, which can be past: its window is counted here.
    let until = (view.deadline_ms.max(0) as u64).max(agentmux_common::time::now_ms_u64() + window_ms.max(0) as u64);
    tokio::spawn(async move {
        if let Some(wake) = wake {
            countdown::wait_out(until, countdown::margin_for(window), wake.notified(), |to| extend(&state, &v.request_id, to as i64)).await;
        }
        // The countdown is over, however it ended.
        drop(asking);
        // Exactly one of the window running out and a veto wins.
        if !begin(&v.request_id) {
            return;
        }
        // A request withdrawn in the last moment is not run, and neither is one from before a restart whose agent is gone by now.
        let started = if request.restarts > 0 && !requests::registry().still_asked_for(&request) {
            Err("the agent that asked for it no longer exists".to_string())
        } else {
            requests::registry().start(&v.request_id)
        };
        let request = match started {
            Ok(started) => started,
            Err(e) => {
                could_not_start(&state, &v, request, e);
                return;
            }
        };
        cleared(&state, &v.request_id, "proceeding");
        let outcome = run(&state, request.clone()).await;
        let settled = match &outcome {
            Ok(()) => Settled::Allowed,
            Err(e) => Settled::Failed(e.clone()),
        };
        report(&request, settled, &ran_note(&request, &outcome));
        let (status, error, end) = match outcome {
            Ok(()) => ("done", None, Status::Done),
            Err(e) => ("failed", Some(e), Status::Failed),
        };
        end_request(&v.request_id, end, |_| {});
        set_status(&v.request_id, status, error.clone());
        audit(&state, &v, "sensitive.run", error.is_none(), error.as_deref(), status, Some(&request.facts));
    });
    Ok(view)
}

/// srv stood still through the end of the window: a new one starts, and the banner and the toast show it, so the veto
/// can still be pressed.
fn extend(state: &AppState, request_id: &str, deadline_ms: i64) {
    let view = {
        let mut map = entries();
        let Some(e) = map.get_mut(request_id).filter(|e| e.view.status == "pending") else { return };
        e.view.deadline_ms = deadline_ms;
        // Published under the lock, so a veto answered meanwhile is published after this, never before.
        state.broker.publish_event::<crate::backend::mps_events::SensitivePending>(&e.view, vec![], REPLAY_EVENTS);
        e.view.clone()
    };
    // It takes the lock itself, and takes the toast down again if the countdown settled while it was raised.
    raise_toast(state, &view);
}

/// A drone's countdown is also announced as the asking agent waiting for the person, in its pane. The banner shows in agent
/// panes only; this is what says it is counting when another tab is in front: the tone, the status bar's waiting light and
/// the notice in the app that takes the person there.
fn announce(state: &AppState, request: &Request) -> Option<crate::backend::user_attention::Asking> {
    (request.op == "drone_fire").then(|| {
        let block = state.reactive_handler.block_for_uid(&request.requester_uid).unwrap_or_default();
        let text = format!("{} asked to run or change a drone. It goes ahead unless you stop it.", request.requester_slug);
        crate::backend::user_attention::Asking::start(&state.broker, &state.mstore, &block, "countdown", &text)
    })
}

/// `pending` → `proceeding`, atomically.
fn begin(request_id: &str) -> bool {
    let mut map = entries();
    match map.get_mut(request_id) {
        Some(e) if e.view.status == "pending" => {
            e.view.status = "proceeding";
            true
        }
        _ => false,
    }
}

/// The request was approved, and its countdown could not be recorded: it ends, and nothing is counted down or run.
fn could_not_count(request: Request, error: String) -> String {
    let ended = end_request(&request.id, Status::Failed, |_| {});
    // Withdrawn or stopped just now: whoever did that said so.
    if !ended.is_some_and(|r| matches!(r.status, Status::Cancelled | Status::Vetoed)) {
        say_failed(&request, &error);
    }
    error
}

/// Something has to be done with a request that nobody else looks after yet, and it can't be read: it ends, now or as soon as
/// that can be written, and its agents are told. Returns why.
pub(crate) fn could_not_read(request_id: &str, error: String) -> String {
    let error = format!("its record could not be read: {error}");
    let why = error.clone();
    let say = move |r: &Request| {
        if matches!(r.status, Status::Failed | Status::Asked | Status::Pending) {
            say_failed(r, &why);
        }
    };
    if let Some(r) = end_request(request_id, Status::Failed, say.clone()) {
        say(&r);
    }
    error
}

fn say_failed(request: &Request, error: &str) {
    report(request, Settled::Failed(error.to_string()), &ran_note(request, &Err(error.to_string())));
}

/// The countdown ended, and the request did not start: it was withdrawn in the last moment, or its start could not be
/// written, and then it doesn't run either. `opened` is the request as the countdown began.
fn could_not_start(state: &AppState, v: &SensitiveView, opened: Request, error: String) {
    let request = match requests::registry().look(&v.request_id) {
        Ok(Some(r)) if r.status == Status::Pending => r,
        Ok(withdrawn) => {
            if withdrawn.is_none() {
                tracing::warn!(request_id = %v.request_id, "sensitive request: not run, because its record is gone");
            }
            set_status(&v.request_id, "cancelled", None);
            cleared(state, &v.request_id, "cancelled");
            return;
        }
        // Nothing says that it was withdrawn: it can't be read now.
        Err(_) => opened,
    };
    tracing::warn!(request_id = %v.request_id, error = %error, "sensitive request: not run, because its start could not be recorded");
    end_request(&v.request_id, Status::Failed, |_| {});
    set_status(&v.request_id, "failed", Some(error.clone()));
    cleared(state, &v.request_id, "cancelled");
    audit(state, v, "sensitive.run", false, Some(&error), "failed", Some(&request.facts));
    say_failed(&request, &error);
}

/// How often an end that could not be written is tried again: well within the shortest countdown, so a request the person said
/// no to has ended before one that starts meanwhile is over.
const END_RETRY: Duration = if cfg!(test) { Duration::from_millis(50) } else { Duration::from_secs(10) };

/// End the request, and return it as it ended, its facts included. What ends it here has already happened, so an end that
/// can't be written now is tried again: a request left open would be joined by the next one like it. `None` when it can't be
/// read now either; then `late` gets it once it has ended as `outcome`, for what could not be said without it.
fn end_request(request_id: &str, outcome: Status, late: impl FnOnce(&Request) + Send + 'static) -> Option<Request> {
    let (error, request) = match requests::registry().end(request_id, outcome, now_ms()) {
        End::Ended(request) => return Some(request),
        End::Gone => return None,
        End::NotYet(error, request) => (error, request),
    };
    tracing::warn!(request_id, error = %error, "sensitive request: its end could not be recorded; trying again");
    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
        let id = request_id.to_string();
        let late = request.is_none().then_some(late);
        runtime.spawn(async move {
            if let (Some(ended), Some(late)) = (end_when_possible(&id, outcome).await, late) {
                if ended.status == outcome {
                    late(&ended);
                }
            }
        });
    }
    request
}

/// End the request, and call `recorded` only once its end is in its record, now or later: for what nobody may hear before that.
/// It gets the request as it ended, which may be another way than `outcome`, or `None` when there is no such request any more.
fn end_then(request_id: &str, outcome: Status, recorded: impl FnOnce(Option<&Request>) + Send + 'static) {
    let error = match requests::registry().end(request_id, outcome, now_ms()) {
        End::Ended(request) => return recorded(Some(&request)),
        End::Gone => return recorded(None),
        End::NotYet(error, _) => error,
    };
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        tracing::warn!(request_id, error = %error, "sensitive request: its end could not be recorded, and it is not tried again outside the runtime");
        return;
    };
    tracing::warn!(request_id, error = %error, "sensitive request: its end could not be recorded; nobody is told until it is");
    let id = request_id.to_string();
    runtime.spawn(async move { recorded(end_when_possible(&id, outcome).await.as_ref()) });
}

/// Try to end the request every [`END_RETRY`] until its end is recorded. `None`: there is no such request any more.
async fn end_when_possible(request_id: &str, outcome: Status) -> Option<Request> {
    loop {
        tokio::time::sleep(END_RETRY).await;
        let id = request_id.to_string();
        // On a thread of its own: each try can wait for another program that holds the database.
        match tokio::task::spawn_blocking(move || requests::registry().end(&id, outcome, now_ms())).await {
            Ok(End::NotYet(..)) => {}
            Ok(End::Gone) => return None,
            Ok(End::Ended(request)) => return Some(request),
            Err(e) => tracing::warn!(request_id, error = %e, "sensitive request: a try to record its end stopped unexpectedly"),
        }
    }
}

fn set_status(request_id: &str, status: &'static str, error: Option<String>) {
    if let Some(e) = entries().get_mut(request_id) {
        e.view.status = status;
        e.view.error = error;
        e.finished_at_ms = Some(now_ms());
    }
}

/// Something else did what the open requests for `op` (whose fact `key` is `value`) asked for, for
/// example the person's own request started the same upgrade: end them, their countdowns included,
/// so none runs it a second time, and tell the agents that asked.
pub fn answered_by_another(state: &AppState, op: &str, key: &str, value: &str, how: &str) {
    for request in requests::registry().open_matching(op, key, value) {
        let what = crate::backend::reactive::sanitize::quote_in_system_note(&request.summary);
        done_another_way(state, &request, format!("[AgentMux] {how}, so your request to {what} is no longer needed."));
    }
}

/// What the open `request` asks for was done another way: it ends, its countdown included, and its agents hear `note`.
pub(crate) fn done_another_way(state: &AppState, request: &Request, note: String) {
    if request.status == Status::Pending {
        cancelled(state, &request.id);
    }
    let say = move |r: &Request| {
        if matches!(r.status, Status::Done | Status::Asked | Status::Pending) {
            report(r, Settled::Ended, &note);
        }
    };
    if let Some(r) = end_request(&request.id, Status::Done, say.clone()) {
        say(&r);
    }
}

/// Tell the agents that asked how it ended, unless it is one of a call for several apps, which says it once at its end.
fn report(request: &Request, how: Settled, note: &str) {
    if !crate::server::app_api::desktop::settled(request, how) {
        tell_askers(request, note);
    }
}

/// What the agents that asked are told happens next once their request goes to its countdown. `counting`: it has begun.
pub(crate) fn what_next(secs: u64, counting: bool) -> String {
    if counting {
        format!("The person has {secs} s to veto it; after that it happens.")
    } else {
        format!("AgentMux restarted since you asked, so it waits until an AgentMux window is open; then the person has {secs} s to veto it, and after that it happens. Asking again joins this request: if it can't wait for a window, withdraw it (Sensitive cancel) and ask anew.")
    }
}

/// What the agents that asked are told when the countdown ended and the operation ran, or could not.
fn ran_note(request: &Request, outcome: &Result<(), String>) -> String {
    let what = crate::backend::reactive::sanitize::quote_in_system_note(&request.summary);
    match outcome {
        Ok(()) => format!("[AgentMux] Your request to {what} went ahead."),
        Err(e) => format!("[AgentMux] Your request to {what} could not go ahead: {}", crate::backend::reactive::sanitize::quote_in_system_note(e)),
    }
}

/// What they are told when the person vetoed it.
fn vetoed_note(request: &Request) -> String {
    format!("[AgentMux] The person vetoed your request to {}; it did not happen.", crate::backend::reactive::sanitize::quote_in_system_note(&request.summary))
}

/// Run the operation in a task of its own, so one that panics settles the
/// window as failed instead of leaving it counted as under way.
async fn run(state: &AppState, request: Request) -> Result<(), String> {
    let runner = runner_for(&request.op).ok_or_else(|| format!("nothing runs {} yet", request.op))?;
    let state = state.clone();
    // The runner is called inside the task too: one that panics before it hands back a future is caught the same way.
    match tokio::spawn(async move { runner(state, request).await }).await {
        Ok(result) => result,
        Err(e) => Err(format!("the operation stopped unexpectedly: {e}")),
    }
}

/// The person vetoes the countdown: `vetoed`, or `too_late` once it has begun
/// or ended. It holds at once. The windows show that it is being recorded, and whoever asked hears of it only when it is.
/// Pressed again before that, it is the same veto. BLOCKING: it can wait for another program that holds the database.
pub fn veto(state: &AppState, request_id: &str) -> &'static str {
    let view = {
        let mut map = entries();
        match map.get_mut(request_id) {
            Some(e) if e.view.status == "pending" => {
                // Decided here, under the lock; the window task only wakes to
                // find it no longer pending. Not finished before it is recorded, so it isn't forgotten before that either.
                e.view.status = "vetoed";
                e.wake.notify_one();
                e.view.clone()
            }
            Some(e) if e.view.status == "vetoed" && e.finished_at_ms.is_none() => return "vetoed",
            _ => return "too_late",
        }
    };
    tracing::info!(request_id, "sensitive request: vetoed by the person");
    // Before the write, which can wait for another program that holds the database.
    retract_toast(state, request_id);
    state.broker.publish_event::<crate::backend::mps_events::SensitivePending>(&view, vec![], REPLAY_EVENTS);
    let state = state.clone();
    end_then(request_id, Status::Vetoed, move |request| {
        if let Some(e) = entries().get_mut(&view.request_id) {
            e.finished_at_ms = Some(now_ms());
        }
        // One that had ended another way: whoever ended it said so.
        if let Some(r) = request.filter(|r| r.status == Status::Vetoed) {
            say_vetoed(r);
        }
        cleared(&state, &view.request_id, "vetoed");
        audit(&state, &view, "sensitive.veto", true, None, "vetoed", request.map(|r| &r.facts));
    });
    "vetoed"
}

/// Whoever has to know hears that the person vetoed `r`.
fn say_vetoed(r: &Request) {
    if r.op == "drone_fire" {
        crate::server::drone_fire::note_stopped(r);
    }
    crate::server::app_api::pin_review::note_vetoed(r);
    report(r, Settled::Vetoed, &vetoed_note(r));
}

/// The person said no, in the app, to what `request_id` asks for: it ends as their veto of it does, whether it is counting
/// down or still under review. One already under way is left to finish. A no that can't be written now is tried again, and
/// whoever asked hears of it once it is written.
pub fn refused_by_person(state: &AppState, request_id: &str) {
    if veto(state, request_id) == "vetoed" {
        return;
    }
    // One that can't be read now may still be open.
    if let Ok(found) = requests::registry().look(request_id) {
        if !found.is_some_and(|r| matches!(r.status, Status::Asked | Status::Pending)) {
            return;
        }
    }
    let state = state.clone();
    end_then(request_id, Status::Vetoed, move |request| {
        let Some(r) = request.filter(|r| r.status == Status::Vetoed) else { return };
        tell_askers(r, &vetoed_note(r));
        let note = format!("{}: {} | requested by {} | vetoed", r.op, r.summary, r.requester_slug);
        state.reactive_handler.log_sensitive_op_audit(Some("operator"), &r.requester_slug, "sensitive.veto", true, None, &r.id, Some(&note), None, None, None, false);
    });
}

/// The request was withdrawn (see `Registry::cancel`) while the countdown ran:
/// end it, so the banner stops counting for an operation that will not run.
/// `cancelled`, or `too_late` once it has begun or ended.
pub fn cancelled(state: &AppState, request_id: &str) -> &'static str {
    {
        let mut map = entries();
        match map.get_mut(request_id) {
            Some(e) if e.view.status == "pending" => {
                e.view.status = "cancelled";
                e.finished_at_ms = Some(now_ms());
                e.wake.notify_one();
            }
            _ => return "too_late",
        }
    }
    cleared(state, request_id, "cancelled");
    "cancelled"
}

/// The person approves it now, skipping the rest of the wait: `approved_now`,
/// or `too_late` once it has begun or ended.
pub fn approve_now(request_id: &str) -> &'static str {
    let mut map = entries();
    match map.get_mut(request_id) {
        Some(e) if e.view.status == "pending" && !e.now => {
            e.now = true;
            e.wake.notify_one();
            "approved_now"
        }
        _ => "too_late",
    }
}

/// Take the countdown's OS notification away.
fn retract_toast(state: &AppState, request_id: &str) {
    if let Some(router) = crate::backend::notify::router::get(&state.broker) {
        router.resolve_nonblocking(&toast_group(request_id), crate::backend::notify::policy::Family::Shutdown);
    }
}

fn cleared(state: &AppState, request_id: &str, outcome: &str) {
    retract_toast(state, request_id);
    let data = SensitiveClearedEvent { request_id: request_id.to_string(), outcome: outcome.to_string() };
    state.broker.publish_event::<crate::backend::mps_events::SensitiveCleared>(&data, vec![], REPLAY_EVENTS);
}

/// The notification group of a countdown's toast: there is no pane, so the request is its own.
pub const TOAST_GROUP_PREFIX: &str = "sensitive:";

fn toast_group(request_id: &str) -> String {
    format!("{TOAST_GROUP_PREFIX}{request_id}")
}

/// What the OS notification says: the title (what will happen, from the operation's table, not
/// from any request text) and the body (who asked and who approved, by display name). The
/// request's facts are left out on purpose: a toast also lands in the Action Center and on a
/// lock screen, and a fact can be a path or an address. The banner in AgentMux shows them.
fn toast_text(requester: &str, approver: Option<&str>, op: &str) -> (String, String) {
    let label = sensitive_ops::spec(op).map_or("A sensitive operation", |s| s.label);
    let mut title = label.to_string();
    if let Some(first) = title.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    let reviewed = match approver {
        Some(a) => format!("Approved by {a}."),
        None => "No super agent reviewed this.".to_string(),
    };
    (title, format!("{requester} asked. {reviewed} It happens when the countdown ends unless you veto it in AgentMux."))
}

/// The OS notification for a countdown: what will happen, the seconds left, and its two buttons
/// (cancel and do it now), which `notify.ack` accepts only with the launcher's proof.
fn raise_toast(state: &AppState, view: &SensitiveView) {
    let Some(router) = crate::backend::notify::router::get(&state.broker) else { return };
    let name = |slug: &str| crate::sagas::pending_shutdown::clean_by(&crate::sagas::pending_shutdown::asker_name(state, slug));
    let (title, body) = toast_text(&name(&view.requester), view.approver.as_deref().map(name).as_deref(), &view.op);
    let info = crate::backend::notify::policy::ShutdownInfo {
        deadline_ms: view.deadline_ms,
        effect: crate::backend::notify::policy::SENSITIVE_EFFECT,
        running: true,
        request_id: view.request_id.clone(),
        labels: Some((view.cancel_label.clone(), view.now_label.clone())),
    };
    router.emit_group(&toast_group(&view.request_id), &title, Some(body), info);
    // A withdrawal or veto that settled the countdown while this was being raised asked the router
    // to retract the toast before it existed: look again now it does, and retract it.
    if status(&view.request_id).is_none_or(|v| v.status != "pending") {
        router.resolve_nonblocking(&toast_group(&view.request_id), crate::backend::notify::policy::Family::Shutdown);
    }
}

/// One audit row for a step of the window: the person's veto, or the run. `facts` are the request's,
/// when known, for the typed audit fields (§4.6); `os_prompt_answer` is the only op with `prompt`,
/// `answer` and `level` among them today, so every other op's row carries none of the three.
fn audit(state: &AppState, v: &SensitiveView, action: &str, ok: bool, error: Option<&str>, outcome: &str, facts: Option<&BTreeMap<String, String>>) {
    let source = if action == "sensitive.veto" { "operator".to_string() } else { approver_label(v.approver.as_deref().unwrap_or("no super agent")) };
    let note = format!("{}: {} | requested by {} | {outcome}", v.op, v.summary, v.requester);
    state.reactive_handler.log_sensitive_op_audit(
        Some(&source),
        &v.requester,
        action,
        ok,
        error,
        &v.request_id,
        Some(&note),
        facts.and_then(|f| f.get("prompt")).map(String::as_str),
        facts.and_then(|f| f.get("answer")).map(String::as_str),
        facts.and_then(|f| f.get("level")).map(String::as_str),
        false,
    );
}

/// Tell every agent that asked for a request, those that joined included. An agent that isn't
/// running is not an error.
pub fn tell_askers(request: &Request, note: &str) {
    for uid in request.askers() {
        tell_one(uid, note);
    }
}

/// Tell one asker, from AgentMux; whether the note was delivered. An agent of another machine (`remote:agent@machine`)
/// has no pane here to put a note in, and srv can't speak as one of that machine's agents: it is not told from here,
/// and that is no failure. Its own machine reads where the request stands (`app.upgrade` with `status`) and tells
/// it how it ended (`remote_ops::upgrade_watch`); the agent can read the same itself.
pub fn tell_one(uid: &str, note: &str) -> bool {
    if uid.starts_with(crate::backend::sensitive_requests::REMOTE_OWNER_PREFIX) {
        tracing::debug!(requester = %uid, "sensitive request: the asker is on another machine; it reads the request's status");
        return false;
    }
    match crate::backend::reactive::get_global_handler().deliver_system_note(uid, note) {
        Ok(()) => true,
        Err(e) => {
            tracing::info!(error = %e, "sensitive request: note not delivered");
            false
        }
    }
}


/// How an audit row names the approver: an agent with its prefix, so none can read as the person; the
/// fallback's own words stay as they are.
fn approver_label(approver: &str) -> String {
    if approver == "no super agent" { approver.to_string() } else { crate::backend::rpc::actor::Actor::Agent(approver.to_string()).label() }
}

/// One audit row for a step of a request, done by `actor` (the agent that did it, or
/// "no super agent" for the fallback): the request, the approval, the denial, the withdrawal.
pub fn audit_step(state: &AppState, actor: &str, r: &Request, action: &str, ok: bool, error: Option<&str>, outcome: &str) {
    let note = format!("{}: {} | requested by {} | {outcome}", r.op, r.summary, r.requester_slug);
    let actor = approver_label(actor);
    state.reactive_handler.log_sensitive_op_audit(
        Some(&actor),
        &r.requester_slug,
        action,
        ok,
        error,
        &r.id,
        Some(&note),
        r.facts.get("prompt").map(String::as_str),
        r.facts.get("answer").map(String::as_str),
        r.facts.get("level").map(String::as_str),
        false,
    );
}

/// The runner of an operation is one for the whole process, so the tests that need one (or none)
/// of a shared operation take turns.
#[cfg(test)]
pub(crate) static TEST_RUNNER_TURN: Mutex<()> = Mutex::new(());

#[cfg(test)]
#[path = "sensitive_window_tests.rs"]
mod tests;

#[cfg(test)]
mod approver_label_tests {
    use super::approver_label;

    #[test]
    fn an_approving_agent_is_named_with_its_prefix_and_the_fallback_keeps_its_words() {
        assert_eq!(approver_label("opaz"), "agent:opaz");
        assert_eq!(approver_label("operator"), "agent:operator");
        assert_eq!(approver_label("no super agent"), "no super agent");
    }
}
