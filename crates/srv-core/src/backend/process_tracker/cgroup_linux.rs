// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Linux tracker: one cgroup v2 per agent, under a systemd user scope srv
//! puts itself in at startup with `Delegate=yes`, so srv may create and
//! manage cgroups below it.
//!
//! A cgroup holds every descendant of what it was given, whatever they do:
//! `setsid`, double forks and reparenting don't leave it (process groups and
//! sessions can't hold an agent's tree: Claude Code and bashwrap each start
//! new sessions). `cgroup.kill` ends all of them at once.
//! See `docs/analysis/agent-spawned-process-tracking-2026-10-07.md`.

use std::path::{Path, PathBuf};

use super::{TrackedProcess, TrackerHandle, TrackingConfidence};

const CGROUP_FS: &str = "/sys/fs/cgroup";

/// srv's delegated scope directory, or `None` when it has none (no cgroup v2,
/// no systemd user manager, or one that ends at the logout): trackers then
/// fall back.
static ROOT: tokio::sync::OnceCell<Option<PathBuf>> = tokio::sync::OnceCell::const_new();

/// Whether an agent's cgroup carries `memory.max` (the memory controller was
/// enabled under the scope), decided once by [`init`].
static MEMORY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// The directory per-agent cgroups are created in, once [`init`] succeeded.
pub fn root() -> Option<&'static Path> {
    ROOT.get().and_then(|r| r.as_deref())
}

/// Whether [`CgroupTracker::set_memory_limit`] can enforce a limit here: a
/// delegated cgroup v2 with the memory controller. False (no enforcement, one
/// line logged at startup) where it is unavailable.
pub fn memory_limit_available() -> bool {
    MEMORY.get().copied().unwrap_or(false)
}

/// Move srv into its own delegated systemd user scope
/// (`agentmux-srv-<pid>.scope`), unless a logout would then end it
/// ([`super::logout_linux`]). Call once at startup, before any agent spawns.
/// Idempotent; never fails startup.
pub async fn init() {
    ROOT.get_or_init(|| async {
        match setup().await {
            Ok(dir) => {
                tracing::info!(cgroup = %dir.display(), "[process-tracker] agent processes tracked by cgroup");
                Some(dir)
            }
            Err(e) => {
                tracing::warn!(error = %e, "[process-tracker] no delegated cgroup; agent process tracking falls back");
                None
            }
        }
    })
    .await;
}

