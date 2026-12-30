// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `AgentProcessRegistry` — app-wide map from block_id → tracker handle.
//!
//! Created once at host startup, passed into each `SubprocessController`
//! / `PersistentSubprocessController` instance so it can wrap spawns
//! in its per-block job. Polled periodically from a background task
//! that emits `agent:process-added` / `agent:process-exited` events to
//! the frontend's swarm activity panel.
//!
//! Centralizing this here (rather than one tracker per controller)
//! means the lifetime of the tracker matches the lifetime of the pane
//! — multiple turns on the same block share the same job, so
//! descendants from turn N are still visible on turn N+1.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use parking_lot::Mutex;

use super::{agent_started, new_tracker, TrackedProcess, TrackerHandle, TrackingConfidence};
use crate::backend::mps;

/// Host-wide registry, set once at startup. Exposed as a global so
/// `SubprocessController` / `PersistentSubprocessController` can reach
/// it without threading an `Arc` through every constructor + test site.
/// Tests that don't initialize it see `None` and silently skip
/// tracker registration — the job-object spawn path no-ops cleanly.
static GLOBAL: OnceLock<Arc<AgentProcessRegistry>> = OnceLock::new();

pub fn set_global(registry: Arc<AgentProcessRegistry>) {
    let _ = GLOBAL.set(registry);
}

pub fn global() -> Option<Arc<AgentProcessRegistry>> {
    GLOBAL.get().cloned()
}

/// How much higher than srv's own `oom_score_adj` what it starts for an agent or a pane is set.
#[cfg(target_os = "linux")]
const OOM_SCORE_RAISE: i32 = 500;

/// Has the kernel end `pid`, and whatever it forks from here on, before srv when memory runs out. Best effort: a
/// process that has already gone has nothing to raise. Never srv's own process.
fn kill_before_srv(pid: u32) {
    #[cfg(target_os = "linux")]
    if pid != std::process::id() {
        let own = std::fs::read_to_string("/proc/self/oom_score_adj").ok().and_then(|v| v.trim().parse::<i32>().ok()).unwrap_or(0);
        let _ = std::fs::write(format!("/proc/{pid}/oom_score_adj"), (own + OOM_SCORE_RAISE).min(1000).to_string());
    }
    #[cfg(not(target_os = "linux"))]
    let _ = pid;
}

/// Assign a freshly-spawned child PID to `block_id`'s tracker, creating the
/// tracker if needed. The single call site every `Controller` impl should use
/// immediately after its own spawn — no-ops silently if the registry global
/// isn't initialized (tests), and with a warn log if the platform tracker
/// rejects the PID, since this is opportunistic enrichment, not a liveness signal on
/// its own (see `broker::process::ProcessStatus`'s own doc comment).
pub fn track_spawned(block_id: &str, pid: u32) {
    track(block_id, pid, false);
}

fn track(block_id: &str, pid: u32, agent: bool) {
    let Some(registry) = global() else { return };
    if let Err(e) = registry.assign_kind(block_id, pid, agent) {
        tracing::warn!(
            block_id = %block_id,
            pid = pid,
            err = %e,
            "[process-tracker] assign_process failed"
        );
    }
}

/// Put a process srv spawned on an agent's behalf (`Shell()`, `!cmd`) into
/// that agent's tracker, so it dies with the agent like anything the agent
/// started itself (SPEC_AGENT_TEARDOWN_SINGLE_PATH_2026_10_01.md §6.5). Unlike
/// [`track_spawned`] it never creates a tracker (a block with no agent process
/// has nothing to join) and doesn't mark the PID as a root, so the process
/// still counts as something the agent started. Best-effort, like
/// [`track_spawned`].
pub fn track_adopted(block_id: &str, pid: u32) {
    if block_id.is_empty() {
        return;
    }
    let Some(registry) = global() else { return };
    if let Err(e) = registry.adopt(block_id, pid) {
        tracing::warn!(block_id = %block_id, pid = pid, err = %e, "[process-tracker] adopt failed");
    }
}

/// Make a child about to be spawned for `block_id` join its tracker before it
/// execs, so nothing it forks escapes between spawn and [`track_spawned`]
/// (Linux: the agent's cgroup). `create`: start the block's tracker if it has
/// none (an agent's own CLI); otherwise join only an existing one (`Shell()`,
/// `!cmd`, like [`track_adopted`]). Still call `track_spawned*` /
/// `track_adopted` after the spawn: that records the PID and covers platforms
/// with no pre-exec placement.
///
/// An agent's own CLI (`create`) also leads its own process group on Unix,
/// so a signal to its group (its own, or one of its tools') can't reach srv,
/// and its teardown (`process::kill_child_and_group`) takes its MCP servers
/// too. The launcher finds these groups through `agent_roots` if srv dies
/// without closing them.
pub fn place_spawn(block_id: &str, cmd: &mut tokio::process::Command, create: bool) {
    #[cfg(unix)]
    if create {
        cmd.process_group(0);
        name_roots_file(global().is_some(), |name, file| set_or_remove(cmd, name, file));
        if let Some(level) = spawn_nice() {
            nice_before_exec(cmd, level);
        }
    }
    #[cfg(target_os = "linux")]
    if let Some(target) = spawn_target(block_id, create) {
        super::cgroup_linux::join_before_exec(cmd, target);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (block_id, cmd, create);
}

/// The nice level an agent's process tree runs at on Unix while
/// `agent:belownormalpriority` is on. Measured on Linux (2026-10-24): with
/// agent builds at normal priority the page's long tasks were 4x idle and an
/// `AgentInput` took 2 s at the median; at nice 10 both were back within a
/// third of idle, and 19 did no better.
#[cfg(unix)]
pub const AGENT_NICE_LEVEL: i32 = 10;

/// The nice level for an agent spawn made now: [`AGENT_NICE_LEVEL`] when the
/// live setting is on, `None` when it is off or no registry is attached
/// (tests, early boot), like [`track_spawned_agent`].
#[cfg(unix)]
fn spawn_nice() -> Option<i32> {
    global()?.agent_nice()
}

/// Make a child about to be spawned run at nice level `level` (never lower
/// than it already has: an unprivileged `setpriority` can't reduce niceness,
/// so a srv started niced keeps it). Everything the child forks inherits it
/// and cannot lower it. Only `setpriority`, which is async-signal-safe, runs
/// between fork and exec; a failure is not fatal.
#[cfg(unix)]
fn nice_before_exec(cmd: &mut tokio::process::Command, level: i32) {
    // SAFETY: the hook calls only `setpriority`, on no allocated memory.
    unsafe {
        cmd.pre_exec(move || {
            libc::setpriority(libc::PRIO_PROCESS, 0, level);
            Ok(())
        });
    }
}

/// Tells a CLI about to be spawned where it will be recorded (`roots_file`), so that a command it runs can look for it. A
/// CLI that won't be recorded is told of no file: srv may have the name of another AgentMux's file, when an agent there
/// started this one.
#[cfg(unix)]
fn name_roots_file(recorded: bool, set: impl FnOnce(&str, Option<std::path::PathBuf>)) {
    set(agentmux_common::agent_roots::FILE_ENV, recorded.then(super::roots_file::path));
}

#[cfg(unix)]
fn set_or_remove(cmd: &mut tokio::process::Command, name: &str, value: Option<std::path::PathBuf>) {
    match value {
        Some(value) => cmd.env(name, value),
        None => cmd.env_remove(name),
    };
}

/// Wrap a PTY command's argv so it runs at `nice -n level` (`portable_pty`
/// has no pre-exec hook). The wrapper `exec`s, so the PID is the agent's.
/// Leaves an empty argv alone: that is the user's default shell, never an agent.
#[cfg(unix)]
fn nice_wrap_argv(argv: &mut Vec<std::ffi::OsString>, level: i32) {
    if argv.is_empty() {
        return;
    }
    let mut wrapped: Vec<std::ffi::OsString> = vec!["/usr/bin/env".into(), "nice".into(), "-n".into(), level.to_string().into()];
    wrapped.append(argv);
    *argv = wrapped;
}

/// An agent CLI srv runs outside any block's tracker (the Drone runner, the
/// ambient side call): it too leads its own process group on Unix, like
/// [`place_spawn`]'s, so its kill takes its helpers and a signal to its group
/// can't reach srv. Call [`record_untracked_cli`] once it is spawned.
pub fn own_process_group(cmd: &mut tokio::process::Command) {
    #[cfg(unix)]
    {
        cmd.process_group(0);
        name_roots_file(global().is_some(), |name, file| set_or_remove(cmd, name, file));
    }
    #[cfg(not(unix))]
    let _ = cmd;
}

/// Record a CLI spawned with [`own_process_group`] for the launcher
/// (`roots_file`), which ends it if srv dies first.
pub fn record_untracked_cli(pid: Option<u32>) {
    #[cfg(unix)]
    if let Some(pid) = pid {
        debug_assert!(agentmux_common::process::leads_own_group(pid), "{pid} should lead its own process group");
        kill_before_srv(pid);
        if global().is_some() {
            super::roots_file::record(pid);
        }
    }
    #[cfg(not(unix))]
    let _ = pid;
}

/// How a spawn joins its block's tracker (see [`spawn_tracked`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Join {
    /// The agent's own process: starts the block's tracker if needed and is
    /// recorded as a root ([`track_spawned_agent`]).
    Agent,
    /// Started on an agent's behalf (`Shell()`, `!cmd`): joins an existing
    /// tracker only ([`track_adopted`]).
    Adopted,
}

