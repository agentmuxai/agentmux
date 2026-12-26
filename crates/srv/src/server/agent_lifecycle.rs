// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What keeps agents that outlive their pane from piling up
//! (`docs/specs/SPEC_ALWAYS_AVAILABLE_AGENTS_2026_10_27.md` §7, D5 and D6; P4a). With
//! `agents:always_available` on, closing a pane no longer stops its agent, so two limits stand in for
//! the pane:
//!
//! - **Idle stop (D5).** An agent with no view (its block is parked) that has been idle for the window
//!   (`agents:idle_stop_minutes`, default 60, 0 = never; `agent:idle_stop_minutes` on its block
//!   overrides it; the agent definition's `idle_timeout_minutes` comes first: -1 never, a number its own
//!   minutes, 0 the host's) is stopped by a sweep once a minute. It stays addressable: a message starts it and
//!   resumes its session (`jekt_start`). Never stopped: an agent in a turn, one waiting on the user, one
//!   that holds a claimed Kanban task or has a held message, one that holds the build slot, or one with
//!   background work or a session timer still going (`background_set`, `in_session_work`).
//! - **Cap (D6).** A start (`agent_attach::start_agent`: `agent.start`, a message, a Job) is admitted
//!   while fewer than `agents:max_running` (default 24, 0 = no cap) agent processes run and, on Windows,
//!   commit use is under `agents:commit_limit_pct` (default 85, 0 = off). Over either, the agent idle
//!   longest with no view is stopped to make room; when none can be, the start is refused with
//!   `capacity:` and a message stays held.
//!
//! An agent that is shown in a pane is never stopped by either: it has a view. Off, none of this runs.

use std::collections::HashMap;
use std::time::Duration;

use crate::backend::agent_state::{agent_status_of_block, AgentState};
use crate::backend::{blockcontroller, obj};

use super::AppState;

pub const SETTING_IDLE_STOP_MINUTES: &str = "agents:idle_stop_minutes";
pub const SETTING_MAX_RUNNING: &str = "agents:max_running";
pub const SETTING_COMMIT_LIMIT_PCT: &str = "agents:commit_limit_pct";
/// Block meta: this agent's own idle window in minutes (0 = never stop it).
pub const META_IDLE_STOP_MINUTES: &str = "agent:idle_stop_minutes";

const DEFAULT_IDLE_STOP_MINUTES: f64 = 60.0;
const DEFAULT_MAX_RUNNING: f64 = 24.0;
const DEFAULT_COMMIT_LIMIT_PCT: f64 = 85.0;
/// How often the idle sweep runs.
const SWEEP_EVERY: Duration = Duration::from_secs(60);

/// The limits, from settings. `None`: that limit is off.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Policy {
    pub idle_stop_ms: Option<u64>,
    pub max_running: Option<usize>,
    pub commit_limit_pct: Option<f64>,
}

impl Policy {
    pub(crate) fn from_extra(extra: &HashMap<String, serde_json::Value>) -> Self {
        let num = |key: &str, default: f64| extra.get(key).and_then(|v| v.as_f64()).unwrap_or(default);
        let on = |n: f64| (n > 0.0).then_some(n);
        Self {
            idle_stop_ms: on(num(SETTING_IDLE_STOP_MINUTES, DEFAULT_IDLE_STOP_MINUTES)).map(|m| (m * 60_000.0) as u64),
            max_running: on(num(SETTING_MAX_RUNNING, DEFAULT_MAX_RUNNING)).map(|n| n as usize),
            commit_limit_pct: on(num(SETTING_COMMIT_LIMIT_PCT, DEFAULT_COMMIT_LIMIT_PCT)),
        }
    }
}

fn policy(state: &AppState) -> Policy {
    Policy::from_extra(&state.config_watcher.get_full_config().settings.extra)
}

/// A running agent process and what the policy needs to know about it.
#[derive(Debug, Clone)]
pub(crate) struct Live {
    pub block_id: String,
    /// The agent's slug (what a Kanban claim and the build slot name), else its id.
    pub agent_id: String,
    pub uid: String,
    /// In no tab: nobody is looking at it.
    pub parked: bool,
    pub state: Option<AgentState>,
    pub since_ms: u64,
    /// The block's own window: `Some(None)` never stop it, `Some(Some(ms))` its own window.
    pub idle_override: Option<Option<u64>>,
}

