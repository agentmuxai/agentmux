// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Agent-spawned process tracking.
//!
//! Gives the host a complete, authoritative view of what each agent CLI
//! has forked — backgrounded shells, dev servers, Docker containers,
//! file watchers, nested bash/python/node children, etc. The goal is
//! end-user visibility: a user running multiple agents can see in one
//! place what's still running on their machine, and kill it reliably
//! when they're done.
//!
//! The API is a platform-agnostic trait, one impl per platform. Terminals a
//! person types in get the no-op `StubTracker` everywhere but Windows (see
//! `AgentProcessRegistry::ensure_tracker_kind`).
//!
//! | Platform | Impl            | Mechanism                                  | Confidence |
//! |----------|-----------------|--------------------------------------------|------------|
//! | Windows  | `JobObjectTracker` | `CreateJobObject` + `AssignProcessToJobObject` + `TerminateJobObject` | high       |
//! | Linux    | `CgroupTracker` | cgroup v2 per agent in srv's delegated user scope; `cgroup.procs` / `cgroup.kill` | high |
//! | Linux, no delegated cgroup; macOS | `ScanTracker` | process table: descendants of the CLI + the inherited `AGENTMUX_BLOCKID` env tag | best effort |
//! | other    | `StubTracker`   | no-op                                                          | none       |
//!
//! The frontend's swarm panel surfaces the confidence level so users know
//! when tracking may miss escaped descendants.
//!
//! See `agent-spawned-process-tracking-2026-10-07`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub mod ancestry;
#[cfg_attr(not(windows), allow(dead_code))] // Only the Job Object leaves anything behind.
pub mod keep;
pub mod memory_limit;
pub mod registry;

#[cfg(windows)]
pub mod windows;

#[cfg(windows)]
mod calls_windows;

#[cfg(target_os = "linux")]
pub mod cgroup_linux;

#[cfg(target_os = "linux")]
pub mod logout_linux;

#[cfg(unix)]
pub mod roots_file;

pub mod scan;

// `stub` is defined inline below; there is no separate `stub` file. A file-form
// `pub mod stub;` here would collide with it (E0428) and break `task dev`.

/// A single process tracked by the host — PID + metadata enriched
/// per-platform. The frontend renders one row per entry.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct TrackedProcess {
    pub pid: u32,
    /// Full command line, or best approximation. May be empty if the
    /// platform doesn't expose it cheaply (macOS without `libproc`).
    pub command: String,
    /// Working-set / RSS in bytes. 0 if unavailable.
    #[ts(type = "number")]
    pub rss_bytes: u64,
    /// Unix ms of process creation, 0 if unavailable.
    #[ts(type = "number")]
    pub started_at_ms: u64,
    /// Parent PID, if the platform exposes it. Drives
    /// [`agent_started`]'s ancestry walk.
    pub parent_pid: Option<u32>,
    /// The executable alone (path or name), which [`agent_started`]
    /// classifies by: `command` may be a whole argv (`/bin/bash -c npm
    /// test`). Empty means `command` is the executable.
    #[serde(skip)]
    #[ts(skip)]
    pub exe: String,
}

impl TrackedProcess {
    fn image(&self) -> String {
        image_name(if self.exe.is_empty() { &self.command } else { &self.exe })
    }
}

/// Lowercased executable name without directory or `.exe` suffix —
/// `C:\Program Files\Git\bin\bash.exe` → `bash`.
fn image_name(command: &str) -> String {
    let base = command.rsplit(['\\', '/']).next().unwrap_or(command);
    let base = base.to_ascii_lowercase();
    base.strip_suffix(".exe").map(str::to_string).unwrap_or(base)
}

/// Interpreters an agent runs its tool commands through (Claude Code's Bash
/// tool spawns `bash.exe -c ...` directly under `claude.exe`; Codex/Gemini
/// use `powershell`/`cmd`).
fn is_shell(p: &TrackedProcess) -> bool {
    matches!(
        p.image().as_str(),
        "bash" | "sh" | "dash" | "zsh" | "fish" | "cmd" | "powershell" | "pwsh" | "nu"
    )
}

