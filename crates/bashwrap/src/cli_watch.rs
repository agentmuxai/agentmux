// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! macOS and Linux: a command the agent is waiting for ends when the agent's CLI is gone.
//!
//! The command runs in a session of its own, so what ends the CLI and its process group does not reach it: an agent that
//! was stopped in the middle of a turn left its command running. On Windows the call's owner sees to it (`hold/owner.rs`).
//!
//! Only a call the agent surely still waits for ends this way. One made in the background, one whose waiting time isn't
//! known, and one that has run for that long, which the CLI moves to the background, go on without the agent. So does every
//! call of a CLI that can't be told: it is the process above this one that srv wrote down when it started it
//! (`agentmux_common::agent_roots`), by pid and start time, and not just this one's parent.

use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;

use agentmux_common::agent_roots::Root;
use agentmux_procstats::ProcInfo;

/// How often the CLI is looked for.
#[cfg(unix)]
const LOOK_EVERY: Duration = Duration::from_millis(250);
/// This long before the agent stops waiting, a call counts as moved to the background already.
const EARLY: Duration = Duration::from_secs(1);
/// How long the command has to end by itself, once asked.
#[cfg(unix)]
const ENDS_BY_ITSELF: Duration = Duration::from_secs(2);
/// How often the command is looked at while it ends.
#[cfg(unix)]
const POLL: Duration = Duration::from_millis(50);
/// Where srv writes down the CLIs it starts ([`keep_roots_file`]).
#[cfg(unix)]
static ROOTS_FILE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
/// The shell the command runs in. It leads a process group of its own.
#[cfg(unix)]
static SHELL: std::sync::Mutex<Option<Root>> = std::sync::Mutex::new(None);

/// The CLI among the processes above `own`, and the process it started for this call: `own`, or a shell above it.
fn cli_above(own: u32, all: &[ProcInfo], is_cli: impl Fn(u32) -> Option<Root>) -> Option<(Root, &ProcInfo)> {
    let mut call = all.iter().find(|p| p.pid == own)?;
    // No more steps than there are processes, whatever the list says.
    for _ in all {
        let above = all.iter().find(|p| call.is_child_of(p))?;
        if let Some(cli) = is_cli(above.pid) {
            return Some((cli, call));
        }
        call = above;
    }
    None
}

/// How much longer the agent surely waits for a call that has run for `age`. The CLI's clock starts once it has started the
/// call's process, so that process's age is never less than what the clock says.
fn still_waits(waited_for: Duration, age: Duration) -> Option<Duration> {
    waited_for.checked_sub(age)?.checked_sub(EARLY)
}

/// Keeps the name of srv's file for this process alone. A CLI that a command starts is not in that file, so with the name in
/// its environment its own calls would be taken for calls of the CLI above it. Call it before anything is started.
#[cfg(unix)]
pub(crate) fn keep_roots_file() {
    use agentmux_common::agent_roots::FILE_ENV;
    if let Some(file) = std::env::var_os(FILE_ENV) {
        let _ = ROOTS_FILE.set(file.into());
        std::env::remove_var(FILE_ENV);
    }
}

/// The CLI to look for, and until when the agent waits for this call.
#[cfg(unix)]
struct Watch {
    cli: Root,
    until: Instant,
}

#[cfg(unix)]
impl Watch {
    /// `None` when the call is to be left alone.
    fn start(waited_for: Duration) -> Option<Self> {
        use agentmux_common::{agent_roots, process::process_start_time};
        let roots = agent_roots::read_file(ROOTS_FILE.get()?)?.roots;
        let (now, now_ms) = (Instant::now(), agentmux_common::time::now_ms_u64());
        let all = agentmux_procstats::snapshot().ok()?;
        let is_cli = |pid| roots.iter().find(|r| r.pid == pid && process_start_time(pid) == Some(r.start)).copied();
        let (cli, call) = cli_above(std::process::id(), &all, is_cli)?;
        let age = Duration::from_millis(now_ms.checked_sub(call.started_at_ms?)?);
        Some(Self { cli, until: now + still_waits(waited_for, age)? })
    }