impl Live {
    /// Idle with no view, so it may be stopped to make room. An agent set to never stop is not.
    pub(crate) fn evictable(&self) -> bool {
        self.parked && self.state == Some(AgentState::Idle) && self.idle_override != Some(None)
    }

    /// Idle with no view for longer than its window (`default_ms` unless the block sets its own).
    pub(crate) fn idle_expired(&self, now_ms: u64, default_ms: Option<u64>) -> bool {
        let window = self.idle_override.unwrap_or(default_ms);
        self.evictable() && window.is_some_and(|w| now_ms.saturating_sub(self.since_ms) >= w)
    }
}

/// When each parked agent block was first seen without a view (ms). The agent-state tracker times how
/// long a state has lasted, shown in a pane or not; the idle window is for the time with no view.
fn view_lost_at() -> &'static std::sync::Mutex<HashMap<String, u64>> {
    static LOST: std::sync::OnceLock<std::sync::Mutex<HashMap<String, u64>>> = std::sync::OnceLock::new();
    LOST.get_or_init(Default::default)
}

/// Move each parked agent's `since_ms` up to when it was first seen parked, and forget blocks that are
/// shown again or gone. A sweep sees a pane's closing within a minute, so the window can only run long.
fn idle_from_view_lost(lost: &mut HashMap<String, u64>, lives: &mut [Live], now: u64) {
    lost.retain(|block_id, _| lives.iter().any(|l| l.parked && l.block_id == *block_id));
    for l in lives.iter_mut().filter(|l| l.parked) {
        let first_parked = *lost.entry(l.block_id.clone()).or_insert(now);
        l.since_ms = l.since_ms.max(first_parked);
    }
}

/// The block's own idle window: `Some(None)` never stop it, `Some(Some(ms))` its own window.
pub(crate) fn idle_override_of(block: &obj::Block) -> Option<Option<u64>> {
    block.meta.get(META_IDLE_STOP_MINUTES).and_then(|v| v.as_f64()).map(|m| (m > 0.0).then(|| (m * 60_000.0) as u64))
}

/// The window a definition's `idle_timeout_minutes` sets: `-1` never stops the agent, a positive number is its own
/// minutes, and `0` (every definition's default) leaves it to the block's setting and the host's.
pub(crate) fn definition_idle_override(minutes: i64) -> Option<Option<u64>> {
    match minutes {
        m if m < 0 => Some(None),
        0 => None,
        m => Some(Some(m as u64 * 60_000)),
    }
}

/// The agent's own idle window, from its definition and else its block: `Some(None)` never stop it, `Some(Some(ms))` its
/// own window, `None` the host's.
fn own_idle_override(state: &AppState, uid: &str, block: &obj::Block) -> Option<Option<u64>> {
    let from_definition = state.mstore.agent_def_get(uid).ok().flatten().and_then(|d| definition_idle_override(d.idle_timeout_minutes));
    from_definition.or_else(|| idle_override_of(block))
}

/// The idle window that applies to `block`: its own, else the default (`None`: no window).
pub(crate) fn idle_window_of(state: &AppState, block: &obj::Block) -> Option<u64> {
    let uid = crate::sagas::park_agents::agent_of_block(state, &block.oid, block).map(|a| a.id);
    let own = match uid {
        Some(uid) => own_idle_override(state, &uid, block),
        None => idle_override_of(block),
    };
    own.unwrap_or(policy(state).idle_stop_ms)
}

/// The agent processes running now, one per agent block that has a live controller.
pub(crate) fn live_agents(state: &AppState) -> Vec<Live> {
    let mstore = &state.mstore;
    let now = agentmux_common::time::now_ms_u64();
    let Ok(blocks) = super::app_api::agent_block::blocks_in_tabs_or_parked(mstore) else {
        return Vec::new();
    };
    let mut lives: Vec<Live> = blocks
        .into_iter()
        .filter_map(|(block, tab)| {
            let controller = blockcontroller::get_controller(&block.oid)?;
            if controller.get_runtime_status().shellprocstatus != blockcontroller::STATUS_RUNNING {
                return None;
            }
            let agent = crate::sagas::park_agents::agent_of_block(state, &block.oid, &block)?;
            let slug = mstore.agent_def_get(&agent.id).ok().flatten().map(|d| d.slug).filter(|s| !s.is_empty());
            let status = agent_status_of_block(mstore, &block.oid);
            let idle_override = own_idle_override(state, &agent.id, &block);
            Some(Live {
                block_id: block.oid.clone(),
                agent_id: slug.unwrap_or_else(|| agent.id.clone()),
                uid: agent.id,
                parked: tab.is_none(),
                state: status.map(|s| s.state),
                since_ms: status.map_or(now, |s| s.since_ms),
                idle_override,
            })
        })
        .collect();
    idle_from_view_lost(&mut view_lost_at().lock().unwrap_or_else(|e| e.into_inner()), &mut lives, now);
    lives
}

