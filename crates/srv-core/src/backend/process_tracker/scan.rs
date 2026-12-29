// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Finding an agent's processes in the process table, by the env tag they
//! inherit. Two uses:
//!
//! - [`tagged`], on every OS: after a teardown, what still carries the tag got
//!   out of the agent's tracker, and is reported (`agent_teardown`).
//! - [`ScanTracker`]: the best-effort tracker where the OS can't hold the
//!   tree: macOS (no cgroups), Linux without a delegated cgroup, and Windows
//!   when a Job Object can't be created.
//!
//! An agent's processes are:
//!
//! - every descendant of the processes assigned to it (its CLI), and
//! - every process carrying its `AGENTMUX_BLOCKID` in its environment, which
//!   whatever the agent starts inherits, `setsid` daemons and orphans
//!   reparented to init or launchd included, plus their descendants.
//!
//! A process that cleared its environment after leaving the tree is missed;
//! hence `BestEffort`. See
//! `agent-spawned-process-tracking-2026-10-07` §6.3.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::sync::{Arc, Mutex};

use super::{TrackedProcess, TrackerHandle, TrackingConfidence};

/// A process-table snapshot shared by every scan tracker, refreshed at most
/// this often: the 2 s poll of N agents costs one OS scan, not N.
const SNAPSHOT_TTL: std::time::Duration = std::time::Duration::from_millis(500);

struct Snapshot {
    sys: sysinfo::System,
    at: Option<std::time::Instant>,
}

static SNAPSHOT: Mutex<Option<Snapshot>> = Mutex::new(None);

/// Run `f` over a snapshot of the process table, environments and command
/// lines included, taken no earlier than `after` (when given) and no older
/// than [`SNAPSHOT_TTL`]. Callers waiting on the lock share the scan the
/// first of them takes.
fn with_snapshot<T>(after: Option<std::time::Instant>, f: impl FnOnce(&sysinfo::System) -> T) -> T {
    let mut guard = SNAPSHOT.lock().unwrap_or_else(|e| e.into_inner());
    let snap = guard.get_or_insert_with(|| Snapshot { sys: sysinfo::System::new(), at: None });
    let stale = match snap.at {
        None => true,
        Some(t) => after.is_some_and(|a| t < a) || t.elapsed() >= SNAPSHOT_TTL,
    };
    if stale {
        // Stamped with when the scan STARTED: a process spawned while it ran
        // may be missing from it, so it must not satisfy a later `after`.
        let started = std::time::Instant::now();
        snap.sys.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::All,
            true,
            // `nothing()` still reads every thread of every process (sysinfo's
            // "tasks"); the scan reads only process-level fields.
            sysinfo::ProcessRefreshKind::nothing()
                .without_tasks()
                .with_cmd(sysinfo::UpdateKind::Always)
                .with_environ(sysinfo::UpdateKind::Always)
                .with_memory(),
        );
        snap.at = Some(started);
    }
    f(&snap.sys)
}

/// Is `p` the process recorded as started at `started_ms`? A PID the OS has
/// reused for another process is not (start times are whole seconds).
fn same_process(started_ms: u64, p: &sysinfo::Process) -> bool {
    started_ms.abs_diff(p.start_time() * 1000) <= 1000
}

fn is_root(roots: &HashMap<u32, u64>, pid: u32, p: &sysinfo::Process) -> bool {
    roots.get(&pid).is_some_and(|started| same_process(*started, p))
}