async fn setup() -> Result<PathBuf, String> {
    if !Path::new(CGROUP_FS).join("cgroup.controllers").exists() {
        return Err("cgroup v2 is not mounted at /sys/fs/cgroup".into());
    }
    let unit = format!("agentmux-srv-{}.scope", std::process::id());
    let cgroup = own_cgroup()?;
    if !cgroup.ends_with(&format!("/{unit}")) {
        if !super::logout_linux::may_join_user_manager(crate::backend::pane_env::is_headless_server(), &cgroup) {
            return Err("this user does not linger, so a scope of their service manager would end the server at their logout".into());
        }
        start_transient_scope(&unit).await?;
        let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !own_cgroup()?.ends_with(&format!("/{unit}")) {
            if std::time::Instant::now() >= until {
                return Err(format!("systemd did not move srv into {unit}"));
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }
    let dir = Path::new(CGROUP_FS).join(own_cgroup()?.trim_start_matches('/'));
    // Prove delegation: a child cgroup can be made and removed.
    let probe = dir.join("probe");
    std::fs::create_dir(&probe).map_err(|e| format!("create a cgroup in {}: {e}", dir.display()))?;
    let _ = std::fs::remove_dir(&probe);
    // A limit is best effort: without the memory controller, tracking still works.
    let memory = match enable_memory(&dir) {
        Ok(()) => {
            tracing::info!(cgroup = %dir.display(), "[process-tracker] agent memory limits use cgroup memory.max");
            true
        }
        Err(e) => {
            tracing::warn!(error = %e, "[process-tracker] agent memory limits are not enforced on Linux");
            false
        }
    };
    MEMORY.set(memory).ok();
    Ok(dir)
}

/// Make a child of `dir` carry `memory.max`, a controller this cgroup must
/// enable for its children first.
///
/// cgroup v2 forbids a cgroup from both holding processes and enabling a
/// domain controller for its children (the no-internal-process rule), so srv
/// and everything else in the scope move into a leaf cgroup of their own first.
/// See `docs/analysis/agent-spawned-process-tracking-2026-10-07.md` §3.3.
fn enable_memory(dir: &Path) -> Result<(), String> {
    let controllers = std::fs::read_to_string(dir.join("cgroup.controllers")).map_err(|e| format!("read {}: {e}", dir.join("cgroup.controllers").display()))?;
    if !controllers.split_whitespace().any(|c| c == "memory") {
        return Err(format!("the memory controller is not available under {}", dir.display()));
    }
    move_into_leaf(dir, "srv")?;
    std::fs::write(dir.join("cgroup.subtree_control"), "+memory").map_err(|e| format!("enable memory in {}: {e}", dir.join("cgroup.subtree_control").display()))?;
    let probe = dir.join("memory-probe");
    let _ = std::fs::remove_dir(&probe);
    std::fs::create_dir(&probe).map_err(|e| format!("create {}: {e}", probe.display()))?;
    let usable = probe.join("memory.max").exists();
    let _ = std::fs::remove_dir(&probe);
    if !usable {
        return Err(format!("a cgroup under {} has no memory.max after enabling the controller", dir.display()));
    }
    Ok(())
}

/// Move every process in `dir` itself into `dir/<name>`, leaving it with none.
/// A pid that exited between the read and the move is skipped.
fn move_into_leaf(dir: &Path, name: &str) -> Result<(), String> {
    let leaf = dir.join(name);
    std::fs::create_dir_all(&leaf).map_err(|e| format!("create {}: {e}", leaf.display()))?;
    for _ in 0..10 {
        let pids = pids_in(dir);
        if pids.is_empty() {
            return Ok(());
        }
        for pid in pids {
            if let Err(e) = std::fs::write(leaf.join("cgroup.procs"), pid.to_string()) {
                let gone = e.raw_os_error().is_some_and(|n| n == libc::ESRCH || n == libc::ENOENT);
                if !gone {
                    return Err(format!("move pid {pid} from {}: {e}", dir.display()));
                }
            }
        }
    }
    Err(format!("{} still holds processes", dir.display()))
}

/// This process's cgroup v2 path (`/user.slice/…`).
fn own_cgroup() -> Result<String, String> {
    let text = std::fs::read_to_string("/proc/self/cgroup").map_err(|e| format!("read /proc/self/cgroup: {e}"))?;
    text.lines()
        .find_map(|l| l.strip_prefix("0::"))
        .map(str::to_string)
        .ok_or_else(|| "no cgroup v2 entry in /proc/self/cgroup".into())
}

/// Ask the user's systemd manager for a transient scope holding this
/// process, delegated to us (what `systemd-run --user --scope -p
/// Delegate=yes` does).
async fn start_transient_scope(unit: &str) -> Result<(), String> {
    use zbus::zvariant::Value;
    let conn = zbus::Connection::session().await.map_err(|e| format!("session bus: {e}"))?;
    let props: Vec<(&str, Value)> = vec![
        ("Description", Value::from("AgentMux srv and the agents it runs")),
        ("PIDs", Value::from(vec![std::process::id()])),
        ("Delegate", Value::from(true)),
    ];
    let aux: Vec<(&str, Vec<(&str, Value)>)> = Vec::new();
    conn.call_method(
        Some("org.freedesktop.systemd1"),
        "/org/freedesktop/systemd1",
        Some("org.freedesktop.systemd1.Manager"),
        "StartTransientUnit",
        &(unit, "fail", props, aux),
    )
    .await
    .map_err(|e| format!("StartTransientUnit {unit}: {e}"))?;
    Ok(())
}

/// One agent's cgroup.
pub struct CgroupTracker {
    dir: PathBuf,
    /// Whether this cgroup can carry `memory.max` (see [`memory_limit_available`]).
    memory: bool,
}

impl CgroupTracker {
    pub fn new(root: &Path, block_id: &str) -> Result<Self, String> {
        let name: String = block_id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
        let dir = root.join(format!("agent-{name}"));
        match std::fs::create_dir(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("create {}: {e}", dir.display())),
        }
        Ok(Self { dir, memory: memory_limit_available() })
    }

    fn pids(&self) -> Vec<u32> {
        pids_in(&self.dir)
    }
}

fn pids_in(dir: &Path) -> Vec<u32> {
    std::fs::read_to_string(dir.join("cgroup.procs"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.trim().parse().ok())
        .collect()
}

/// What a `memory.max` file holds: the limit in bytes, or `max` for no limit.
fn memory_max_value(limit: Option<u64>) -> String {
    limit.map_or_else(|| "max".to_string(), |bytes| bytes.to_string())
}

/// The cgroup's `memory.max` in bytes, or `None` when it is `max` (no limit) or unreadable.
fn memory_max_of(dir: &Path) -> Option<u64> {
    std::fs::read_to_string(dir.join("memory.max")).ok()?.trim().parse().ok()
}

/// One field of `memory.events`.
fn event_count(events: &str, field: &str) -> u64 {
    events
        .lines()
        .find_map(|l| l.strip_prefix(field)?.strip_prefix(' '))
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0)
}

/// Whether the kernel ended one of the cgroup's processes for passing its
/// `memory.max`. A `max` event alone is not a hit: the kernel counts page cache
/// toward the limit and reclaims it on a heavy write or build without refusing
/// memory or ending anything.
fn oom_kill_seen(events: &str) -> bool {
    event_count(events, "oom_kill") > 0
}

fn read_bytes(dir: &Path, file: &str) -> Option<u64> {
    std::fs::read_to_string(dir.join(file)).ok()?.trim().parse().ok()
}

/// `usage_usec` from a `cpu.stat`.
fn usage_usec(stat: &str) -> Option<u64> {
    stat.lines().find_map(|l| l.strip_prefix("usage_usec ")).and_then(|v| v.trim().parse().ok())
}

fn populated(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join("cgroup.events"))
        .map(|t| t.lines().any(|l| l == "populated 1"))
        .unwrap_or(false)
}