/// The ids of the agents running in this process: the only ones whose memory folders it looks at
/// (`native_drift::OwnedAgents`). `Live::uid` is the `db_agents` row id, the same id as the agent
/// definition and the memory roster (`AgentInstance::id == definition_id`, `row.rs`).
pub(crate) fn running_agent_ids(state: &AppState) -> std::collections::HashSet<String> {
    live_agents(state).into_iter().map(|l| l.uid).collect()
}

/// Why this agent is not stopped even when idle: it holds a claimed Kanban task, has a message held
/// for it, holds the build slot, waits on a background command it started, or holds work or a timer inside its
/// session that a stop would end. `None`: nothing keeps it.
pub(crate) fn exempt(state: &AppState, live: &Live) -> Option<&'static str> {
    exempt_agent(state, &live.agent_id, &live.uid)
        .or_else(|| {
            let now = agentmux_common::time::now_ms();
            crate::backend::background_set::awaits_a_command(&state.mstore, &live.block_id, now).then_some("waits on a background command")
        })
        .or_else(|| crate::backend::in_session_work::keeps_awake(&live.block_id, agentmux_common::time::now_ms_u64()))
}

/// [`exempt`] for the agent `uid`, whose slug (else its id) is `agent_id`: what a Kanban claim and
/// the build slot name.
pub(crate) fn exempt_agent(state: &AppState, agent_id: &str, uid: &str) -> Option<&'static str> {
    // A read that fails keeps the agent: stopping it on a guess could drop work.
    match state.work_store.work_queue_claimed_by(agent_id, uid) {
        Ok(claimed) if claimed.is_empty() => {}
        Ok(_) => return Some("holds a claimed task"),
        Err(_) => return Some("its claimed tasks could not be read"),
    }
    match state.mstore.jekt_held_targets() {
        Ok(held) if !held.iter().any(|t| t == uid) => {}
        Ok(_) => return Some("has a held message"),
        Err(_) => return Some("its held messages could not be read"),
    }
    if build_slot_holder().is_some_and(|holder| holder.eq_ignore_ascii_case(agent_id)) {
        return Some("holds the build slot");
    }
    let now_secs = agentmux_common::time::now_ms_u64() / 1000;
    if agentmux_common::build_slot::lock_dir().is_some_and(|root| agentmux_common::build_slot::is_waiting(&root, agent_id, now_secs)) {
        return Some("waits for the build slot");
    }
    None
}

/// The agent that holds the host's build slot (`~/.agentmux/shared/locks/build-slot.sh`), if any.
fn build_slot_holder() -> Option<String> {
    let owner = agentmux_common::home::dir()?.join(".agentmux").join("shared").join("locks").join("build").join("slot").join("owner");
    holder_in(&std::fs::read_to_string(owner).ok()?)
}

/// The `agent=` line of a build-slot owner file.
fn holder_in(owner_file: &str) -> Option<String> {
    owner_file.lines().find_map(|l| l.strip_prefix("agent=")).map(|a| a.trim().to_string()).filter(|a| !a.is_empty())
}

/// Stop `live`'s process (the block, the transcript and the session stay), recorded as AgentMux's own stop
/// and not one somebody chose, so a message starts it again.
async fn stop(state: &AppState, live: &Live, why: &str) -> bool {
    match crate::sagas::agent_teardown::stop_by_agentmux(state, &live.block_id, why).await {
        Ok(_) => {
            tracing::info!(agent = %live.agent_id, block_id = %live.block_id, "agent lifecycle: stopped it ({why})");
            true
        }
        Err(e) => {
            tracing::warn!(agent = %live.agent_id, block_id = %live.block_id, "agent lifecycle: could not stop it ({why}): {e}");
            false
        }
    }
}

