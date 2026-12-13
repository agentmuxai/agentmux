// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Best-effort child-process termination, by PID.
//!
//! Before this module, the same two operations were implemented five
//! times across four crates — `agentmux-srv` (twice), `agentmux-cef`,
//! `agentmux-bashwrap` — one of which described itself as a *"Mirror of
//! the cef-side helper"* (`docs/reports/REPORT_DRY_AND_MODULARITY_AUDIT_2026_09_06.md`
//! §2.2). Only one of the five suppressed the console flash that `taskkill`
//! otherwise causes from a GUI-subsystem parent; here every Windows path
//! does.
//!
//! **This is not `process_tracker`.** That module owns *tracked* agent
//! process trees (Job Object / cgroup / pgid) and is the right tool when
//! the child was assigned to a tracker at spawn. These helpers are for the
//! untracked cases — a one-shot login CLI, a shell node, a pager left
//! behind by a hook — where all the caller has is a PID.
//!
//! Every function is scoped strictly to the given PID (and, on Windows,
//! its tree via `/T`) — **never** by image name. Killing by image name is
//! the cross-instance hazard CLAUDE.md bans outright.
//!
//! ## The `kill(2)` argument ranges, and why the guards are what they are
//!
//! Callers hand us a `u32`; POSIX `kill(2)` takes a signed `pid_t`, and
//! its argument is **not** simply "a process id". Every range means
//! something different:
//!
//! | `pid` argument | `kill(2)` signals… |
//! |---|---|
//! | `> 0` | exactly that one process |
//! | `== 0` | every process in the **caller's own** process group |
//! | `== -1` | **every process the caller may signal — a system-wide broadcast** |
//! | `< -1` | every process in process group `-pid` |
//!
//! Three successive ReAgent P1s on PR #3033 each caught this module
//! hitting one of the non-literal rows through an innocent-looking `u32`:
//!
//! 1. `u32::MAX - 1` cast with `as` wraps to `-2` → row four, group 2.
//! 2. `0` → row two, the caller's own group (the test runner).
//! 3. `1`, negated for the group call → `-1` → row three, the broadcast.
//!
//! So the guards are derived from the table, not added one hole at a time:
//!
//! - [`checked_pid`] refuses `0` and anything that does not fit `pid_t`,
//!   which is exactly the set of inputs that could reach rows two and
//!   four from the single-PID path. Every `pid_t` that reaches
//!   [`kill_pid`] is strictly positive → row one only.
//! - [`signal_process_group`] (and [`kill_process_group`] and
//!   [`force_kill_tree`], which go through it on Unix) additionally
//!   requires `pgid >= 2`, because it negates: `-1` would be row three, and `-0` is `0`, row two. Every
//!   value it passes to `kill(2)` is `<= -2` → row four only, and never
//!   the broadcast.
//!
//! Real PIDs are never 0 or 1 for anything this module should touch
//! (1 is `init`/`systemd`), and never approach `i32::MAX` on any supported
//! platform (Linux `pid_max` caps at 4194304; Windows PIDs are small
//! multiples of 4) — so the guards cost nothing in practice and close the
//! whole class, not just the three instances that were reported.

#[cfg(windows)]
use crate::win32::NoWindow;
use std::io;

/// Convert a caller-supplied PID to a signed, **strictly positive** `pid_t`.
/// Refuses `0` (the caller's own process group to `kill(2)`) and anything
/// that would wrap negative (a process group, or the broadcast). Shared by
/// both public functions so the guard can't drift.
fn checked_pid(pid: u32) -> io::Result<i32> {
    if pid == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "pid 0 would target the caller's own process group — refusing",
        ));
    }
    i32::try_from(pid).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("pid {pid} does not fit in pid_t — refusing (would wrap negative)"),
        )
    })
}

