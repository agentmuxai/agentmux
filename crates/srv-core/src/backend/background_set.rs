// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What an agent has running in the background while no turn is in flight
//! (`docs/specs/SPEC_AGENT_STATE_BACKGROUND_WORK_2026_11_01.md` §5, §9 step 1).
//!
//! **Shadow only.** This decides nothing yet: no state, no surface reads it. Every
//! [`SAMPLE_EVERY_MS`] the fleet look hands over the agents that read Idle, and for each this works out
//! the set it would call Background and logs when an agent enters or leaves it (target
//! `background_shadow`), with a count for App health to read later ([`shadow_counts`]). A week of that
//! log sets the denylist and the grace period (D7) before the state is switched on.
//!
//! Two sources in this step: the declared background shells (`db_background_tasks` rows still
//! `running`) and the process trees an agent left behind (the pane's tracker). Background subagents and
//! Monitor come with the state itself (the Monitor's task type is not verified, §5).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use crate::backend::background_work;
use crate::backend::process_tracker::TrackedProcess;
use crate::backend::storage::background_tasks::{BackgroundTask, BackgroundTaskStatus};
use crate::backend::storage::store::Store;

/// A process tree counts once it has run this long: a command that is about to finish is not background work.
pub const GRACE_MS: u64 = 30_000;
/// A declared background shell with no pid to check counts for this long, then no more (rows have stuck
/// `running` before, #2518).
const NO_PID_FOR_MS: i64 = 30 * 60 * 1000;
/// A declared background shell keeps its idle agent from being stopped for at most this long: a dev server runs for good.
const KEEPS_ITS_AGENT_FOR_MS: i64 = 4 * 60 * 60 * 1000;
/// The same for a row with no pid to check, which may be one stuck `running`: longer than the idle window, not for long.
const UNCHECKED_KEEPS_FOR_MS: i64 = 2 * 60 * 60 * 1000;
/// How often the shadow looks. The tracker read is not free and a minute of latency costs nothing here.
const SAMPLE_EVERY_MS: u64 = 10_000;
/// Daemons that outlive the command that started them and are not work the agent waits on (sccache, a git
/// fsmonitor, build servers). A command line containing one of these is left out. The shadow log is what
/// completes this list (D7).
const DENY: [&str; 7] = ["sccache", "fsmonitor--daemon", "vbcscompiler", "mspdbsrv", "gradle daemon", "buildkitd", "rust-analyzer"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A shell command the agent put in the background (`run_in_background`).
    Shell,
    /// A process tree the agent's call left behind.
    Process,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub kind: Kind,
    pub label: String,
    pub started_at_ms: u64,
}

fn denied(label: &str) -> bool {
    let l = label.to_ascii_lowercase();
    DENY.iter().any(|d| l.contains(d))
}

/// The trees among `members` that count: past the grace period, and not a daemon on the denylist.
pub fn from_tracker(now_ms: u64, members: &[TrackedProcess]) -> Vec<Item> {
    background_work::trees("", "", members)
        .into_iter()
        .filter(|w| !denied(&w.label) && (w.started_at_ms == 0 || now_ms.saturating_sub(w.started_at_ms) >= GRACE_MS))
        .map(|w| Item { kind: Kind::Process, label: w.label, started_at_ms: w.started_at_ms })
        .collect()
}

/// The declared background shells that still run: a row counts while its pid is in the tracker, or, with
/// no pid, for [`NO_PID_FOR_MS`].
pub fn from_tasks(now_ms: i64, tasks: &[BackgroundTask], members: &[TrackedProcess]) -> Vec<Item> {
    tasks
        .iter()
        .filter(|t| t.status == BackgroundTaskStatus::Running)
        .filter(|t| match t.pid {
            Some(pid) => members.iter().any(|m| i64::from(m.pid) == pid),
            None => now_ms.saturating_sub(t.started_at_ms) < NO_PID_FOR_MS,
        })
        .map(|t| Item { kind: Kind::Shell, label: t.label.clone(), started_at_ms: t.started_at_ms.max(0) as u64 })
        .collect()
}