/// The words of a note to the lead of an agent that was stopped to make room for another's start: who, why,
/// what it was working on (its goal, cut short), and how to get it back.
fn stop_note(victim: &str, started: &str, why: &str, goal: Option<&str>) -> String {
    let mut note = format!("Your agent {victim} was stopped to make room for starting {started} ({why}).");
    if let Some(goal) = goal.map(str::trim).filter(|g| !g.is_empty()) {
        let short: String = goal.chars().take(160).collect();
        note.push_str(&format!(" It was working on: {short}{}.", if short.len() < goal.len() { "…" } else { "" }));
    }
    note.push_str(" Start it again with Agents start once there is room.");
    note
}

/// Tell the stopped agent's lead (see `worker_notes::tell_leader`) that admission stopped it: losing an agent
/// in silence is what this exists to prevent.
fn tell_leader_of_stop(state: &AppState, victim: &Live, started: &str, why: &str) {
    let name_of = |id: &str| state.mstore.agent_def_get(id).ok().flatten().map(|d| d.name).unwrap_or_else(|| id.to_string());
    let goal = state.mstore.get::<obj::Block>(&victim.block_id).ok().flatten().and_then(|b| crate::backend::work_facts::goal_of(&b.meta));
    let note = stop_note(&name_of(&victim.uid), &name_of(started), why, goal.as_deref());
    if !crate::backend::worker_notes::tell_leader(&state.mstore, &victim.uid, &note) {
        tracing::info!(agent = %victim.agent_id, "agent lifecycle: no leader to tell that it was stopped to make room");
    }
}

/// Tell the stopped agent's lead that the idle sweep stopped it. A note that waits for the lead's next turn: a stop for
/// idleness is ordinary, and not worth a turn of its own.
fn tell_leader_of_idle_stop(state: &AppState, victim: &Live) {
    let name = state.mstore.agent_def_get(&victim.uid).ok().flatten().map(|d| d.name).unwrap_or_else(|| victim.agent_id.clone());
    let note = format!("Your agent {name} was stopped after sitting idle with no view. A message to it starts it again.");
    crate::backend::worker_notes::tell_leader_held(&state.mstore, &victim.uid, &note, &format!("idle-stop:{}", victim.uid));
}

/// One idle sweep: stop each agent with no view that has been idle past its window and that nothing
/// keeps running. Returns how many were stopped.
pub(crate) async fn sweep_once(state: &AppState) -> usize {
    if !crate::sagas::park_agents::enabled(state) {
        return 0;
    }
    let default_ms = policy(state).idle_stop_ms;
    let now = agentmux_common::time::now_ms_u64();
    let mut stopped = 0;
    for live in live_agents(state) {
        if live.idle_expired(now, default_ms) && exempt(state, &live).is_none() && stop(state, &live, "idle with no view").await {
            tell_leader_of_idle_stop(state, &live);
            stopped += 1;
        }
    }
    stopped
}

/// Run the idle sweep once a minute.
pub(crate) fn install(state: &AppState) {
    // An agent that starts a turn is wanted running, whatever stopped it before.
    super::agent_wanted_running::install(state.broker.clone(), state.mstore.clone(), state.event_bus.clone());
    // A turn the harness cancelled mid-task is resumed once when the agent still holds a claimed task.
    super::agent_cancelled::install(state.broker.clone(), state.clone());
    // An agent whose processes reach their memory limit is told, in a note and in its pane.
    super::agent_memory_limit::install(state);
    let state = state.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(SWEEP_EVERY).await;
            sweep_once(&state).await;
        }
    });
}

/// Commit use as a percentage of the commit limit, where the host reports it (Windows:
/// `GlobalMemoryStatusEx`). `None` elsewhere: Linux overcommits and macOS has no commit limit, so no
/// figure means no refusal.
pub(crate) fn commit_used_pct() -> Option<f64> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut mem: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        mem.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if unsafe { GlobalMemoryStatusEx(&mut mem) } != 0 && mem.ullTotalPageFile > 0 {
            return Some((mem.ullTotalPageFile - mem.ullAvailPageFile) as f64 / mem.ullTotalPageFile as f64 * 100.0);
        }
    }
    None
}

/// The commit (GB) the host can hold in all, where it reports one (Windows: `GlobalMemoryStatusEx`).
pub(crate) fn commit_total_gb() -> Option<f64> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut mem: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        mem.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if unsafe { GlobalMemoryStatusEx(&mut mem) } != 0 && mem.ullTotalPageFile > 0 {
            return Some(mem.ullTotalPageFile as f64 / (1024.0 * 1024.0 * 1024.0));
        }
    }
    None
}

