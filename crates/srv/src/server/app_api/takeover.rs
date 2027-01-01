// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Full control of mouse and keyboard (docs/specs/SPEC_DESKTOP_TAKEOVER_2026_12_31.md).
//!
//! An agent asks, the person answers on a card, and only that answer (which comes
//! through the host) starts the guard process. srv then holds the one takeover:
//! which agent, which apps, and everything on this side that ends it. The guard
//! holds the input, and ends by itself when srv stops talking to it.

use std::process::Stdio;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot};

use agentmux_common::api_types::DesktopTakeoverRequest;
use agentmux_common::time::now_ms_u64;
use agentmux_common::win32::NoWindow;
use agentmux_takeover::protocol::{line, FromGuard, ToGuard};
use agentmux_takeover::rules::EndReason;
use agentmux_takeover::{DEFAULT_MINUTES, HEARTBEAT_LOST_MS, HEARTBEAT_MS, MAX_ACTIONS, MAX_MINUTES};

use crate::backend::agent_state::{self, AgentState};
use crate::backend::desktop_gate::{self as gate, Choice, DesktopRequest, TakeoverAsk, TakeoverView};
use crate::server::AppState;

use super::desktop;

/// How long the agent may stay between turns before its takeover ends.
const IDLE_LIMIT: Duration = Duration::from_secs(3);
/// How long after input is blocked the agent has to start acting.
const FIRST_TURN_LIMIT: Duration = Duration::from_secs(30);

/// An ask waiting for the person's answer.
struct Asked {
    request_id: String,
    agent: String,
    block_id: String,
    apps: Vec<String>,
    minutes: u64,
    /// The `Desktop` tool's process.
    pid: u32,
}

static ASKED: Mutex<Vec<Asked>> = Mutex::new(Vec::new());

enum Order {
    /// Prove input is still blocked, before an action.
    Check(oneshot::Sender<()>),
    End(EndReason),
}

/// The one takeover, from the person's yes until the guard is gone.
struct Live {
    agent: String,
    block_id: String,
    apps: Vec<String>,
    mark: u32,
    /// Input is blocked and the agent may act.
    active: bool,
    until_ms: u64,
    actions: u32,
    last_action_ms: u64,
    orders: mpsc::UnboundedSender<Order>,
}

static LIVE: Mutex<Option<Live>> = Mutex::new(None);

fn live() -> MutexGuard<'static, Option<Live>> {
    LIVE.lock().unwrap_or_else(|e| e.into_inner())
}

fn asked() -> MutexGuard<'static, Vec<Asked>> {
    ASKED.lock().unwrap_or_else(|e| e.into_inner())
}

/// For the pane's bar, while input is blocked.
pub(crate) fn view() -> Option<TakeoverView> {
    live().as_ref().filter(|l| l.active).map(|l| TakeoverView {
        agent: l.agent.clone(),
        block_id: l.block_id.clone(),
        apps: l.apps.clone(),
        until_ms: l.until_ms,
    })
}

/// End the takeover the agent in pane `block_id` holds, if it holds one.
pub(crate) fn end_for_pane(block_id: &str, reason: EndReason) {
    if let Some(l) = live().as_ref().filter(|l| l.block_id == block_id) {
        let _ = l.orders.send(Order::End(reason));
    }
}

/// An action of the holder that may go ahead after `wait_ms`, or why not.
fn admit(l: &mut Live, agent: &str, block_id: &str, app: &str, now: u64) -> Result<(u64, u32), String> {
    if l.block_id != block_id || l.agent != agent {
        return Err("Another agent has full control of this computer. Try again after it ends.".into());
    }
    if !l.active {
        return Err("Full control isn't active; wait for the [AgentMux] note.".into());
    }
    if !l.apps.iter().any(|a| a == app) {
        return Err(format!(
            "{app} isn't on the card: full control covers only {}. To use another app, call give_back first.",
            l.apps.join(", ")
        ));
    }
    if l.actions >= MAX_ACTIONS {
        let _ = l.orders.send(Order::End(EndReason::ActionCap));
        return Err("The limit on actions for one takeover was reached.".into());
    }
    let wait = (l.last_action_ms + gate::MIN_ACTION_GAP_MS).saturating_sub(now);
    l.actions += 1;
    l.last_action_ms = now + wait;
    Ok((wait, l.mark))
}