/// Spawn `cmd` for `block_id` already inside the block's tracker, so nothing
/// it starts can escape between spawn and assignment: on Linux it joins the
/// cgroup before exec ([`place_spawn`]); on Windows it starts suspended, is
/// assigned to the job, then resumed. The one way an agent-side tokio spawn
/// should start (the Codex App Server, which spawns internally, uses
/// [`place_spawn`] and [`track_spawned_agent`]).
pub fn spawn_tracked(block_id: &str, cmd: &mut tokio::process::Command, join: Join) -> std::io::Result<tokio::process::Child> {
    place_spawn(block_id, cmd, join == Join::Agent);
    #[cfg(windows)]
    let suspended = start_suspended(block_id, cmd, join == Join::Agent);
    let child = cmd.spawn()?;
    if let Some(pid) = child.id() {
        match join {
            Join::Agent => track_spawned_agent(block_id, pid),
            Join::Adopted => track_adopted(block_id, pid),
        }
        // Resumed whether or not the assignment worked: a child left
        // suspended would never run.
        #[cfg(windows)]
        if suspended {
            if let Err(e) = agentmux_common::win32::resume_main_thread(pid) {
                let mut child = child;
                let _ = child.start_kill();
                return Err(std::io::Error::other(format!("resume suspended child {pid}: {e}")));
            }
        }
    }
    Ok(child)
}

/// Make `cmd` start suspended when the block has (or, `create`, gets) a Job
/// Object to put it in first. Agent-side spawns set no creation flag but
/// `CREATE_NO_WINDOW`, which this keeps.
#[cfg(windows)]
fn start_suspended(block_id: &str, cmd: &mut tokio::process::Command, create: bool) -> bool {
    use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};
    let Some(registry) = global() else { return false };
    if block_id.is_empty() {
        return false;
    }
    let tracker = if create {
        Some(registry.ensure_tracker_kind(block_id, true))
    } else {
        registry.inner.lock().get(block_id).map(|e| e.tracker.clone())
    };
    if !tracker.is_some_and(|t| t.confidence() == TrackingConfidence::High) {
        return false;
    }
    cmd.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
    true
}

/// [`place_spawn`] for an agent's PTY spawn, which has no pre-exec hook: the
/// command is wrapped to join first (`cgroup_linux::join_before_exec_pty`).
pub fn place_pty_spawn(block_id: &str, cmd: &mut portable_pty::CommandBuilder) {
    #[cfg(unix)]
    name_roots_file(global().is_some(), |name, file| match file {
        Some(file) => cmd.env(name, file),
        None => cmd.env_remove(name),
    });
    // Before the cgroup wrapper, so the wrapper stays the outermost command.
    #[cfg(unix)]
    if let Some(level) = spawn_nice() {
        nice_wrap_argv(cmd.get_argv_mut(), level);
    }
    #[cfg(target_os = "linux")]
    if let Some(target) = spawn_target(block_id, true) {
        super::cgroup_linux::join_before_exec_pty(cmd, target);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (block_id, cmd);
}

/// Where a spawn for `block_id` joins its agent's tree, if anywhere.
#[cfg(target_os = "linux")]
fn spawn_target(block_id: &str, create: bool) -> Option<std::path::PathBuf> {
    if block_id.is_empty() {
        return None;
    }
    let registry = global()?;
    let tracker = if create {
        Some(registry.ensure_tracker_kind(block_id, true))
    } else {
        registry.inner.lock().get(block_id).map(|e| e.tracker.clone())
    };
    tracker?.spawn_target()
}

/// Settings key: run agents' process trees at below-normal CPU priority so
/// their builds and tests yield to AgentMux (and the user's foreground apps)
/// under contention, while still using every idle core. Default on. Windows:
/// a Job Object priority class. Linux and macOS: nice [`AGENT_NICE_LEVEL`]
/// set at spawn ([`place_spawn`], [`place_pty_spawn`]).
pub const SETTING_AGENT_BELOW_NORMAL_PRIORITY: &str = "agent:belownormalpriority";

/// Settings key: refuse a host agent's credential from a process outside the agent's tree. Default on.
pub const SETTING_AGENT_HOST_CREDENTIAL_CHECK: &str = "agent:hostcredentialcheck";

/// [`track_spawned`] for an **agent** process: also applies the agent CPU
/// priority policy to the block's whole tree. Terminal panes a human types in
/// keep calling [`track_spawned`] and are never deprioritized.
pub fn track_spawned_agent(block_id: &str, pid: u32) {
    track(block_id, pid, true);
    let Some(registry) = global() else { return };
    #[cfg(unix)]
    super::roots_file::record(pid);
    let on = registry.agent_below_normal_priority();
    if let Err(e) = registry.set_below_normal_priority(block_id, on) {
        tracing::warn!(block_id = %block_id, err = %e, "[process-tracker] could not set job CPU priority");
    }
    if let Err(e) = registry.ensure_tracker(block_id).set_memory_limit(registry.agent_job_memory_limit()) {
        tracing::warn!(block_id = %block_id, err = %e, "[process-tracker] could not set job memory limit");
    }
}

/// Where a process stands against the blocks handed one credential ([`AgentProcessRegistry::placement`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// In the tree of one of them.
    Holder,
    /// In the tree of a block that is none of them.
    AnotherBlock,
    /// In no block's tree, where the system keeps each holder's tree itself (a job object, a cgroup).
    NoBlock,
    /// Cannot be said.
    Unknown,
}

/// One block's tracked tree, as [`AgentProcessRegistry::members_by_block`]
/// reports it.
#[derive(Debug, Clone)]
pub struct BlockMembers {
    pub block_id: String,
    pub pids: Vec<u32>,
    /// The PIDs assigned as the block's own process (the agent CLI or shell).
    pub roots: HashSet<u32>,
    pub confidence: TrackingConfidence,
    pub cpu_time_ns: Option<u64>,
}

pub struct AgentProcessRegistry {
    inner: Mutex<HashMap<String, RegistryEntry>>,
    broker: Option<Arc<mps::Broker>>,
    /// Live settings, read per spawn so a settings.json change applies to the
    /// next agent spawn. `None` in tests and before bootstrap wires it.
    config: Mutex<Option<Arc<crate::backend::wconfig::ConfigState>>>,
    /// Told when an agent's processes reach their memory limit (see [`MemoryLimitHook`]).
    limit_hook: Mutex<Option<MemoryLimitHook>>,
    /// Where what closed terminals left running is written for the launcher (`agentmux_common::left_running`). Held
    /// while the file is rewritten.
    left_list: Mutex<Option<std::path::PathBuf>>,
    /// What closed terminals left running on purpose: no teardown is to end it.
    left: Mutex<Vec<agentmux_procstats::ProcKey>>,
}

/// Called with `(block_id, peak_bytes, limit_bytes)` when an agent block's tree reaches its memory
/// limit, outside the registry's locks. It runs on the poll task, so it must only hand off.
pub type MemoryLimitHook = Arc<dyn Fn(&str, u64, u64) + Send + Sync>;

struct RegistryEntry {
    tracker: Arc<dyn TrackerHandle>,
    /// Each process srv started into this block (its CLI or shell, and what it ran for the agent), with its start identity.
    started: Vec<agentmux_procstats::ProcKey>,
    /// An agent's block (its tree is the agent's), not a terminal a person types in.
    agent: bool,
    /// A terminal the person opened: its programs with windows outlive it.
    persons: bool,
    /// Last-known PID set from the most recent poll. Used to diff
    /// against the current set so we only emit events for
    /// additions/removals — not on every poll tick.
    last_pids: HashSet<u32>,
    /// Who started whom, noted at each poll, so a stopped harness's tree is found past an exited intermediate process.
    ancestry: super::ancestry::Ancestry,
    /// Every PID handed to `assign` — the agent CLI itself, one per
    /// (re)spawn. `agent_started` excludes them and their non-shell
    /// children (MCP servers) from what we report.
    roots: HashSet<u32>,
    /// When, and at what peak, the tracker's memory limit was last reported as reached.
    limit_reported: Option<(std::time::Instant, u64)>,
}