/// What stopping one idle agent frees, in GB of commit: a `claude.exe` holds about 1 GB of private commit
/// (`agents::runner::DEFAULT_AGENT_COMMIT_RESERVE_GB` has the measurement).
const COMMIT_FREED_BY_ONE_STOP_GB: f64 = 1.0;

/// Whether stopping one idle agent can bring commit use down to the limit. `Err` says how much has to go
/// and that nothing was stopped, so a start that stops an agent for nothing is never made. With no total
/// to size the shortfall against (non-Windows, or a failed read) it cannot tell, and the stop goes ahead.
fn one_stop_brings_commit_down(used_pct: f64, limit_pct: f64, total_gb: Option<f64>) -> Result<(), String> {
    let Some(total) = total_gb else { return Ok(()) };
    let short_gb = (used_pct - limit_pct) / 100.0 * total;
    if short_gb <= COMMIT_FREED_BY_ONE_STOP_GB {
        return Ok(());
    }
    Err(format!(
        "capacity: memory commit is at {used_pct:.0}% (the limit is {limit_pct:.0}%): about {short_gb:.1} GB has to be freed and stopping one idle agent frees about {COMMIT_FREED_BY_ONE_STOP_GB:.0} GB, so no agent was stopped. Free memory (close programs or stop agents), then start it again"
    ))
}

/// The commit use and limit (percent) when use is over the limit, whichever limit `over_limit` names first
/// (it names the cap before commit): a stop for the cap is as useless as one for commit when commit use is
/// past what one stop frees.
fn commit_over(policy: &Policy, used_pct: Option<f64>) -> Option<(f64, f64)> {
    match (used_pct, policy.commit_limit_pct) {
        (Some(used), Some(limit)) if used > limit => Some((used, limit)),
        _ => None,
    }
}

/// Which limit a start is over, and why.
#[derive(Debug, PartialEq)]
enum Over {
    Cap(String),
    Commit(String),
}

impl Over {
    fn why(&self) -> &str {
        match self {
            Over::Cap(why) | Over::Commit(why) => why,
        }
    }
}

/// Whether the host is at its cap or over its commit limit, given the agents running.
fn over_limit(policy: &Policy, running: usize, commit_pct: Option<f64>) -> Option<Over> {
    if let Some(max) = policy.max_running.filter(|max| running >= *max) {
        return Some(Over::Cap(format!("{running} agents are running (the limit is {max})")));
    }
    match (policy.commit_limit_pct, commit_pct) {
        (Some(limit), Some(used)) if used > limit => Some(Over::Commit(format!("memory commit is at {used:.0}% (the limit is {limit:.0}%)"))),
        _ => None,
    }
}

/// How long an admitted start counts as running before its process shows as such.
const PENDING_FOR: Duration = Duration::from_secs(90);

/// Starts admitted but not yet seen running, so a burst of starts counts each other.
/// Each entry holds a `Weak` to its instance's store: that keeps the store's address from being reused
/// while the entry exists, and an entry whose store is gone (a test's) is dropped.
type Reservation = (std::sync::Weak<crate::backend::storage::store::Store>, std::time::Instant);

fn pending() -> &'static std::sync::Mutex<HashMap<String, Reservation>> {
    static PENDING: std::sync::OnceLock<std::sync::Mutex<HashMap<String, Reservation>>> = std::sync::OnceLock::new();
    PENDING.get_or_init(Default::default)
}

/// The reservations a batch made ([`admit_batch`]): only these let their agent's start through without
/// counting the room again, and only once. An ordinary reservation (a start that was admitted) does not,
/// or an agent started, stopped and started again within [`PENDING_FOR`] would skip the cap.
fn batch_held() -> &'static std::sync::Mutex<std::collections::HashSet<String>> {
    static HELD: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> = std::sync::OnceLock::new();
    HELD.get_or_init(Default::default)
}

/// The key of an admitted start: per store, so two instances in one process (tests) do not count each other.
fn pending_key(state: &AppState, agent_id: &str) -> String {
    format!("{:p}:{agent_id}", std::sync::Arc::as_ptr(&state.mstore))
}