/// `members` without the processes of a declared shell's tree: its pid and everything below it. The shell
/// is counted once, as the shell.
fn without_declared(tasks: &[BackgroundTask], members: &[TrackedProcess]) -> Vec<TrackedProcess> {
    let mut claimed: Vec<u32> = members
        .iter()
        .filter(|m| tasks.iter().any(|t| t.status == BackgroundTaskStatus::Running && t.pid == Some(i64::from(m.pid))))
        .map(|m| m.pid)
        .collect();
    let mut i = 0;
    while i < claimed.len() {
        let parent = claimed[i];
        let children: Vec<u32> =
            members.iter().filter(|m| m.parent_pid == Some(parent) && !claimed.contains(&m.pid)).map(|m| m.pid).collect();
        claimed.extend(children);
        i += 1;
    }
    members.iter().filter(|m| !claimed.contains(&m.pid)).cloned().collect()
}

/// Everything one agent has in the background now: the declared shells, then the trees left behind that
/// are not one of those shells.
pub fn set_of(now_ms: u64, tasks: &[BackgroundTask], members: &[TrackedProcess]) -> Vec<Item> {
    let mut items = from_tasks(now_ms as i64, tasks, members);
    items.extend(from_tracker(now_ms, &without_declared(tasks, members)));
    items
}

/// What the agent in pane `block_id` has running in the background now: its declared background shells and the process
/// trees its calls left behind, past the grace period and not a daemon on the denylist. Empty when none, or when the
/// tracker or the store is not up. Blocking: reads the tracker and the store.
pub fn for_block(block_id: &str, now_ms: u64) -> Vec<Item> {
    let Some(registry) = crate::backend::process_tracker::registry::global() else { return Vec::new() };
    let members = registry.list_block(block_id);
    let store = STORE.get();
    let tasks = store.and_then(|s| s.background_task_list_for_block(block_id).ok()).unwrap_or_default();
    let in_container: Vec<String> = store
        .and_then(|s| s.background_container_running().ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|c| c.block_id == block_id)
        .map(|c| c.id)
        .collect();
    with_container_shells(set_of(now_ms, &tasks, &members), &tasks, &in_container)
}

/// `items` and the declared shells of a container agent that still run: the host cannot see their processes (the
/// pid is the container's own, kept apart), so they count while the container-side check says they run, however
/// long that is. `in_container` is the ids of the running calls the container filed a pid for.
fn with_container_shells(mut items: Vec<Item>, tasks: &[BackgroundTask], in_container: &[String]) -> Vec<Item> {
    for t in tasks.iter().filter(|t| t.status == BackgroundTaskStatus::Running && t.pid.is_none() && in_container.contains(&t.id)) {
        let item = Item { kind: Kind::Shell, label: t.label.clone(), started_at_ms: t.started_at_ms.max(0) as u64 };
        if !items.contains(&item) {
            items.push(item);
        }
    }
    items
}

/// Whether the agent in pane `block_id` may still be waiting on a background command of its own: a declared shell that
/// runs and is young enough. Stopped as idle, it would never be woken when the command ends. Processes left behind do not
/// count, or idle agents would never be stopped. A read that fails answers yes. Blocking: reads the tracker and the store.
pub fn awaits_a_command(store: &Store, block_id: &str, now_ms: i64) -> bool {
    let Ok(tasks) = store.background_task_list_for_block(block_id) else { return true };
    let members: Option<Vec<i64>> = crate::backend::process_tracker::registry::global()
        .map(|r| r.list_block(block_id).into_iter().map(|m| i64::from(m.pid)).collect());
    let in_container: Vec<String> = store
        .background_container_running()
        .unwrap_or_default()
        .into_iter()
        .filter(|c| c.block_id == block_id)
        .map(|c| c.id)
        .collect();
    a_command_keeps(&tasks, members.as_deref(), &in_container, now_ms)
}