/// Kill everything in `dir`: `cgroup.kill` (kernel 5.14+), else SIGKILL each
/// member until none is left.
fn kill_all(dir: &Path) {
    if std::fs::write(dir.join("cgroup.kill"), "1").is_ok() {
        return;
    }
    for _ in 0..5 {
        let pids = pids_in(dir);
        if pids.is_empty() {
            return;
        }
        for pid in pids {
            signal(pid, libc::SIGKILL);
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn signal(pid: u32, sig: libc::c_int) {
    // SAFETY: kill(2) with a pid read from cgroup.procs and a constant signal.
    unsafe {
        libc::kill(pid as libc::pid_t, sig);
    }
}

/// What each of `pids` is, as the process table shows it.
///
/// `ProcessRefreshKind::nothing()` is "everything off except tasks": on Linux that
/// reads every THREAD of every process as well (a `/proc/<pid>/task/<tid>/stat`
/// each), and an agent's processes are Node apps with dozens. Nothing here reads
/// thread data, so it is switched off: a 40-thread process lists in 0.43 ms
/// instead of 10.6 ms, and the listing is called about 13 times a second with 12
/// agents (SPEC_SRV_PROCESS_LISTING_WITHOUT_THREADS_2026_10_18.md).
fn describe_pids(pids: &[u32]) -> Vec<TrackedProcess> {
    let list: Vec<sysinfo::Pid> = pids.iter().map(|p| sysinfo::Pid::from_u32(*p)).collect();
    let mut sys = sysinfo::System::new();
    sys.refresh_processes_specifics(
        sysinfo::ProcessesToUpdate::Some(&list),
        true,
        sysinfo::ProcessRefreshKind::nothing().without_tasks().with_cmd(sysinfo::UpdateKind::Always).with_memory(),
    );
    sys.processes()
        .iter()
        .map(|(pid, p)| {
            let cmd: Vec<String> = p.cmd().iter().map(|a| a.to_string_lossy().into_owned()).collect();
            TrackedProcess {
                pid: pid.as_u32(),
                command: if cmd.is_empty() { p.name().to_string_lossy().into_owned() } else { cmd.join(" ") },
                rss_bytes: p.memory(),
                started_at_ms: p.start_time() * 1000,
                parent_pid: p.parent().map(|pp| pp.as_u32()),
                exe: cmd.first().cloned().unwrap_or_else(|| p.name().to_string_lossy().into_owned()),
            }
        })
        .collect()
}

impl TrackerHandle for CgroupTracker {
    fn assign_process(&self, pid: u32) -> Result<(), String> {
        std::fs::write(self.dir.join("cgroup.procs"), pid.to_string())
            .map_err(|e| format!("move pid {pid} into {}: {e}", self.dir.display()))
    }

    fn list_members(&self) -> Vec<TrackedProcess> {
        let pids = self.pids();
        if pids.is_empty() {
            return Vec::new();
        }
        describe_pids(&pids)
    }

    fn kill_tree(&self) {
        kill_all(&self.dir);
    }

    fn kill_pid(&self, pid: u32) -> bool {
        if !self.pids().contains(&pid) {
            return false;
        }
        signal(pid, libc::SIGKILL);
        true
    }

    fn confidence(&self) -> TrackingConfidence {
        TrackingConfidence::High
    }

    fn terminate(&self) -> bool {
        for pid in self.pids() {
            signal(pid, libc::SIGTERM);
        }
        true
    }

    fn member_count(&self) -> usize {
        self.pids().len()
    }

    fn member_pids(&self) -> Vec<u32> {
        self.pids()
    }

    /// `cpu.stat`'s `usage_usec` exists whether or not the cpu controller is
    /// enabled, and counts members that have exited.
    fn cpu_time_ns(&self) -> Option<u64> {
        let stat = std::fs::read_to_string(self.dir.join("cpu.stat")).ok()?;
        usage_usec(&stat).map(|us| us * 1000)
    }

    fn set_memory_limit(&self, limit_bytes: Option<u64>) -> Result<(), String> {
        if !self.memory {
            // Said once, at startup (`enable_memory`), not per agent.
            return Ok(());
        }
        let path = self.dir.join("memory.max");
        std::fs::write(&path, memory_max_value(limit_bytes)).map_err(|e| format!("write {}: {e}", path.display()))?;
        tracing::info!(
            cgroup = %self.dir.display(),
            limit_bytes = ?limit_bytes,
            "[process-tracker] agent cgroup memory limit set"
        );
        Ok(())
    }

    /// `(peak, limit)` once the kernel ended one of the cgroup's processes for
    /// passing its `memory.max` (`memory.events`' `oom_kill`). A `max` event
    /// or a peak within 95% of the limit is not enough: page cache counts
    /// toward both, so a heavy write reclaims without a process being refused
    /// memory or ended. The peak is `memory.peak` (kernel 5.19+), else the
    /// current use.
    fn memory_limit_reached(&self) -> Option<(u64, u64)> {
        if !self.memory {
            return None;
        }
        let limit = memory_max_of(&self.dir)?;
        let peak = read_bytes(&self.dir, "memory.peak").or_else(|| read_bytes(&self.dir, "memory.current"))?;
        let events = std::fs::read_to_string(self.dir.join("memory.events")).unwrap_or_default();
        oom_kill_seen(&events).then_some((peak, limit))
    }

    fn spawn_target(&self) -> Option<PathBuf> {
        Some(self.dir.join("cgroup.procs"))
    }
}

impl Drop for CgroupTracker {
    /// The agent is gone: end whatever it left and remove its cgroup, which
    /// the kernel allows only once it's empty.
    fn drop(&mut self) {
        let dir = self.dir.clone();
        kill_all(&dir);
        std::thread::spawn(move || {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while populated(&dir) && std::time::Instant::now() < until {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            if let Err(e) = std::fs::remove_dir(&dir) {
                tracing::warn!(cgroup = %dir.display(), error = %e, "[process-tracker] could not remove an agent's cgroup");
            }
        });
    }
}

/// Make a child join `procs` (a `cgroup.procs` file) before it execs, so it
/// is tracked before it runs any code of its own and before it can fork.
pub fn join_before_exec(cmd: &mut tokio::process::Command, procs: PathBuf) {
    let Ok(path) = std::ffi::CString::new(procs.into_os_string().into_encoded_bytes()) else { return };
    // SAFETY: the hook only calls open/write/close, which are
    // async-signal-safe, on memory allocated before the fork.
    unsafe {
        cmd.pre_exec(move || {
            let fd = libc::open(path.as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);
            if fd >= 0 {
                // "0" moves the writing process: this child.
                libc::write(fd, b"0".as_ptr().cast(), 1);
                libc::close(fd);
            }
            // Failing to join is not fatal: the parent assigns the PID right
            // after spawn as well.
            Ok(())
        });
    }
}

/// [`join_before_exec`] for a PTY spawn (portable-pty has no pre-exec hook):
/// run the command through `sh`, which joins and then `exec`s it, so the
/// program starts already in the cgroup, as the same process.
pub fn join_before_exec_pty(cmd: &mut portable_pty::CommandBuilder, procs: PathBuf) {
    let argv = cmd.get_argv_mut();
    if argv.is_empty() {
        return; // the user's default shell: never an agent
    }
    let mut wrapped: Vec<std::ffi::OsString> = vec![
        "/bin/sh".into(),
        "-c".into(),
        r#"echo 0 > "$0" 2>/dev/null; exec "$@""#.into(),
        procs.into_os_string(),
    ];
    wrapped.append(argv);
    *argv = wrapped;
}

#[cfg(test)]
mod tests {
    /// A process is one entry, however many threads it has: the test process
    /// has a thread per test and a runtime, and still lists exactly once.
    #[test]
    fn a_process_with_many_threads_lists_once() {
        let _threads: Vec<_> = (0..8).map(|_| std::thread::spawn(|| std::thread::sleep(std::time::Duration::from_secs(5)))).collect();
        let me = std::process::id();
        let listed = describe_pids(&[me]);
        let pids: Vec<u32> = listed.iter().map(|p| p.pid).collect();
        assert_eq!(pids, vec![me], "one entry for this process, not one per thread: {pids:?}");
    }

    /// Without thread data the listing still says what it always did: the
    /// command line, the parent, the start time and the memory.
    #[test]
    fn the_listing_still_reports_command_parent_start_and_memory() {
        let mut child = std::process::Command::new("sleep").arg("3077").spawn().unwrap();
        let pid = child.id();
        let listed = describe_pids(&[pid]);
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(listed.len(), 1, "{listed:?}");
        let p = &listed[0];
        assert_eq!(p.pid, pid);
        assert_eq!(p.command, "sleep 3077");
        assert_eq!(p.exe, "sleep");
        assert_eq!(p.parent_pid, Some(std::process::id()));
        assert!(p.rss_bytes > 0, "memory: {}", p.rss_bytes);
        assert!(p.started_at_ms > 0);
    }

    use super::*;

    #[test]
    fn usage_usec_is_read_from_cpu_stat() {
        let stat = "usage_usec 1234567
user_usec 1000000
system_usec 234567
";
        assert_eq!(usage_usec(stat), Some(1_234_567));
        assert_eq!(usage_usec("user_usec 5
"), None);
    }

    #[test]
    fn a_limit_is_a_number_of_bytes_or_max_for_none() {
        assert_eq!(memory_max_value(Some(1234)), "1234");
        assert_eq!(memory_max_value(None), "max");
    }

    #[test]
    fn only_an_oom_kill_says_the_limit_was_hit() {
        assert!(oom_kill_seen("low 0\nhigh 0\nmax 3\noom 0\noom_kill 1\n"));
        assert!(oom_kill_seen("oom_kill 2\n"), "the kernel ended a process");
        assert!(!oom_kill_seen("max 1\n"), "reclaiming page cache is not a hit");
        assert!(!oom_kill_seen("max 0\nhigh 12\noom_kill 0\n"));
        assert!(!oom_kill_seen(""));
        assert_eq!(event_count("max 7\n", "max"), 7);
    }

    /// Without the memory controller there is no `memory.max` to write: a spawn
    /// is not an error and reports nothing, as the fallback promises.
    #[test]
    fn a_cgroup_without_the_memory_controller_ignores_a_limit() {
        let tracker = CgroupTracker { dir: PathBuf::from("/nonexistent-agentmux-cgroup"), memory: false };
        assert_eq!(tracker.set_memory_limit(Some(64 * 1024 * 1024)), Ok(()));
        assert_eq!(tracker.memory_limit_reached(), None);
    }

    /// The other fallback: no cgroup v2 files at all, which the startup log
    /// names instead of failing.
    #[test]
    fn enabling_the_memory_controller_without_cgroup_v2_says_why() {
        let dir = std::env::temp_dir().join(format!("agentmux-cgroup-fallback-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let err = enable_memory(&dir).unwrap_err();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(err.contains("cgroup.controllers"), "{err}");
    }

    /// A process whose memory passes its agent's `memory.max` is ended by the
    /// kernel: the enforcement Linux gets, instead of Windows' refused allocation.
    ///
    /// It makes the kernel OOM-kill a process on purpose, which a desktop that watches the kernel
    /// log (Omarchy's `omarchy-crash-watch`) shows as "Out of memory — Stopped a process to free
    /// memory". So it runs only where `AGENTMUX_TEST_OOM_KILL` is set (a machine nobody sits at),
    /// not in an ordinary local run.
    #[tokio::test]
    async fn a_process_past_the_agents_memory_limit_is_killed() {
        use std::os::unix::process::ExitStatusExt as _;
        if std::env::var_os("AGENTMUX_TEST_OOM_KILL").is_none_or(|v| v.is_empty() || v == "0") {
            eprintln!("skipped: set AGENTMUX_TEST_OOM_KILL=1 to run it (it triggers a kernel OOM kill, which a desktop shows as an alert)");
            return;
        }
        let Some(root) = test_root().await else {
            eprintln!("skipped: no delegated cgroup here");
            return;
        };
        if !memory_limit_available() {
            eprintln!("skipped: no cgroup memory controller here");
            return;
        }
        let tracker = CgroupTracker::new(root, "test-memory-limit").unwrap();
        let limit = 64 * 1024 * 1024;
        tracker.set_memory_limit(Some(limit)).unwrap();
        // No swap: the allocation cannot hide there instead of being ended.
        let _ = std::fs::write(tracker.dir.join("memory.swap.max"), "0");
        // `exec`, so the test waits on the process that allocates 256 MB.
        let script = "exec python3 -c 'x = bytearray(256 * 1024 * 1024); import time; time.sleep(30)'";
        let mut child = sh(script, tracker.spawn_target());
        let status = tokio::time::timeout(std::time::Duration::from_secs(30), child.wait())
            .await
            .expect("the process past the limit ends, rather than finishing its sleep")
            .unwrap();
        assert_eq!(status.signal(), Some(libc::SIGKILL), "ended by the kernel: {status:?}");
        assert!(tracker.memory_limit_reached().is_some(), "the agent's hit is reported");
    }

    /// A delegated scope for this test binary, or `None` where there is no
    /// systemd user manager (CI containers): the tests then skip.
    async fn test_root() -> Option<&'static Path> {
        init().await;
        root()
    }

    fn sh(script: &str, procs: Option<PathBuf>) -> tokio::process::Child {
        let mut cmd = tokio::process::Command::new("sh");
        cmd.args(["-c", script]).kill_on_drop(true);
        if let Some(p) = procs {
            join_before_exec(&mut cmd, p);
        }
        cmd.spawn().expect("spawn sh")
    }

    async fn wait_for(mut f: impl FnMut() -> bool) -> bool {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !f() {
            if std::time::Instant::now() >= until {
                return false;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        true
    }

    /// The command lines of the tracker's members, as `list_members` reports them.
    fn commands(tracker: &CgroupTracker) -> Vec<String> {
        tracker.list_members().into_iter().map(|p| p.command).collect()
    }

    /// The launcher's cleanup after srv died (`agent_roots::kill_orphans`):
    /// `cgroup.kill` ends an agent's CLI and whatever detached from it, and
    /// leaves the rest of srv's scope alone.
    #[tokio::test]
    async fn the_launchers_cleanup_kills_agent_cgroups_only() {
        let Some(root) = test_root().await else { return };
        // A scope of its own inside the test's, so other tests' agent
        // cgroups aren't touched.
        let scope = root.join(format!("cleanup-{}", std::process::id()));
        std::fs::create_dir_all(&scope).unwrap();
        let agent = CgroupTracker::new(&scope, "cli").unwrap();
        let other = scope.join("other");
        std::fs::create_dir_all(&other).unwrap();
        let _cli = sh("setsid sleep 3041 & sleep 3042", agent.spawn_target());
        let _bystander = sh("exec sleep 3043", Some(other.join("cgroup.procs")));
        let started = wait_for(|| agent.pids().len() >= 3 && pids_in(&other).len() == 1).await;

        let killed = agentmux_common::agent_roots::kill_agent_cgroups(&scope);
        let emptied = wait_for(|| agent.pids().is_empty()).await;
        let bystanders = pids_in(&other).len();

        // Clean up before asserting, so a failure leaves nothing running.
        let _ = std::fs::write(other.join("cgroup.kill"), "1");
        wait_for(|| pids_in(&other).is_empty()).await;
        drop(agent);
        let _ = std::fs::remove_dir(&other);
        let _ = std::fs::remove_dir(&scope);

        assert!(started);
        assert_eq!(killed, 1);
        assert!(emptied, "the agent cgroup is empty");
        assert_eq!(bystanders, 1, "the rest of the scope is untouched");
    }

    /// The case process groups can't hold: a `setsid` daemon, a double
    /// fork, and a plain child all stay in the agent's cgroup, are listed,
    /// and end with `kill_tree`.
    #[tokio::test]
    async fn every_descendant_is_tracked_and_killed_however_it_detaches() {
        let Some(root) = test_root().await else {
            eprintln!("skipped: no delegated cgroup here");
            return;
        };
        let tracker = CgroupTracker::new(root, "test-detaching-descendants").unwrap();
        let mut child = sh(
            "setsid sleep 3001 & (sleep 3002 &); sleep 3003 & echo started; wait",
            tracker.spawn_target(),
        );
        // Wait for the commands themselves, not for a member count: four members
        // are reached while `setsid` has not yet exec'd into `sleep` (it then
        // reads `setsid sleep 3001`).
        let expected = ["sleep 3001", "sleep 3002", "sleep 3003"];
        let all_listed = || {
            let listed = commands(&tracker);
            expected.iter().all(|s| listed.iter().any(|c| c == s))
        };
        assert!(wait_for(all_listed).await, "listed: {:?}", commands(&tracker));
        assert!(tracker.member_count() >= 4, "members: {:?}", tracker.pids());
        tracker.kill_tree();
        assert!(wait_for(|| !populated(&tracker.dir)).await, "left: {:?}", tracker.pids());
        let _ = child.wait().await;
    }

    /// An agent CLI leads its own process group (`place_spawn`) and joins its
    /// agent cgroup before it runs: the two don't get in each other's way.
    #[tokio::test]
    async fn a_group_leader_still_joins_its_cgroup_before_exec() {
        use std::os::unix::process::CommandExt as _;
        let Some(root) = test_root().await else { return };
        let tracker = CgroupTracker::new(root, "group-leader").unwrap();
        let mut cmd = tokio::process::Command::new("sh");
        cmd.args(["-c", "sleep 3051 & wait"]).kill_on_drop(true).process_group(0);
        join_before_exec(&mut cmd, tracker.spawn_target().unwrap());
        let child = cmd.spawn().expect("spawn sh");
        let pid = child.id().unwrap();
        assert!(wait_for(|| tracker.pids().len() >= 2).await, "the CLI and its child are in the agent cgroup");
        assert_eq!(unsafe { libc::getpgid(pid as i32) }, pid as i32, "and the CLI leads its own group");
        let own = std::fs::read_to_string(format!("/proc/{pid}/cgroup")).unwrap();
        assert!(own.trim().ends_with("/agent-group-leader"), "{own}");
        drop(child);
        drop(tracker);
    }

    /// `terminate` asks politely: a process that exits on SIGTERM is gone
    /// without a kill.
    #[tokio::test]
    async fn terminate_sends_sigterm_to_every_member() {
        let Some(root) = test_root().await else { return };
        let tracker = CgroupTracker::new(root, "test-terminate").unwrap();
        let _child = sh("setsid sleep 3011 & sleep 3012", tracker.spawn_target());
        // Wait for both sleeps, not for two members: `terminate` signals the
        // members of the moment, and a `sleep` the shell forks just after it
        // would outlive it.
        let both_listed = || {
            let listed = commands(&tracker);
            ["sleep 3011", "sleep 3012"].iter().all(|s| listed.iter().any(|c| c == s))
        };
        assert!(wait_for(both_listed).await, "listed: {:?}", commands(&tracker));
        tracker.terminate();
        assert!(wait_for(|| tracker.member_count() == 0).await, "left: {:?}", tracker.pids());
    }

    /// Dropping the tracker (the agent's block is gone) ends what's left and
    /// removes the cgroup.
    #[tokio::test]
    async fn drop_kills_what_is_left_and_removes_the_cgroup() {
        let Some(root) = test_root().await else { return };
        let tracker = CgroupTracker::new(root, "test-drop").unwrap();
        let dir = tracker.dir.clone();
        let _child = sh("trap '' TERM; setsid sleep 3021 & sleep 3022", tracker.spawn_target());
        assert!(wait_for(|| pids_in(&dir).len() >= 2).await);
        drop(tracker);
        assert!(wait_for(|| !dir.exists()).await, "cgroup still there: {:?}", pids_in(&dir));
    }

    /// A PTY-style spawn wrapped by `join_before_exec_pty` starts in the
    /// cgroup as the same process, with its own argv.
    #[tokio::test]
    async fn a_wrapped_pty_command_joins_before_it_runs() {
        let Some(root) = test_root().await else { return };
        let tracker = CgroupTracker::new(root, "test-pty-wrap").unwrap();
        let mut b = portable_pty::CommandBuilder::new("sleep");
        b.arg("3041");
        join_before_exec_pty(&mut b, tracker.spawn_target().unwrap());
        let argv: Vec<String> = b.get_argv().iter().map(|a| a.to_string_lossy().into_owned()).collect();
        let mut child = tokio::process::Command::new(&argv[0]).args(&argv[1..]).kill_on_drop(true).spawn().unwrap();
        let pid = child.id().unwrap();
        // The wrapper joins the cgroup before it execs, so the member is first
        // `/bin/sh -c echo 0 > ...` and only then `sleep 3041`: wait for the
        // exec, in the same pid.
        let exec_done = || tracker.list_members().first().is_some_and(|p| p.pid == pid && p.command == "sleep 3041");
        assert!(wait_for(exec_done).await, "members: {:?}", commands(&tracker));
        assert_eq!(tracker.pids(), vec![pid], "exec'd in place: no child process");
        tracker.kill_tree();
        let _ = child.wait().await;
    }

    /// `assign_process` after spawn tracks a child spawned without the
    /// pre-exec hook (the PTY path), and `kill_pid` only touches members.
    #[tokio::test]
    async fn assign_after_spawn_and_kill_pid_only_members() {
        let Some(root) = test_root().await else { return };
        let tracker = CgroupTracker::new(root, "test-assign").unwrap();
        // `exec`, so the shell is the sleep: dash forks a plain `sleep` either
        // before or after the move below, and the member list would depend on which.
        let mut child = sh("exec sleep 3031", None);
        let pid = child.id().unwrap();
        tracker.assign_process(pid).unwrap();
        assert_eq!(tracker.pids(), vec![pid]);
        assert!(!tracker.kill_pid(1), "pid 1 is not a member");
        assert!(tracker.kill_pid(pid));
        let _ = child.wait().await;
        assert!(wait_for(|| tracker.member_count() == 0).await);
    }
}
