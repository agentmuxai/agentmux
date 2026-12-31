// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A task added to a factory's board starts work on it (docs/specs/SPEC_FACTORY_FROM_EXISTING_PARTS_2026_12_23.md §8).
//!
//! The tasks still waiting for that are the rows of `work_autostart.rs`. A few times a minute each is given to a free
//! agent of the next step's seat, by the same choices, limits and message as `Factory assign_next`. When it can't
//! start, the row says why. A claim by anyone ends the wait, so a task is started once. The start's own claim keeps
//! the row until the message has arrived: if AgentMux ends in between, the message is sent again, with the same claim,
//! once the agent is open. Several AgentMux programs can share a board: a start in flight is its maker's while that
//! runs, and one other takes it over once it has ended.

use std::collections::HashSet;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use agentmux_common::time::now_ms;
use serde_json::json;

use super::factory_operate::{
    again, choose, deliver, gather, in_flight, refuse_gate, refuse_held, refuse_limit, refuse_ready, route, stage_id, start_on, Choose, SeatCandidate,
    Started, MOVES,
};
use super::AppState;
use crate::backend::storage::store::Store;
use crate::backend::storage::work_autostart::Pending;
use crate::backend::storage::work_board::BoardTask;
use crate::backend::storage::work_boards::Board;
use crate::backend::storage::work_queue::{passes_floor, work_state};
use crate::backend::storage::work_spend::factory_stage_of;

const TICK: Duration = Duration::from_secs(10);
/// How long a task whose start message did not arrive waits before the next try.
const RETRY_MS: i64 = 5 * 60_000;
/// How long after this AgentMux began looking, or after the start, an agent that was told nothing may still open. The
/// same grace `work_tasks` gives claims over a start.
const RESUME_GRACE_MS: i64 = 10 * 60_000;
/// A mark not stamped for this long was left by a program that ended: a running one stamps its own every tick, since a
/// delivery has no fixed upper time.
const MARK_STALE_MS: i64 = 60_000;
/// Looks further apart than this mean the computer slept, or the program stalled: every mark looks quiet then, so quiet
/// is counted from now, which gives each running program the time to stamp its own.
const WOKE_GAP_MS: i64 = 30_000;
/// How long a reason stands against an AgentMux that has no one in the seat.
const WHY_FRESH_MS: i64 = 60_000;
/// Who the task's history and the message say started it.
const BY: &str = "agentmux";

/// The AgentMux that is looking.
struct Watcher {
    /// This run of the program: made at its start, so no other has it.
    id: String,
    /// When it began looking, or last woke.
    since: AtomicI64,
    /// When it last looked.
    looked: AtomicI64,
    /// Tasks whose message arrived while the row could not be removed.
    kept: Mutex<HashSet<String>>,
}

impl Watcher {
    fn new(id: impl Into<String>, now: i64) -> Self {
        Watcher { id: id.into(), since: AtomicI64::new(now), looked: AtomicI64::new(now), kept: Mutex::default() }
    }

    /// Note a look at `now`.
    fn looking(&self, now: i64) {
        if now - self.looked.swap(now, Ordering::Relaxed) > WOKE_GAP_MS {
            self.since.store(now, Ordering::Relaxed);
        }
    }

    fn kept(&self) -> std::sync::MutexGuard<'_, HashSet<String>> {
        self.kept.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Run the check for as long as the app does.
pub(crate) fn start(state: AppState) {
    let me = std::sync::Arc::new(Watcher::new(uuid::Uuid::new_v4().to_string(), now_ms()));
    // On its own, so a slow delivery never lets this program's marks go quiet.
    let (store, id) = (state.work_store.clone(), me.id.clone());
    tokio::spawn(async move {
        let mut every = tokio::time::interval(TICK);
        loop {
            every.tick().await;
            let (store, id) = (store.clone(), id.clone());
            if let Ok(Err(e)) = tokio::task::spawn_blocking(move || store.autostart_beat(&id, now_ms())).await {
                tracing::warn!(error = %e, "factory: starts in flight were not marked as still held");
            }
        }
    });
    tokio::spawn(async move {
        let mut every = tokio::time::interval(TICK);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            every.tick().await;
            pass(&state, &me).await;
        }
    });
}

/// What one look decided.
#[derive(Default)]
struct Look {
    starts: Vec<(Pending, Started)>,
    /// A reason changed, so the board is drawn again.
    changed: bool,
}

