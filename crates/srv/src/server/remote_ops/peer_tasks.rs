// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `tasks.by_agent` and `GET /api/v1/peer-tasks`: the tasks of the agents on the person's other computers, for the Atlas map
//! (SPEC_ATLAS_AGENT_MAP_2026_11_13.md §6.3).
//!
//! **Answering:** what each agent running here holds and what waits for it, as a map node or its card lists them: number, title,
//! column, held or waiting, pull request. At most [`MAX_TASKS`] for each agent, and how many there are in all; never a payload,
//! a note, a result or a question. The trust is the board read's (`tasks.list`): an approved install of the person's own, and
//! only a board the asking agent may see.
//!
//! **Asking:** the route answers at once with what is known and current, and asks each computer that is due in a task of its
//! own, so a slow computer delays neither the map nor the others. Nothing is asked unless the route is: the map asks it only
//! while it is on screen. An answer counts for [`FRESH_FOR`] and is in memory only. A computer that refuses (or is too old to
//! know the question) shows nothing from that moment on, unless it only could not check who asks. Why a computer of the person's own has nothing to show is in the answer too.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::extract::{Extension, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::op::{OpStatus, RemoteOpResult};
use super::{AppState, RemoteCaller, RemoteRefusal, RemoteResult};
use crate::backend::lan::discovery::LanInstance;
use crate::backend::reactive::types::AgentRegistration;
use crate::backend::storage::work_board::BoardTask;
use crate::backend::storage::work_queue::work_state;
use crate::server::app_api::kanban::holder_of;
use crate::server::app_api::kanban_counts::{column_of, holder_state, SOURCES};
use crate::server::caller::Caller;

pub(super) const OP: &str = "tasks.by_agent";
const REASON: &str = "show its agents' tasks on the map";

/// The most tasks one agent's answer lists: what a card on the map lists (`MAX_CARD_TASKS` in `atlas-work.ts`).
const MAX_TASKS: usize = 6;
/// The most agents one answer lists.
const MAX_AGENTS: usize = 200;
/// The longest title sent, in characters: a node shows the start of it and its hover label the rest.
const MAX_TITLE: usize = 200;

/// How long one computer gets to answer, and how long the check before it that the computer is the person's own may take.
const ASK_FOR: Duration = Duration::from_secs(4);
/// A computer that answered is asked again after this long, while the map is open.
const ASK_EVERY: Duration = Duration::from_secs(12);
/// One that did not answer is asked again after this long, so one lost answer is made good before the last one is too old.
const AFTER_SILENCE: Duration = Duration::from_secs(15);
/// One that refused, or does not know the question, is left alone this long.
const AFTER_REFUSAL: Duration = Duration::from_secs(5 * 60);
/// How many times in a row one that could not check who asks is asked again after [`AFTER_SILENCE`]. After that it has refused.
const SOON_AGAIN: u32 = 3;
/// An answer older than this is not shown: less than the minute after which the computer itself is shown as not seen lately.
const FRESH_FOR: Duration = Duration::from_secs(45);
/// An ask still not over by now was lost with its task.
const ASK_LOST: Duration = Duration::from_secs(15);

/// One task, as a node or a card of the map lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct TaskLine {
    num: i64,
    title: String,
    /// The Kanban column it sits in there.
    column: String,
    /// The agent holds it; false for one that waits for the agent to take it.
    held: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pr_url: Option<String>,
}

/// An agent's tasks: the first of them, held ones before waiting ones, and how many there are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct AgentTasks {
    /// The name its computer lists it by.
    agent: String,
    total: usize,
    tasks: Vec<TaskLine>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Answer {
    agents: Vec<AgentTasks>,
}

// ── Answering ───────────────────────────────────────────────────────────────

/// A task of the board with who holds it here (a place in the registrations) and that holder's state.
struct Row {
    task: BoardTask,
    holder: Option<usize>,
    state: Option<&'static str>,
}

fn over(state: &str) -> bool {
    matches!(state, work_state::DONE | work_state::FAILED | work_state::CANCELLED)
}

/// Whether nobody has taken the task yet and it is for `agent`: by its uid, or by its name in any case. The rule of
/// `waitsFor` in `atlas-work.ts`.
fn waits_for(row: &Row, agent: &AgentRegistration) -> bool {
    let item = &row.task.item;
    if row.holder.is_some() || !matches!(item.state.as_str(), work_state::OPEN | work_state::HELD) {
        return false;
    }
    let by_uid = !item.target_agent_uid.is_empty() && agent.uid.as_deref() == Some(item.target_agent_uid.as_str());
    by_uid || (!item.target_agent.is_empty() && item.target_agent.eq_ignore_ascii_case(&agent.agent_id))
}

