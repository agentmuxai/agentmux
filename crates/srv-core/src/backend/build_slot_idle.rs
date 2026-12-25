// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Notices a build-slot holder that has stopped working: the processes of its run have used no CPU for
//! [`IDLE_AFTER_SECS`] (a hung test, a prompt waiting for input, a lost network call), while
//! everyone else waits in the queue. Never stops anything.
//!
//! Git Bash cannot do this itself: it sees no CPU time for native programs and reports pid 1 for a
//! parent that is one. So the script records its Windows process id (`winpid` in the owner file)
//! and srv, once a minute while a slot is held, adds up the CPU of that process and everything
//! below it. Git Bash can break that chain (a native program it starts may not be its child), so
//! the script also gives the command `BUILD_SLOT_RUN=<token>`, which everything it starts
//! inherits: those processes are counted too, and so is an sccache server, which compiles for the
//! run although an earlier one may have started it. A program's environment is read only when it
//! started no earlier than the slot's run, as a run's processes cannot be older. When the sum has
//! not moved, srv
//!
//! - writes `<slot>/idle` (`build-slot status` prints "idle for N min, no CPU"), and
//! - tells the holder's agent once, then at most once an hour while it stays idle.
//!
//! The same look tells a holder whose line has waited long (`build_slot_waiting.rs`), idle or not.
//!
//! The decisions are pure ([`Watch::observe`], [`run_processes`]) and the process list is a
//! parameter of [`check`], so they are tested without a clock or a running build.

use std::collections::{BTreeMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::time::Duration;

use agentmux_common::build_slot::{self as slot, SlotHolder};

use crate::backend::reactive::ReactiveHandler;

#[path = "build_slot_waiting.rs"]
mod waiting;

/// A holder whose tree used no CPU for this long is idle.
pub const IDLE_AFTER_SECS: u64 = 10 * 60;
/// While it stays idle, its agent hears of it at most this often.
pub const RENOTIFY_SECS: u64 = 60 * 60;
const CHECK_EVERY: Duration = Duration::from_secs(60);
/// The script's own heartbeat (a subshell that wakes every few seconds) is in the tree, and a
/// fork under Git Bash costs it a little CPU each time. That much, plus [`NOISE_MS_PER_SEC`] for
/// every second since the CPU last moved, is not work.
const NOISE_FLOOR_MS: u64 = 500;
const NOISE_MS_PER_SEC: u64 = 10;

/// The variable the script gives the command it runs: the run's token.
const RUN_VAR: &str = "BUILD_SLOT_RUN=";

/// One process, as far as the check needs to know it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Proc {
    pub pid: u32,
    pub parent: Option<u32>,
    /// CPU time used since it started, user plus kernel, in milliseconds.
    pub cpu_ms: u64,
    /// When it started, in epoch seconds.
    pub started: u64,
    pub name: String,
    /// The build-slot run it was started by, from its environment.
    pub run: Option<String>,
}

/// Whether `p` is sccache: its server compiles outside any run's tree.
fn is_sccache(p: &Proc) -> bool {
    let name = p.name.to_ascii_lowercase();
    name == "sccache" || name == "sccache.exe"
}

/// The processes of the run `token` whose script is `root`: `root`, those that carry the token, sccache when the run has
/// any process, and everything below those. Empty when the run has none.
pub fn run_processes<'a>(procs: &'a [Proc], root: u32, token: &str) -> Vec<&'a Proc> {
    let mut seen: HashSet<u32> = procs.iter().filter(|p| p.pid == root || p.run.as_deref() == Some(token)).map(|p| p.pid).collect();
    if !seen.is_empty() {
        seen.extend(procs.iter().filter(|p| is_sccache(p)).map(|p| p.pid));
    }
    let mut queue: Vec<u32> = seen.iter().copied().collect();
    while let Some(pid) = queue.pop() {
        let Some(parent_started) = procs.iter().find(|p| p.pid == pid).map(|p| p.started) else { continue };
        for p in procs {
            // A parent id can name a process that reused it: a child is never older than its parent. `seen` keeps a
            // cycle from looping.
            if p.parent == Some(pid) && p.started >= parent_started && seen.insert(p.pid) {
                queue.push(p.pid);
            }
        }
    }
    procs.iter().filter(|p| seen.contains(&p.pid)).collect()
}