/// The gate for actions while anyone holds full control: `None` when nobody does,
/// else the mark to put on the agent's input, or why the action is refused.
pub(crate) async fn authorize(agent: &str, block_id: &str, app: &str) -> Option<Result<u32, String>> {
    let (admitted, orders) = {
        let mut held = live();
        let l = held.as_mut()?;
        (admit(l, agent, block_id, app, now_ms_u64()), l.orders.clone())
    };
    let (wait, mark) = match admitted {
        Ok(ok) => ok,
        Err(why) => return Some(Err(why)),
    };
    tokio::time::sleep(Duration::from_millis(wait)).await;
    let (tx, rx) = oneshot::channel();
    let _ = orders.send(Order::Check(tx));
    let checked = matches!(tokio::time::timeout(Duration::from_secs(1), rx).await, Ok(Ok(())));
    let still = live().as_ref().is_some_and(|l| l.active && l.mark == mark);
    Some(if checked && still { Ok(mark) } else { Err("Full control has ended; nothing was done.".into()) })
}

fn audit(agent: &str, decision: &str, details: Value) {
    gate::audit(&json!({ "ts_ms": now_ms_u64(), "agent": agent, "action": "takeover", "decision": decision, "details": details }));
}

fn reply(status: &str, message: &str) -> Response {
    Json(json!({ "status": status, "message": message })).into_response()
}

/// `POST /api/v1/agent/desktop/takeover`: ask for full control, or give it back.
pub(crate) async fn handle_takeover(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<DesktopTakeoverRequest>,
) -> Response {
    let block_id = match desktop::caller_block(&state, caller.as_ref(), &req.auth) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let agent = req.auth.agent_id.clone();
    if req.action == "give" {
        let mine = live().as_ref().is_some_and(|l| l.block_id == block_id && l.agent == agent);
        if mine {
            end_for_pane(&block_id, EndReason::GivenBack);
            return reply("released", "Gave back the mouse and keyboard.");
        }
        return reply("released", "You didn't have full control.");
    }
    if req.action != "take" {
        return reply("refused", "unknown takeover action");
    }
    let policy = desktop::policy(&state);
    if !policy.enabled {
        return reply("refused", desktop::OFF);
    }
    if !agentmux_takeover::supported() {
        return reply("refused", "Full control isn't supported on this system yet; use the Desktop actions app by app.");
    }
    if live().is_some() {
        return reply("refused", "Full control of this computer is already held. Try again after it ends.");
    }
    let mut apps = Vec::new();
    for w in &req.windows {
        let app = gate::app_key(&w.app);
        if let Some(why) = gate::blocked_reason(&w.app, &w.title, &policy.added, &policy.allowed) {
            return reply("refused", &format!("{app} can't be controlled: {why}."));
        }
        if !apps.contains(&app) {
            apps.push(app);
        }
    }
    if apps.is_empty() {
        return reply("refused", "take_control needs windows: the ids `apps` listed, for the apps you need.");
    }
    let minutes = req.minutes.unwrap_or(DEFAULT_MINUTES).clamp(1, MAX_MINUTES);
    let reason: String = req.reason.trim().chars().take(300).collect();
    if reason.is_empty() {
        return reply("refused", "take_control needs a reason: the person reads it on the card.");
    }
    let request = DesktopRequest {
        id: uuid::Uuid::new_v4().to_string(),
        agent: agent.clone(),
        app: apps.join(", "),
        title: String::new(),
        asked_ms: now_ms_u64(),
        block_id: block_id.clone(),
        grant_minutes: minutes,
        takeover: Some(TakeoverAsk { apps: apps.clone(), reason: reason.clone(), minutes }),
    };
    {
        let mut waiting = asked();
        waiting.retain(|a| a.block_id != block_id);
        waiting.push(Asked { request_id: request.id.clone(), agent: agent.clone(), block_id, apps: apps.clone(), minutes, pid: req.pid });
    }
    gate::with_gate(|g| g.ask_takeover(request));
    audit(&agent, "asked", json!({ "apps": apps, "minutes": minutes, "reason": reason }));
    desktop::publish(&state);
    reply(
        "pending",
        "Asked the person for full control; nothing was done yet. An [AgentMux] note brings the answer. Don't wait \
         for it or ask again: end your turn or carry on with other work.",
    )
}

