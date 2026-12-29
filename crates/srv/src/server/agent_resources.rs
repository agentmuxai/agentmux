// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What an agent owns — the one inventory
// (docs/specs/SPEC_AGENT_TEARDOWN_SINGLE_PATH_2026_10_01.md §6.1).
//
// Everything that answers "what does this agent own?" reads it: the teardown
// (`sagas::agent_teardown`), and — as later phases wire them — the close
// dialog, the `/quit` summary and Swarm. It covers the sources srv tracks;
// `Shell()` and `!cmd` processes appear under `processes` since they join the
// agent's tracker (§6.5). [`survivors`] re-checks a snapshot after a teardown
// (§6.2 step 8).

use serde::Serialize;

use crate::backend::storage::cron::CronJob;
pub use crate::backend::work_claims::holds_claim;
pub(crate) use crate::backend::work_claims::claims_held_by;
use crate::server::AppState;

/// One process the agent started (the CLI or a descendant), from its
/// block's process tracker.
#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct ProcessEntry {
    pub pid: u32,
    pub command: String,
    /// Unix ms; 0 if the platform doesn't expose it. With `pid`, identifies
    /// the process across a later re-check (PID reuse).
    pub started_at_ms: u64,
}

/// A `run_in_background` Bash command the agent declared (bashwrap).
#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct BackgroundTaskEntry {
    pub id: String,
    pub label: String,
    pub pid: Option<i64>,
    /// Unix ms, when bashwrap first saw it.
    pub started_at_ms: i64,
    /// Unix ms, the last time bashwrap saw it still running.
    pub last_seen_ms: i64,
}

/// A srv-spawned `Shell()` session the agent started.
#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct ShellEntry {
    pub shell_id: String,
    pub cmd: String,
}

/// Everything one agent owns, at one moment.
#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct AgentResources {
    pub block_id: String,
    /// The CLI and every process it started that the tracker sees (R1, R2).
    pub processes: Vec<ProcessEntry>,
    /// Still-running declared background tasks (the R2 subset, e.g. `task dev`).
    pub background_tasks: Vec<BackgroundTaskEntry>,
    /// Running `Shell()` sessions (R3).
    pub shell_sessions: Vec<ShellEntry>,
    /// Sub-blocks, e.g. PtyShell drawers (R4).
    pub sub_blocks: Vec<String>,
    /// A container agent's container (R6), by name.
    pub container: Option<String>,
    /// The agent's working directory (`cmd:cwd`), empty if unset: where the
    /// Docker Compose projects it may have started live.
    pub cwd: String,
}

/// Who an agent is, for the work-queue and cron sources, which are keyed by
/// identity rather than block.
#[derive(Clone, Debug, Default)]
pub struct AgentIdentity {
    pub agent_id: String,
    pub uid: Option<String>,
}

impl AgentIdentity {
    /// Resolve while the block is still registered: a teardown unregisters it.
    pub fn of(state: &AppState, block_id: &str) -> Self {
        let reg = state.reactive_handler.get_agent_by_block(block_id);
        Self {
            agent_id: reg.as_ref().map(|a| a.agent_id.clone()).unwrap_or_default(),
            uid: reg.and_then(|a| a.uid),
        }
    }

    /// The name to show: the agent id, else the block id.
    pub fn label(&self, block_id: &str) -> String {
        if self.agent_id.is_empty() { block_id.to_string() } else { self.agent_id.clone() }
    }
}