/// What was counted, by program: `bash.exe x2, cargo.exe, rustc.exe x4`.
pub fn measured_text(counted: &[&Proc]) -> String {
    const SHOWN: usize = 8;
    let mut names: BTreeMap<String, usize> = BTreeMap::new();
    for p in counted {
        let name: String = p.name.chars().filter(|c| !c.is_control() && *c != ',').collect();
        *names.entry(name).or_default() += 1;
    }
    let others = names.len().saturating_sub(SHOWN);
    let mut parts: Vec<String> = names.into_iter().take(SHOWN).map(|(name, n)| if n > 1 { format!("{name} x{n}") } else { name }).collect();
    if others > 0 {
        parts.push(format!("and {others} other programs"));
    }
    parts.join(", ")
}

/// What the last look at the holder found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Working, or not known to be idle.
    Busy,
    /// No CPU since `since` (epoch seconds). `notify`: its agent should be told now.
    Idle { since: u64, notify: bool },
}

#[derive(Debug)]
struct Run {
    token: String,
    /// The tree's CPU when it last moved by more than noise, and when that was.
    base_cpu_ms: u64,
    base_at: u64,
    notified_at: Option<u64>,
}

/// What srv remembers between looks: the run being watched.
#[derive(Debug, Default)]
pub struct Watch {
    run: Option<Run>,
}

impl Watch {
    /// Forgets the run: the slot is free, or the holder cannot be watched.
    pub fn forget(&mut self) {
        self.run = None;
    }

    /// One look: `cpu_ms` is the holder tree's CPU now (`None` when it could not be read) and
    /// `now` epoch seconds.
    pub fn observe(&mut self, token: &str, cpu_ms: Option<u64>, now: u64) -> Step {
        let Some(cpu) = cpu_ms else {
            self.run = None;
            return Step::Busy;
        };
        let run = match &mut self.run {
            Some(run) if run.token == token => run,
            other => other.insert(Run { token: token.to_string(), base_cpu_ms: cpu, base_at: now, notified_at: None }),
        };
        let allowed = NOISE_FLOOR_MS + now.saturating_sub(run.base_at) * NOISE_MS_PER_SEC;
        // Less than before means a child ended: something happened.
        if cpu < run.base_cpu_ms || cpu - run.base_cpu_ms > allowed {
            *run = Run { token: run.token.clone(), base_cpu_ms: cpu, base_at: now, notified_at: None };
            return Step::Busy;
        }
        if now.saturating_sub(run.base_at) < IDLE_AFTER_SECS {
            return Step::Busy;
        }
        let notify = run.notified_at.is_none_or(|at| now.saturating_sub(at) >= RENOTIFY_SECS);
        if notify {
            run.notified_at = Some(now);
        }
        Step::Idle { since: run.base_at, notify }
    }
}

/// A holder found idle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Idle {
    pub holder: SlotHolder,
    pub since: u64,
    pub notify: bool,
    /// The processes whose CPU was counted ([`measured_text`]).
    pub measured: String,
}

/// Whether a process that started at `started` can belong to a run that took the slot at `since`
/// (epoch seconds): it cannot be older, give or take clocks rounded to the second.
fn may_be_of_run(started: u64, since: u64) -> bool {
    started.saturating_add(2) >= since
}