impl RegistryEntry {
    fn new(tracker: Arc<dyn TrackerHandle>, agent: bool) -> Self {
        Self {
            tracker,
            started: Vec::new(),
            agent,
            persons: false,
            last_pids: HashSet::new(),
            ancestry: super::ancestry::Ancestry::default(),
            roots: HashSet::new(),
            limit_reported: None,
        }
    }
}

impl AgentProcessRegistry {
    pub fn new(broker: Option<Arc<mps::Broker>>) -> Self {
        Self {
            inner: Mutex::new(HashMap::new()),
            broker,
            config: Mutex::new(None),
            limit_hook: Mutex::new(None),
            left_list: Mutex::new(None),
            left: Mutex::new(Vec::new()),
        }
    }

    /// Set what is told when an agent's processes reach their memory limit (srv: the agent's note and pane line).
    pub fn set_memory_limit_hook(&self, hook: MemoryLimitHook) {
        *self.limit_hook.lock() = Some(hook);
    }

    /// Attach the live settings (bootstrap).
    pub fn set_config(&self, config: Arc<crate::backend::wconfig::ConfigState>) {
        *self.config.lock() = Some(config);
    }

    /// The `agent:belownormalpriority` setting; `true` when unset or when no
    /// settings are attached.
    pub fn agent_below_normal_priority(&self) -> bool {
        self.config
            .lock()
            .as_ref()
            .and_then(|c| c.get_settings().extra.get(SETTING_AGENT_BELOW_NORMAL_PRIORITY).and_then(|v| v.as_bool()))
            .unwrap_or(true)
    }

    /// The `agent:hostcredentialcheck` setting; `true` when unset or when no settings are attached.
    pub fn host_credential_check(&self) -> bool {
        self.config
            .lock()
            .as_ref()
            .and_then(|c| c.get_settings().extra.get(SETTING_AGENT_HOST_CREDENTIAL_CHECK).and_then(|v| v.as_bool()))
            .unwrap_or(true)
    }

    /// How much memory one agent's processes may use together, in bytes: the
    /// `agent:jobmemorylimitgb` setting, or a share of what the machine can
    /// commit when it is not set (RAM plus page file on Windows, RAM plus swap
    /// on Linux). `None` is no limit (see `memory_limit`).
    pub fn agent_job_memory_limit(&self) -> Option<u64> {
        let setting = self
            .config
            .lock()
            .as_ref()
            .and_then(|c| c.get_settings().extra.get(super::memory_limit::SETTING_AGENT_JOB_MEMORY_LIMIT_GB).and_then(|v| v.as_f64()));
        super::memory_limit::limit_bytes(setting, super::memory_limit::commit_limit())
    }

    /// The nice level an agent's process tree runs at on Unix: [`AGENT_NICE_LEVEL`]
    /// while `agent:belownormalpriority` is on, `None` while it is off.
    #[cfg(unix)]
    pub fn agent_nice(&self) -> Option<i32> {
        self.agent_below_normal_priority().then_some(AGENT_NICE_LEVEL)
    }

    /// Apply (or lift) the below-normal priority limit on `block_id`'s tree.
    pub fn set_below_normal_priority(&self, block_id: &str, on: bool) -> Result<(), String> {
        let tracker = self.ensure_tracker(block_id);
        tracker.set_below_normal_priority(on)
    }

    /// Ensure a tracker exists for this block. Idempotent — calling
    /// twice for the same block returns the existing tracker so the
    /// job survives controller re-creation (e.g. on /clear).
    pub fn ensure_tracker(&self, block_id: &str) -> Arc<dyn TrackerHandle> {
        self.ensure_tracker_kind(block_id, false)
    }

    /// [`ensure_tracker`](Self::ensure_tracker) for an agent's block
    /// (`agent`) or a terminal a person types in. The kind matters on every
    /// Unix, where an agent gets a cgroup or the best-effort scan tracker (its
    /// whole tree ends with it) and a terminal keeps Unix semantics: what the
    /// user `nohup`s outlives it.
    pub fn ensure_tracker_kind(&self, block_id: &str, agent: bool) -> Arc<dyn TrackerHandle> {
        let mut map = self.inner.lock();
        if let Some(entry) = map.get_mut(block_id) {
            entry.agent |= agent;
            return entry.tracker.clone();
        }
        let tracker = new_tracker(block_id, agent);
        map.insert(block_id.to_string(), RegistryEntry::new(tracker.clone(), agent));
        tracing::info!(
            block_id = %block_id,
            confidence = ?tracker.confidence(),
            "[process-tracker] registered tracker"
        );
        tracker
    }

    /// Has `tracker` tell what runs in an agent's block, for a test of who asks it what.
    #[cfg(any(test, feature = "test-support"))]
    pub fn track_agent_with(&self, block_id: &str, tracker: Arc<dyn TrackerHandle>) {
        self.inner.lock().insert(block_id.to_string(), RegistryEntry::new(tracker, true));
    }

    /// Assign a freshly-spawned agent/shell PID to `block_id`'s tracker
    /// (creating it if needed) and remember it as a root.
    /// The tracker is an agent's or a terminal's (see
    /// [`ensure_tracker_kind`](Self::ensure_tracker_kind)).
    pub fn assign_kind(&self, block_id: &str, pid: u32, agent: bool) -> Result<(), String> {
        kill_before_srv(pid);
        let tracker = self.ensure_tracker_kind(block_id, agent);
        // Before the assignment: what srv started here is recorded even when the tracker refuses it.
        self.note_started(block_id, pid);
        tracker.assign_process(pid)?;
        if let Some(entry) = self.inner.lock().get_mut(block_id) {
            entry.roots.insert(pid);
        }
        Ok(())
    }

    /// Remember that srv started `pid` into `block_id`, dropping what has exited since.
    fn note_started(&self, block_id: &str, pid: u32) {
        let Some(key) = agentmux_procstats::key_of(pid) else { return };
        if let Some(entry) = self.inner.lock().get_mut(block_id) {
            entry.started.retain(|k| agentmux_procstats::is_running(*k));
            entry.started.push(key);
        }
    }

    /// Where `chain` (a process and its ancestors) stands against `holders`, the blocks handed one credential, the first of
    /// them the credential's own. A block holds it through a process srv started there that is still the same process, or one
    /// its tree holds because of how it was started; never through a process's environment.
    pub fn placement(&self, holders: &[String], chain: &[u32]) -> Placement {
        type Tree = (bool, Arc<dyn TrackerHandle>, Vec<agentmux_procstats::ProcKey>);
        let (trees, own_recorded): (Vec<Tree>, bool) = {
            let map = self.inner.lock();
            let trees = map.iter().map(|(id, e)| (holders.contains(id), e.tracker.clone(), e.started.clone())).collect();
            (trees, holders.first().is_some_and(|own| map.contains_key(own)))
        };
        let holds = |(_, tracker, started): &Tree| {
            started.iter().any(|k| chain.contains(&k.pid) && agentmux_procstats::is_running(*k)) || tracker.holds_by_origin(chain)
        };
        if trees.iter().filter(|t| t.0).any(holds) {
            Placement::Holder
        } else if trees.iter().filter(|t| !t.0).any(holds) {
            Placement::AnotherBlock
        } else if own_recorded && trees.iter().filter(|t| t.0).all(|t| t.1.confidence() == TrackingConfidence::High) {
            Placement::NoBlock
        } else {
            Placement::Unknown
        }
    }

    /// Add `pid` to `block_id`'s tracker if it has one, without marking it a
    /// root. `Ok(false)` when the block has no tracker.
    pub fn adopt(&self, block_id: &str, pid: u32) -> Result<bool, String> {
        let tracker = match self.inner.lock().get(block_id) {
            Some(e) => e.tracker.clone(),
            None => return Ok(false),
        };
        kill_before_srv(pid);
        self.note_started(block_id, pid);
        tracker.assign_process(pid)?;
        Ok(true)
    }