/// The process-side inventory of `block_id`: in-memory reads plus two
/// local-store (SQLite) reads, so call it off the async workers
/// (`spawn_blocking`), as the teardown does.
pub fn snapshot(state: &AppState, block_id: &str) -> AgentResources {
    let mut processes: Vec<ProcessEntry> = state
        .process_tracker
        .list_block(block_id)
        .into_iter()
        .map(|p| ProcessEntry { pid: p.pid, command: p.command, started_at_ms: p.started_at_ms })
        .collect();
    // The Windows tracker doesn't record start times; take them from the OS,
    // so a later re-check can tell a reused PID from the same process.
    let missing: Vec<u32> = processes.iter().filter(|p| p.started_at_ms == 0).map(|p| p.pid).collect();
    if !missing.is_empty() {
        let times = start_times(&missing);
        // One that already exited has no start time to record; keeping it
        // with 0 ("unknown") would let a later check match a reused PID.
        processes.retain_mut(|p| {
            if p.started_at_ms == 0 {
                match times.get(&p.pid) {
                    Some(t) => p.started_at_ms = *t,
                    None => return false,
                }
            }
            true
        });
    }
    let background_tasks = state
        .mstore
        .background_task_list_for_block(block_id)
        .unwrap_or_default()
        .into_iter()
        .filter(|t| t.ended_at_ms.is_none())
        .map(|t| BackgroundTaskEntry { id: t.id, label: t.label, pid: t.pid, started_at_ms: t.started_at_ms, last_seen_ms: t.last_seen_ms })
        .collect();
    let shell_sessions = state
        .shell_sessions
        .list_active()
        .into_iter()
        .filter(|s| s.block_id == block_id)
        .map(|s| ShellEntry { shell_id: s.shell_id, cmd: s.cmd })
        .collect();
    let block = state.mstore.get::<crate::backend::obj::Block>(block_id).ok().flatten();
    let container = block.as_ref().and_then(container_of);
    let cwd = block
        .as_ref()
        .map(|b| crate::backend::obj::meta_get_string(&b.meta, "cmd:cwd", ""))
        .unwrap_or_default();
    let sub_blocks = block.and_then(|b| b.subblockids).unwrap_or_default();
    AgentResources { block_id: block_id.to_string(), processes, background_tasks, shell_sessions, sub_blocks, container, cwd }
}

/// The container a container agent's block runs in (`agentMode` =
/// `container`), named from its `agentId` as the launch path names it.
pub fn container_of(block: &crate::backend::obj::Block) -> Option<String> {
    crate::backend::container::container_of_meta(&block.meta)
}

/// Is `container` used by a live controller other than `block_id`'s (the same
/// agent open in a second pane)? Store reads: call off the async workers.
pub fn container_shared(state: &AppState, block_id: &str, container: &str) -> bool {
    crate::backend::blockcontroller::get_all_controllers()
        .into_keys()
        .filter(|id| id != block_id)
        .filter_map(|id| state.mstore.get::<crate::backend::obj::Block>(&id).ok().flatten())
        .any(|b| container_of(&b).as_deref() == Some(container))
}

/// Start time (Unix ms, at the OS's one-second resolution) of each of `pids`
/// that is running now; a PID that isn't running is absent. One targeted OS
/// query.
pub fn start_times(pids: &[u32]) -> std::collections::HashMap<u32, u64> {
    if pids.is_empty() {
        return Default::default();
    }
    let list: Vec<sysinfo::Pid> = pids.iter().map(|p| sysinfo::Pid::from_u32(*p)).collect();
    let mut sys = sysinfo::System::new();
    sys.refresh_processes_specifics(
        sysinfo::ProcessesToUpdate::Some(&list),
        true,
        sysinfo::ProcessRefreshKind::nothing(),
    );
    sys.processes().iter().map(|(pid, p)| (pid.as_u32(), p.start_time() * 1000)).collect()
}

/// The processes of a snapshot that are still running: the same PID with the
/// same start time. A PID the OS has since reused for another process is not
/// a survivor (spec §8).
pub fn survivors(before: &[ProcessEntry]) -> Vec<ProcessEntry> {
    let pids: Vec<u32> = before.iter().map(|p| p.pid).collect();
    let live = start_times(&pids);
    before
        .iter()
        .filter(|p| live.get(&p.pid).is_some_and(|now| same_start(p.started_at_ms, *now)))
        .cloned()
        .collect()
}

/// The PIDs of `tasks` that are still that task (spec §8, PID reuse).
///
/// A process that was already running when bashwrap last saw the task
/// running IS the task's process: the OS can't reuse a PID while its owner is
/// alive. So the test is "started no later than `last_seen_ms`", which also
/// holds for a task that started long after it was declared (a tool call
/// waiting on a permission prompt). A reused PID started after the task was
/// last seen, and is left alone.
pub fn live_background_pids(tasks: &[BackgroundTaskEntry]) -> Vec<u32> {
    let pids: Vec<u32> = tasks.iter().filter_map(|t| t.pid.and_then(|p| u32::try_from(p).ok())).filter(|p| *p > 1).collect();
    let live = start_times(&pids);
    tasks
        .iter()
        .filter_map(|t| {
            let pid = u32::try_from(t.pid?).ok()?;
            let started = *live.get(&pid)?;
            // The OS reports start times in whole seconds.
            (started <= (t.last_seen_ms.max(t.started_at_ms).max(0) as u64) + 1_000).then_some(pid)
        })
        .collect()
}