fn line_of(row: &Row, held: bool) -> TaskLine {
    let t = &row.task;
    TaskLine {
        num: t.card.num,
        title: short(&t.item.title),
        column: column_of(t, row.state).to_string(),
        held,
        pr_url: Some(t.card.pr_url.trim().to_string()).filter(|url| !url.is_empty()),
    }
}

/// `title` on one line and no longer than [`MAX_TITLE`].
fn short(title: &str) -> String {
    title.chars().map(|c| if c.is_control() { ' ' } else { c }).take(MAX_TITLE).collect()
}

/// What each of `agents` that has tasks lists: those it holds, newest first, then those waiting for it in the order they are
/// handed out. The order of `tasksOf` in `atlas-work.ts`.
fn by_agent_of(agents: &[AgentRegistration], rows: &[Row]) -> Vec<AgentTasks> {
    let mut out = Vec::new();
    for (at, agent) in agents.iter().enumerate() {
        let mut held: Vec<&Row> = rows.iter().filter(|r| r.holder == Some(at) && !over(&r.task.item.state)).collect();
        held.sort_by_key(|r| Reverse(r.task.item.updated_at));
        let mut waiting: Vec<&Row> = rows.iter().filter(|r| waits_for(r, agent)).collect();
        let rank = |r: &Row| r.task.card.rank.unwrap_or(r.task.item.created_at as f64);
        waiting.sort_by(|a, b| b.task.item.priority.cmp(&a.task.item.priority).then(rank(a).total_cmp(&rank(b))));
        let total = held.len() + waiting.len();
        if total == 0 {
            continue;
        }
        let tasks = held.into_iter().map(|r| line_of(r, true)).chain(waiting.into_iter().map(|r| line_of(r, false))).take(MAX_TASKS).collect();
        out.push(AgentTasks { agent: agent.agent_id.clone(), total, tasks });
        if out.len() == MAX_AGENTS {
            break;
        }
    }
    out
}

/// The answering half: the tasks of this computer's agents on its default board, if the asking agent may see that board.
pub(super) async fn by_agent(state: &AppState, caller: &RemoteCaller, _params: Value) -> RemoteResult {
    let (state, actor) = (state.clone(), caller.actor());
    let agents = tokio::task::spawn_blocking(move || -> Result<Vec<AgentTasks>, RemoteRefusal> {
        let board = crate::server::work_tasks::pick_board(&state, None, Some((&actor, "")), false).map_err(|e| RemoteRefusal::new("board_not_open", e))?;
        let agents = state.reactive_handler.list_agents();
        // Every unfinished task of the board, and no finished one, which is nobody's work: the 0 is how many finished ones to list.
        let tasks = state
            .work_store
            .work_board_list_in(Some(&board.id), i64::MAX, 0, agentmux_common::time::now_ms())
            .map_err(|e| RemoteRefusal::failed(format!("{OP}: {e}")))?;
        let rows: Vec<Row> = tasks
            .into_iter()
            .map(|task| {
                let holder = holder_of(&agents, &task.item).and_then(|h| agents.iter().position(|a| a.block_id == h.block_id));
                Row { state: holder_state(&agents, &state.mstore, &task.item), holder, task }
            })
            .collect();
        Ok(by_agent_of(&agents, &rows))
    })
    .await
    .map_err(|e| RemoteRefusal::failed(format!("{OP}: {e}")))??;
    serde_json::to_value(Answer { agents }).map_err(|e| RemoteRefusal::failed(format!("{OP}: {e}")))
}

// ── Asking ──────────────────────────────────────────────────────────────────

/// How an ask ended.
#[derive(Debug, PartialEq, Eq)]
enum Said {
    Tasks(Vec<AgentTasks>),
    /// Its AgentMux is too old to know the question.
    TooOld,
    /// It refused, or gave something else: it has nothing to show.
    No,
    /// It refused because it could not check who signed the question. That can pass in seconds (it has just started, or could not look
    /// up the key just then), so it is asked again soon, [`SOON_AGAIN`] times; one that goes on so has refused.
    Unchecked,
    /// It refused because its clock and this computer's are more than a minute apart, which lasts until one is put right.
    Clock,
    /// This computer could not tell now that it is the person's own, so it was not asked: nothing to show, but that can change.
    Unproven,
    /// It is the person's own, but this computer could not send it the question: the fault is here, not there.
    NotAsked,
    /// It did not answer.
    Silent,
}