    /// The block's own processes that run (the agent's CLI, or a terminal's shell), and the pid of every one it ever had.
    /// More than one runs while a new one has started and the one before it is still going. What srv ran for the agent
    /// besides is in neither. Both are of one moment: a pid without a running process is one that has ended, and not one
    /// that came in between.
    pub fn roots(&self, block_id: &str) -> (Vec<agentmux_procstats::ProcKey>, HashSet<u32>) {
        let map = self.inner.lock();
        let Some(entry) = map.get(block_id) else { return Default::default() };
        let own = |k: &&agentmux_procstats::ProcKey| entry.roots.contains(&k.pid) && agentmux_procstats::is_running(**k);
        (entry.started.iter().filter(own).copied().collect(), entry.roots.clone())
    }

    /// What srv ran for the block's agent besides its own process ([`Self::adopt`]), if it still runs.
    pub fn adopted_running(&self, block_id: &str) -> Vec<u32> {
        let map = self.inner.lock();
        let Some(entry) = map.get(block_id) else { return Vec::new() };
        entry.started.iter().filter(|k| !entry.roots.contains(&k.pid) && agentmux_procstats::is_running(**k)).map(|k| k.pid).collect()
    }

    /// Whether `block_id` is an agent's pane, not a terminal a person types in. `false` without a tracker.
    pub fn is_agent_block(&self, block_id: &str) -> bool {
        self.inner.lock().get(block_id).is_some_and(|e| e.agent)
    }

    /// `block_id` is a terminal the person opened, not an agent's pane or one an agent opened: closing it leaves the
    /// programs with windows started from it running ([`remove`](Self::remove)).
    pub fn mark_persons_terminal(&self, block_id: &str) {
        self.ensure_tracker(block_id);
        if let Some(entry) = self.inner.lock().get_mut(block_id) {
            entry.persons = true;
        }
    }

    /// Writes what closed terminals leave running to `list`, for the launcher to leave at a quit too.
    pub fn write_left_running_to(&self, list: std::path::PathBuf) {
        *self.left_list.lock() = Some(list);
    }

    fn note_left(&self, pids: &[u32]) {
        let keys: Vec<_> = pids.iter().filter_map(|pid| agentmux_procstats::key_of(*pid)).collect();
        {
            let mut left = self.left.lock();
            left.retain(|key| agentmux_procstats::is_running(*key));
            left.extend_from_slice(&keys);
        }
        let new: Vec<_> = keys.iter().map(|key| agentmux_common::left_running::Left { pid: key.pid, started: key.start_key }).collect();
        let list = self.left_list.lock();
        let Some(path) = list.as_ref().filter(|_| !new.is_empty()) else { return };
        let running = |l: agentmux_common::left_running::Left| {
            agentmux_procstats::is_running(agentmux_procstats::ProcKey { pid: l.pid, start_key: l.started })
        };
        if let Err(e) = agentmux_common::left_running::add(path, &new, running) {
            tracing::warn!(err = %e, "[process-tracker] what was left running ends at a quit: its list can't be written");
        }
    }

    /// Whether a closed terminal left `pid` running.
    pub fn was_left_running(&self, pid: u32) -> bool {
        self.left.lock().iter().any(|key| key.pid == pid && agentmux_procstats::is_running(*key))
    }

    /// The blocks that are terminals the person opened.
    pub fn persons_terminals(&self) -> Vec<String> {
        self.inner.lock().iter().filter(|(_, e)| e.persons && !e.agent).map(|(id, _)| id.clone()).collect()
    }

    /// Closes every terminal the person opened as a pane close does. For the app's exit, where their programs with
    /// windows are to go on; ending srv without this ends them with their jobs.
    pub fn release_persons_terminals(&self) {
        for block_id in self.persons_terminals() {
            self.remove(&block_id);
        }
    }

    /// Drop a block's tracker — call when the pane closes. The tracker's
    /// Drop impl kills the whole process tree (`KILL_ON_JOB_CLOSE` on
    /// Windows, `cgroup.kill` on Linux; nothing on the stub). From a terminal
    /// the person opened, the programs with windows are left running.
    pub fn remove(&self, block_id: &str) {
        // Taken out first: what follows reads processes, which needs no lock on the registry.
        let Some(mut entry) = self.inner.lock().remove(block_id) else { return };
        if entry.persons && !entry.agent {
            // Noted once more: what started since the last poll may hang from a process about to end.
            entry.ancestry.note(&entry.tracker.list_members(), agentmux_common::time::now_ms_u64());
            self.note_left(&entry.tracker.leave_programs_with_windows(&entry.ancestry));
        }
        tracing::info!(block_id = %block_id, "[process-tracker] dropped tracker on pane close");
    }

    /// `(tracked block count, summed last-known PID count across all
    /// blocks)` — diagnostic-only, for the periodic `mem_attribution` log
    /// (`sysinfo.rs`) to correlate against commit/handle growth. A block
    /// count that grows without bound (no matching `remove` on pane close)
    /// or a PID count far exceeding what's actually open would both be
    /// visible here well before the commit-side symptom is undeniable.
    #[cfg(any(windows, test))]
    pub fn stats(&self) -> (usize, usize) {
        let map = self.inner.lock();
        let pids: usize = map.values().map(|e| e.last_pids.len()).sum();
        (map.len(), pids)
    }

    /// Processes the agent started through its tools (see
    /// [`agent_started`]) — for the RPC endpoint, Swarm and the pane-close
    /// confirmation. Excludes the CLI itself, conhost and MCP servers;
    /// `kill_tree` still takes all of them.
    pub fn list_block(&self, block_id: &str) -> Vec<TrackedProcess> {
        self.listed(block_id, |tracker| tracker.list_members())
    }

    /// [`list_block`](Self::list_block) from a read made for this call, for what ends the processes it lists: the list the
    /// panes share may be a moment old, and a program that started since is not in it.
    pub fn list_block_now(&self, block_id: &str) -> Vec<TrackedProcess> {
        let asked = std::time::Instant::now();
        self.listed(block_id, |tracker| tracker.list_members_since(asked))
    }

    fn listed(&self, block_id: &str, read: impl FnOnce(&dyn TrackerHandle) -> Vec<TrackedProcess>) -> Vec<TrackedProcess> {
        let (tracker, roots) = match self.inner.lock().get(block_id) {
            Some(e) => (e.tracker.clone(), e.roots.clone()),
            None => return Vec::new(),
        };
        let members = read(tracker.as_ref());
        #[cfg(windows)]
        let members = super::calls_windows::with_what_a_call_started(members);
        agent_started(members, &roots)
    }

    /// Everything in `block_id`'s tree that descends from `root_pid`, MCP servers and shells included: what a stopped agent
    /// CLI left behind. A Windows parent's death does not end its children, and the tree is told by each member's parent
    /// pid, which stays what it was after the parent has gone, together with what the tracker's polls noted while the
    /// intermediate processes were alive (`Ancestry`). Empty without a tracker.
    pub fn descendants_of_pid(&self, block_id: &str, root_pid: u32) -> Vec<u32> {
        let mut map = self.inner.lock();
        let Some(entry) = map.get_mut(block_id) else { return Vec::new() };
        let members = entry.tracker.list_members();
        entry.ancestry.note(&members, agentmux_common::time::now_ms_u64());
        entry.ancestry.descendants(root_pid, &members)
    }

    /// The block of the agent whose process tree holds any of `pids` (a process and its ancestors), if one does. Terminals
    /// a person types in are not agents' trees. The answer is from a read made for this question, so a process that started a
    /// moment ago is in it. The trackers are queried outside the registry lock.
    pub fn agent_block_holding(&self, pids: &[u32]) -> Option<String> {
        let asked = std::time::Instant::now();
        let trackers: Vec<(String, Arc<dyn TrackerHandle>)> =
            self.inner.lock().iter().filter(|(_, e)| e.agent).map(|(id, e)| (id.clone(), e.tracker.clone())).collect();
        trackers.into_iter().find(|(_, t)| t.member_pids_since(asked).iter().any(|m| pids.contains(m))).map(|(id, _)| id)
    }

    /// [`agent_block_holding`](Self::agent_block_holding) by how a process was started alone: a process that only carries a
    /// block's environment tag (a copy of an agent's environment) is not in its tree.
    pub fn agent_block_by_origin(&self, pids: &[u32]) -> Option<String> {
        let trackers: Vec<(String, Arc<dyn TrackerHandle>)> =
            self.inner.lock().iter().filter(|(_, e)| e.agent).map(|(id, e)| (id.clone(), e.tracker.clone())).collect();
        trackers.into_iter().find(|(_, t)| t.holds_by_origin(pids)).map(|(id, _)| id)
    }