/// The person answered the card (called from the host-only route).
pub(crate) fn answered(state: &AppState, request: &DesktopRequest, choice: Choice, host_pid: Option<u32>) {
    let found = {
        let mut waiting = asked();
        waiting.iter().position(|a| a.request_id == request.id).map(|i| waiting.remove(i))
    };
    let Some(ask) = found else { return };
    if choice == Choice::Deny {
        audit(&ask.agent, "denied", json!({ "apps": ask.apps }));
        desktop::tell(&ask.block_id, "[AgentMux] The person did not allow full control. Don't ask again unless they ask you to.");
        return;
    }
    if !desktop::policy(state).enabled {
        desktop::tell(&ask.block_id, "[AgentMux] Full control did not start: Desktop driving is off.");
        return;
    }
    let random = || (uuid::Uuid::new_v4().as_u128() as u32) | 1;
    let (mark, mut probe) = (random(), random());
    while probe == mark {
        probe = random();
    }
    let (orders, inbox) = mpsc::unbounded_channel();
    {
        let mut held = live();
        if held.is_some() {
            desktop::tell(&ask.block_id, "[AgentMux] Full control did not start: another agent holds it.");
            return;
        }
        *held = Some(Live {
            agent: ask.agent.clone(),
            block_id: ask.block_id.clone(),
            apps: ask.apps.clone(),
            mark,
            active: false,
            until_ms: 0,
            actions: 0,
            last_action_ms: 0,
            orders,
        });
    }
    let watch: Vec<u32> = [Some(std::process::id()), host_pid, Some(ask.pid)].into_iter().flatten().filter(|&p| p != 0).collect();
    let start = ToGuard::Start { agent: ask.agent.clone(), mark, probe, minutes: ask.minutes, watch };
    let state = state.clone();
    tokio::spawn(async move {
        let reason = run_guard(&state, &ask, start, inbox).await;
        ended(&state, &ask, reason);
    });
}

/// The guard is gone, so input is the person's again.
fn ended(state: &AppState, ask: &Asked, reason: EndReason) {
    let had_control = live().take().is_some_and(|l| l.actions > 0 || l.active);
    audit(&ask.agent, "ended", json!({ "apps": ask.apps, "why": reason, "had_control": had_control }));
    // Esc and Stop are the person saying stop: app grants go with the takeover.
    if matches!(reason, EndReason::Esc | EndReason::Stopped) {
        gate::with_gate(|g| {
            g.stop(&ask.block_id);
            g.tell_stopped(&ask.agent);
        });
        desktop::forget_pane(&ask.block_id);
    }
    desktop::publish(state);
    desktop::tell(
        &ask.block_id,
        &format!(
            "[AgentMux] Full control is over: {}. The mouse and keyboard are the person's again. Don't ask for it again \
             unless the work they want still needs it, and never right after they pressed Esc or Stop.",
            reason.say()
        ),
    );
}

/// What on this side ends the takeover.
struct Watch {
    started_ms: u64,
    active_since: Option<Instant>,
    idle_since: Option<Instant>,
    acted: bool,
}

impl Watch {
    fn wrong(&mut self, state: &AppState, block_id: &str) -> Option<EndReason> {
        let needs_person = crate::backend::user_attention::open_requests().iter().any(|a| {
            a.since_ms >= self.started_ms && (a.block_id == block_id || matches!(a.kind.as_str(), "desktop" | "countdown" | "upgrade"))
        });
        if needs_person {
            return Some(EndReason::NeedsPerson);
        }
        let since = self.active_since;
        match agent_state::current_state(&state.mstore, block_id) {
            Some(AgentState::Working) => {
                self.idle_since = None;
                self.acted |= since.is_some();
                None
            }
            Some(AgentState::Waiting) => since.map(|_| EndReason::NeedsPerson),
            Some(AgentState::Idle) => {
                let since = since?;
                let idle = *self.idle_since.get_or_insert_with(Instant::now);
                let over = if self.acted { idle.elapsed() >= IDLE_LIMIT } else { since.elapsed() >= FIRST_TURN_LIMIT };
                over.then_some(EndReason::TurnEnded)
            }
            _ => Some(EndReason::AgentGone),
        }
    }
}

async fn send(stdin: &mut tokio::process::ChildStdin, message: &ToGuard) -> bool {
    let bytes = format!("{}\n", line(message));
    let write = async {
        stdin.write_all(bytes.as_bytes()).await?;
        stdin.flush().await
    };
    matches!(tokio::time::timeout(Duration::from_secs(1), write).await, Ok(Ok(())))
}

/// How long the guard gets to say its first word.
const START_MS: u64 = 10_000;

/// srv gives up on the guard, which kills it and so gives input back.
fn lost(why: &str) -> EndReason {
    tracing::warn!("[takeover] gave up on the guard: {why}");
    EndReason::CannotBlock
}

/// What the guard says about why it is ending.
async fn log_guard(errors: tokio::process::ChildStderr) {
    let mut lines = BufReader::new(errors).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        tracing::warn!("[takeover] guard: {line}");
    }
}