/// The admitted starts of this instance that are not yet running and not yet [`PENDING_FOR`] old. One
/// seen among `live` is dropped for good: it counts as itself from then on, and if it is stopped to
/// make room it must not count a second time.
fn pending_not_running(state: &AppState, live: &[Live]) -> usize {
    let prefix = pending_key(state, "");
    let mut pending = pending().lock().unwrap_or_else(|e| e.into_inner());
    pending.retain(|key, (store, at)| {
        if at.elapsed() >= PENDING_FOR || store.strong_count() == 0 {
            return false;
        }
        match key.strip_prefix(prefix.as_str()) {
            Some(id) => !live.iter().any(|l| l.uid == id || l.agent_id == id),
            None => true,
        }
    });
    pending.keys().filter(|key| key.starts_with(prefix.as_str())).count()
}

/// Whether `agent_id` holds a reservation that has not run out.
fn is_reserved(state: &AppState, agent_id: &str) -> bool {
    pending().lock().unwrap_or_else(|e| e.into_inner()).get(&pending_key(state, agent_id)).is_some_and(|(store, at)| at.elapsed() < PENDING_FOR && store.strong_count() > 0)
}

/// Whether `agent_id`'s start is the one a batch reserved room for, taking that claim: the next start
/// of the agent is counted as any other.
fn take_batch_claim(state: &AppState, agent_id: &str) -> bool {
    let key = pending_key(state, agent_id);
    is_reserved(state, agent_id) && batch_held().lock().unwrap_or_else(|e| e.into_inner()).remove(&key)
}

/// A start that was admitted did not happen (the agent is unknown, its provider has no headless mode, its
/// CLI is missing): its room is free again.
pub(crate) fn release_start(state: &AppState, agent_id: &str) {
    let key = pending_key(state, agent_id);
    batch_held().lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
    pending().lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
}

/// The room [`admit_batch`] claimed under the stand-in key `from` is now the agent `to`'s, in one step:
/// a batch that makes its agents as it goes (spawn) keeps its room under stand-ins until each exists,
/// and the agent's own start must find its room reserved, not count it against itself.
pub(crate) fn rekey_reservation(state: &AppState, from: &str, to: &str) {
    let mut pending = pending().lock().unwrap_or_else(|e| e.into_inner());
    let (from_key, to_key) = (pending_key(state, from), pending_key(state, to));
    if let Some(reservation) = pending.remove(&from_key) {
        pending.insert(to_key.clone(), reservation);
        let mut claims = batch_held().lock().unwrap_or_else(|e| e.into_inner());
        if claims.remove(&from_key) {
            claims.insert(to_key);
        }
    }
}

/// One admission at a time: the count, the stop that makes room and the claim of the room are one step.
fn admission() -> &'static tokio::sync::Mutex<()> {
    static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    &LOCK
}

/// May `agent_id` be started? Yes when it already runs, when nothing is over a limit, or when an idle
/// agent with no view can be stopped to make room; otherwise `Err("capacity: ...")`.
pub(crate) async fn admit_start(state: &AppState, agent_id: &str) -> Result<(), String> {
    admit(state, agent_id, commit_used_pct, commit_total_gb, true).await
}

pub(crate) async fn admit_start_with(state: &AppState, agent_id: &str, commit_pct: impl Fn() -> Option<f64>) -> Result<(), String> {
    admit(state, agent_id, commit_pct, || None, true).await
}

/// [`admit_start_with`] with the host's commit total given too: with one, a stop that cannot free enough is
/// not made.
#[cfg(test)]
pub(crate) async fn admit_start_with_total(state: &AppState, agent_id: &str, commit_pct: impl Fn() -> Option<f64>, commit_total: impl Fn() -> Option<f64>) -> Result<(), String> {
    admit(state, agent_id, commit_pct, commit_total, true).await
}

/// Why `agent_id`'s start would be refused now: [`admit_start`] without its side effects (it stops no one
/// and claims no room), so a sender is not told "starting" about a start that will not happen. `None`:
/// it would go ahead, or no limit applies.
pub(crate) fn start_blocked(state: &AppState, agent_id: &str) -> Option<String> {
    start_blocked_with(state, agent_id, commit_used_pct, commit_total_gb)
}