async fn pass(state: &AppState, me: &std::sync::Arc<Watcher>) {
    me.looking(now_ms());
    let store = state.work_store.clone();
    let pending = match tokio::task::spawn_blocking(move || store.autostart_pending()).await {
        Ok(Ok(pending)) if !pending.is_empty() => pending,
        _ => return,
    };
    let agents = gather(state);
    let store = state.work_store.clone();
    let floor = crate::backend::quota_mode::claim_floor(&state.config_watcher.get_full_config().settings.extra);
    let watcher = me.clone();
    let Ok(looked) = tokio::task::spawn_blocking(move || look(&store, &watcher, pending, agents, floor, now_ms())).await else { return };
    if looked.changed {
        crate::server::work_queue::publish_changed(state);
    }
    for (waiting, started) in looked.starts {
        let kept = match deliver(state, ("", BY), started).await {
            // A row that could not be removed is remembered, so the next look removes it and sends nothing.
            Ok(_) => state.work_store.autostart_drop(&waiting.work_id).inspect_err(|_| drop(me.kept().insert(waiting.work_id.clone()))),
            Err(why) => state.work_store.autostart_retry(&waiting.work_id, &sentence(&why), &me.id, now_ms()),
        };
        if let Err(e) = kept {
            tracing::warn!(error = %e, "factory: what became of a start was not written");
        }
    }
}

/// Claim what can start now, and write why for what can't.
fn look(store: &Store, me: &Watcher, pending: Vec<Pending>, mut agents: Vec<SeatCandidate>, floor: Option<i64>, now: i64) -> Look {
    let _one_at_a_time = MOVES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut out = Look::default();
    let mut ready: Vec<(Pending, BoardTask, Board)> = Vec::new();
    // A read that failed says nothing: only a board that is really gone may drop its tasks' rows.
    let Ok(boards) = store.work_boards_list(true, now) else { return out };
    let say = |work_id: &str, why: &str, here: bool| store.autostart_why(work_id, why, &me.id, here, now - WHY_FRESH_MS, now).unwrap_or(false);
    for waiting in pending {
        let Ok(task) = store.work_board_get(&waiting.work_id) else { continue };
        if !waiting.sending.is_empty() {
            finish(store, me, waiting, task.as_ref(), &agents, now, &mut out);
            continue;
        }
        let board = boards.iter().find(|b| b.id == waiting.board).cloned();
        let factory = store.factory_record_get(&waiting.board).map(|r| r.is_some());
        match (task, board, factory) {
            // An archived board is read-only: its tasks wait.
            (_, Some(board), Ok(true)) if board.archived => {}
            (Some(task), Some(board), Ok(true))
                if task.card.board_id == board.id
                    && task.item.attempts == waiting.attempts
                    && matches!(task.item.state.as_str(), work_state::OPEN | work_state::HELD) =>
            {
                // On hold, after another task or not due yet: the row already says so.
                if task.item.state == work_state::OPEN && refuse_ready(&task, now).is_ok() {
                    if waiting.tried_at == 0 || now - waiting.tried_at >= RETRY_MS {
                        ready.push((waiting, task, board));
                    }
                } else {
                    out.changed |= say(&waiting.work_id, "", true);
                }
            }
            // Claimed since, finished, cancelled, moved, gone, or a board that is no factory any more.
            (_, _, Ok(_)) => drop(store.autostart_drop_as(&waiting.work_id, "")),
            // A read that failed says nothing: look again next time.
            (_, _, Err(_)) => {}
        }
    }
    ready.sort_by(|a, b| {
        let rank = |t: &BoardTask| t.card.rank.unwrap_or(t.item.created_at as f64);
        b.1.item.priority.cmp(&a.1.item.priority).then(rank(&a.1).total_cmp(&rank(&b.1))).then(a.1.item.id.cmp(&b.1.item.id))
    });
    for (waiting, task, board) in ready {
        match begin(store, me, &task, &board, &agents, floor, now) {
            Ok(Some((started, agent))) => {
                // Taken now: the next task of this pass goes to someone else.
                if let Some(taken) = agents.iter_mut().find(|a| a.id == agent) {
                    taken.held += 1;
                    taken.state = "working".into();
                }
                out.starts.push((waiting, started));
            }
            // Another AgentMux is starting it.
            Ok(None) => {}
            Err(no) => out.changed |= say(&waiting.work_id, &sentence(&no.why), no.here),
        }
    }
    out
}

/// A start whose message is not known to have arrived. While the program that made it runs, its mark stays fresh and no
/// other touches it. A mark gone quiet is anyone's to take over, in one write, so only one does. Its own, seen here, is
/// one a write failed on: no delivery of this program is in flight while it looks.
fn finish(store: &Store, me: &Watcher, waiting: Pending, task: Option<&BoardTask>, agents: &[SeatCandidate], now: i64, out: &mut Look) {
    let mine = waiting.owner == me.id;
    if mine && me.kept().contains(&waiting.work_id) {
        if store.autostart_drop_as(&waiting.work_id, &waiting.sending).is_ok() {
            me.kept().remove(&waiting.work_id);
        }
        return;
    }
    let since = me.since.load(Ordering::Relaxed);
    let quiet = now - waiting.tried_at.max(since) >= MARK_STALE_MS;
    match task.map(|t| (t.item.state.as_str(), t.item.attempts, again(&waiting.sending, t))) {
        Some((_, _, Some((started, uid, agent)))) => {
            // Its agent may not be open yet just after a start: wait for it, but not for ever.
            let here = agents.iter().any(|a| if uid.is_empty() { a.id == agent } else { a.uid == uid });
            let take_over = || store.autostart_take_over(&waiting.work_id, &waiting.sending, &waiting.owner, waiting.tried_at, &me.id, now);
            if (mine || (quiet && (here || now - waiting.tried_at.max(since) >= RESUME_GRACE_MS))) && take_over().unwrap_or(false) {
                out.starts.push((waiting, started));
            }
        }
        // The claim is gone without a message: once no one can be making it, it waits like any other.
        Some((work_state::OPEN | work_state::HELD, attempts, None)) => {
            if quiet || mine {
                let _ = store.autostart_release(&waiting.work_id, &waiting.sending, attempts);
            }
        }
        _ => drop(store.autostart_drop_as(&waiting.work_id, &waiting.sending)),
    }
}