/// On Windows a second process of `agentmux-bashwrap` owns the terminal a command runs in, and stays after the call while
/// something the command started still runs. It is no work of the agent's: it and the host of its console are left out, and
/// what it holds counts as started by the process that started it. That one is another `agentmux-bashwrap` while the call
/// runs and gone afterwards. A call's first `agentmux-bashwrap` has a shell above it, or, when the agent was stopped and
/// the call goes on in the background, nothing; it has the terminal's owner below it.
fn without_terminal_owners(members: Vec<TrackedProcess>) -> Vec<TrackedProcess> {
    let wrappers: HashSet<u32> = members.iter().filter(|p| p.image() == "agentmux-bashwrap").map(|p| p.pid).collect();
    if wrappers.is_empty() {
        return members;
    }
    let present: HashSet<u32> = members.iter().map(|p| p.pid).collect();
    let owners: HashMap<u32, Option<u32>> = members
        .iter()
        // Where a tracker reads the arguments too, `hold` says which one it is.
        .filter(|p| wrappers.contains(&p.pid) && (p.exe.is_empty() || p.command.ends_with(" hold")))
        .filter(|p| match p.parent_pid.filter(|parent| present.contains(parent)) {
            Some(parent) => wrappers.contains(&parent),
            None => !members.iter().any(|c| c.parent_pid == Some(p.pid) && wrappers.contains(&c.pid)),
        })
        .map(|p| (p.pid, p.parent_pid))
        .collect();
    let held = |p: &TrackedProcess| p.parent_pid.and_then(|parent| owners.get(&parent)).copied();
    members
        .into_iter()
        .filter(|p| !owners.contains_key(&p.pid) && !(held(p).is_some() && p.image() == "openconsole"))
        .map(|p| match held(&p) {
            Some(parent) => TrackedProcess { parent_pid: parent, ..p },
            None => p,
        })
        .collect()
}

/// Filter a tracker's raw membership down to the processes the agent
/// started through its tools — what the Swarm list, the pane-close
/// confirmation and the process events should count.
///
/// The raw job also holds the agent's own plumbing: the CLI itself
/// (`roots` — every PID handed to `assign_process`), its `conhost.exe`, and
/// MCP servers such as `agentmux-mcp.exe` (direct non-shell children of the
/// root, plus their own conhosts/children). Counting those made every idle
/// agent report ~3 processes and every pane close ask for confirmation.
///
/// Rule: drop roots, `conhost` and terminal owners
/// ([`without_terminal_owners`]); keep a process iff walking its parents
/// inside the job passes through a shell before reaching a root, or through
/// `agentmux-bashwrap`: on macOS and Linux the shell that starts a call
/// becomes it, and no shell is left above. A root
/// that is itself a shell (terminal blocks) counts as that shell. A chain
/// that hits a parent no longer in the job — a launching shell that exited
/// (`npm run dev &`), or a root that exited (a terminal's shell, a
/// respawned CLI) — is kept: those orphans are exactly what the user needs
/// to see.
pub fn agent_started(members: Vec<TrackedProcess>, roots: &HashSet<u32>) -> Vec<TrackedProcess> {
    let members = without_terminal_owners(members);
    let by_pid: HashMap<u32, &TrackedProcess> = members.iter().map(|p| (p.pid, p)).collect();
    let keep: HashSet<u32> = members
        .iter()
        .filter(|p| !roots.contains(&p.pid) && p.image() != "conhost")
        .filter(|p| {
            let mut cur = *p;
            // Bounded walk: a PID-reuse cycle can't spin forever.
            for _ in 0..=members.len() {
                if is_shell(cur) || cur.image() == "agentmux-bashwrap" {
                    return true;
                }
                let Some(parent) = cur.parent_pid else { return true };
                if roots.contains(&parent) {
                    // A root that has exited leaves an orphan like any other
                    // missing parent — keep it (ReAgent P1 on #3430).
                    return by_pid.get(&parent).is_none_or(|r| is_shell(r));
                }
                match by_pid.get(&parent) {
                    Some(next) => cur = next,
                    None => return true,
                }
            }
            false
        })
        .map(|p| p.pid)
        .collect();
    members.into_iter().filter(|p| keep.contains(&p.pid)).collect()
}