    /// The block of the agent whose environment tag one of `pids` carries, read from the processes themselves: a tracker that
    /// holds its tree by the kernel's own grouping does not look at it.
    #[cfg(target_os = "linux")]
    pub fn agent_block_in_environment(&self, pids: &[u32]) -> Option<String> {
        let blocks: Vec<String> = self.inner.lock().iter().filter(|(_, e)| e.agent).map(|(id, _)| id.clone()).collect();
        pids.iter().filter_map(|pid| std::fs::read(format!("/proc/{pid}/environ")).ok()).find_map(|environ| {
            blocks.iter().find(|id| environ.split(|b| *b == 0).any(|entry| entry == super::scan::block_tag(id).as_encoded_bytes())).cloned()
        })
    }

    /// The block that is not an agent's in which srv started one of `pids` (a process and its ancestors), while that process
    /// still runs: the terminal pane a command was typed in.
    pub fn terminal_block_of(&self, pids: &[u32]) -> Option<String> {
        let map = self.inner.lock();
        map.iter()
            .find(|(_, e)| !e.agent && e.started.iter().any(|k| pids.contains(&k.pid) && agentmux_procstats::is_running(*k)))
            .map(|(id, _)| id.clone())
    }

    /// The PIDs in every agent block's process tree, each with its block.
    pub fn agent_member_pids(&self) -> Vec<(String, u32)> {
        let trackers: Vec<(String, Arc<dyn TrackerHandle>)> =
            self.inner.lock().iter().filter(|(_, e)| e.agent).map(|(id, e)| (id.clone(), e.tracker.clone())).collect();
        trackers.into_iter().flat_map(|(id, t)| t.member_pids().into_iter().map(move |pid| (id.clone(), pid))).collect()
    }

    /// Whether any block is tracked (a cheap check before a process-table read).
    pub fn has_tracked_blocks(&self) -> bool {
        !self.inner.lock().is_empty()
    }

    /// Every tracked block's members for Tower: PIDs (plumbing included), the
    /// roots, the tracker's confidence and the tree's CPU account. The trackers
    /// are queried outside the registry lock.
    pub fn members_by_block(&self) -> Vec<BlockMembers> {
        let entries: Vec<(String, Arc<dyn TrackerHandle>, HashSet<u32>)> = self
            .inner
            .lock()
            .iter()
            .map(|(id, e)| (id.clone(), e.tracker.clone(), e.roots.clone()))
            .collect();
        entries
            .into_iter()
            .map(|(block_id, tracker, roots)| BlockMembers {
                pids: tracker.member_pids(),
                cpu_time_ns: tracker.cpu_time_ns(),
                confidence: tracker.confidence(),
                block_id,
                roots,
            })
            .collect()
    }

    /// Confidence of a block's tracker — drives the "tracking is
    /// best-effort on macOS" badge in the swarm UI.
    pub fn confidence_of(&self, block_id: &str) -> TrackingConfidence {
        self.inner
            .lock()
            .get(block_id)
            .map(|e| e.tracker.confidence())
            .unwrap_or(TrackingConfidence::None)
    }

    /// Ask everything in `block_id`'s tree to exit (SIGTERM on Linux), the
    /// graceful step before [`remove`](Self::remove) kills what's left.
    /// `false` when nothing was asked (no tracker, or no graceful signal).
    pub fn terminate(&self, block_id: &str) -> bool {
        let tracker = self.inner.lock().get(block_id).map(|e| e.tracker.clone());
        tracker.is_some_and(|t| t.terminate())
    }

    /// Every process in `block_id`'s tree, plumbing included; 0 without a
    /// tracker.
    pub fn member_count(&self, block_id: &str) -> usize {
        let tracker = self.inner.lock().get(block_id).map(|e| e.tracker.clone());
        tracker.map_or(0, |t| t.member_count())
    }

    /// Kill the entire process tree for a given block. Returns `true`
    /// if a tracker was found (the kill was dispatched). Does NOT
    /// synchronously wait for descendants to actually exit — the
    /// poller's next tick will pick up the state changes and emit
    /// `agent:process-exited` events the frontend can react to.
    pub fn kill_tree(&self, block_id: &str) -> bool {
        let tracker = self.inner.lock().get(block_id).map(|e| e.tracker.clone());
        match tracker {
            Some(t) => {
                t.kill_tree();
                true
            }
            None => false,
        }
    }

    /// Kill a single PID if it's a member of the given block's tree.
    /// Returns `true` if the tracker was found and the PID matched.
    pub fn kill_pid(&self, block_id: &str, pid: u32) -> bool {
        let tracker = self.inner.lock().get(block_id).map(|e| e.tracker.clone());
        match tracker {
            Some(t) => t.kill_pid(pid),
            None => false,
        }
    }

    /// Poll every tracked block's membership and diff against the
    /// last-known set. Emits `agent:process-added` / `-exited` events
    /// for each delta.
    ///
    /// Called by a background Tokio task on a ~2s interval.
    pub fn poll_and_emit(&self) {
        #[cfg(unix)]
        super::roots_file::prune();
        let mut hits: Vec<(String, u64, u64)> = Vec::new();
        let mut map = self.inner.lock();
        for (block_id, entry) in map.iter_mut() {
            let members = entry.tracker.list_members();
            entry.ancestry.note(&members, agentmux_common::time::now_ms_u64());
            let current_members = agent_started(members, &entry.roots);
            let current_pids: HashSet<u32> = current_members.iter().map(|p| p.pid).collect();

            for added_pid in current_pids.difference(&entry.last_pids) {
                if let Some(p) = current_members.iter().find(|p| p.pid == *added_pid) {
                    if let Some(broker) = &self.broker {
                        let added = crate::backend::mps_events::ProcessAddedEvent { block_id: block_id.clone(), process: p.clone() };
                        broker.publish_event::<crate::backend::mps_events::AgentProcessAdded>(&added, vec![format!("block:{}", block_id)], 0);
                    }
                }
            }
            for removed_pid in entry.last_pids.difference(&current_pids) {
                if let Some(broker) = &self.broker {
                    let exited = crate::backend::mps_events::ProcessExitedEvent { block_id: block_id.clone(), pid: *removed_pid };
                    broker.publish_event::<crate::backend::mps_events::AgentProcessExited>(&exited, vec![format!("block:{}", block_id)], 0);
                }
            }

            entry.last_pids = current_pids;
            if let Some((peak, limit)) = report_memory_limit(block_id, entry) {
                if entry.agent {
                    hits.push((block_id.clone(), peak, limit));
                }
            }
        }
        drop(map);
        if hits.is_empty() {
            return;
        }
        let hook = self.limit_hook.lock().clone();
        if let Some(hook) = hook {
            for (block_id, peak, limit) in hits {
                hook(&block_id, peak, limit);
            }
        }
    }

}

/// Whether a peak at the limit is worth saying again: the first time, and then only when it has grown.
fn limit_report_due(reported_peak: Option<u64>, peak: u64) -> bool {
    reported_peak.is_none_or(|p| peak > p)
}

/// How often a block's memory limit being reached is reported.
const LIMIT_REPORT_EVERY: std::time::Duration = std::time::Duration::from_secs(3600);

/// Says in the log, once an hour per agent, that its processes reached their memory limit, and
/// returns `(peak, limit)` when it did so the agent can be told too.
fn report_memory_limit(block_id: &str, entry: &mut RegistryEntry) -> Option<(u64, u64)> {
    if entry.limit_reported.is_some_and(|(at, _)| at.elapsed() < LIMIT_REPORT_EVERY) {
        return None;
    }
    let (peak, limit) = entry.tracker.memory_limit_reached()?;
    // The job's peak never goes down: say it again only if it has gone up since.
    if !limit_report_due(entry.limit_reported.map(|(_, p)| p), peak) {
        return None;
    }
    entry.limit_reported = Some((std::time::Instant::now(), peak));
    let gb = |b: u64| format!("{:.1}", b as f64 / (1024.0 * 1024.0 * 1024.0));
    tracing::warn!(
        block_id = %block_id,
        peak_gb = gb(peak),
        limit_gb = gb(limit),
        "[process-tracker] agent job memory limit reached: past it the agent's own processes are refused memory or ended; the limit is the `{}` setting (0 turns it off)",
        super::memory_limit::SETTING_AGENT_JOB_MEMORY_LIMIT_GB
    );
    Some((peak, limit))
}