/// Why a task was not started, and whether this AgentMux has grounds to say so over another: it has someone in the
/// seat, or every AgentMux would say the same.
struct No {
    why: String,
    here: bool,
}

impl From<String> for No {
    fn from(why: String) -> Self {
        No { why, here: true }
    }
}

/// Claim `task` for an agent of the factory, or say why not. `None`: another AgentMux has just taken it.
fn begin(store: &Store, me: &Watcher, task: &BoardTask, board: &Board, agents: &[SeatCandidate], floor: Option<i64>, now: i64) -> Result<Option<(Started, String)>, No> {
    let from = factory_stage_of(task);
    let next = route(task, board, true);
    if !matches!(next.to, "research" | "progress") {
        return Err(String::from("This step has no work to start").into());
    }
    refuse_held(store, board, from)?;
    refuse_limit(store, board, next.to, now)?;
    refuse_gate(store, task, &super::kanban_counts::graph_of(store, board))?;
    let stage = stage_id(board, next.to);
    let seat = store.factory_stage_get(&board.id, &stage).map_err(|e| e.to_string())?.map(|o| o.seat).unwrap_or_default();
    if seat.trim().is_empty() {
        return Err(format!("No seat is set for the {stage} step, so there is no one to give it to").into());
    }
    let record = store.factory_record_get(&board.id).map_err(|e| e.to_string())?.map(|r| r.record).unwrap_or_default();
    let own = of_the_factory(&record, &seat, agents);
    let agent = choose(task, board, &seat, own.as_deref().unwrap_or(agents))
        .map_err(|why| No { here: matches!(why, Choose::Why("all busy" | "all limited")), why: words(why, &seat) })?;
    // Quota mode holds back what a claim with no id would not take.
    if floor.is_some_and(|floor| !passes_floor(&task.item, floor)) {
        return Err(String::from("Quota mode is tight").into());
    }
    let answer = json!({ "started": true, "task": task.card.task_ref, "agent": agent.id, "from": from, "to": next.to, "by": BY });
    let id = agent.id.clone();
    let mark = in_flight(task, &next, agent);
    if !store.autostart_take(&task.item.id, &me.id, &mark, now).map_err(|e| e.to_string())? {
        return Ok(None);
    }
    let started = start_on(store, task, &next, agent, ("factory_assign", &id), ("", BY), answer, now).inspect_err(|_| {
        let _ = store.autostart_release(&task.item.id, &mark, task.item.attempts);
    })?;
    Ok(Some((started, id)))
}

/// The agents the factory itself lists in `seat`, when it lists any: another factory's agent with the same seat name is
/// then left alone.
fn of_the_factory(record: &serde_json::Value, seat: &str, agents: &[SeatCandidate]) -> Option<Vec<SeatCandidate>> {
    let listed: Vec<&serde_json::Value> = record["seats_set"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| e["seat"].as_str().is_some_and(|s| s.eq_ignore_ascii_case(seat.trim())))
        .collect();
    let is_listed = |a: &SeatCandidate| {
        listed.iter().any(|e| [&e["agent"], &e["slug"]].iter().any(|v| v.as_str().is_some_and(|v| v == a.id || (!a.uid.is_empty() && v == a.uid))))
    };
    (!listed.is_empty()).then(|| agents.iter().filter(|a| is_listed(a)).cloned().collect())
}

fn words(why: Choose, seat: &str) -> String {
    match why {
        Choose::Aimed => "The agent it names is not one this factory can start".into(),
        Choose::Why("all busy") => format!("Every {seat} agent is busy"),
        Choose::Why("all limited") => format!("Every {seat} agent is out of quota or signed out"),
        Choose::Why("none in the group") => format!("No {seat} agent is in the group the task names"),
        Choose::Why(_) => format!("No open agent holds the {seat} seat"),
    }
}

/// A refusal as a line for the task's row.
fn sentence(why: &str) -> String {
    let why = why.strip_prefix("REFUSED: ").unwrap_or(why);
    let mut chars = why.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

#[cfg(test)]
#[path = "factory_starts_tests.rs"]
mod tests;