/// Opaque per-agent handle returned by the tracker when we wrap a spawn.
/// Held inside `AgentProcessRegistry` for the lifetime of the pane;
/// dropped when the pane closes or the agent exits.
#[allow(dead_code)]
pub trait TrackerHandle: Send + Sync {
    /// Add a freshly-spawned process to the tracked tree. Called by the
    /// controller immediately after `tokio::process::Command::spawn`.
    /// Descendants created AFTER this call are caught automatically;
    /// descendants created BEFORE (in the ~1ms race window) escape.
    /// No-op in the stub impl — platforms without a real tracker
    /// silently accept the PID and move on.
    fn assign_process(&self, pid: u32) -> Result<(), String>;

    /// Enumerate the current members of this tracked tree.
    ///
    /// Must be cheap enough to poll every ~2s. On Windows this is a
    /// single Job Object query; the planned Linux and macOS impls would
    /// read `cgroup.procs` and scan sysctl respectively.
    fn list_members(&self) -> Vec<TrackedProcess>;

    /// [`list_members`](Self::list_members) from a read made no earlier than `asked`, for what is about to be decided from
    /// it. A tracker that asks the system each time answers with that.
    fn list_members_since(&self, _asked: std::time::Instant) -> Vec<TrackedProcess> {
        self.list_members()
    }

    /// Forcibly terminate every process in this tracked tree.
    fn kill_tree(&self);

    /// Terminate a single process by PID, if it's a member of this tree.
    /// Returns `true` if the PID was known and the kill was attempted.
    fn kill_pid(&self, pid: u32) -> bool;

    /// Describes how confidently this platform tracks descendants.
    /// Surfaced to the UI so the user can tell when tracking is
    /// best-effort and escape-prone.
    fn confidence(&self) -> TrackingConfidence;

    /// Run every process in this tree at below-normal CPU priority (`on`), or
    /// back at normal. Descendants inherit it and cannot raise it themselves.
    /// Windows only (a Job Object priority-class limit); a no-op elsewhere: on
    /// Linux and macOS the priority is set at spawn instead
    /// (`registry::place_spawn`, nice `AGENT_NICE_LEVEL`), where it is inherited too.
    /// See `ANALYSIS_SRV_HTTP_STALL_IO_DRIVER_STARVATION_2026_09_26` §8.3.
    fn set_below_normal_priority(&self, _on: bool) -> Result<(), String> {
        Ok(())
    }

    /// Cap the memory all of this tree's processes may use together, in bytes
    /// (`None` lifts the cap). Past it the agent's own processes are refused
    /// memory or ended, so a runaway build fails inside its own tree. Windows (a
    /// Job Object memory limit) and Linux (cgroup v2 `memory.max`); a no-op
    /// elsewhere, and macOS has no enforcement.
    fn set_memory_limit(&self, _limit_bytes: Option<u64>) -> Result<(), String> {
        Ok(())
    }

    /// `(peak, limit)` in bytes when the tree reached its memory limit: an
    /// allocation was refused on Windows, or the kernel ended a process on
    /// Linux. `None` otherwise, and where there is no limit.
    fn memory_limit_reached(&self) -> Option<(u64, u64)> {
        None
    }

    /// Ask every member to exit (SIGTERM): the graceful step a teardown
    /// takes before [`kill_tree`](Self::kill_tree). `false` where the
    /// platform has no graceful signal for a whole tree yet (Windows), so
    /// there is nothing to wait for.
    fn terminate(&self) -> bool {
        false
    }

    /// How many processes the tree holds right now, the agent's own CLI and
    /// plumbing included: what a teardown waits to reach zero.
    fn member_count(&self) -> usize {
        self.list_members().len()
    }

    /// The tree's PIDs alone, plumbing included, without the per-process
    /// enrichment `list_members` does: what Tower reads every refresh
    /// (SPEC_TOWER_TASK_MANAGER_PANE_2026_10_08.md §5).
    fn member_pids(&self) -> Vec<u32> {
        self.list_members().into_iter().map(|p| p.pid).collect()
    }

    /// [`member_pids`](Self::member_pids) from a read made no earlier than `asked`, for a decision about one process that may
    /// have started a moment ago. A tracker that asks the system each time answers with that.
    fn member_pids_since(&self, _asked: std::time::Instant) -> Vec<u32> {
        self.member_pids()
    }