/// Signal one process to end — `SIGTERM` on Unix, to its whole process group when it leads one (a PTY child is a
/// session leader, a CLI spawned with `process_group(0)` leads its own group), so the helpers it started get it
/// too; `taskkill /F /T /PID` on Windows (which also takes the tree, since Windows has no process-group signal).
/// No grace and no `SIGKILL` follow: for the full escalation use [`kill_tree`].
///
/// Returns `Err` if the PID is `0` or out of range for `pid_t` (see the
/// module doc), or if the signal/command could not be delivered. A process
/// that has already exited surfaces as an error too (Unix `ESRCH`, Windows
/// non-zero `taskkill` exit) — callers treating "already gone" as success
/// should ignore the result, which is what every prior copy did.
///
/// `1` is accepted here: to `kill(2)` a positive `1` is exactly one process
/// (row one of the table), not a special value. It only becomes the
/// broadcast when *negated*, which a plain pid never is: the group path is
/// taken only for `pid >= 2`.
pub fn kill_pid(pid: u32) -> io::Result<()> {
    let pid = checked_pid(pid)?;
    #[cfg(windows)]
    {
        let status = taskkill_tree(pid).status()?;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!("taskkill exit {:?}", status.code())))
        }
    }
    #[cfg(unix)]
    {
        // A group leader (a PTY child is a session leader; a CLI spawned with `process_group(0)` leads its own
        // group) takes its group with it, so the helpers it started get the signal too. Anything else is one pid.
        if pid >= 2 && leads_own_group(pid as u32) {
            return signal_process_group(pid as u32, libc::SIGTERM);
        }
        // SAFETY: kill(2) is a well-defined POSIX syscall; `pid` is a
        // checked, strictly-positive pid_t (never 0, never negative), so
        // this is row one of the module-doc table — exactly one process.
        let ret = unsafe { libc::kill(pid, libc::SIGTERM) };
        if ret != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

/// How long [`kill_tree`] waits between its polite signal and the forced one.
#[cfg(unix)]
const KILL_GRACE: std::time::Duration = std::time::Duration::from_millis(300);

/// The one process-tree kill for a caller that owns the PID it passes (a child it spawned and has not reaped, or a
/// group it leads): the process and everything it started.
///
/// - **Unix:** `SIGTERM`, [`KILL_GRACE`], then `SIGKILL`. To the whole process group when `pid` leads one (or led
///   one that still has members: a leader that exited and was reaped), otherwise to `pid` alone, and the forced
///   signal only while the pid still has the start time it had at the first. That guard protects the forced signal
///   only: the first `SIGTERM` goes to whatever holds the pid now, so a caller with a recorded pid that may be stale
///   uses [`kill_process_group`], which never signals a lone pid.
/// - **Windows:** `taskkill /F /T /PID`, which takes the tree at once.
///
/// Blocks for the grace period on Unix: from async code run it on a thread of its own. Best-effort and silent,
/// because a caller cannot do anything about a tree that is already going; `0`, `1` and an out-of-range pid
/// are refused (see the module doc).
pub fn kill_tree(pid: u32) {
    let Ok(checked) = checked_pid(pid) else { return };
    if checked < 2 {
        // `1` is init, and negated it is the broadcast.
        return;
    }
    #[cfg(windows)]
    {
        let _ = taskkill_tree(checked).status();
    }
    #[cfg(unix)]
    {
        if kill_group_with_escalation(pid) {
            return;
        }
        let started = process_start_time(pid);
        // SAFETY: kill(2) with a checked pid >= 2: row one of the module-doc table, exactly one process.
        if unsafe { libc::kill(checked, libc::SIGTERM) } != 0 {
            return; // already gone
        }
        std::thread::sleep(KILL_GRACE);
        if started.is_some() && process_start_time(pid) == started {
            // SAFETY: as above; the start time is unchanged, so this is still the process we signalled.
            unsafe { libc::kill(checked, libc::SIGKILL) };
        }
    }
}

/// `SIGTERM`, [`KILL_GRACE`], `SIGKILL` to the process group `pid` leads, or led and still has members. Returns
/// whether there was such a group; a pid that leads none is not signalled at all.
#[cfg(unix)]
fn kill_group_with_escalation(pid: u32) -> bool {
    if !(leads_own_group(pid) || orphaned_group_alive(pid)) {
        return false;
    }
    let _ = signal_process_group(pid, libc::SIGTERM);
    std::thread::sleep(KILL_GRACE);
    let _ = signal_process_group(pid, libc::SIGKILL);
    true
}

/// Terminate a process **group** led by `pid`, with escalation: `SIGTERM`, a short grace, then `SIGKILL`, to the
/// group. Group only: a pid that leads no group (and no orphaned one) is not signalled, so a recorded pid that has
/// since been reused is left alone. On Windows it is [`kill_tree`] (`taskkill /T`).
///
/// A PID of `0`, `1`, or anything out of range for `pid_t` is a **no-op**.
pub fn kill_process_group(pid: u32) {
    #[cfg(windows)]
    kill_tree(pid);
    #[cfg(unix)]
    {
        let Ok(checked) = checked_pid(pid) else { return };
        if checked >= 2 {
            kill_group_with_escalation(pid);
        }
    }
}

/// Send one `signal` to the process group led by `pid`, with no grace and
/// no escalation: the building block of [`kill_process_group`], for callers
/// that pick their own signal and timing (the launcher's teardown backstop).
/// Same guards: `0`, `1` and anything out of range for `pid_t` are refused
/// with `InvalidInput` and nothing is sent. An already-empty group is an
/// `ESRCH` error, which callers usually ignore.
#[cfg(unix)]
pub fn signal_process_group(pid: u32, signal: libc::c_int) -> io::Result<()> {
    let pgid = checked_pid(pid)?;
    if pgid < 2 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "pgid 1 would be negated to -1, the broadcast to every process — refusing",
        ));
    }
    // SAFETY: kill(2) is a well-defined POSIX syscall; `pgid >= 2` by the
    // guards above, so `-pgid <= -2`: row four of the module-doc table,
    // exactly that one process group. It can never be 0 (the caller's own
    // group) or -1 (the broadcast).
    if unsafe { libc::kill(-pgid, signal) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Kill a process and everything it spawned at once, with no grace:
/// `SIGKILL` to the process group led by `pid` on Unix (the child must be a
/// group or session leader), `taskkill /F /T /PID` on Windows. For a caller
/// that has already asked nicely, or never can (bashwrap's idle kill of a
/// wrapped command). The guards are [`signal_process_group`]'s on Unix and
/// [`kill_pid`]'s on Windows; the result is for logging, since "already
/// gone" is an error too.
pub fn force_kill_tree(pid: u32) -> io::Result<()> {
    #[cfg(windows)]
    {
        kill_pid(pid)
    }
    #[cfg(unix)]
    {
        signal_process_group(pid, libc::SIGKILL)
    }
}

/// Force-kill a child and, on Unix, the process group it leads: what an
/// agent CLI spawned with `process_group(0)` needs, since its MCP servers
/// and other helpers live in that group, not in srv's. Then reap it.
///
/// The group is signalled only while tokio hasn't reaped the child
/// (`id()` is `Some` until then), so the pid, and the group it names, are
/// still this child's and can't have been reused. A child that doesn't lead
/// its own group (spawned without `process_group(0)`) gets only the
/// single-pid kill, as before: its group is srv's.
///
/// On Windows the child's tree goes first (`taskkill /T`, which finds the descendants through the child, so the
/// child must still be running), then the child itself.
pub async fn kill_child_and_group(child: &mut tokio::process::Child) -> io::Result<()> {
    #[cfg(windows)]
    if let Some(pid) = child.id().and_then(|p| checked_pid(p).ok()) {
        let _ = tokio::process::Command::from(taskkill_tree(pid)).status().await;
    }
    #[cfg(unix)]
    signal_unreaped_group(child);
    child.kill().await
}

/// [`kill_child_and_group`] without the wait, for a caller that reaps the
/// child later (`start_kill`).
///
/// On Windows this still blocks for the `taskkill` that takes the tree (tens of milliseconds): it has to finish
/// before the child is killed, because `/T` finds the descendants through the live child. That is the cost of not
/// leaving a grandchild behind.
pub fn start_kill_child_and_group(child: &mut tokio::process::Child) -> io::Result<()> {
    signal_unreaped_group(child);
    child.start_kill()
}

/// A child that, if dropped before it was reaped, takes its process group
/// with it ([`start_kill_child_and_group`]) rather than only itself, as
/// `kill_on_drop` does. For a CLI a caller may abandon (a cancelled task):
/// its helpers live in the CLI's group and would otherwise outlive it. Derefs
/// to the child. A drop on Windows blocks briefly for the tree kill (see
/// [`start_kill_child_and_group`]).
pub struct KillGroupOnDrop(pub tokio::process::Child);

impl std::ops::Deref for KillGroupOnDrop {
    type Target = tokio::process::Child;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for KillGroupOnDrop {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Drop for KillGroupOnDrop {
    fn drop(&mut self) {
        let _ = start_kill_child_and_group(&mut self.0);
    }
}

fn signal_unreaped_group(child: &tokio::process::Child) {
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        if leads_own_group(pid) {
            let _ = signal_process_group(pid, libc::SIGKILL);
        }
    }
    // Windows has no process group to signal: the tree is found through the child's pid, while it is running.
    #[cfg(windows)]
    if let Some(pid) = child.id().and_then(|p| checked_pid(p).ok()) {
        let _ = taskkill_tree(pid).status();
    }
}

/// True when `pid` is the leader of its own process group, so `kill(-pid)`
/// reaches its group and nothing else (never the caller's own group, whose
/// leader is someone else).
#[cfg(unix)]
pub fn leads_own_group(pid: u32) -> bool {
    let Ok(pid) = checked_pid(pid) else { return false };
    // SAFETY: getpgid(2) only reads; a pid that isn't running returns -1.
    pid >= 2 && unsafe { libc::getpgid(pid) } == pid
}

/// True when process group `pgid` still has members although no process has
/// that pid any more: its leader exited and was reaped, but what the leader
/// started (an agent CLI's MCP servers) lives on. The kernel does not hand a
/// pid out again while it is still a group id, so `kill(-pgid)` reaches
/// exactly those survivors. `false` while the pid is a live process (the
/// caller decides then whether it is the same one), and for an empty group.
#[cfg(unix)]
pub fn orphaned_group_alive(pgid: u32) -> bool {
    let Ok(pid) = checked_pid(pgid) else { return false };
    // SAFETY: signal 0 only checks that the group exists; `pid >= 2` keeps
    // `-pid` clear of the caller's own group (0) and the broadcast (-1).
    pid >= 2 && process_start_time(pgid).is_none() && unsafe { libc::kill(-pid, 0) } == 0
}

/// When `pid` started, in a unit fixed per platform (clock ticks since boot
/// on Linux, microseconds since the epoch on macOS), or `None` when it isn't
/// running or the platform can't say. A pid plus its start time names one
/// process even across pid reuse: the launcher checks both before it
/// signals a pid it read from a file (`agent_roots`).
#[cfg(unix)]
pub fn process_start_time(pid: u32) -> Option<u64> {
    let pid = checked_pid(pid).ok()?;
    #[cfg(target_os = "linux")]
    {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        start_time_from_stat(&stat)
    }
    #[cfg(target_os = "macos")]
    {
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
        // SAFETY: proc_pidinfo writes at most `size` bytes into `info`, a
        // zeroed proc_bsdinfo of exactly that size.
        let got = unsafe {
            libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&mut info as *mut libc::proc_bsdinfo).cast(), size)
        };
        (got == size).then(|| info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = pid;
        None
    }
}

/// Field 22 (`starttime`) of a `/proc/<pid>/stat` line. The command name in
/// field 2 is in parentheses and may itself hold spaces and `)`, so the
/// fields are counted from the last `)`.
#[cfg(any(target_os = "linux", test))]
fn start_time_from_stat(stat: &str) -> Option<u64> {
    let rest = &stat[stat.rfind(')')? + 1..];
    // After the `)`: field 3 (state) is the first, so field 22 is the 20th.
    rest.split_whitespace().nth(19)?.parse().ok()
}

/// `taskkill /F /T /PID <pid>` with stdio detached and the console flash
/// suppressed — the one Windows kill command, built once.
#[cfg(windows)]
fn taskkill_tree(pid: i32) -> std::process::Command {
    let mut cmd = std::process::Command::new("taskkill");
    cmd.args(["/F", "/T", "/PID", &pid.to_string()])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .no_window();
    cmd
}

/// The cap on srv's app-exit teardown (`agent_teardown::app_exit`: every
/// agent closed, then leftover shells swept). Shared so the launcher's wait
/// for srv ([`SRV_EXIT_WAIT`]) stays above it.
pub const SRV_APP_EXIT_CAP: std::time::Duration = std::time::Duration::from_secs(8);

/// How long the launcher waits for srv to exit on its own after telling it
/// to (stdin closed; on Unix also SIGTERM) before force-killing it: on every
/// quit and on an upgrade (`upgrade::quiesce_srv`). Above
/// [`SRV_APP_EXIT_CAP`] with room for srv's own exit, so a force-kill never
/// lands mid-teardown. srv usually exits well before it.
pub const SRV_EXIT_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
const _: () = assert!(SRV_EXIT_WAIT.as_millis() > SRV_APP_EXIT_CAP.as_millis() + 1000);

/// The exit code of the CEF host when it stops at start-up because the browser sandbox is blocked by system
/// policy (AppArmor) and the start was made from an agent's environment, where nobody can answer the dialog
/// (`agentmux_cef::linux_sandbox`). `78` is `EX_CONFIG`. The launcher does not relaunch the host on it (a relaunch
/// would stop the same way, three times) and exits with it, so a `task dev` run ends with this code within seconds.
pub const HOST_EXIT_SANDBOX_UNAVAILABLE: i32 = 78;

#[cfg(test)]
mod tests {
    use super::*;

    // ── Row two: pid 0 is the caller's own group ────────────────────────

    #[test]
    fn kill_pid_refuses_zero() {
        let err = kill_pid(0).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{err}");
        assert!(err.to_string().contains("own process group"), "{err}");
    }

    #[test]
    fn kill_process_group_refuses_zero() {
        kill_process_group(0);
    }

    // ── Row three: pgid 1 negated is -1, the broadcast ──────────────────

    /// The third P1: `kill_process_group(1)` would have called
    /// `kill(-1, SIGTERM)` then `kill(-1, SIGKILL)` — every process the
    /// runner may signal. Must be a silent no-op, reached without any
    /// syscall.
    #[test]
    fn kill_process_group_refuses_one() {
        kill_process_group(1);
    }

    // ── Row four via overflow: u32::MAX - 1 wraps to -2 ─────────────────

    #[test]
    fn kill_pid_refuses_a_pid_that_would_wrap_negative() {
        let err = kill_pid(u32::MAX - 1).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{err}");
        assert!(err.to_string().contains("does not fit"), "{err}");
    }

    #[test]
    fn kill_process_group_refuses_a_pid_that_would_wrap_negative() {
        kill_process_group(u32::MAX - 1);
    }

    // ── Row one: a real, positive, nonexistent pid fails cleanly ────────

    /// `i32::MAX` fits `pid_t`, so the guard must pass it through — and it
    /// cannot be a live process on any supported platform, so the OS
    /// rejects it (`ESRCH` / non-zero `taskkill`). Asserting the error is
    /// NOT the guard's proves the syscall was actually made.
    #[test]
    fn kill_pid_on_a_nonexistent_in_range_pid_is_an_error_not_a_panic() {
        let err = kill_pid(i32::MAX as u32).unwrap_err();
        assert_ne!(err.kind(), io::ErrorKind::InvalidInput, "guard should NOT have fired: {err}");
    }

    /// The guard's exact contract: strictly positive and fits `pid_t`.
    /// `1` passes `checked_pid` — it is a legitimate single-process target
    /// for `kill_pid`; only `kill_process_group` layers the `>= 2` rule on
    /// top, because only it negates.
    #[test]
    fn checked_pid_boundaries() {
        assert!(checked_pid(0).is_err(), "0 is the caller's own group");
        assert_eq!(checked_pid(1).unwrap(), 1);
        assert_eq!(checked_pid(i32::MAX as u32).unwrap(), i32::MAX);
        assert!(checked_pid(i32::MAX as u32 + 1).is_err());
        assert!(checked_pid(u32::MAX).is_err());
    }

    // ── signal_process_group / force_kill_tree: the same guards ──────────

    #[test]
    fn force_kill_tree_refuses_zero_and_a_pid_that_would_wrap_negative() {
        for pid in [0, u32::MAX - 1] {
            let err = force_kill_tree(pid).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{pid}: {err}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn signal_process_group_refuses_zero_one_and_overflow() {
        for pid in [0, 1, u32::MAX - 1] {
            let err = signal_process_group(pid, 0).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{pid}: {err}");
        }
    }

    /// What bashwrap's idle kill relies on: one SIGKILL to the group of a
    /// child spawned as its own group leader, with no grace period.
    #[cfg(unix)]
    #[test]
    fn force_kill_tree_sigkills_the_group() {
        use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .expect("spawn sleep");
        force_kill_tree(child.id()).expect("signal the group");
        let status = child.wait().expect("reap sleep");
        assert_eq!(status.signal(), Some(libc::SIGKILL));
    }

    #[test]
    fn start_time_is_field_22_even_with_a_paren_in_the_name() {
        let stat = "4242 (a) b (c) S 1 4242 4242 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 987654 1000 10";
        assert_eq!(start_time_from_stat(stat), Some(987654));
        assert_eq!(start_time_from_stat("4242 (x) S 1"), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_running_process_has_a_start_time_and_a_gone_one_has_none() {
        let mut child = std::process::Command::new("sleep").arg("30").spawn().expect("spawn sleep");
        let start = process_start_time(child.id());
        assert!(start.is_some());
        assert_eq!(process_start_time(child.id()), start, "stable while it runs");
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(process_start_time(child.id()), None);
        assert_eq!(process_start_time(0), None);
    }

    /// An agent CLI's teardown: the CLI leads its own group, so the kill
    /// takes what it started too (here a grandchild `sleep`), and leaves the
    /// caller's group alone.
    #[cfg(unix)]
    #[tokio::test]
    async fn kill_child_and_group_takes_the_grandchild() {
        let mut cmd = tokio::process::Command::new("sh");
        cmd.args(["-c", "sleep 30 & echo $!; wait"]).stdout(std::process::Stdio::piped()).process_group(0);
        let mut child = cmd.spawn().expect("spawn sh");
        let pid = child.id().unwrap();
        assert!(leads_own_group(pid));
        let mut out = child.stdout.take().unwrap();
        let mut line = Vec::new();
        let mut byte = [0u8; 1];
        while tokio::io::AsyncReadExt::read(&mut out, &mut byte).await.unwrap() == 1 && byte[0] != b'\n' {
            line.push(byte[0]);
        }
        let grandchild: u32 = String::from_utf8(line).unwrap().trim().parse().unwrap();
        assert!(process_start_time(grandchild).is_some());
        kill_child_and_group(&mut child).await.unwrap();
        let mut gone = false;
        for _ in 0..50 {
            // The grandchild is reparented and reaped by init once killed.
            if process_start_time(grandchild).is_none() || is_zombie(grandchild) {
                gone = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(gone, "the grandchild in the CLI's group was killed");
    }

    #[cfg(unix)]
    fn is_zombie(pid: u32) -> bool {
        #[cfg(target_os = "linux")]
        {
            std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .ok()
                .and_then(|s| s.rfind(')').map(|i| s[i + 1..].trim_start().starts_with('Z')))
                .unwrap_or(false)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = pid;
            false
        }
    }

    /// One agent's teardown leaves another agent's CLI and helpers alone.
    #[cfg(unix)]
    #[tokio::test]
    async fn kill_child_and_group_leaves_a_sibling_group_alone() {
        let spawn = || {
            let mut cmd = tokio::process::Command::new("sh");
            cmd.args(["-c", "sleep 30 & wait"]).process_group(0);
            cmd.spawn().expect("spawn sh")
        };
        let mut one = spawn();
        let mut other = spawn();
        kill_child_and_group(&mut one).await.unwrap();
        let other_pid = other.id().unwrap();
        assert!(leads_own_group(other_pid), "the sibling's group still has its leader");
        assert!(other.try_wait().unwrap().is_none(), "the sibling still runs");
        kill_child_and_group(&mut other).await.unwrap();
    }

    /// A leader that exited and was reaped leaves a group the kernel still
    /// holds: it is reported alive until its last member is gone.
    #[cfg(unix)]
    #[test]
    fn a_group_outlives_its_reaped_leader_until_its_last_member_exits() {
        use std::io::BufRead as _;
        use std::os::unix::process::CommandExt as _;
        let mut leader = std::process::Command::new("sh")
            .args(["-c", "sleep 30 & echo $!"])
            .stdout(std::process::Stdio::piped())
            .process_group(0)
            .spawn()
            .unwrap();
        let pgid = leader.id();
        let mut line = String::new();
        std::io::BufReader::new(leader.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let helper: i32 = line.trim().parse().unwrap();
        leader.wait().unwrap();
        assert!(orphaned_group_alive(pgid), "the helper still holds the group");
        assert!(!orphaned_group_alive(0) && !orphaned_group_alive(1));
        // SAFETY: the helper is the sleep started above.
        unsafe { libc::kill(helper, libc::SIGKILL) };
        for _ in 0..100 {
            if !orphaned_group_alive(pgid) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("the group is still reported alive after its last member was killed");
    }

    /// An abandoned CLI (its task dropped) takes its helpers with it.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_dropped_guard_kills_the_childs_group() {
        let mut cmd = tokio::process::Command::new("sh");
        cmd.args(["-c", "sleep 30 & echo $!; wait"]).stdout(std::process::Stdio::piped()).process_group(0);
        let mut guard = KillGroupOnDrop(cmd.spawn().expect("spawn sh"));
        let mut out = guard.stdout.take().unwrap();
        let mut line = Vec::new();
        let mut byte = [0u8; 1];
        while tokio::io::AsyncReadExt::read(&mut out, &mut byte).await.unwrap() == 1 && byte[0] != b'\n' {
            line.push(byte[0]);
        }
        let helper: u32 = String::from_utf8(line).unwrap().trim().parse().unwrap();
        assert!(process_start_time(helper).is_some());
        drop(guard);
        let mut gone = false;
        for _ in 0..100 {
            if process_start_time(helper).is_none() || is_zombie(helper) {
                gone = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(gone, "the helper outlived the dropped guard");
    }

    /// A child that doesn't lead its own group is killed by pid alone: its
    /// group is the caller's.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_child_in_the_callers_group_is_killed_alone() {
        let mut child = tokio::process::Command::new("sleep").arg("30").spawn().expect("spawn sleep");
        assert!(!leads_own_group(child.id().unwrap()));
        kill_child_and_group(&mut child).await.unwrap();
        assert!(child.wait().await.is_ok());
    }

    // ── kill_tree: the one process-tree kill ────────────────────────────

    #[test]
    fn kill_tree_refuses_zero_one_and_a_pid_that_would_wrap_negative() {
        for pid in [0, 1, u32::MAX - 1] {
            kill_tree(pid);
        }
    }

    /// The first line a child prints (its pid report, or a "ready"), read a byte at a time so nothing after it is lost.
    #[cfg(unix)]
    async fn first_line(child: &mut tokio::process::Child) -> String {
        let out = child.stdout.as_mut().expect("piped stdout");
        let mut line = Vec::new();
        let mut byte = [0u8; 1];
        while tokio::io::AsyncReadExt::read(out, &mut byte).await.unwrap() == 1 && byte[0] != b'\n' {
            line.push(byte[0]);
        }
        String::from_utf8(line).unwrap().trim().to_string()
    }

    #[cfg(unix)]
    async fn wait_gone(pid: u32) -> bool {
        for _ in 0..100 {
            if process_start_time(pid).is_none() || is_zombie(pid) {
                return true;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        false
    }

    /// A group leader whose grandchild ignores `SIGTERM` (an ignored signal survives `exec`): the grace passes and
    /// the forced signal takes the grandchild.
    #[cfg(unix)]
    #[tokio::test]
    async fn kill_tree_takes_a_group_leaders_grandchild_that_ignores_term() {
        let mut cmd = tokio::process::Command::new("sh");
        cmd.args(["-c", "trap '' TERM; sleep 30 & echo $!; wait"]).stdout(std::process::Stdio::piped()).process_group(0);
        let mut child = cmd.spawn().expect("spawn sh");
        let grandchild: u32 = first_line(&mut child).await.parse().unwrap();
        assert!(process_start_time(grandchild).is_some());
        let leader = child.id().unwrap();
        tokio::task::spawn_blocking(move || kill_tree(leader)).await.unwrap();
        child.wait().await.expect("reap the leader");
        assert!(wait_gone(grandchild).await, "the grandchild outlived the tree kill");
    }

    /// A process that leads no group of its own is killed alone, and escalated past an ignored `SIGTERM`.
    #[cfg(unix)]
    #[tokio::test]
    async fn kill_tree_escalates_for_a_process_outside_its_own_group() {
        use std::os::unix::process::ExitStatusExt as _;
        let mut cmd = tokio::process::Command::new("sh");
        cmd.args(["-c", "trap '' TERM; echo ready; exec sleep 30"]).stdout(std::process::Stdio::piped());
        let mut child = cmd.spawn().expect("spawn sh");
        assert_eq!(first_line(&mut child).await, "ready");
        let pid = child.id().unwrap();
        assert!(!leads_own_group(pid));
        tokio::task::spawn_blocking(move || kill_tree(pid)).await.unwrap();
        let status = child.wait().await.expect("reap");
        assert_eq!(status.signal(), Some(libc::SIGKILL));
    }

    /// `kill_process_group` is group-only: a recorded pid that leads no group (it may have been reused) is not signalled.
    #[cfg(unix)]
    #[tokio::test]
    async fn kill_process_group_leaves_a_pid_that_leads_no_group_alone() {
        let mut child = tokio::process::Command::new("sleep").arg("30").spawn().expect("spawn sleep");
        let pid = child.id().unwrap();
        assert!(!leads_own_group(pid));
        tokio::task::spawn_blocking(move || kill_process_group(pid)).await.unwrap();
        assert!(child.try_wait().unwrap().is_none(), "a pid outside any group of its own was signalled");
        child.kill().await.unwrap();
    }

    /// `kill_pid` on a group leader reaches what the leader started, not only the leader.
    #[cfg(unix)]
    #[tokio::test]
    async fn kill_pid_on_a_group_leader_reaches_its_grandchild() {
        let mut cmd = tokio::process::Command::new("sh");
        cmd.args(["-c", "sleep 30 & echo $!; wait"]).stdout(std::process::Stdio::piped()).process_group(0);
        let mut child = cmd.spawn().expect("spawn sh");
        let grandchild: u32 = first_line(&mut child).await.parse().unwrap();
        kill_pid(child.id().unwrap()).expect("signal the group");
        child.wait().await.expect("reap the leader");
        assert!(wait_gone(grandchild).await, "the grandchild did not get the signal");
    }

    /// Windows: the tree under a child goes with it (`taskkill /T` finds it through the child, which must still run).
    #[cfg(windows)]
    #[tokio::test]
    async fn kill_child_and_group_takes_the_grandchild_on_windows() {
        use crate::win32::NoWindow as _;
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
        const STILL_ACTIVE: u32 = 259;
        fn alive(pid: u32) -> bool {
            // SAFETY: OpenProcess/GetExitCodeProcess/CloseHandle on a handle this function opens and closes.
            unsafe {
                let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                if handle.is_null() {
                    return false;
                }
                let mut code = 0u32;
                let ok = GetExitCodeProcess(handle, &mut code);
                CloseHandle(handle);
                ok != 0 && code == STILL_ACTIVE
            }
        }
        let mut cmd = tokio::process::Command::new("powershell");
        cmd.args([
            "-NoProfile",
            "-Command",
            "$p = Start-Process -PassThru -WindowStyle Hidden ping -ArgumentList '-n','60','127.0.0.1'; $p.Id; $p.WaitForExit()",
        ])
        .stdout(std::process::Stdio::piped())
        .no_window();
        let mut child = cmd.spawn().expect("spawn powershell");
        let out = child.stdout.as_mut().expect("piped stdout");
        let mut line = Vec::new();
        let mut byte = [0u8; 1];
        while tokio::io::AsyncReadExt::read(out, &mut byte).await.unwrap() == 1 && byte[0] != b'\n' {
            line.push(byte[0]);
        }
        let grandchild: u32 = String::from_utf8(line).unwrap().trim().parse().unwrap();
        assert!(alive(grandchild), "the grandchild runs before the kill");
        kill_child_and_group(&mut child).await.ok();
        for _ in 0..100 {
            if !alive(grandchild) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("the grandchild outlived kill_child_and_group");
    }

    #[cfg(windows)]
    #[test]
    fn taskkill_command_targets_pid_never_image_name() {
        let cmd = taskkill_tree(4242);
        let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args, ["/F", "/T", "/PID", "4242"]);
        assert!(!args.iter().any(|a| a.eq_ignore_ascii_case("/IM")));
    }
}