/// One look at the slot under `root` at `now` (epoch seconds). `processes` lists the machine's
/// processes, for a run that took the slot at the time it is given, and is only called when a slot is held. Keeps `<slot>/idle` in step with what it
/// finds, and returns the holder when it is idle.
pub fn check(root: &Path, watch: &mut Watch, now: u64, processes: impl FnOnce(u64) -> Vec<Proc>) -> Option<Idle> {
    let Some(holder) = slot::read_holder(root, now) else {
        watch.forget();
        return None;
    };
    // A script from before version 9 wrote no Windows id, and a run with no token cannot be told
    // from the next one: neither can be watched.
    let Some(pid) = holder.process_id().filter(|_| !holder.token.is_empty()) else {
        watch.forget();
        return None;
    };
    let procs = processes(holder.since_ms / 1000);
    let counted = run_processes(&procs, pid, &holder.token);
    let cpu = (!counted.is_empty()).then(|| counted.iter().fold(0u64, |sum, p| sum.saturating_add(p.cpu_ms)));
    match watch.observe(&holder.token, cpu, now) {
        Step::Busy => {
            slot::clear_idle(root);
            None
        }
        Step::Idle { since, notify } => {
            let measured = measured_text(&counted);
            if let Err(e) = slot::write_idle(root, &holder.token, since, &measured) {
                tracing::debug!(error = %e, "build slot: could not write the idle note");
            }
            Some(Idle { holder, since, notify, measured })
        }
    }
}

/// What the holder's agent is told.
pub fn note_text(idle: &Idle, now: u64) -> String {
    let minutes = now.saturating_sub(idle.since) / 60;
    let process = match idle.holder.process_id() {
        Some(pid) => format!("its process id is {pid}, and what it started runs below it"),
        None => "by its process id, which `BUILD_SLOT_VERBOSE=1 build-slot status` shows".to_string(),
    };
    let command: String = idle.holder.command.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    format!(
        "The build you started in the build slot has used no CPU for {minutes} min: {command}\n\
         It may be stuck (a hung test, a prompt waiting for input, a lost network call), and anyone queued behind it is waiting. \
         `build-slot status` shows it. AgentMux has not stopped it: if it is stuck, end it ({process}) so the slot is free. \
         It counted these processes: {measured}. If your build's compiler or test program is running and is not among them, \
         it was not counted: end nothing. You hear of it again at most once an hour while it stays idle.",
        measured = idle.measured
    )
}

/// The machine's processes now. Environments hold other programs' secrets, so they are read only for the processes that
/// can be of a run that took the slot at `since`, and nothing read is kept after the call. Threads are left out, which
/// Linux would otherwise list as processes.
fn snapshot(since: u64) -> Vec<Proc> {
    let mut sys = sysinfo::System::new();
    let listing = sysinfo::ProcessRefreshKind::nothing().with_cpu().without_tasks();
    sys.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, listing);
    let recent: Vec<sysinfo::Pid> = sys.processes().iter().filter(|(_, p)| may_be_of_run(p.start_time(), since)).map(|(pid, _)| *pid).collect();
    let environments = sysinfo::ProcessRefreshKind::nothing().with_environ(sysinfo::UpdateKind::Always).without_tasks();
    sys.refresh_processes_specifics(sysinfo::ProcessesToUpdate::Some(&recent), false, environments);
    sys.processes()
        .iter()
        .map(|(pid, p)| Proc {
            pid: pid.as_u32(),
            parent: p.parent().map(|p| p.as_u32()),
            cpu_ms: p.accumulated_cpu_time(),
            started: p.start_time(),
            name: p.name().to_string_lossy().into_owned(),
            run: p.environ().iter().find_map(|e| e.to_str()?.strip_prefix(RUN_VAR)).map(str::to_string),
        })
        .collect()
}

/// Tells the idle holder's agent, from the watch's own thread. That thread has no Tokio runtime, and a note to an agent
/// between turns starts a turn, which spawns tasks (the status heartbeat): without a runtime `tokio::spawn` panics, while
/// the handler lock is held (#2577: on 2026-11-15 that stopped all agent messaging on a machine for two hours). So the
/// delivery runs inside `runtime`, and a panic in it is logged and costs this note, not the watch.
fn tell_holder(runtime: &tokio::runtime::Handle, handler: &ReactiveHandler, idle: &Idle, now: u64) {
    tell(runtime, handler, &idle.holder.agent, &note_text(idle, now), "it is idle");
}