    /// Whether this tree holds any process of `chain` (a process and its ancestors) because of how it was started: the tree's
    /// roots and what descends from them, or the kernel's own grouping, never what a process's environment says. A tracker
    /// that also counts processes carrying the block's environment tag answers differently from
    /// [`member_pids`](Self::member_pids): a process that merely inherited that environment is not in the tree.
    fn holds_by_origin(&self, chain: &[u32]) -> bool {
        self.member_pids().iter().any(|m| chain.contains(m))
    }

    /// CPU time the whole tree has used, in nanoseconds, **including members
    /// that have exited** (a Job Object's accounting, a cgroup's `cpu.stat`),
    /// so a burst of short-lived build processes isn't lost between two
    /// samples. `None` where the platform keeps no such account.
    fn cpu_time_ns(&self) -> Option<u64> {
        None
    }

    /// The pane closing is a terminal the person opened: the programs with windows started from it, and what those
    /// started, go on when this tracker is dropped, and the rest is ended now ([`keep`]). Only a Job Object holds a
    /// person's terminal, so elsewhere there is nothing to do. `remembered` is who started whom while it could still be
    /// seen. Returns the processes left.
    fn leave_programs_with_windows(&self, _remembered: &ancestry::Ancestry) -> Vec<u32> {
        Vec::new()
    }

    /// Where a child about to be spawned joins the tree before it execs
    /// (Linux: the cgroup's `cgroup.procs`), so nothing it forks can slip
    /// out between spawn and [`assign_process`](Self::assign_process).
    /// `None`: only the after-spawn assignment.
    fn spawn_target(&self) -> Option<std::path::PathBuf> {
        None
    }
}

/// How reliable this platform's tracker is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub enum TrackingConfidence {
    /// Descendants can't escape the tracker. Windows Job Objects +
    /// Linux cgroups v2.
    #[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))] // Only those two trackers build it.
    High,
    /// Descendants can escape via `setsid`, launchd, etc. macOS.
    BestEffort,
    /// Platform has no tracker. No guarantees.
    None,
}