/// Why the agent `agent_id`, as it is set up, can't run at all, whatever the limits say: a start would only reach a turn
/// that refuses every message. Today: a Codex agent in a container that is on a model route.
pub(crate) fn cannot_run(state: &AppState, agent_id: &str) -> Option<&'static str> {
    use crate::backend::model_gateway::launch;
    let def = state.mstore.agent_def_get(agent_id).ok().flatten()?;
    let harness = state.id_store.resolve_effective_provider_id(&def);
    let in_container = crate::backend::runtime_adapter::RuntimeKind::of_agent_type(&def.agent_type).is_container();
    launch::container_route_refusal(&harness, in_container, launch::choice_of(&state.mstore, &def.id).is_some())
}

pub(crate) fn start_blocked_with(state: &AppState, agent_id: &str, commit_pct: impl Fn() -> Option<f64>, commit_total: impl Fn() -> Option<f64>) -> Option<String> {
    let live = live_agents(state);
    if live.iter().any(|l| l.uid == agent_id || l.agent_id == agent_id) {
        return None;
    }
    if let Some(why) = cannot_run(state, agent_id) {
        return Some(why.to_string());
    }
    // A host agent in a folder a container agent can write waits for the person, whatever the limits say.
    if let Some(why) = state.mstore.agent_def_get(agent_id).ok().flatten().and_then(|def| crate::backend::folder_overlap::waiting_reason(&state.mstore, &def)) {
        return Some(why);
    }
    if !crate::sagas::park_agents::enabled(state) || is_reserved(state, agent_id) {
        return None;
    }
    let policy = policy(state);
    let used = commit_pct();
    let over = over_limit(&policy, live.len() + pending_not_running(state, &live), used)?;
    if let Some((used, limit)) = commit_over(&policy, used) {
        if let Err(why) = one_stop_brings_commit_down(used, limit, commit_total()) {
            return Some(why);
        }
    }
    let can_stop_one = live.iter().any(|l| l.evictable() && exempt(state, l).is_none());
    (!can_stop_one).then(|| format!("capacity: {}, and no agent with no view is idle enough to stop for it", over.why()))
}

/// [`admit_start`] for a start that must not cost another agent its process (restart resume): over a limit
/// it is refused with `Err("capacity: ...")` where `admit_start` would stop an idle agent to make room.
/// The check and the claim of the room are one step under the admission lock.
pub(crate) async fn admit_start_without_eviction(state: &AppState, agent_id: &str) -> Result<(), String> {
    admit(state, agent_id, commit_used_pct, commit_total_gb, false).await
}

async fn admit(state: &AppState, agent_id: &str, commit_pct: impl Fn() -> Option<f64>, commit_total: impl Fn() -> Option<f64>, evict: bool) -> Result<(), String> {
    if !crate::sagas::park_agents::enabled(state) {
        return Ok(());
    }
    // A batch already claimed this agent's room (`admit_batch`): its start is the one that room is for.
    if take_batch_claim(state, agent_id) {
        return Ok(());
    }
    let policy = policy(state);
    if policy.max_running.is_none() && policy.commit_limit_pct.is_none() {
        return Ok(());
    }
    let _one_at_a_time = admission().lock().await;
    let mut live = live_agents(state);
    if live.iter().any(|l| l.uid == agent_id || l.agent_id == agent_id) {
        return Ok(());
    }
    let mut could_not_stop = std::collections::HashSet::new();
    let mut stopped_for_commit = None;
    loop {
        let used = commit_pct();
        let Some(over) = over_limit(&policy, live.len() + pending_not_running(state, &live), used) else {
            let reservation = (std::sync::Arc::downgrade(&state.mstore), std::time::Instant::now());
            pending().lock().unwrap_or_else(|e| e.into_inner()).insert(pending_key(state, agent_id), reservation);
            return Ok(());
        };
        if !evict {
            return Err(format!("capacity: {}, and this start does not stop other agents", over.why()));
        }
        // The commit figure may not fall until a stopped process has fully exited: one stop per start,
        // not every idle agent for a figure that is slow to move (or held up by something else).
        let commit_over = commit_over(&policy, used);
        if let (Some((used, limit)), Some(stopped)) = (commit_over, &stopped_for_commit) {
            return Err(format!("capacity: memory commit is at {used:.0}% (the limit is {limit:.0}%), and stopping {stopped} did not bring it down"));
        }
        if let Some((used, limit)) = commit_over {
            one_stop_brings_commit_down(used, limit, commit_total())?;
        }
        let victim = live
            .iter()
            .filter(|l| l.evictable() && !could_not_stop.contains(&l.block_id) && exempt(state, l).is_none())
            .min_by_key(|l| l.since_ms)
            .cloned();
        let Some(victim) = victim else {
            return Err(format!("capacity: {}, and no agent with no view is idle enough to stop for it", over.why()));
        };
        if stop(state, &victim, &format!("to make room: {}", over.why())).await {
            tell_leader_of_stop(state, &victim, agent_id, over.why());
            if commit_over.is_some() {
                stopped_for_commit = Some(victim.agent_id.clone());
            }
            live.retain(|l| l.block_id != victim.block_id);
        } else {
            could_not_stop.insert(victim.block_id);
        }
    }
}