/// Start the guard and talk to it until it is gone. Dropping the child kills it,
/// so every return gives input back.
async fn run_guard(state: &AppState, ask: &Asked, start: ToGuard, mut orders: mpsc::UnboundedReceiver<Order>) -> EndReason {
    let child = std::env::current_exe().and_then(|exe| {
        let mut command = tokio::process::Command::new(exe);
        command.arg(agentmux_takeover::CHILD_ARG).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true).no_window();
        // It needs no instance identity.
        crate::backend::pane_env::sanitize_external_command(&mut command);
        command.spawn()
    });
    let Ok(mut child) = child else { return lost("it could not be started") };
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else { return lost("it has no pipes") };
    if !send(&mut stdin, &start).await {
        return lost("it did not take the start order");
    }
    if let Some(errors) = child.stderr.take() {
        tokio::spawn(log_guard(errors));
    }
    let mut lines = BufReader::new(stdout).lines();
    let mut beat = tokio::time::interval(Duration::from_millis(HEARTBEAT_MS));
    let mut look = tokio::time::interval(Duration::from_millis(500));
    let (mut heard, mut spoke) = (Instant::now(), false);
    let mut watch = Watch { started_ms: now_ms_u64(), active_since: None, idle_since: None, acted: false };
    let mut checks: Vec<(u64, oneshot::Sender<()>)> = Vec::new();
    let mut seq = 0;
    loop {
        tokio::select! {
            read = lines.next_line() => {
                let Ok(Some(read)) = read else { return lost("it ended without saying why") };
                (heard, spoke) = (Instant::now(), true);
                match serde_json::from_str::<FromGuard>(&read) {
                    Ok(FromGuard::Active) => {
                        watch.active_since = Some(Instant::now());
                        if let Some(l) = live().as_mut() {
                            l.active = true;
                            l.until_ms = now_ms_u64() + ask.minutes * 60_000;
                        }
                        audit(&ask.agent, "started", json!({ "apps": ask.apps, "minutes": ask.minutes }));
                        desktop::publish(state);
                        desktop::tell(&ask.block_id, &format!(
                            "[AgentMux] You have full control for up to {} minutes. Use Desktop on {} only; their mouse and \
                             keyboard do nothing until you call give_back, your turn ends or they press Esc. Call give_back as \
                             soon as you are done.",
                            ask.minutes, ask.apps.join(", "),
                        ));
                    }
                    Ok(FromGuard::Checked { seq }) => {
                        if let Some(i) = checks.iter().position(|(n, _)| *n == seq) {
                            let _ = checks.swap_remove(i).1.send(());
                        }
                    }
                    Ok(FromGuard::Ending { .. }) => {
                        if let Some(l) = live().as_mut() {
                            l.active = false;
                        }
                        desktop::publish(state);
                    }
                    // The guard stays a moment to drop what the agent still sends; it needs no more from us.
                    Ok(FromGuard::Ended { reason }) => {
                        tokio::spawn(async move {
                            let _ = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
                            drop(stdin);
                        });
                        return reason;
                    }
                    _ => {}
                }
            }
            _ = beat.tick() => {
                // Until it first speaks nothing is blocked, so a slow start gets longer.
                let quiet = if spoke { HEARTBEAT_LOST_MS } else { START_MS };
                if heard.elapsed() > Duration::from_millis(quiet) || !send(&mut stdin, &ToGuard::Ping).await {
                    return lost("it stopped answering");
                }
            }
            _ = look.tick() => {
                if let Some(reason) = watch.wrong(state, &ask.block_id) {
                    send(&mut stdin, &ToGuard::End { reason }).await;
                }
            }
            Some(order) = orders.recv() => match order {
                Order::Check(reply) => {
                    seq += 1;
                    checks.push((seq, reply));
                    send(&mut stdin, &ToGuard::Check { seq }).await;
                }
                Order::End(reason) => {
                    send(&mut stdin, &ToGuard::End { reason }).await;
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(orders: mpsc::UnboundedSender<Order>) -> Live {
        Live {
            agent: "nova".into(),
            block_id: "b1".into(),
            apps: vec!["notepad".into()],
            mark: 5,
            active: true,
            until_ms: 0,
            actions: 0,
            last_action_ms: 0,
            orders,
        }
    }

    #[test]
    fn only_the_holder_acts_and_only_on_the_apps_named() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut l = held(tx);
        assert_eq!(admit(&mut l, "nova", "b1", "notepad", 10_000), Ok((0, 5)));
        assert_eq!(admit(&mut l, "nova", "b1", "notepad", 10_100), Ok((400, 5)), "two a second");
        assert!(admit(&mut l, "nova", "b1", "word", 20_000).unwrap_err().contains("isn't on the card"));
        assert!(admit(&mut l, "ada", "b2", "notepad", 20_000).unwrap_err().contains("Another agent"));
        l.active = false;
        assert!(admit(&mut l, "nova", "b1", "notepad", 30_000).is_err(), "not before input is blocked, not after Esc");
    }

    #[test]
    fn the_action_cap_ends_the_takeover() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut l = held(tx);
        l.actions = MAX_ACTIONS;
        assert!(admit(&mut l, "nova", "b1", "notepad", 10_000).is_err());
        assert!(matches!(rx.try_recv(), Ok(Order::End(EndReason::ActionCap))));
    }
}