/// [`awaits_a_command`] over what was read. `members`: the pids the tracker lists for the pane, `None` with no tracker to
/// ask. `in_container`: the ids of the pane's rows whose shell runs in a container.
fn a_command_keeps(tasks: &[BackgroundTask], members: Option<&[i64]>, in_container: &[String], now_ms: i64) -> bool {
    tasks.iter().filter(|t| t.status == BackgroundTaskStatus::Running).any(|t| {
        let age = now_ms.saturating_sub(t.started_at_ms);
        match (t.pid, members) {
            (Some(pid), Some(members)) => age < KEEPS_ITS_AGENT_FOR_MS && members.contains(&pid),
            (None, _) if in_container.contains(&t.id) => age < KEEPS_ITS_AGENT_FOR_MS,
            // No pid, or no tracker to look it up in: the row can't be checked.
            _ => age < UNCHECKED_KEEPS_FOR_MS,
        }
    })
}

/// Who entered or left the would-be Background set since the last look, and how long each who left was in it.
/// `before` is the set (block id → when it entered) the last look left; `now` is this look's.
fn changes(before: &mut HashMap<String, u64>, now: &HashMap<String, u64>, at_ms: u64) -> (Vec<String>, Vec<(String, u64)>) {
    let entered: Vec<String> = now.keys().filter(|b| !before.contains_key(*b)).cloned().collect();
    let left: Vec<(String, u64)> =
        before.iter().filter(|(b, _)| !now.contains_key(*b)).map(|(b, since)| (b.clone(), at_ms.saturating_sub(*since))).collect();
    let next: HashMap<String, u64> = now.keys().map(|b| (b.clone(), before.get(b).copied().unwrap_or(at_ms))).collect();
    *before = next;
    (entered, left)
}

static STORE: OnceLock<Arc<Store>> = OnceLock::new();
static LAST_SAMPLE_MS: AtomicU64 = AtomicU64::new(0);
static IN_SET: AtomicU32 = AtomicU32::new(0);
static ENTERED: AtomicU64 = AtomicU64::new(0);
static SET: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);

/// Where the declared background shells are read from. Called once, with the fleet source.
pub fn watch(store: Arc<Store>) {
    let _ = STORE.set(store);
}

/// How many agents are in the would-be Background set now, and how many times an agent has entered it
/// since srv started.
pub fn shadow_counts() -> (u32, u64) {
    (IN_SET.load(Ordering::Relaxed), ENTERED.load(Ordering::Relaxed))
}

/// One look, from the fleet's once-a-second observation: `idle` is the agents that read Idle (agent, block).
/// Only every [`SAMPLE_EVERY_MS`]. Blocking: reads the tracker and the store.
pub fn shadow_sample(idle: &[(String, String)], now_ms: u64) {
    let last = LAST_SAMPLE_MS.load(Ordering::Relaxed);
    if now_ms.saturating_sub(last) < SAMPLE_EVERY_MS || LAST_SAMPLE_MS.compare_exchange(last, now_ms, Ordering::Relaxed, Ordering::Relaxed).is_err() {
        return;
    }
    let Some(registry) = crate::backend::process_tracker::registry::global() else { return };
    let mut now: HashMap<String, u64> = HashMap::new();
    let mut named: HashMap<String, (String, Item, usize)> = HashMap::new();
    for (agent, block_id) in idle {
        let members = registry.list_block(block_id);
        let tasks = STORE.get().and_then(|s| s.background_task_list_for_block(block_id).ok()).unwrap_or_default();
        let items = set_of(now_ms, &tasks, &members);
        if let Some(first) = items.first().cloned() {
            now.insert(block_id.clone(), now_ms);
            named.insert(block_id.clone(), (agent.clone(), first, items.len()));
        }
    }
    let (entered, left) = {
        let mut guard = SET.lock().unwrap_or_else(|e| e.into_inner());
        changes(guard.get_or_insert_with(HashMap::new), &now, now_ms)
    };
    for block_id in &entered {
        if let Some((agent, first, n)) = named.get(block_id) {
            ENTERED.fetch_add(1, Ordering::Relaxed);
            tracing::info!(target: "background_shadow", agent = %agent, kind = ?first.kind, items = n, first = %first.label, "would be Background");
        }
    }
    for (block_id, for_ms) in &left {
        tracing::info!(target: "background_shadow", block = %block_id, for_s = for_ms / 1000, "no longer would be Background");
    }
    IN_SET.store(now.len() as u32, Ordering::Relaxed);
}

#[cfg(test)]
#[path = "background_set_tests.rs"]
mod tests;