/// Spawn the polling task. It holds the registry weakly and ends once the
/// registry's last `Arc` is dropped (host shutdown). ~2s cadence balances
/// latency (new processes show up fast) with CPU overhead (job queries are
/// cheap but not free).
pub fn spawn_poller(registry: Arc<AgentProcessRegistry>) -> tokio::task::JoinHandle<()> {
    let registry = Arc::downgrade(&registry);
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(2));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            let Some(registry) = registry.upgrade() else { break };
            // Per-process OS queries for every tracked block plus a
            // system-wide process snapshot, under two mutexes — never on an
            // async worker (see `backend::blocking`). Awaited, so still one
            // pass at a time.
            if let Err(e) = tokio::task::spawn_blocking(move || registry.poll_and_emit()).await {
                tracing::warn!(error = %e, "[process-tracker] poll task failed");
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a spawned CLI is told of the file: `Some(None)` when a name srv itself has is taken away from it.
    #[cfg(unix)]
    fn told(cmd: &tokio::process::Command) -> Option<Option<std::path::PathBuf>> {
        let name = std::ffi::OsStr::new(agentmux_common::agent_roots::FILE_ENV);
        cmd.as_std().get_envs().find(|(n, _)| *n == name).map(|(_, file)| file.map(Into::into))
    }

    #[cfg(unix)]
    #[test]
    fn a_cli_is_told_of_the_file_it_is_recorded_in_and_of_no_other() {
        let mut cmd = tokio::process::Command::new("true");
        name_roots_file(true, |name, file| set_or_remove(&mut cmd, name, file));
        assert_eq!(told(&cmd), Some(Some(crate::backend::process_tracker::roots_file::path())));
        name_roots_file(false, |name, file| set_or_remove(&mut cmd, name, file));
        assert_eq!(told(&cmd), Some(None));
    }

    /// Each way srv starts a CLI says one or the other, and a process that only joins an agent's says nothing.
    #[cfg(unix)]
    #[test]
    fn every_cli_spawn_is_told() {
        let command = || tokio::process::Command::new("true");
        let (mut agent, mut adopted, mut untracked) = (command(), command(), command());
        place_spawn("", &mut agent, true);
        place_spawn("", &mut adopted, false);
        own_process_group(&mut untracked);
        assert!(told(&agent).is_some());
        assert!(told(&adopted).is_none());
        assert!(told(&untracked).is_some());
    }

    #[test]
    fn a_memory_limit_report_is_repeated_only_when_the_peak_has_grown() {
        assert!(limit_report_due(None, 10));
        assert!(!limit_report_due(Some(10), 10));
        assert!(!limit_report_due(Some(10), 9));
        assert!(limit_report_due(Some(10), 11));
    }

    #[test]
    fn agent_cpu_priority_policy_defaults_on_and_follows_the_setting() {
        let reg = AgentProcessRegistry::new(None);
        // No settings attached (tests, early boot): on.
        assert!(reg.agent_below_normal_priority());

        let config = Arc::new(crate::backend::wconfig::ConfigState::with_config(
            crate::backend::wconfig::build_default_config(),
        ));
        reg.set_config(Arc::clone(&config));
        // Key absent: on.
        assert!(reg.agent_below_normal_priority());

        let mut settings = config.get_settings();
        settings.extra.insert(SETTING_AGENT_BELOW_NORMAL_PRIORITY.to_string(), serde_json::json!(false));
        config.update_settings(settings.clone());
        assert!(!reg.agent_below_normal_priority(), "read live, not captured");

        settings.extra.insert(SETTING_AGENT_BELOW_NORMAL_PRIORITY.to_string(), serde_json::json!(true));
        config.update_settings(settings);
        assert!(reg.agent_below_normal_priority());
    }

    fn sleeper() -> std::process::Child {
        #[cfg(windows)]
        let mut cmd = std::process::Command::new("ping");
        #[cfg(windows)]
        cmd.args(["-n", "30", "127.0.0.1"]);
        #[cfg(not(windows))]
        let mut cmd = std::process::Command::new("sleep");
        #[cfg(not(windows))]
        cmd.arg("30");
        cmd.stdout(std::process::Stdio::null()).spawn().expect("a process to track")
    }

    #[test]
    fn a_process_is_placed_against_the_blocks_handed_a_credential() {
        let reg = AgentProcessRegistry::new(None);
        let (mut shell, mut other, mut loose) = (sleeper(), sleeper(), sleeper());
        reg.assign_kind("held-terminal", shell.id(), false).unwrap();
        reg.assign_kind("held-other", other.id(), false).unwrap();
        let holders = vec!["held-terminal".to_string()];
        assert_eq!(reg.placement(&holders, &[shell.id()]), Placement::Holder);
        assert_eq!(reg.placement(&holders, &[other.id()]), Placement::AnotherBlock);
        // In no block's tree: said only where the system keeps each holder's tree itself.
        let kept_by_the_system = reg.confidence_of("held-terminal") == TrackingConfidence::High;
        let loose_is = if kept_by_the_system { Placement::NoBlock } else { Placement::Unknown };
        assert_eq!(reg.placement(&holders, &[loose.id()]), loose_is);
        // A credential whose own block srv has no tree for places nothing outside.
        assert_eq!(reg.placement(&["never-tracked".to_string()], &[loose.id()]), Placement::Unknown);
        // A record of an earlier process under the same id does not count for the one running there now.
        let earlier = agentmux_procstats::ProcKey { pid: loose.id(), start_key: 1 };
        reg.inner.lock().get_mut("held-terminal").unwrap().started.push(earlier);
        assert_ne!(reg.placement(&holders, &[loose.id()]), Placement::Holder);
        for child in [&mut shell, &mut other, &mut loose] {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// One that is put on record while they are read is in both or in neither.
    #[test]
    fn a_blocks_own_processes_are_read_at_one_moment() {
        let reg = Arc::new(AgentProcessRegistry::new(None));
        reg.ensure_tracker_kind("one-moment", true);
        let key = agentmux_procstats::key_of(std::process::id()).unwrap();
        let recorded = std::thread::spawn({
            let reg = reg.clone();
            move || {
                for round in 0..20_000 {
                    let mut map = reg.inner.lock();
                    let entry = map.get_mut("one-moment").unwrap();
                    if round % 2 == 0 {
                        entry.started.push(key);
                        entry.roots.insert(key.pid);
                    } else {
                        entry.started.clear();
                        entry.roots.clear();
                    }
                }
            }
        });
        while !recorded.is_finished() {
            let (running, all) = reg.roots("one-moment");
            assert_eq!(running.len(), all.len(), "a process that runs looks like one that has ended");
        }
        recorded.join().unwrap();
        reg.remove("one-moment");
    }

    /// A process in an agent's tree is found, with the block it belongs to; one in a terminal a person types in, or in no tree, is not.
    #[test]
    fn an_agents_tree_holds_its_processes_and_a_terminals_does_not() {
        let reg = AgentProcessRegistry::new(None);
        let (mut agent, mut terminal) = (sleeper(), sleeper());
        reg.assign_kind("agent-block", agent.id(), true).unwrap();
        reg.assign_kind("terminal-block", terminal.id(), false).unwrap();
        assert_eq!(reg.agent_block_holding(&[agent.id()]).as_deref(), Some("agent-block"));
        assert_eq!(reg.agent_block_holding(&[u32::MAX - 1, agent.id()]).as_deref(), Some("agent-block"), "any process of the chain");
        assert_eq!(reg.agent_block_holding(&[terminal.id()]), None, "a terminal's tree is not an agent's");
        assert_eq!(reg.agent_block_holding(&[u32::MAX - 1]), None);
        reg.remove("agent-block");
        reg.remove("terminal-block");
        let _ = (agent.kill(), terminal.kill());
        let _ = (agent.wait(), terminal.wait());
    }

    #[cfg(unix)]
    #[test]
    fn agent_nice_follows_the_setting() {
        let reg = AgentProcessRegistry::new(None);
        assert_eq!(reg.agent_nice(), Some(AGENT_NICE_LEVEL), "on when no settings are attached");

        let config = Arc::new(crate::backend::wconfig::ConfigState::with_config(
            crate::backend::wconfig::build_default_config(),
        ));
        reg.set_config(Arc::clone(&config));
        let mut settings = config.get_settings();
        settings.extra.insert(SETTING_AGENT_BELOW_NORMAL_PRIORITY.to_string(), serde_json::json!(false));
        config.update_settings(settings.clone());
        assert_eq!(reg.agent_nice(), None, "off, read live");
        settings.extra.insert(SETTING_AGENT_BELOW_NORMAL_PRIORITY.to_string(), serde_json::json!(true));
        config.update_settings(settings);
        assert_eq!(reg.agent_nice(), Some(AGENT_NICE_LEVEL));
    }

    #[cfg(unix)]
    #[test]
    fn a_pty_argv_is_wrapped_in_nice_and_an_empty_one_is_left_alone() {
        let mut argv: Vec<std::ffi::OsString> = vec!["claude".into(), "--flag".into()];
        nice_wrap_argv(&mut argv, 10);
        assert_eq!(argv, ["/usr/bin/env", "nice", "-n", "10", "claude", "--flag"]);
        let mut shell: Vec<std::ffi::OsString> = Vec::new();
        nice_wrap_argv(&mut shell, 10);
        assert!(shell.is_empty(), "the user's default shell is never wrapped");
    }

    /// Nice value (field 19 of /proc/<pid>/stat) from a stat line; the command
    /// name in field 2 may hold spaces, so count from the closing parenthesis.
    #[cfg(target_os = "linux")]
    fn nice_of_stat(stat: &str) -> i32 {
        let rest = &stat[stat.rfind(')').expect("stat has a command name") + 2..];
        rest.split(' ').nth(16).expect("stat has a nice field").parse().expect("nice is a number")
    }

    #[cfg(target_os = "linux")]
    fn own_nice() -> i32 {
        nice_of_stat(&std::fs::read_to_string("/proc/self/stat").unwrap())
    }

    /// The nice value of a grandchild: `sh` starts `cut`, which reads its own stat.
    #[cfg(target_os = "linux")]
    const GRANDCHILD_NICE: &str = "cut -d' ' -f19 /proc/self/stat";

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn an_agent_spawn_runs_at_nice_10_and_its_children_inherit_it() {
        let mut cmd = tokio::process::Command::new("sh");
        cmd.arg("-c").arg(GRANDCHILD_NICE);
        nice_before_exec(&mut cmd, AGENT_NICE_LEVEL);
        let out = cmd.output().await.unwrap();
        assert!(out.status.success());
        let nice: i32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
        // Never lower than the test process's own (a niced CI runner keeps it).
        assert_eq!(nice, own_nice().max(AGENT_NICE_LEVEL));
    }

    /// Negative control: the same spawn without the hook is at the parent's nice,
    /// so the test above detects the hook, not a niced test runner.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn without_the_hook_a_spawn_keeps_the_parents_priority() {
        let out = tokio::process::Command::new("sh").arg("-c").arg(GRANDCHILD_NICE).output().await.unwrap();
        let nice: i32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
        assert_eq!(nice, own_nice());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_wrapped_pty_command_runs_at_nice() {
        let mut argv: Vec<std::ffi::OsString> = vec!["sh".into(), "-c".into(), GRANDCHILD_NICE.into()];
        nice_wrap_argv(&mut argv, AGENT_NICE_LEVEL);
        let out = std::process::Command::new(&argv[0]).args(&argv[1..]).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let nice: i32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
        // `nice -n 10` adds 10, capped at 19.
        assert_eq!(nice, (own_nice() + AGENT_NICE_LEVEL).min(19));
    }

    #[test]
    fn track_spawned_is_a_safe_no_op_without_a_global_registry() {
        // `GLOBAL` is only ever set by `bootstrap/network.rs` at real host
        // startup — never in this test binary — so this exercises the exact
        // "tests silently skip tracker registration" behavior the doc comment
        // on `GLOBAL` promises. Must not panic.
        track_spawned("test-block-track-spawned-no-global", 999_999);
    }

    #[test]
    fn stats_reflects_tracked_block_count_and_drops_on_remove() {
        // A fresh, non-global registry (not `global()`) — this counts
        // entries this test itself created, not whatever other tests
        // running in parallel have registered against the process-wide
        // `GLOBAL`. `stats()` backs the `mem_attribution` diagnostic log
        // (sysinfo.rs) added while investigating a 2026-09-20 leak report.
        let registry = AgentProcessRegistry::new(None);
        assert_eq!(registry.stats(), (0, 0), "empty registry");

        registry.ensure_tracker("block-a");
        assert_eq!(registry.stats(), (1, 0), "one block, no poll yet so no known pids");

        registry.ensure_tracker("block-b");
        assert_eq!(registry.stats().0, 2, "two distinct blocks tracked");

        // Re-registering the same block is idempotent (per ensure_tracker's
        // own doc comment) — must not double-count.
        registry.ensure_tracker("block-a");
        assert_eq!(registry.stats().0, 2, "re-registering an existing block does not grow the count");

        registry.remove("block-a");
        assert_eq!(registry.stats().0, 1, "removed block no longer counted");
    }

    // This test used to be `#[ignore]`d as "environment-dependent", blaming
    // the agent-shell harness's own job object. That was wrong: the Windows
    // tracker opened the process with 0x0200 (PROCESS_SET_INFORMATION) where
    // AssignProcessToJobObject needs PROCESS_SET_QUOTA (0x0100), so EVERY
    // assignment failed with Access Denied — in the shipped app too (no
    // production log ever shows "assigned process to job"). Nested jobs are
    // fine; the access mask wasn't. Keep this test running so it can't
    // silently break again. Windows-only: elsewhere `new_tracker` is still
    // the membership-less stub, so there is nothing to observe (Codex P1 on
    // #3425).
    #[test]
    #[cfg(windows)]
    fn ensure_tracker_and_assign_process_track_a_real_short_lived_child() {
        // Uses a fresh, non-global `AgentProcessRegistry` (not `track_spawned`'s
        // `global()` path) so this doesn't touch the process-wide `GLOBAL`
        // OnceLock other tests in this binary may rely on being unset.
        //
        // Spawns a real, disposable child (rather than assigning the test
        // process's own PID) because `JobObjectTracker`'s Drop impl closes the
        // job handle, which fires `KILL_ON_JOB_CLOSE` on Windows — assigning
        // the test runner's own PID would kill the test process the moment
        // the registry (and its tracker) drops at the end of this test.
        // Alive for a few seconds, so it can't exit (and make the assignment
        // race a dead process) before `assign_process` runs; killed below.
        let mut child = if cfg!(windows) {
            std::process::Command::new("cmd")
                .args(["/C", "ping -n 2 127.0.0.1 > nul & ping -n 10 127.0.0.1 > nul"])
                .spawn()
        } else {
            std::process::Command::new("sh")
                .args(["-c", "sleep 10"])
                .spawn()
        }
        .expect("failed to spawn a disposable test child");
        let pid = child.id();

        let registry = AgentProcessRegistry::new(None);
        registry
            .assign_kind("test-block-real-spawn", pid, false)
            .expect("assign should succeed for a live child we just spawned");

        let raw = registry.ensure_tracker("test-block-real-spawn").list_members();
        assert!(
            raw.iter().any(|p| p.pid == pid),
            "expected pid {pid} to be a job member after assign"
        );

        // The root itself is plumbing, not agent-started; the `ping` its shell
        // launches is. The second ping starts ~1s in, well after assignment,
        // so it can't slip through the spawn/assign race.
        let is_ping = |p: &TrackedProcess| p.command.to_ascii_lowercase().ends_with("ping.exe");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let started = loop {
            let listed = registry.list_block("test-block-real-spawn");
            if listed.iter().any(is_ping) || std::time::Instant::now() > deadline {
                break listed;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        };
        assert!(
            !started.iter().any(|p| p.pid == pid),
            "the assigned root must not be listed as agent-started"
        );
        assert!(
            started.iter().any(|p| is_ping(p) && p.parent_pid == Some(pid)),
            "expected the shell's ping child in list_block, got {started:?}"
        );

        // Reap before `registry` drops, so KILL_ON_JOB_CLOSE has nothing left
        // to terminate.
        let _ = child.kill();
        let _ = child.wait();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn what_srv_starts_for_a_pane_is_ended_for_memory_before_srv() {
        let score = |pid: &str| std::fs::read_to_string(format!("/proc/{pid}/oom_score_adj")).unwrap().trim().parse::<i32>().unwrap();
        let registry = AgentProcessRegistry::new(None);
        let mut child = std::process::Command::new("sleep").arg("5").spawn().unwrap();
        let own = score("self");
        assert_eq!(registry.adopt("no-such-block", child.id()), Ok(false));
        assert_eq!(score(&child.id().to_string()), own, "a process of no tracked pane is left as it was");
        let _ = registry.assign_kind("test-block-oom", child.id(), true);
        // The kernel's highest score is 1000, which srv itself can already be at.
        assert_eq!(score(&child.id().to_string()), (own + OOM_SCORE_RAISE).min(1000));
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn only_a_pane_an_agent_was_started_in_is_an_agents_block() {
        let registry = AgentProcessRegistry::new(None);
        registry.ensure_tracker_kind("test-block-terminal", false);
        registry.ensure_tracker_kind("test-block-agent", true);
        assert!(!registry.is_agent_block("test-block-terminal"));
        assert!(registry.is_agent_block("test-block-agent"));
        assert!(!registry.is_agent_block("no-such-block"));
    }

    #[test]
    fn adopt_never_creates_a_tracker() {
        let registry = AgentProcessRegistry::new(None);
        assert_eq!(registry.adopt("no-such-block", std::process::id()), Ok(false));
        assert_eq!(registry.stats().0, 0, "adopt must not register a tracker");
    }

    /// A `Shell()` process adopted into an agent's tracker is listed as
    /// agent-started and dies when the agent's tracker is released
    /// (agent_teardown spec §6.5).
    #[test]
    #[cfg(windows)]
    fn an_adopted_process_is_listed_and_dies_with_the_agent() {
        let spawn = || {
            std::process::Command::new("cmd")
                .args(["/C", "ping -n 30 127.0.0.1 > nul"])
                .spawn()
                .expect("failed to spawn a disposable test child")
        };
        let (mut agent, mut shell) = (spawn(), spawn());
        let registry = AgentProcessRegistry::new(None);
        registry.assign_kind("test-block-adopt", agent.id(), false).expect("assign the agent root");
        assert_eq!(registry.adopt("test-block-adopt", shell.id()), Ok(true));

        let listed = registry.list_block("test-block-adopt");
        assert!(
            listed.iter().any(|p| p.pid == shell.id()),
            "an adopted shell is agent-started, not a root: {listed:?}"
        );

        registry.remove("test-block-adopt");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while shell.try_wait().ok().flatten().is_none() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(shell.try_wait().ok().flatten().is_some(), "releasing the agent's tracker must end the adopted shell");
        let _ = agent.kill();
        let _ = agent.wait();
    }

    /// `spawn_tracked`'s Windows path: a child started suspended is in the
    /// job before it runs, and runs once resumed (it never stays stuck).
    #[tokio::test]
    #[cfg(windows)]
    async fn a_suspended_child_is_assigned_then_resumed_and_runs() {
        use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};
        let tracker = super::super::windows::JobObjectTracker::new("test-suspended").unwrap();
        let mut cmd = tokio::process::Command::new("cmd");
        cmd.args(["/C", "exit 7"]).creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
        let mut child = cmd.spawn().expect("spawn suspended");
        let pid = child.id().unwrap();
        tracker.assign_process(pid).unwrap();
        assert!(tracker.list_members().iter().any(|p| p.pid == pid), "in the job before it runs");
        agentmux_common::win32::resume_main_thread(pid).unwrap();
        let status = tokio::time::timeout(std::time::Duration::from_secs(10), child.wait())
            .await
            .expect("the resumed child ran and exited")
            .unwrap();
        assert_eq!(status.code(), Some(7));
    }

    /// The job's CPU account grows while a member works and keeps that time
    /// after the member exits, which a per-process sum would lose.
    #[test]
    #[cfg(windows)]
    fn a_jobs_cpu_time_keeps_what_exited_members_used() {
        let tracker = super::super::windows::JobObjectTracker::new("test-job-cpu").unwrap();
        assert_eq!(tracker.cpu_time_ns(), Some(0), "an empty job has used nothing");
        // A busy child: cmd counting to two million (a second or more of CPU),
        // then exiting.
        let mut child = std::process::Command::new("cmd")
            .args(["/C", "for /L %i in (1,1,2000000) do @rem"])
            .spawn()
            .expect("spawn cmd");
        tracker.assign_process(child.id()).unwrap();
        let _ = child.wait();
        let used = tracker.cpu_time_ns().unwrap();
        assert!(used >= 300_000_000, "the exited member's CPU time is kept: {used} ns");
        assert!(tracker.member_pids().is_empty(), "nothing is left running");
    }

    /// After `kill_tree` the job stays usable: a respawned process is still
    /// assigned and listed.
    ///
    /// Children start suspended, as `spawn_tracked` starts them in production:
    /// `AssignProcessToJobObject` needs a live process, and an already-running
    /// child can exit before the assignment runs (rarely, e.g. under CI load),
    /// which makes it fail with ERROR_ACCESS_DENIED (os error 5). Assigning
    /// while suspended closes that race, and the child is resumed once it is in
    /// the job.
    #[test]
    #[cfg(windows)]
    fn a_job_still_tracks_after_kill_tree() {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};
        let spawn = || {
            let mut cmd = std::process::Command::new("cmd");
            cmd.args(["/C", "ping -n 30 127.0.0.1 > nul"])
                .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
            cmd.spawn().expect("failed to spawn a disposable test child")
        };
        let tracker = super::super::windows::JobObjectTracker::new("test-kill-keeps-job").unwrap();
        let mut first = spawn();
        tracker.assign_process(first.id()).unwrap();
        agentmux_common::win32::resume_main_thread(first.id()).expect("resume first child");
        tracker.kill_tree();
        let _ = first.wait();
        let mut second = spawn();
        tracker.assign_process(second.id()).expect("the job still accepts processes");
        agentmux_common::win32::resume_main_thread(second.id()).expect("resume second child");
        assert!(tracker.list_members().iter().any(|p| p.pid == second.id()));
        tracker.kill_tree();
        let _ = second.wait();
    }

    /// `kill_tree` actually ends the job's processes: the child is gone well before its own
    /// 30-second `ping` would end it, so a `kill_tree` that did nothing fails here.
    #[test]
    #[cfg(windows)]
    fn kill_tree_ends_the_process_it_was_given() {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};
        let mut child = std::process::Command::new("cmd")
            .args(["/C", "ping -n 30 127.0.0.1 > nul"])
            .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED)
            .spawn()
            .expect("failed to spawn a disposable test child");
        let tracker = super::super::windows::JobObjectTracker::new("test-kill-ends").unwrap();
        tracker.assign_process(child.id()).unwrap();
        agentmux_common::win32::resume_main_thread(child.id()).expect("resume child");
        tracker.kill_tree();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while child.try_wait().unwrap().is_none() {
            assert!(std::time::Instant::now() < until, "the child was still running 10 s after kill_tree");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// The poller holds the registry weakly: once the last `Arc` is gone, its
    /// next tick ends the task instead of polling a registry nobody owns.
    #[tokio::test]
    async fn the_poller_ends_when_its_registry_is_dropped() {
        let registry = Arc::new(AgentProcessRegistry::new(None));
        let poller = spawn_poller(Arc::clone(&registry));
        // Let it poll once while the registry is alive.
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert!(!poller.is_finished(), "polls while the registry lives");
        drop(registry);
        tokio::time::timeout(std::time::Duration::from_secs(10), poller)
            .await
            .expect("the poller ends after its registry is dropped")
            .unwrap();
    }

    /// A terminal's job as a poll and then a close see it: what it lists, and what the close was told about a program.
    struct Remembering {
        members: Mutex<Vec<TrackedProcess>>,
        below_the_editor: Mutex<Vec<u32>>,
    }

    impl TrackerHandle for Remembering {
        fn assign_process(&self, _pid: u32) -> Result<(), String> {
            Ok(())
        }
        fn list_members(&self) -> Vec<TrackedProcess> {
            self.members.lock().clone()
        }
        fn kill_tree(&self) {}
        fn kill_pid(&self, _pid: u32) -> bool {
            false
        }
        fn confidence(&self) -> TrackingConfidence {
            TrackingConfidence::None
        }
        fn leave_programs_with_windows(&self, remembered: &crate::backend::process_tracker::ancestry::Ancestry) -> Vec<u32> {
            *self.below_the_editor.lock() = remembered.descendants(20, &self.list_members());
            Vec::new()
        }
    }

    #[test]
    fn a_terminals_close_is_told_who_started_whom_while_it_could_be_seen() {
        let member = |pid: u32, parent: u32| TrackedProcess {
            pid,
            command: String::new(),
            rss_bytes: 0,
            started_at_ms: 0,
            parent_pid: Some(parent),
            exe: String::new(),
        };
        let tracker = Arc::new(Remembering {
            members: Mutex::new(vec![member(20, 10), member(21, 20), member(22, 21)]),
            below_the_editor: Mutex::new(Vec::new()),
        });
        let reg = AgentProcessRegistry::new(None);
        reg.inner.lock().insert("term".to_string(), RegistryEntry::new(tracker.clone(), false));
        reg.mark_persons_terminal("term");
        reg.poll_and_emit();
        // The process between the editor and what it started ends before the pane is closed.
        *tracker.members.lock() = vec![member(20, 10), member(22, 21)];
        reg.remove("term");
        assert_eq!(*tracker.below_the_editor.lock(), [22]);
    }
}