/// Kill `pid` and every descendant at once (SIGKILL on Unix, TerminateProcess
/// on Windows), leaves first, after re-checking that `pid` is still the
/// process started at `started_at_ms` (0 = unknown, judged by PID alone).
/// One OS snapshot. Returns how many processes it signalled.
///
/// Not the same as `agentmux_common::process::kill_tree`: that one needs a pid the caller still owns (a child it
/// spawned, a group it leads) and escalates; this one is for a recorded pid that may be another process by now, and
/// finds the descendants by parent links when no group names them.
pub fn kill_tree_if_same_process(pid: u32, started_at_ms: u64) -> usize {
    kill_tree_sparing(pid, started_at_ms, &|_| false)
}

/// [`kill_tree_if_same_process`], but a process `spare` names is not signalled, nor is anything it started.
pub fn kill_tree_sparing(pid: u32, started_at_ms: u64, spare: &dyn Fn(u32) -> bool) -> usize {
    let mut sys = sysinfo::System::new();
    sys.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, sysinfo::ProcessRefreshKind::nothing());
    let root = sysinfo::Pid::from_u32(pid);
    match sys.process(root) {
        Some(p) if same_start(started_at_ms, p.start_time() * 1000) => {}
        _ => return 0, // gone, or the PID now belongs to another process
    }
    let procs: Vec<ProcLink> = sys.processes().iter().map(|(id, p)| (id.as_u32(), p.parent().map(|pp| pp.as_u32()), p.start_time())).collect();
    // Parents come before their children in the tree: kill deepest first.
    tree_sparing(pid, &procs, spare)
        .iter()
        .rev()
        .filter(|id| {
            sys.process(sysinfo::Pid::from_u32(**id)).is_some_and(|p| p.kill_with(sysinfo::Signal::Kill).unwrap_or_else(|| p.kill()))
        })
        .count()
}

/// One process of a snapshot: its PID, the PID it names as its parent, and its start time in whole
/// seconds (0 = unknown).
type ProcLink = (u32, Option<u32>, u64);

/// `root` and its descendants, each parent before its children.
///
/// A process is taken as a child only if it started no earlier than the parent it names. On Windows
/// a process keeps naming its parent's PID after the parent has exited, and the OS gives a freed PID
/// to the next new process, so a stranger can name `root`, or one of its descendants, as its parent.
/// Such stale links can also form a loop, so no process is taken twice. A start time that is not
/// known rules nothing out.
#[cfg(test)]
fn tree_of(root: u32, procs: &[ProcLink]) -> Vec<u32> {
    tree_sparing(root, procs, &|_| false)
}

/// [`tree_of`] without the processes `spare` names and whatever is under them.
fn tree_sparing(root: u32, procs: &[ProcLink], spare: &dyn Fn(u32) -> bool) -> Vec<u32> {
    if spare(root) {
        return Vec::new();
    }
    let started: std::collections::HashMap<u32, u64> = procs.iter().map(|(pid, _, start)| (*pid, *start)).collect();
    let mut tree = vec![root];
    let mut i = 0;
    while i < tree.len() {
        let parent = tree[i];
        let parent_start = started.get(&parent).copied().unwrap_or(0);
        let children: Vec<u32> = procs
            .iter()
            .filter(|(pid, names, start)| *names == Some(parent) && (*start == 0 || *start >= parent_start) && !tree.contains(pid) && !spare(*pid))
            .map(|(pid, _, _)| *pid)
            .collect();
        tree.extend(children);
        i += 1;
    }
    tree
}

/// `recorded` 0 means the start time wasn't known; the OS reports seconds.
fn same_start(recorded_ms: u64, now_ms: u64) -> bool {
    recorded_ms == 0 || recorded_ms.abs_diff(now_ms) <= 1000
}

/// Does a claim held by (`claimed_by`, `claimed_by_uid`) belong to the agent?
/// Does a cron job aimed at (`target`, `target_uid`) deliver to the agent?
/// By UID when the job has one, else by name (case-insensitive, like agent
/// addressing).
pub fn cron_targets(target: &str, target_uid: &str, agent_id: &str, uid: Option<&str>) -> bool {
    match uid.filter(|u| !u.is_empty()) {
        Some(u) if !target_uid.is_empty() => target_uid == u,
        _ => !agent_id.is_empty() && target.eq_ignore_ascii_case(agent_id),
    }
}