/// The members of one agent's tree in `sys`: its live `roots` (PID → start
/// time) and every process whose environment holds `tag`
/// (`AGENTMUX_BLOCKID=<block>`), then all their descendants. Never srv itself.
fn members_in(sys: &sysinfo::System, roots: &HashMap<u32, u64>, tag: Option<&OsString>) -> Vec<TrackedProcess> {
    let me = std::process::id();
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for (pid, p) in sys.processes() {
        if let Some(parent) = p.parent() {
            children.entry(parent.as_u32()).or_default().push(pid.as_u32());
        }
    }
    let mut set: Vec<u32> = sys
        .processes()
        .iter()
        .filter(|(_, p)| p.status() != sysinfo::ProcessStatus::Zombie)
        .filter(|(pid, p)| is_root(roots, pid.as_u32(), p) || tag.is_some_and(|tag| p.environ().iter().any(|e| e == tag)))
        .map(|(pid, _)| pid.as_u32())
        .collect();
    let mut seen: HashSet<u32> = set.iter().copied().collect();
    let mut i = 0;
    while i < set.len() {
        for c in children.get(&set[i]).into_iter().flatten() {
            let zombie = sys.process(sysinfo::Pid::from_u32(*c)).is_some_and(|p| p.status() == sysinfo::ProcessStatus::Zombie);
            if !zombie && seen.insert(*c) {
                set.push(*c);
            }
        }
        i += 1;
    }
    set.into_iter()
        .filter(|pid| *pid != me && *pid > 1)
        .filter_map(|pid| sys.process(sysinfo::Pid::from_u32(pid)).map(|p| (pid, p)))
        .map(|(pid, p)| {
            let cmd: Vec<String> = p.cmd().iter().map(|a| a.to_string_lossy().into_owned()).collect();
            TrackedProcess {
                pid,
                command: if cmd.is_empty() { p.name().to_string_lossy().into_owned() } else { cmd.join(" ") },
                rss_bytes: p.memory(),
                started_at_ms: p.start_time() * 1000,
                parent_pid: p.parent().map(|pp| pp.as_u32()),
                exe: cmd.first().cloned().unwrap_or_else(|| p.name().to_string_lossy().into_owned()),
            }
        })
        .collect()
}

/// Leaves out of `members`, which a shared scan listed, what has ended since. It looks at those processes alone.
fn drop_ended(members: &mut Vec<TrackedProcess>) {
    if members.is_empty() {
        return;
    }
    let pids: Vec<sysinfo::Pid> = members.iter().map(|m| sysinfo::Pid::from_u32(m.pid)).collect();
    let mut now = sysinfo::System::new();
    let what = sysinfo::ProcessRefreshKind::nothing().without_tasks();
    now.refresh_processes_specifics(sysinfo::ProcessesToUpdate::Some(&pids), true, what);
    members.retain(|m| {
        now.process(sysinfo::Pid::from_u32(m.pid))
            .is_some_and(|p| p.status() != sysinfo::ProcessStatus::Zombie && same_process(m.started_at_ms, p))
    });
}

/// Ask `pid` to exit. `false` where there is no such signal (Windows: the
/// agent side runs without a console, so no CTRL_BREAK).
#[cfg(unix)]
fn ask_to_exit(pid: u32) -> bool {
    // SAFETY: kill(2) with a pid from the process table and a constant signal.
    unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) == 0 }
}

#[cfg(windows)]
fn ask_to_exit(_pid: u32) -> bool {
    false
}

#[cfg(unix)]
fn kill_now(pid: u32) {
    // SAFETY: kill(2) with a pid from the process table and a constant signal.
    unsafe {
        libc::kill(pid as libc::pid_t, libc::SIGKILL);
    }
}

#[cfg(windows)]
fn kill_now(pid: u32) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
    // SAFETY: a handle opened, used and closed here.
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !h.is_null() {
            TerminateProcess(h, 1);
            CloseHandle(h);
        }
    }
}

/// The env entry that marks a block's processes.
pub fn block_tag(block_id: &str) -> OsString {
    OsString::from(format!("AGENTMUX_BLOCKID={block_id}"))
}

/// Every live process tagged with `block_id` (and its descendants), from a
/// fresh scan. What a teardown reports as having escaped its tracker.
pub fn tagged(block_id: &str) -> Vec<TrackedProcess> {
    with_snapshot(Some(std::time::Instant::now()), |sys| members_in(sys, &HashMap::new(), Some(&block_tag(block_id))))
}

struct Inner {
    tag: OsString,
    /// The processes assigned to the agent (its CLI, one per spawn): PID →
    /// start time (Unix ms). Pruned as they exit, so a reused PID never
    /// counts.
    roots: Mutex<HashMap<u32, u64>>,
}

impl Inner {
    fn members(&self, fresh: bool) -> Vec<TrackedProcess> {
        self.members_after(fresh.then(std::time::Instant::now))
    }