/// Factory: returns a platform-appropriate tracker handle that will
/// accept the next-spawned process and everything it forks.
///
/// Call once per agent pane; reuse the handle across multiple turns of
/// the `SubprocessController` so children from any turn are all tracked
/// under the same umbrella.
/// `agent`: the block runs an agent, not a terminal a person types in (see
/// `AgentProcessRegistry::ensure_tracker_kind`). Every Unix tells them apart;
/// Windows gives both a Job Object.
pub fn new_tracker(block_id: &str, agent: bool) -> Arc<dyn TrackerHandle> {
    #[cfg(windows)]
    {
        match windows::JobObjectTracker::new(block_id) {
            Ok(t) => Arc::new(t),
            Err(e) => {
                tracing::error!(
                    block_id = %block_id,
                    error = %e,
                    "[process-tracker] JobObjectTracker init failed — falling back to best-effort tracking"
                );
                if agent {
                    Arc::new(scan::ScanTracker::new(block_id))
                } else {
                    Arc::new(stub::StubTracker)
                }
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(root) = cgroup_linux::root().filter(|_| agent) {
            match cgroup_linux::CgroupTracker::new(root, block_id) {
                Ok(t) => return Arc::new(t),
                Err(e) => tracing::warn!(block_id = %block_id, error = %e, "[process-tracker] cgroup tracker init failed"),
            }
        }
        if agent {
            return Arc::new(scan::ScanTracker::new(block_id));
        }
        Arc::new(stub::StubTracker)
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        if agent {
            return Arc::new(scan::ScanTracker::new(block_id));
        }
        Arc::new(stub::StubTracker)
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (block_id, agent);
        Arc::new(stub::StubTracker)
    }
}

pub mod stub {
    //! No-op tracker used on unsupported platforms, and on Windows when
    //! `JobObjectTracker::new` fails (e.g. the process is not elevated enough
    //! to create a job object). All operations succeed silently;
    //! `list_members` always returns empty. Confidence reports `None` so the
    //! UI can inform the user that tracking is disabled.

    use super::{TrackedProcess, TrackerHandle, TrackingConfidence};

    pub struct StubTracker;

    impl TrackerHandle for StubTracker {
        fn assign_process(&self, _pid: u32) -> Result<(), String> {
            Ok(())
        }
        fn list_members(&self) -> Vec<TrackedProcess> {
            Vec::new()
        }
        fn kill_tree(&self) {}
        fn kill_pid(&self, _pid: u32) -> bool {
            false
        }
        fn confidence(&self) -> TrackingConfidence {
            TrackingConfidence::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(pid: u32, parent: Option<u32>, command: &str) -> TrackedProcess {
        TrackedProcess {
            pid,
            command: command.to_string(),
            rss_bytes: 0,
            started_at_ms: 0,
            parent_pid: parent,
            exe: String::new(),
        }
    }

    fn pids(v: &[TrackedProcess]) -> Vec<u32> {
        let mut p: Vec<u32> = v.iter().map(|p| p.pid).collect();
        p.sort();
        p
    }

    /// The live tree of an idle Claude agent (observed after #3425): nothing
    /// in it was started by the agent.
    fn idle_claude() -> Vec<TrackedProcess> {
        vec![
            proc(10, Some(1), r"C:\Users\u\.local\bin\claude.exe"),
            proc(11, Some(10), r"C:\Windows\System32\conhost.exe"),
            proc(12, Some(10), r"C:\Program Files\AgentMux\agentmux-mcp.exe"),
            proc(13, Some(12), r"C:\Windows\System32\conhost.exe"),
        ]
    }

    #[test]
    fn idle_agent_has_no_agent_started_processes() {
        assert!(agent_started(idle_claude(), &HashSet::from([10])).is_empty());
    }

    #[test]
    fn bash_tool_command_and_its_descendants_count() {
        let mut members = idle_claude();
        members.push(proc(20, Some(10), r"C:\Program Files\Git\bin\bash.exe"));
        members.push(proc(21, Some(20), r"C:\Program Files\nodejs\node.exe"));
        members.push(proc(22, Some(21), r"C:\Program Files\nodejs\node.exe"));
        assert_eq!(pids(&agent_started(members, &HashSet::from([10]))), vec![20, 21, 22]);
    }

    /// `sh -c "agentmux-bashwrap …"` runs the wrapper in its own place (macOS, Linux), so no shell is above it.
    #[test]
    fn a_call_whose_shell_became_the_wrapper_counts_whole() {
        let members = vec![
            proc(10, Some(1), "/Users/u/.local/bin/claude"),
            proc(12, Some(10), "/Applications/AgentMux.app/Contents/MacOS/agentmux-mcp"),
            proc(20, Some(10), "/Applications/AgentMux.app/Contents/MacOS/agentmux-bashwrap"),
            proc(21, Some(20), "/opt/homebrew/bin/bash"),
            proc(22, Some(21), "/bin/sleep"),
        ];
        assert_eq!(pids(&agent_started(members, &HashSet::from([10]))), vec![20, 21, 22]);
    }

    #[test]
    fn mcp_server_and_its_children_do_not_count() {
        let mut members = idle_claude();
        members.push(proc(30, Some(10), r"C:\Program Files\nodejs\node.exe"));
        members.push(proc(31, Some(30), r"C:\Program Files\nodejs\node.exe"));
        assert!(agent_started(members, &HashSet::from([10])).is_empty());
    }

    #[test]
    fn orphan_whose_launching_shell_exited_still_counts() {
        // `npm run dev &` — the bash that launched it is gone, the server lives on.
        let mut members = idle_claude();
        members.push(proc(40, Some(39), r"C:\Program Files\nodejs\node.exe"));
        assert_eq!(pids(&agent_started(members, &HashSet::from([10]))), vec![40]);
    }

    #[test]
    fn orphan_of_an_exited_root_still_counts() {
        // A terminal's shell (root 80) backgrounded a server, then exited.
        let members = vec![proc(81, Some(80), r"C:\Program Files\nodejs\node.exe")];
        assert_eq!(pids(&agent_started(members, &HashSet::from([80]))), vec![81]);
    }

    #[test]
    fn terminal_block_rooted_at_a_shell_counts_its_direct_children() {
        let members = vec![
            proc(50, Some(1), r"C:\Program Files\PowerShell\7\pwsh.exe"),
            proc(51, Some(50), r"C:\Windows\System32\conhost.exe"),
            proc(52, Some(50), r"C:\Program Files\nodejs\node.exe"),
        ];
        assert_eq!(pids(&agent_started(members, &HashSet::from([50]))), vec![52]);
    }

    #[test]
    fn respawned_agent_excludes_every_root() {
        // Old and new CLI PIDs were both assigned; neither is agent-started.
        let mut members = idle_claude();
        members.push(proc(60, Some(1), r"C:\Users\u\.local\bin\claude.exe"));
        assert!(agent_started(members, &HashSet::from([10, 60])).is_empty());
    }

    /// A Bash call on Windows, as its job holds it: the CLI's shell, the wrapper, the terminal's owner, the console host, and
    /// the shell with the command.
    fn bash_call() -> Vec<TrackedProcess> {
        const WRAPPER: &str = r"C:\Program Files\AgentMux\runtime\tools\bin\agentmux-bashwrap.exe";
        let mut members = idle_claude();
        members.push(proc(20, Some(10), r"C:\Program Files\Git\bin\bash.exe"));
        members.push(proc(21, Some(20), WRAPPER));
        members.push(proc(22, Some(21), WRAPPER));
        members.push(proc(23, Some(22), r"C:\Windows\System32\conhost.exe"));
        members.push(proc(24, Some(22), r"C:\Program Files\Git\usr\bin\bash.exe"));
        members.push(proc(25, Some(24), r"C:\Program Files\nodejs\node.exe"));
        members
    }

    #[test]
    fn a_running_call_is_one_tree_without_the_owner_of_its_terminal() {
        let started = agent_started(bash_call(), &HashSet::from([10]));
        assert_eq!(pids(&started), vec![20, 21, 24, 25]);
        // What the owner runs is the call's own, so a task known by the wrapper's pid still holds it.
        assert_eq!(started.iter().find(|p| p.pid == 24).unwrap().parent_pid, Some(21));
    }

    /// A stop ends the CLI and the shell above a call in the background, which goes on: its task is known by the wrapper.
    #[test]
    fn a_call_that_a_stop_kept_is_still_listed_with_its_wrapper() {
        let mut members = bash_call();
        members.retain(|p| p.pid >= 21);
        let started = agent_started(members, &HashSet::from([10]));
        assert_eq!(pids(&started), vec![21, 24, 25]);
        assert_eq!(started.iter().find(|p| p.pid == 24).unwrap().parent_pid, Some(21));
    }

    #[test]
    fn the_owner_of_a_terminal_alone_is_nothing_the_agent_started() {
        let mut members = bash_call();
        members.retain(|p| ![20, 21, 24, 25].contains(&p.pid));
        assert!(agent_started(members, &HashSet::from([10])).is_empty());
    }

    /// Where the whole argv is read, a wrapper whose starter is gone is a command's own and stays listed.
    #[test]
    fn a_wrapper_that_owns_no_terminal_is_kept() {
        let lone = |command: &str| {
            let p = TrackedProcess { exe: "/opt/agentmux/agentmux-bashwrap".to_string(), ..proc(30, Some(29), command) };
            agent_started(vec![p], &HashSet::from([10])).len()
        };
        assert_eq!((lone("agentmux-bashwrap exec --tool-id=t"), lone("agentmux-bashwrap hold")), (1, 0));
    }

    /// Linux and macOS report the whole argv as `command`; the shell is
    /// recognised from `exe`.
    #[test]
    fn a_shell_reported_with_its_argv_is_still_a_shell() {
        let argv = |pid, parent, exe: &str, command: &str| TrackedProcess { exe: exe.to_string(), ..proc(pid, parent, command) };
        let members = vec![
            argv(10, Some(1), "/usr/bin/node", "node /usr/lib/claude/cli.js --input-format stream-json"),
            argv(20, Some(10), "/bin/bash", "/bin/bash -c npm test"),
            argv(21, Some(20), "/usr/bin/node", "node /repo/node_modules/.bin/vitest"),
        ];
        assert_eq!(pids(&agent_started(members, &HashSet::from([10]))), vec![20, 21]);
    }

    #[test]
    fn parent_pid_cycle_terminates() {
        let members = vec![proc(70, Some(71), r"C:\x\a.exe"), proc(71, Some(70), r"C:\x\b.exe")];
        assert!(agent_started(members, &HashSet::new()).is_empty());
    }
}