/// Names of the cron jobs targeting the agent (R8).
pub(crate) fn crons_targeting(jobs: &[CronJob], agent_id: &str, uid: Option<&str>) -> Vec<String> {
    jobs.iter()
        .filter(|j| cron_targets(&j.target, &j.target_uid, agent_id, uid))
        .map(|j| j.name.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_live_process_survives_and_a_reused_pid_does_not() {
        let me = std::process::id();
        let started = *start_times(&[me]).get(&me).expect("this process is running");
        assert!(started > 0);
        let entry = |started_at_ms| ProcessEntry { pid: me, command: "test".into(), started_at_ms };
        assert_eq!(survivors(&[entry(started)]).len(), 1, "same pid, same start: still running");
        assert_eq!(survivors(&[entry(0)]).len(), 1, "unknown start time: judged by pid");
        assert!(survivors(&[entry(started - 60_000)]).is_empty(), "same pid, other start: a reused pid");
    }

    #[test]
    fn a_background_task_pid_counts_only_while_it_is_that_task() {
        let me = std::process::id();
        let started = *start_times(&[me]).get(&me).unwrap() as i64;
        let task = |started_at_ms, last_seen_ms| BackgroundTaskEntry {
            id: "t".into(),
            label: "task dev".into(),
            pid: Some(me as i64),
            started_at_ms,
            last_seen_ms,
        };
        assert_eq!(live_background_pids(&[task(started + 500, started + 500)]), vec![me], "seen just after it started");
        assert_eq!(
            live_background_pids(&[task(started - 60_000, started + 10_000)]),
            vec![me],
            "declared a minute before it started (a permission prompt), seen running since: still the task"
        );
        assert!(
            live_background_pids(&[task(started - 60_000, started - 30_000)]).is_empty(),
            "last seen before this process started: the PID was reused"
        );
        let no_pid = BackgroundTaskEntry { pid: None, ..task(started, started) };
        assert!(live_background_pids(&[no_pid]).is_empty());
    }

    #[test]
    fn a_tree_kill_leaves_what_was_left_running_and_what_it_started() {
        // 1: a shell slow to end; 2: its console program; 3: an editor it started; 4: what the editor started.
        let procs = [(1, None, 10), (2, Some(1), 11), (3, Some(1), 11), (4, Some(3), 12)];
        let left = |pid: u32| pid == 3;
        assert_eq!(tree_sparing(1, &procs, &left), vec![1, 2]);
        assert!(tree_sparing(3, &procs, &left).is_empty());
    }

    #[test]
    fn a_tree_is_the_root_and_what_it_started_parents_first() {
        // root 10 started 4 and 5; 5 started 6. 7 belongs to someone else.
        let procs = [(10, Some(1), 100), (4, Some(10), 100), (5, Some(10), 101), (6, Some(5), 102), (7, Some(1), 90)];
        let tree = tree_of(10, &procs);
        assert_eq!(tree[0], 10);
        let place = |pid: u32| tree.iter().position(|p| *p == pid).unwrap_or_else(|| panic!("{pid} is not in {tree:?}"));
        assert!(place(5) < place(6), "a parent comes before its child: {tree:?}");
        assert_eq!(tree.len(), 4, "{tree:?}");
        // A root the snapshot does not list is still the root, alone.
        assert_eq!(tree_of(99, &procs), vec![99]);
    }

    /// A PID is given to a new process after its owner exits, and a process whose parent has exited
    /// still names that PID: it is not a child of whoever has the PID now.
    #[test]
    fn a_process_that_started_before_the_parent_it_names_is_not_its_child() {
        // 20 started at 500. 30 has been running since 100 and names 20: its real parent had that PID.
        // 31 is 30's own child. 21 is 20's real child. 22 names 20 with no start time known.
        let procs = [(20, Some(1), 500), (30, Some(20), 100), (31, Some(30), 150), (21, Some(20), 500), (22, Some(20), 0)];
        let mut tree = tree_of(20, &procs);
        tree.sort_unstable();
        assert_eq!(tree, vec![20, 21, 22]);
    }

    /// Stale parent PIDs can name each other; the walk still ends, with each process once.
    #[test]
    fn processes_that_name_each_other_as_parent_are_walked_once() {
        let procs = [(40, Some(41), 100), (41, Some(40), 100), (42, Some(42), 100)];
        let mut tree = tree_of(40, &procs);
        tree.sort_unstable();
        assert_eq!(tree, vec![40, 41]);
        assert_eq!(tree_of(42, &procs), vec![42], "a process that names itself");
    }

    /// The verify step's forced kill takes the whole tree, and a child that
    /// would ignore a polite signal still dies.
    #[test]
    fn force_kill_tree_takes_the_child_too() {
        use std::time::{Duration, Instant};
        #[cfg(windows)]
        let (mut parent, child_name) =
            (std::process::Command::new("cmd").args(["/C", "ping -n 30 127.0.0.1 > nul"]).spawn().unwrap(), "ping");
        #[cfg(unix)]
        let (mut parent, child_name) =
            (std::process::Command::new("sh").args(["-c", "trap '' TERM; sleep 30 & wait"]).spawn().unwrap(), "sleep");
        let pid = parent.id();
        // The shell's child, by name, with its start time (whole seconds). By parent alone it could be
        // the shell's console host on Windows, or a process whose own parent once had the shell's PID.
        let child_of = |pid: u32| {
            let mut sys = sysinfo::System::new();
            sys.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, sysinfo::ProcessRefreshKind::nothing());
            sys.processes()
                .iter()
                .find(|(_, p)| {
                    p.parent() == Some(sysinfo::Pid::from_u32(pid)) && p.name().to_string_lossy().to_ascii_lowercase().starts_with(child_name)
                })
                .map(|(id, p)| (id.as_u32(), p.start_time()))
        };
        let until = Instant::now() + Duration::from_secs(10);
        let mut child = None;
        while child.is_none() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(100));
            child = child_of(pid);
        }
        let (child, child_started_s) = child.expect("the shell started its child");
        // Not before the second after the child's start: a process that gets the child's PID once it
        // is dead then has a later start time, and cannot be taken for the child below.
        let now_s = agentmux_common::time::now_secs_u64;
        let until = Instant::now() + Duration::from_secs(5);
        while now_s() <= child_started_s && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }

        assert_eq!(kill_tree_if_same_process(pid, 60_000), 0, "a start time that doesn't match: not this process, nothing killed");
        // Children go first; a shell whose child died may exit on its own
        // before its turn, so count >= 1 and check both are gone below.
        assert!(kill_tree_if_same_process(pid, 0) >= 1);

        // The parent, by its handle: the wait is bounded, and a PID alone may be another process by now.
        let until = Instant::now() + Duration::from_secs(10);
        let mut exited = parent.try_wait().unwrap().is_some();
        while !exited && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
            exited = parent.try_wait().unwrap().is_some();
        }
        if !exited {
            let _ = parent.kill();
            let _ = parent.wait();
        }
        assert!(exited, "the parent is gone");
        // The child, by PID and start time.
        let child_runs = || start_times(&[child]).get(&child).is_some_and(|started_ms| *started_ms == child_started_s * 1000);
        let until = Instant::now() + Duration::from_secs(10);
        while child_runs() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!child_runs(), "the child is gone");
    }

    #[test]
    fn only_a_container_agent_has_a_container() {
        let block = |meta: &[(&str, &str)]| crate::backend::obj::Block {
            meta: meta.iter().map(|(k, v)| (k.to_string(), serde_json::json!(v))).collect(),
            ..Default::default()
        };
        assert_eq!(
            container_of(&block(&[("agentMode", "container"), ("agentId", "lark")])).as_deref(),
            Some(crate::backend::container::container_name_for_slug("lark").as_str())
        );
        assert_eq!(container_of(&block(&[("agentMode", "host"), ("agentId", "lark")])), None);
        assert_eq!(container_of(&block(&[("agentMode", "container")])), None, "no agentId, no name");
    }

    /// A start time of 0 means "unknown" and matches whatever process the OS gives that PID next, and
    /// Windows hands a freed PID out at once (another test spawning), so the entry carries the real start
    /// time. The OS also takes a moment to stop listing an exited process: wait for it up to a deadline
    /// rather than assume it is gone the instant `wait` returns.
    #[test]
    fn an_exited_process_is_not_a_survivor() {
        // Waits on its piped stdin (kept open until the kill), so there is no grandchild to leave behind.
        #[cfg(windows)]
        let mut child = std::process::Command::new("cmd").args(["/C", "set /p x="]).stdin(std::process::Stdio::piped()).spawn().unwrap();
        #[cfg(unix)]
        let mut child = std::process::Command::new("sh").args(["-c", "read x"]).stdin(std::process::Stdio::piped()).spawn().unwrap();
        let pid = child.id();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut started_at_ms = 0;
        while started_at_ms == 0 && std::time::Instant::now() < until {
            started_at_ms = start_times(&[pid]).get(&pid).copied().unwrap_or(0);
            if started_at_ms == 0 {
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
        }
        assert_ne!(started_at_ms, 0, "the running child has a start time");
        let entry = ProcessEntry { pid, command: "gone".into(), started_at_ms };
        assert_eq!(survivors(std::slice::from_ref(&entry)).len(), 1, "a running process is a survivor");
        child.kill().unwrap();
        child.wait().unwrap();
        drop(child);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !survivors(std::slice::from_ref(&entry)).is_empty() && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(survivors(std::slice::from_ref(&entry)).is_empty(), "an exited process is not a survivor");
    }
}