    /// Whether the CLI went while the agent waited for the call.
    async fn cli_went(self) -> bool {
        loop {
            // In this order: a CLI that is gone now can't have let go of the call later than now.
            let gone = is_gone(&self.cli);
            if Instant::now() >= self.until {
                return false;
            }
            if gone {
                return true;
            }
            tokio::time::sleep(LOOK_EVERY).await;
        }
    }
}

/// Whether `process` has surely ended: another one has its pid, or nobody has. Not being able to tell is not that.
#[cfg(unix)]
fn is_gone(process: &Root) -> bool {
    if let Some(start) = agentmux_common::process::process_start_time(process.pid) {
        return start != process.start;
    }
    let Ok(pid @ 2..) = libc::pid_t::try_from(process.pid) else { return false };
    // SAFETY: signal 0 is never delivered: it only asks whether the one process `pid` is there.
    unsafe { libc::kill(pid, 0) == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) }
}

/// Comes back once the CLI is gone although the agent still waited for this call, and never otherwise.
/// `waited_for`: how long the agent waits, `None` for a call to be left alone.
#[cfg(unix)]
pub(crate) async fn agent_went(waited_for: Option<Duration>) {
    if let Some(waited_for) = waited_for {
        let watch = tokio::task::spawn_blocking(move || Watch::start(waited_for)).await.ok().flatten();
        if let Some(watch) = watch {
            tracing::info!(target: "bashwrap", cli = watch.cli.pid, "the command ends if the agent goes while it waits for it");
            if watch.cli_went().await {
                return;
            }
        }
    }
    std::future::pending().await
}

/// The command runs in `shell`, which has just been started.
#[cfg(unix)]
pub(crate) fn started(shell: Option<u32>) {
    let shell = shell.and_then(|pid| Some(Root { pid, start: agentmux_common::process::process_start_time(pid)? }));
    *SHELL.lock().unwrap_or_else(|e| e.into_inner()) = shell;
}

/// Whether anything in the process group of `shell` but the shell itself still runs. Yes when that can't be told.
#[cfg(unix)]
fn others_run(shell: u32) -> bool {
    let Ok(all) = agentmux_procstats::snapshot() else { return true };
    let in_its_group = |pid: u32| {
        let (Ok(pid), Ok(shell)) = (libc::pid_t::try_from(pid), libc::pid_t::try_from(shell)) else { return false };
        // SAFETY: getpgid(2) only reads.
        unsafe { libc::getpgid(pid) == shell }
    };
    // One without memory has ended, and stays in the list until the shell asks how.
    all.iter().any(|p| p.pid != shell && p.mem_resident.is_some() && in_its_group(p.pid))
}

/// The command's shell, held: it neither ends nor goes on to the command's next step.
#[cfg(unix)]
struct Held {
    shell: libc::pid_t,
    /// Lets the shell go once its input is closed, so also when this process is ended: a held shell can't be asked to end,
    /// and macOS wakes none whose terminal goes.
    release: std::process::Child,
}