    /// The members in a scan no older than the shared one may be, and started no earlier than `after` when given.
    fn members_after(&self, after: Option<std::time::Instant>) -> Vec<TrackedProcess> {
        with_snapshot(after, |sys| {
            let mut roots = self.roots.lock().unwrap_or_else(|e| e.into_inner());
            roots.retain(|pid, started| sys.process(sysinfo::Pid::from_u32(*pid)).is_some_and(|p| same_process(*started, p)));
            members_in(sys, &roots, Some(&self.tag))
        })
    }

    /// Whether one of this agent's roots is in `chain`, a process and its ancestors: the peer descends from the agent's CLI.
    /// Reads the snapshot the other readers share, never a scan of its own: the chain is already a fresh read of the process
    /// table, and a root has been in the table since it was assigned.
    fn rooted_in(&self, chain: &[u32]) -> bool {
        let roots = self.roots.lock().unwrap_or_else(|e| e.into_inner()).clone();
        with_snapshot(None, |sys| {
            roots.iter().any(|(pid, started)| chain.contains(pid) && sys.process(sysinfo::Pid::from_u32(*pid)).is_some_and(|p| same_process(*started, p)))
        })
    }

    /// SIGKILL every member, leaves first, again until none is left (a
    /// member may fork between the scan and the signal).
    fn kill_all(&self) {
        for _ in 0..4 {
            let members = self.members(true);
            if members.is_empty() {
                return;
            }
            for p in members.iter().rev() {
                kill_now(p.pid);
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
    }
}

/// One agent's best-effort tracker.
pub struct ScanTracker {
    inner: Arc<Inner>,
}

impl ScanTracker {
    pub fn new(block_id: &str) -> Self {
        Self { inner: Arc::new(Inner { tag: block_tag(block_id), roots: Mutex::new(HashMap::new()) }) }
    }
}

impl TrackerHandle for ScanTracker {
    fn assign_process(&self, pid: u32) -> Result<(), String> {
        // Its start time, from a fresh scan: recorded with the PID so a later
        // process reusing the PID is not taken for it.
        let started = with_snapshot(Some(std::time::Instant::now()), |sys| {
            sys.process(sysinfo::Pid::from_u32(pid)).map(|p| p.start_time() * 1000)
        });
        let Some(started) = started else {
            return Err(format!("pid {pid} is not running"));
        };
        self.inner.roots.lock().unwrap_or_else(|e| e.into_inner()).insert(pid, started);
        Ok(())
    }

    /// From the shared scan, which may be from just before a stop: without what that stop has ended.
    fn list_members(&self) -> Vec<TrackedProcess> {
        let mut members = self.inner.members(false);
        drop_ended(&mut members);
        members
    }

    fn list_members_since(&self, asked: std::time::Instant) -> Vec<TrackedProcess> {
        self.inner.members_after(Some(asked))
    }

    fn member_pids_since(&self, asked: std::time::Instant) -> Vec<u32> {
        self.list_members_since(asked).into_iter().map(|p| p.pid).collect()
    }

    fn kill_tree(&self) {
        self.inner.kill_all();
    }

    fn kill_pid(&self, pid: u32) -> bool {
        if !self.inner.members(true).iter().any(|p| p.pid == pid) {
            return false;
        }
        kill_now(pid);
        true
    }

    fn confidence(&self) -> TrackingConfidence {
        TrackingConfidence::BestEffort
    }

    fn terminate(&self) -> bool {
        let mut asked = false;
        for p in self.inner.members(true) {
            asked |= ask_to_exit(p.pid);
        }
        asked
    }

    fn member_count(&self) -> usize {
        self.inner.members(true).len()
    }

    fn holds_by_origin(&self, chain: &[u32]) -> bool {
        self.inner.rooted_in(chain)
    }
}

impl Drop for ScanTracker {
    /// The agent is gone: end what it left. Off the caller's thread, since a
    /// scan takes tens of milliseconds and the caller may be async.
    fn drop(&mut self) {
        let inner = Arc::clone(&self.inner);
        std::thread::spawn(move || inner.kill_all());
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// Run by the tests below as a process of its own that only waits.
    #[test]
    #[ignore]
    fn waiting_child() {
        if std::env::var_os("SCAN_TEST_WAIT").is_some() {
            std::thread::sleep(std::time::Duration::from_secs(120));
        }
    }

    /// Run `script` in a shell. In it `$WAIT <mark>` starts [`waiting_child`], with `mark` in its command line.
    fn spawn(script: &str, block_id: Option<&str>) -> std::process::Child {
        let mut cmd = std::process::Command::new("sh");
        let wait = r#""$SCAN_TEST_EXE" --ignored --exact backend::process_tracker::scan::tests::waiting_child"#;
        cmd.args(["-c", &script.replace("$WAIT", wait)]);
        cmd.env("SCAN_TEST_EXE", std::env::current_exe().expect("this test's program")).env("SCAN_TEST_WAIT", "1");
        if let Some(id) = block_id {
            cmd.env("AGENTMUX_BLOCKID", id);
        }
        cmd.spawn().expect("spawn sh")
    }

    fn wait_for(mut f: impl FnMut() -> bool) -> bool {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while !f() {
            if std::time::Instant::now() >= until {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        true
    }

    fn commands(t: &ScanTracker) -> Vec<String> {
        t.inner.members(true).into_iter().map(|p| p.command).collect()
    }

    /// The tag finds a detached process (a double fork, so reparented to
    /// init or launchd once its shell exits; `setsid` isn't on every Unix),
    /// and `kill_tree` ends it.
    #[test]
    fn a_detached_tagged_process_is_found_and_killed() {
        let block = format!("scan-test-detached-{}", std::process::id());
        let tracker = ScanTracker::new(&block);
        let mut sh = spawn("($WAIT 4001 >/dev/null 2>&1 < /dev/null &)", Some(&block));
        let _ = sh.wait();
        let found = || commands(&tracker).iter().any(|c| c.contains("4001"));
        assert!(wait_for(found), "members: {:?}; tagged: {:?}", commands(&tracker), tagged(&block));
        tracker.kill_tree();
        assert!(wait_for(|| commands(&tracker).is_empty()), "left: {:?}", commands(&tracker));
    }

    /// A scan asked for "after now" sees a process spawned just before the
    /// call, even while other threads keep the shared snapshot busy (a scan
    /// that started before the spawn but finished after it doesn't count).
    #[test]
    fn a_fresh_scan_sees_a_just_spawned_process_under_concurrent_scans() {
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let busy: Vec<_> = (0..6)
            .map(|_| {
                let stop = Arc::clone(&stop);
                std::thread::spawn(move || {
                    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                        let _ = tagged("scan-test-busy-nothing");
                        std::thread::sleep(std::time::Duration::from_micros(200));
                    }
                })
            })
            .collect();
        let tracker = ScanTracker::new(&format!("scan-test-race-{}", std::process::id()));
        for _ in 0..200 {
            let mut child = spawn("exec sleep 4041", None);
            let assigned = tracker.assign_process(child.id());
            let _ = child.kill();
            let _ = child.wait();
            assert!(assigned.is_ok(), "{assigned:?}");
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        for t in busy {
            let _ = t.join();
        }
    }

    /// A root that exited is forgotten: a later process reusing its PID is
    /// not taken for the agent's.
    #[test]
    fn an_exited_root_is_pruned_and_its_pid_not_trusted() {
        let block = format!("scan-test-prune-{}", std::process::id());
        let tracker = ScanTracker::new(&block);
        let mut root = spawn("exec sleep 4031", None);
        tracker.assign_process(root.id()).unwrap();
        assert!(wait_for(|| tracker.member_count() == 1));
        let _ = root.kill();
        let _ = root.wait();
        assert!(wait_for(|| tracker.member_count() == 0));
        assert!(tracker.inner.roots.lock().unwrap().is_empty(), "the exited root was pruned");
        assert!(tracker.assign_process(root.id()).is_err(), "a PID that isn't running can't be assigned");
    }

    /// Asked about a process that started after the last scan, the tree reads again: the kept scan does not have it.
    #[test]
    fn a_process_started_after_the_last_scan_is_in_a_read_made_for_the_question() {
        let block = format!("scan-test-since-{}", std::process::id());
        let tracker = ScanTracker::new(&block);
        // A scan the process below cannot be in, young enough to be reused.
        let _ = tracker.member_pids();
        let mut child = spawn("exec $WAIT 4061 >/dev/null", Some(&block));
        // Asked only once it runs this test's program. The wait reads the process table itself, not the tracker.
        let pid = child.id();
        let runs_it = || {
            agentmux_procstats::snapshot().expect("the process table").iter().any(|p| p.pid == pid && p.name.starts_with("agentmux"))
        };
        assert!(wait_for(runs_it), "the process did not start");
        let found = tracker.member_pids_since(std::time::Instant::now());
        let _ = child.kill();
        let _ = child.wait();
        assert!(found.contains(&child.id()), "{found:?}");
    }

    /// What the shared scan still has, and has ended since, is not listed; what goes on is.
    #[test]
    fn a_process_that_ended_after_the_last_scan_is_not_listed() {
        let tracker = ScanTracker::new(&format!("scan-test-ended-{}", std::process::id()));
        let (mut ends, mut stays) = (spawn("exec sleep 4071", None), spawn("exec sleep 4072", None));
        tracker.assign_process(ends.id()).unwrap();
        // The scan this makes has both, and is young enough to be reused.
        tracker.assign_process(stays.id()).unwrap();
        let _ = (ends.kill(), ends.wait());
        let listed: Vec<u32> = tracker.list_members().iter().map(|p| p.pid).collect();
        let _ = (stays.kill(), stays.wait());
        assert_eq!(listed, [stays.id()], "{} has ended", ends.id());
    }

    /// Descendants of an assigned root count even without the tag (a
    /// process that cleared its environment), and processes of other blocks
    /// don't.
    #[test]
    fn roots_descendants_count_and_other_blocks_do_not() {
        let block = format!("scan-test-roots-{}", std::process::id());
        let tracker = ScanTracker::new(&block);
        let mut root = spawn("env -i sleep 4011 & sleep 4012; wait", None);
        tracker.assign_process(root.id()).unwrap();
        let mut other = spawn("exec sleep 4013", Some("some-other-block"));
        assert!(wait_for(|| commands(&tracker).iter().any(|c| c == "sleep 4011")), "{:?}", commands(&tracker));
        assert!(!commands(&tracker).iter().any(|c| c == "sleep 4013"), "another block's process is not a member");
        tracker.terminate();
        assert!(wait_for(|| tracker.member_count() == 0), "left: {:?}", commands(&tracker));
        let _ = root.wait();
        let _ = other.kill();
        let _ = other.wait();
    }

    /// A peer is in the tree by its ancestors: a descendant of an assigned root is, and a process that only carries the block's
    /// environment tag is a member of the tree for teardown and is not one for deciding where a sender came from.
    #[test]
    fn a_peer_is_in_the_tree_by_its_ancestors_and_not_by_the_environment_tag() {
        let block = format!("scan-test-origin-{}", std::process::id());
        let tracker = ScanTracker::new(&block);
        let mut root = spawn("exec sleep 4051", None);
        tracker.assign_process(root.id()).unwrap();
        let mut copied = spawn("exec $WAIT 4052 >/dev/null", Some(&block));
        assert!(wait_for(|| commands(&tracker).iter().any(|c| c.contains("4052"))), "{:?}", commands(&tracker));
        assert!(tracker.member_pids().contains(&copied.id()), "the tagged process is a member");
        assert!(tracker.holds_by_origin(&[root.id()]), "the root is in its own tree");
        assert!(tracker.holds_by_origin(&[u32::MAX - 1, root.id()]), "a descendant has the root in its chain");
        assert!(!tracker.holds_by_origin(&[copied.id()]), "a process that only copied the environment is not");
        let _ = (root.kill(), copied.kill());
        let _ = (root.wait(), copied.wait());
    }

    /// Dropping the tracker (the agent's block is gone) ends what it left.
    #[test]
    fn drop_kills_what_is_left() {
        let block = format!("scan-test-drop-{}", std::process::id());
        let mut sh = spawn("trap '' TERM; ($WAIT 4021 >/dev/null 2>&1 < /dev/null &)", Some(&block));
        let _ = sh.wait();
        let tracker = ScanTracker::new(&block);
        assert!(wait_for(|| tracker.member_count() == 1));
        drop(tracker);
        assert!(wait_for(|| tagged(&block).is_empty()), "left: {:?}", tagged(&block));
    }
}