/// What is known of one computer's tasks.
#[derive(Debug, Default)]
struct Known {
    /// Its last answer, and when it was asked for.
    answer: Option<(Instant, Vec<AgentTasks>)>,
    /// Why its last ask brought no tasks, as the app is told it.
    trouble: Option<&'static str>,
    /// How many times in a row it could not check who asks.
    unchecked: u32,
    asking_since: Option<Instant>,
    ask_again: Option<Instant>,
}

impl Known {
    fn asking(&self, now: Instant) -> bool {
        self.asking_since.is_some_and(|since| now.duration_since(since) < ASK_LOST)
    }

    fn due(&self, now: Instant) -> bool {
        !self.asking(now) && self.ask_again.is_none_or(|at| now >= at)
    }

    /// Its tasks, while they are current.
    fn current(&self, now: Instant) -> Option<&[AgentTasks]> {
        self.answer.as_ref().filter(|(asked, _)| now.duration_since(*asked) <= FRESH_FOR).map(|(_, agents)| agents.as_slice())
    }

    /// Why there are no tasks of it to show, when it was asked and gave none that are current.
    fn unread(&self, now: Instant) -> Option<&'static str> {
        self.trouble.filter(|_| self.current(now).is_none())
    }

    /// Takes in how the ask made at `asked` ended, at `now`.
    fn heard(&mut self, said: Said, asked: Instant, now: Instant) {
        self.asking_since = None;
        self.unchecked = if said == Said::Unchecked { self.unchecked.saturating_add(1) } else { 0 };
        self.trouble = match said {
            Said::Tasks(_) | Said::Unproven => None,
            Said::TooOld => Some("outdated"),
            Said::No | Said::Unchecked => Some("refused"),
            Said::Clock => Some("clock"),
            Said::NotAsked => Some("not_asked"),
            Said::Silent => Some("no_answer"),
        };
        let wait = match said {
            Said::Tasks(agents) => {
                self.answer = Some((asked, agents));
                ASK_EVERY
            }
            Said::TooOld | Said::No | Said::Clock => {
                self.answer = None;
                AFTER_REFUSAL
            }
            Said::Unproven => {
                self.answer = None;
                AFTER_SILENCE
            }
            Said::Unchecked if self.unchecked > SOON_AGAIN => AFTER_REFUSAL,
            // What it said last still counts for as long as any answer does.
            Said::Unchecked | Said::NotAsked | Said::Silent => AFTER_SILENCE,
        };
        self.ask_again = Some(now + wait);
    }
}

/// By the computer's section on the map, its install and the version it runs: another install at the same place, or the same one
/// after an update, starts with nothing known.
type Key = (String, String, String);
static KNOWN: LazyLock<Mutex<HashMap<Key, Known>>> = LazyLock::new(Default::default);

fn known() -> MutexGuard<'static, HashMap<Key, Known>> {
    KNOWN.lock().unwrap_or_else(|e| e.into_inner())
}

/// An answer with every bound this computer relies on put on it again: the text is another computer's.
fn bounded(agents: Vec<AgentTasks>) -> Vec<AgentTasks> {
    agents
        .into_iter()
        .take(MAX_AGENTS)
        .map(|a| {
            let tasks: Vec<TaskLine> = a.tasks.into_iter().take(MAX_TASKS).map(bounded_line).collect();
            AgentTasks { agent: a.agent, total: a.total.max(tasks.len()), tasks }
        })
        .collect()
}

fn bounded_line(t: TaskLine) -> TaskLine {
    TaskLine {
        title: short(&t.title),
        // A column a newer AgentMux has and this one does not is a task that waits.
        column: if SOURCES.contains(&t.column.as_str()) { t.column } else { "backlog".to_string() },
        pr_url: t.pr_url.filter(|url| url.starts_with("https://")),
        ..t
    }
}

/// The refusals that say nothing of the asker or the question: the computer was busy, or had just started.
const PASSING: [&str; 3] = ["busy", "in_progress", "signed_before_restart"];

fn said_by(answer: RemoteOpResult) -> Said {
    if answer.status == OpStatus::Done {
        return serde_json::from_value::<Answer>(answer.result).map_or(Said::No, |a| Said::Tasks(bounded(a.agents)));
    }
    match answer.refused_reason.as_deref() {
        Some(why) if PASSING.contains(&why) => Said::Silent,
        Some("unknown_op" | "peer_cannot_do_remote_ops") => Said::TooOld,
        // An ask is given up long before it could be a minute old, so the time it is refused for is a clock's.
        Some("stale_request") => Said::Clock,
        Some("unknown_sender" | "unverified_sender") => Said::Unchecked,
        Some(_) => Said::No,
        None if answer.status == OpStatus::Refused => Said::No,
        None => Said::Silent,
    }
}