/// Delivers `text` to `agent` as [`tell_holder`] describes.
fn tell(runtime: &tokio::runtime::Handle, handler: &ReactiveHandler, agent: &str, text: &str, about: &str) {
    let _in_runtime = runtime.enter();
    match std::panic::catch_unwind(AssertUnwindSafe(|| handler.deliver_system_note(agent, text))) {
        Ok(Ok(())) => tracing::info!(agent = %agent, about, "build slot: told the holder"),
        Ok(Err(e)) => tracing::debug!(agent = %agent, about, error = %e, "build slot: the holder was not told"),
        Err(_) => tracing::error!(agent = %agent, about, "build slot: telling the holder panicked; the watch goes on"),
    }
}

/// Starts the once-a-minute look. Only the srv that runs the host's cleanups does it, so two
/// AgentMux channels on one machine do not both write the note or message the agent.
pub fn install() {
    if !crate::backend::build_cache_service::this_srv_may_clean() {
        return;
    }
    // Called during srv start, inside the runtime: the watch's thread delivers through this handle.
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        tracing::warn!("build slot: idle watch not started: not called from inside the Tokio runtime");
        return;
    };
    let spawned = std::thread::Builder::new().name("build-slot-idle".into()).spawn(move || {
        let (mut watch, mut told) = (Watch::default(), waiting::Told::default());
        loop {
            std::thread::sleep(CHECK_EVERY);
            let Some(root) = slot::lock_dir() else { return };
            let now = agentmux_common::time::now_secs_u64();
            let handler = crate::backend::reactive::get_global_handler();
            if let Some(idle) = check(&root, &mut watch, now, snapshot).filter(|i| i.notify) {
                tell_holder(&runtime, handler, &idle, now);
            }
            for crowded in waiting::crowded(&root, now) {
                if told.due(&crowded.holder.token, now, RENOTIFY_SECS) {
                    tell(&runtime, handler, &crowded.holder.agent, &waiting::note_text(&crowded), "others are waiting");
                }
            }
        }
    });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "build slot: idle watch not started");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: u32, parent: Option<u32>, cpu_ms: u64) -> Proc {
        Proc { pid, parent, cpu_ms, started: 0, name: format!("p{pid}.exe"), run: None }
    }

    fn of_run(token: &str, name: &str, pid: u32, parent: Option<u32>, cpu_ms: u64) -> Proc {
        Proc { pid, parent, cpu_ms, started: 0, name: name.into(), run: Some(token.into()) }
    }

    fn cpu_of(procs: &[Proc], root: u32) -> u64 {
        run_processes(procs, root, "tok").iter().map(|p| p.cpu_ms).sum()
    }

    #[test]
    fn the_tree_adds_the_root_and_everything_below_it_and_nothing_else() {
        let procs = [p(1, None, 5), p(10, Some(1), 100), p(11, Some(10), 200), p(12, Some(10), 300), p(20, Some(1), 7000)];
        assert_eq!(cpu_of(&procs, 10), 600, "the root, a child and a grandchild; not its sibling or parent");
        assert!(run_processes(&procs, 99, "tok").is_empty(), "a root that is not running");
        let looped = [p(1, Some(2), 1), p(2, Some(1), 2)];
        assert_eq!(cpu_of(&looped, 1), 3, "a parent cycle (a reused pid) does not loop");
    }

    /// Git Bash on Windows: cargo's parent is not the script's child, and another run's build is not this one's.
    #[test]
    fn processes_that_carry_the_runs_token_are_counted_although_the_parent_chain_is_broken() {
        let procs = [
            p(10, None, 100),
            of_run("tok", "cargo.exe", 30, Some(999), 5000),
            p(31, Some(30), 700),
            of_run("tok", "rustc.exe", 32, Some(30), 9000),
            of_run("another", "rustc.exe", 40, Some(998), 1_000_000),
        ];
        assert_eq!(cpu_of(&procs, 10), 14_800);
        assert_eq!(measured_text(&run_processes(&procs, 10, "tok")), "cargo.exe, p10.exe, p31.exe, rustc.exe");
    }

    #[test]
    fn a_process_older_than_its_parent_id_is_not_that_processes_child() {
        let at = |started: u64, pid: u32, parent: Option<u32>| Proc { started, ..p(pid, parent, 1000) };
        // 30 reused the id of 20's long-gone parent.
        let procs = [at(500, 10, None), at(600, 30, Some(10)), at(100, 20, Some(30)), at(700, 31, Some(30))];
        assert_eq!(cpu_of(&procs, 10), 3000, "20 and what is below it are not counted");
    }

    #[test]
    fn an_sccache_server_counts_while_the_run_has_a_process() {
        let server = Proc { name: "sccache.exe".into(), ..p(50, None, 8000) };
        let procs = [p(10, None, 100), server, p(51, Some(50), 900)];
        assert_eq!(cpu_of(&procs, 10), 9000, "the server and the compiler it runs");
        assert!(run_processes(&procs, 99, "tok").is_empty(), "not on its own, once the run is gone");
    }

    #[test]
    fn what_was_counted_reads_by_program() {
        let procs = [of_run("tok", "rustc.exe", 1, None, 0), of_run("tok", "rustc.exe", 2, None, 0), of_run("tok", "cargo.exe", 3, None, 0)];
        assert_eq!(measured_text(&run_processes(&procs, 99, "tok")), "cargo.exe, rustc.exe x2");
    }

    const T0: u64 = 1_000_000;

    #[test]
    fn a_tree_that_uses_no_cpu_is_idle_after_the_wait_and_told_once_an_hour() {
        let mut w = Watch::default();
        assert_eq!(w.observe("a", Some(5000), T0), Step::Busy, "the first look only takes the base");
        assert_eq!(w.observe("a", Some(5000), T0 + 9 * 60), Step::Busy, "not yet");
        assert_eq!(w.observe("a", Some(5000), T0 + 10 * 60), Step::Idle { since: T0, notify: true });
        assert_eq!(w.observe("a", Some(5000), T0 + 11 * 60), Step::Idle { since: T0, notify: false }, "told already");
        assert_eq!(w.observe("a", Some(5000), T0 + 10 * 60 + 59 * 60), Step::Idle { since: T0, notify: false });
        assert_eq!(w.observe("a", Some(5000), T0 + 10 * 60 + 60 * 60), Step::Idle { since: T0, notify: true }, "an hour after the first note");
    }

    #[test]
    fn a_busy_command_is_never_idle() {
        let mut w = Watch::default();
        let mut cpu = 1000;
        for minute in 0..60 {
            cpu += 20_000; // a compile using a core for a fifth of the minute
            assert_eq!(w.observe("a", Some(cpu), T0 + minute * 60), Step::Busy, "minute {minute}");
        }
    }

    #[test]
    fn the_scripts_own_heartbeat_is_not_work_but_a_real_burst_is() {
        let mut w = Watch::default();
        w.observe("a", Some(1000), T0);
        // The heartbeat's forks: 30 ms every 20 s is 90 ms a minute.
        assert!(matches!(w.observe("a", Some(1000 + 900), T0 + 10 * 60), Step::Idle { notify: true, .. }));
        // Ten seconds of CPU in one minute is a build that woke up.
        assert_eq!(w.observe("a", Some(1000 + 900 + 10_000), T0 + 11 * 60), Step::Busy);
        assert_eq!(w.observe("a", Some(1000 + 900 + 10_000), T0 + 12 * 60), Step::Busy, "the wait starts over");
        assert!(matches!(w.observe("a", Some(1000 + 900 + 10_000), T0 + 21 * 60), Step::Idle { since, notify: true } if since == T0 + 11 * 60));
    }

    #[test]
    fn a_child_that_ends_counts_as_activity() {
        let mut w = Watch::default();
        w.observe("a", Some(50_000), T0);
        assert_eq!(w.observe("a", Some(10_000), T0 + 10 * 60), Step::Busy, "the total fell: a process ended");
    }

    #[test]
    fn a_new_run_or_an_unreadable_tree_starts_over() {
        let mut w = Watch::default();
        w.observe("a", Some(5000), T0);
        assert!(matches!(w.observe("a", Some(5000), T0 + 10 * 60), Step::Idle { .. }));
        assert_eq!(w.observe("b", Some(5000), T0 + 11 * 60), Step::Busy, "another holder: not idle for the first one's minutes");
        assert_eq!(w.observe("b", Some(5000), T0 + 12 * 60), Step::Busy);
        assert_eq!(w.observe("b", None, T0 + 30 * 60), Step::Busy, "the tree could not be read");
        assert_eq!(w.observe("b", Some(5000), T0 + 31 * 60), Step::Busy, "and the wait began again");
    }

    /// A held slot whose heartbeat was last touched at `alive_at` (epoch seconds): the looks below
    /// pretend to be minutes apart, so the heartbeat is dated after the last of them.
    fn holder_slot(root: &Path, owner: &str, alive_at: u64) {
        let dir = root.join("slot");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("owner"), owner).unwrap();
        let beat = std::fs::File::create(dir.join("heartbeat")).unwrap();
        beat.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(alive_at)).unwrap();
    }

    /// Both the Windows id and the pid are 700: `check` looks for the one this platform uses.
    const OWNER: &str = "agent=lazo\npid=700\nwinpid=700\ntoken=tok\nstart=1\ncmd=cargo test -p srv\n";

    #[test]
    fn check_writes_the_idle_note_and_removes_it_when_the_holder_works_again() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let t0 = agentmux_common::time::now_secs_u64();
        holder_slot(root, OWNER, t0 + 30 * 60);
        let idle_file = root.join("slot").join("idle");
        let mut w = Watch::default();
        let quiet = |since: u64| {
            assert_eq!(since, 1, "the slot's own start");
            vec![p(700, None, 100), p(701, Some(700), 4000)]
        };
        assert_eq!(check(root, &mut w, t0, quiet), None, "the first look");
        assert!(!idle_file.exists());
        let idle = check(root, &mut w, t0 + 11 * 60, quiet).expect("11 minutes with no CPU");
        assert_eq!((idle.since, idle.notify, idle.holder.agent.as_str()), (t0, true, "lazo"));
        let text = std::fs::read_to_string(&idle_file).unwrap();
        assert_eq!(text, format!("token=tok\nidle_since={t0}\nmeasured=p700.exe, p701.exe\n"));
        let busy = |_: u64| vec![p(700, None, 100), p(701, Some(700), 90_000)];
        assert_eq!(check(root, &mut w, t0 + 12 * 60, busy), None);
        assert!(!idle_file.exists(), "work removes the note");
    }

    #[test]
    fn only_a_process_no_older_than_the_run_has_its_environment_read() {
        assert!(may_be_of_run(T0, T0) && may_be_of_run(T0 + 60, T0));
        assert!(may_be_of_run(T0 - 2, T0), "clocks rounded to the second");
        assert!(!may_be_of_run(T0 - 3, T0) && !may_be_of_run(0, T0));
    }

    #[test]
    fn a_free_slot_or_a_holder_that_cannot_be_watched_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut w = Watch::default();
        let never = |_: u64| -> Vec<Proc> { panic!("no slot is held: the machine's processes are not listed") };
        assert_eq!(check(root, &mut w, agentmux_common::time::now_secs_u64(), never), None);
        holder_slot(root, "agent=lazo\npid=1\ntoken=tok\nstart=1\ncmd=x\n", agentmux_common::time::now_secs_u64());
        let never = |_: u64| -> Vec<Proc> { panic!("no usable process id: the processes are not listed") };
        assert_eq!(check(root, &mut w, agentmux_common::time::now_secs_u64(), never), None, "a script from before version 9 wrote no Windows id");
    }

    #[test]
    fn the_note_names_the_command_and_says_nothing_was_stopped() {
        let holder = SlotHolder { agent: "lazo".into(), command: "cargo test -p srv\nsecond line".into(), pid: Some(4321), winpid: Some(4321), ..Default::default() };
        let text = note_text(&Idle { holder, since: T0, notify: true, measured: "bash.exe, cargo.exe".into() }, T0 + 12 * 60 + 5);
        assert!(text.contains("12 min") && text.contains("cargo test -p srv second line"), "got {text}");
        assert!(text.contains("has not stopped it"));
        assert!(text.contains("bash.exe, cargo.exe"), "the note names what was counted: {text}");
        assert!(text.contains("process id is 4321"), "the note gives the id to end: {text}");
    }

    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    use crate::backend::reactive::SenderDelivery;

    /// What the watch finds: `lazo`'s build idle since `T0`, to be told now.
    fn idle_lazo() -> Idle {
        let holder = SlotHolder { agent: "lazo".into(), command: "cargo test -p srv".into(), pid: Some(700), winpid: Some(700), ..Default::default() };
        Idle { holder, since: T0, notify: true, measured: "cargo.exe".into() }
    }

    /// A handler with `lazo` registered whose sender does what starting a turn does: spawn a task (the status heartbeat).
    fn handler_whose_delivery_spawns(ran: &Arc<AtomicBool>) -> ReactiveHandler {
        let handler = ReactiveHandler::new();
        let ran = ran.clone();
        handler.set_message_sender(Arc::new(move |_block: &str, _text: &str, _inline: &[serde_json::Value], _origin: &crate::backend::message_origin::MessageOrigin, _expires: Option<i64>| {
            let ran = ran.clone();
            tokio::spawn(async move { ran.store(true, Ordering::SeqCst) });
            Ok(SenderDelivery::Delivered)
        }));
        handler.register_agent("lazo", "block1", None).unwrap();
        handler
    }

    fn wait_for(flag: &AtomicBool) -> bool {
        for _ in 0..200 {
            if flag.load(Ordering::SeqCst) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        false
    }

    /// #2577. The watch's thread has no Tokio runtime and the note starts a turn, which spawns a task: that panicked under
    /// the handler lock on 2026-11-15 and stopped all agent messaging on the machine.
    #[test]
    fn the_idle_note_reaches_an_agent_between_turns_from_a_thread_with_no_runtime() {
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        let ran = Arc::new(AtomicBool::new(false));
        let handler = handler_whose_delivery_spawns(&ran);

        // Without the runtime the delivery panics: this is what the watch did.
        let without = std::thread::scope(|s| s.spawn(|| handler.deliver_system_note("lazo", "[AgentMux] idle")).join());
        assert!(without.is_err(), "a delivery that spawns, on a thread with no runtime, panics");
        assert!(!ran.load(Ordering::SeqCst));

        // The same delivery through `tell_holder` runs the task, and the handler works after both.
        let rt = runtime.handle().clone();
        std::thread::scope(|s| s.spawn(|| tell_holder(&rt, &handler, &idle_lazo(), T0 + 11 * 60)).join()).expect("the watch's thread does not panic");
        assert!(wait_for(&ran), "the task the delivery spawned ran on the runtime");
        assert_eq!(handler.list_agents().len(), 1, "messaging works");
        assert!(handler.get_audit_log(5).iter().any(|e| e.success), "and the note was audited as delivered");
    }

    #[test]
    fn a_delivery_that_panics_costs_the_watch_only_that_note() {
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        let handler = ReactiveHandler::new();
        handler.set_message_sender(Arc::new(|_: &str, _: &str, _: &[serde_json::Value], _: &crate::backend::message_origin::MessageOrigin, _: Option<i64>| -> Result<SenderDelivery, String> {
            panic!("a panic in the controller's delivery")
        }));
        handler.register_agent("lazo", "block1", None).unwrap();
        let rt = runtime.handle().clone();
        std::thread::scope(|s| s.spawn(|| tell_holder(&rt, &handler, &idle_lazo(), T0 + 11 * 60)).join()).expect("tell_holder keeps the panic to itself");
        assert_eq!(handler.list_agents().len(), 1, "and the handler still answers");
    }
}