#[cfg(unix)]
impl Held {
    /// `None` when nobody can be started who lets the shell go: one that goes too early is better than one that never does.
    fn hold(shell: u32) -> Option<Self> {
        use std::os::unix::process::CommandExt as _;
        use std::process::{Command, Stdio};
        let pid = libc::pid_t::try_from(shell).ok().filter(|pid| *pid >= 2)?;
        let release = Command::new("/bin/sh")
            .args(["-c", "trap '' HUP INT TERM; read -r _; kill -CONT \"$1\"", "sh", &shell.to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .ok()?;
        // SAFETY: `pid` is one process, the command's shell, never a group or everybody.
        unsafe { libc::kill(pid, libc::SIGSTOP) };
        Some(Self { shell: pid, release })
    }
}

#[cfg(unix)]
impl Drop for Held {
    fn drop(&mut self) {
        // SAFETY: as in `hold`.
        unsafe { libc::kill(self.shell, libc::SIGCONT) };
        drop(self.release.stdin.take());
        let _ = self.release.wait();
    }
}

/// Ends the command's shell and what is in its process group: asks first, then ends what is left. Each signal goes out only
/// while the group is still the command's. Blocks for up to [`ENDS_BY_ITSELF`].
///
/// The shell is held until the programs it started have ended. It would be gone at once, and the system then hangs up on
/// every program in its terminal, also on one that is just cleaning up. Nor may it go on to the command's next step.
#[cfg(unix)]
pub(crate) fn end_command() {
    use agentmux_common::process::{leads_own_group, orphaned_group_alive, process_start_time, signal_process_group};
    let Some(shell) = *SHELL.lock().unwrap_or_else(|e| e.into_inner()) else { return };
    let is_there = || match process_start_time(shell.pid) {
        Some(start) => start == shell.start && leads_own_group(shell.pid),
        None => orphaned_group_alive(shell.pid),
    };
    if !is_there() {
        return;
    }
    let until = Instant::now() + ENDS_BY_ITSELF;
    let held = Held::hold(shell.pid);
    let _ = signal_process_group(shell.pid, libc::SIGTERM);
    while held.is_some() && others_run(shell.pid) && Instant::now() < until {
        std::thread::sleep(POLL);
    }
    drop(held);
    while is_there() {
        if Instant::now() >= until {
            let _ = signal_process_group(shell.pid, libc::SIGKILL);
            return;
        }
        std::thread::sleep(POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: u32, ppid: u32, started_at_ms: u64) -> ProcInfo {
        ProcInfo {
            pid,
            ppid: Some(ppid),
            start_key: started_at_ms,
            started_at_ms: Some(started_at_ms),
            name: String::new(),
            cpu_ns: None,
            mem_private: None,
            mem_resident: None,
            mem_commit: None,
        }
    }

    /// This process (40), srv (10), a shell the CLI started (30), and srv's CLI (20).
    fn processes() -> Vec<ProcInfo> {
        vec![process(40, 30, 400), process(10, 1, 100), process(30, 20, 300), process(20, 10, 200)]
    }

    fn found(all: &[ProcInfo], cli: u32) -> Option<(u32, u32)> {
        let is_cli = |pid| (pid == cli).then_some(Root { pid, start: 7 });
        cli_above(40, all, is_cli).map(|(cli, call)| (cli.pid, call.pid))
    }

    #[test]
    fn the_cli_is_found_with_a_shell_in_between_and_without() {
        assert_eq!(found(&processes(), 20), Some((20, 30)), "the shell is what the CLI started for the call");
        assert_eq!(found(&processes(), 30), Some((30, 40)));
    }

    #[test]
    fn no_cli_above_is_no_cli() {
        assert_eq!(found(&processes(), 99), None);
        assert_eq!(found(&processes(), 40), None, "this process itself is not its CLI");
        assert_eq!(found(&[], 20), None);
        // The CLI went, and a newer process has its pid.
        let mut all = processes();
        all[3].started_at_ms = Some(900);
        assert_eq!(found(&all, 20), None);
        // A list that goes round in a circle.
        assert_eq!(found(&[process(40, 30, 1), process(30, 40, 1)], 20), None);
    }

    /// The shell can't ask how a program ended while it is held, so an ended one stays listed on Linux.
    #[cfg(unix)]
    #[test]
    fn a_program_that_has_ended_does_not_run_though_nobody_asked_how() {
        use std::os::unix::process::CommandExt as _;
        let start = |does: &str, group: i32| std::process::Command::new("sh").args(["-c", does]).process_group(group).spawn().unwrap();
        let mut shell = start("exec sleep 60", 0);
        let group = i32::try_from(shell.id()).unwrap();
        let mut ended = start("exit", group);
        let asked = Instant::now();
        while others_run(shell.id()) && asked.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(POLL);
        }
        let ended_runs = others_run(shell.id());
        let mut runs = start("exec sleep 60", group);
        let other_runs = others_run(shell.id());
        for program in [&mut runs, &mut ended, &mut shell] {
            let _ = program.kill();
            program.wait().unwrap();
        }
        assert_eq!((ended_runs, other_runs), (false, true));
    }

    #[test]
    fn the_agent_waits_for_what_is_left_and_not_to_the_last_moment() {
        let ms = Duration::from_millis;
        assert_eq!(still_waits(ms(30_000), ms(4_000)), Some(ms(25_000)));
        assert_eq!(still_waits(ms(30_000), ms(29_500)), None, "about to be moved to the background");
        assert_eq!(still_waits(ms(30_000), ms(31_000)), None);
        assert_eq!(still_waits(ms(500), ms(0)), None);
    }
}