/// Asks one computer. Only an install this computer trusts as the person's own is asked: never another person's computer,
/// paired or not, and never one that is only on the same network. `slug` is the agent that signs, if one runs here.
async fn ask(state: &AppState, slug: Option<&str>, peer: &LanInstance) -> Said {
    if peer.install_id.is_empty() {
        return Said::Unproven;
    }
    // Timed on its own: a slow check here is not the other computer's silence.
    let trust = crate::server::reactive::lan_continuity::instance_trust(state, &peer.install_id);
    if !matches!(tokio::time::timeout(ASK_FOR, trust).await, Ok(Ok(_))) {
        return Said::Unproven;
    }
    let Some(slug) = slug else { return Said::NotAsked };
    match tokio::time::timeout(ASK_FOR, super::send::call_peer_if_sent(state, slug, peer, OP, json!({}), REASON)).await {
        Err(_) => Said::Silent,
        Ok(Ok(answer)) => said_by(answer),
        Ok(Err(unsent)) => {
            tracing::debug!(host = %peer.hostname, why = ?unsent, "{OP}: not asked");
            Said::NotAsked
        }
    }
}

/// Asks each computer of `targets` that is due, each in a task of its own.
fn ask_the_due(state: &AppState, slug: Option<&str>, targets: &[(Key, LanInstance)], now: Instant) {
    let mut known = known();
    known.retain(|key, _| targets.iter().any(|(k, _)| k == key));
    for (key, peer) in targets {
        let one = known.entry(key.clone()).or_default();
        if !one.due(now) {
            continue;
        }
        one.asking_since = Some(now);
        let (state, slug, key, peer) = (state.clone(), slug.map(str::to_string), key.clone(), peer.clone());
        tokio::spawn(async move {
            let said = ask(&state, slug.as_deref(), &peer).await;
            if let Some(one) = self::known().get_mut(&key) {
                one.heard(said, now, Instant::now());
            }
        });
    }
}

/// The computers on the network that the map draws, each with its key.
fn targets(peers: &[LanInstance]) -> Vec<(Key, LanInstance)> {
    let own = crate::backend::lan::listeners::cached_local_addresses();
    crate::backend::swarm_remote::lan_sections(peers, &own)
        .into_iter()
        .map(|(section, peer)| ((section, peer.install_id.clone(), peer.version.clone()), peer))
        .collect()
}

/// `GET /api/v1/peer-tasks`: `{machines: {<section>: [{agent, total, tasks}]}, unread: {<section>: why}, asking}`. `machines` has
/// the computers whose answer is current, by the key of their section on the map; `unread` those of the person's own that have
/// none, with why (`no_answer`, `outdated`, `refused`, `clock`, or `not_asked` when this computer could not ask); `asking` says an answer
/// is still on its way, so it is worth asking again soon. For the app's own windows: the computers are asked in the name of one
/// of this computer's agents, which must not become a way for another agent to read what it may not see itself (it has `Tasks list` with a host).
pub(crate) async fn handle(State(state): State<AppState>, caller: Option<Extension<Caller>>) -> Response {
    if caller.is_some_and(|c| c.uid().is_some()) {
        return (StatusCode::FORBIDDEN, Json(json!({ "error": crate::backend::route_audience::PEER_TASKS }))).into_response();
    }
    let nothing = || Json(json!({ "machines": {}, "unread": {}, "asking": false })).into_response();
    if !super::enabled(&state) {
        return nothing();
    }
    let slug = super::fleet_sync::signer(&state);
    let targets = targets(&state.lan_discovery.get_instances());
    let now = Instant::now();
    ask_the_due(&state, slug.as_deref(), &targets, now);
    let known = known();
    let machines: HashMap<&str, &[AgentTasks]> = targets.iter().filter_map(|(key, _)| Some((key.0.as_str(), known.get(key)?.current(now)?))).collect();
    let unread: HashMap<&str, &str> = targets.iter().filter_map(|(key, _)| Some((key.0.as_str(), known.get(key)?.unread(now)?))).collect();
    let asking = targets.iter().any(|(key, _)| known.get(key).is_some_and(|k| k.asking(now)));
    Json(json!({ "machines": machines, "unread": unread, "asking": asking })).into_response()
}

#[cfg(test)]
#[path = "peer_tasks_tests.rs"]
mod tests;