/// An agent a batch would start: the key its room is held under (its id, or a stand-in while it does
/// not exist yet) and the name a refusal gives it.
pub(crate) struct Wanted {
    pub key: String,
    pub label: String,
}

/// "A", "A and B", "A, B and C".
fn names_in_words(labels: &[&str]) -> String {
    match labels {
        [] => String::new(),
        [only] => (*only).to_string(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

/// May all of `wanted` start? A batch never stops an agent to make room (a start may stop one idle
/// agent with no view; five of them stopping five would be a mass stop nobody asked for), and it is
/// admitted whole or refused whole. Those already running need no room. With `reserve` the room is
/// claimed under the same lock as the check, so a start that comes between this and the batch's own
/// cannot take it; [`release_batch`] gives it back when the batch is done or failed.
pub(crate) async fn admit_batch(state: &AppState, wanted: &[Wanted], reserve: bool) -> Result<(), String> {
    admit_batch_with(state, wanted, reserve, commit_used_pct).await
}

pub(crate) async fn admit_batch_with(state: &AppState, wanted: &[Wanted], reserve: bool, commit_pct: impl Fn() -> Option<f64>) -> Result<(), String> {
    if !crate::sagas::park_agents::enabled(state) {
        return Ok(());
    }
    let policy = policy(state);
    if policy.max_running.is_none() && policy.commit_limit_pct.is_none() {
        return Ok(());
    }
    let _one_at_a_time = admission().lock().await;
    let live = live_agents(state);
    let to_start: Vec<&Wanted> = wanted.iter().filter(|w| !live.iter().any(|l| l.uid == w.key || l.agent_id == w.key) && !is_reserved(state, &w.key)).collect();
    if to_start.is_empty() {
        return Ok(());
    }
    let running = live.len() + pending_not_running(state, &live);
    let asked = to_start.len();
    let room = policy.max_running.map_or(usize::MAX, |max| max.saturating_sub(running));
    let idle = live.iter().filter(|l| l.evictable() && exempt(state, l).is_none()).count();
    let stop_some = if idle > 0 { format!("Stop some agents ({idle} {} idle with no view), or ask for fewer.", if idle == 1 { "is" } else { "are" }) } else { "Stop some agents, or ask for fewer.".to_string() };
    if let (Some(limit), Some(used)) = (policy.commit_limit_pct, commit_pct()) {
        if used > limit {
            return Err(format!("capacity: memory commit is at {used:.0}% (the limit is {limit:.0}%), so none of the {asked} asked would start. {stop_some}"));
        }
    }
    if asked > room {
        let max = policy.max_running.unwrap_or(running);
        let labels: Vec<&str> = to_start.iter().map(|w| w.label.as_str()).collect();
        let fit = names_in_words(&labels[..room]);
        let rest = names_in_words(&labels[room..]);
        let outcome = if room == 0 { format!("none of the {asked} asked would fit: {rest}") } else { format!("room for {room} of the {asked} asked: {fit} would fit, {rest} would not") };
        return Err(format!("capacity: {running} agents are running (the limit is {max}); {outcome}. {stop_some}"));
    }
    if reserve {
        let mut held = pending().lock().unwrap_or_else(|e| e.into_inner());
        let mut claims = batch_held().lock().unwrap_or_else(|e| e.into_inner());
        for w in to_start {
            let key = pending_key(state, &w.key);
            claims.insert(key.clone());
            held.insert(key, (std::sync::Arc::downgrade(&state.mstore), std::time::Instant::now()));
        }
    }
    Ok(())
}

/// Give back the room [`admit_batch`] claimed for `wanted`: the batch is done (its agents run, and
/// count as themselves) or failed.
pub(crate) fn release_batch(state: &AppState, wanted: &[Wanted]) {
    for w in wanted {
        release_start(state, &w.key);
    }
}

#[cfg(test)]
mod tests;
