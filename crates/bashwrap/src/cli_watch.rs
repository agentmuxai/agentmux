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
/// How long the command's shell has to stop once it is told to. It needs far less, but a busy machine takes its time.
#[cfg(unix)]
const STOPS_WITHIN: Duration = Duration::from_millis(500);
/// How long what doesn't listen is ended again and again, for what it starts in that moment.
#[cfg(unix)]
const ENDED_WITHIN: Duration = Duration::from_millis(500);
/// Where srv writes down the CLIs it starts ([`keep_roots_file`]).
#[cfg(unix)]
static ROOTS_FILE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
/// The shell the command runs in. It leads a session of its own.
#[cfg(unix)]
static SHELL: std::sync::Mutex<Option<Root>> = std::sync::Mutex::new(None);
/// What came of looking for the CLI ([`look_for_the_cli`]).
#[cfg(unix)]
static FOUND: std::sync::Mutex<Option<tokio::task::JoinHandle<Option<Watch>>>> = std::sync::Mutex::new(None);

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

/// Looks for the CLI, for [`agent_went`]. To be called before anything that takes time: a CLI that is gone by then can't be
/// told any more, and its command would go on. `waited_for`: how long the agent waits.
#[cfg(unix)]
pub(crate) fn look_for_the_cli(waited_for: Duration) {
    let found = tokio::task::spawn_blocking(move || {
        let watch = Watch::start(waited_for)?;
        tracing::info!(target: "bashwrap", cli = watch.cli.pid, "the command ends if the agent goes while it waits for it");
        Some(watch)
    });
    *FOUND.lock().unwrap_or_else(|e| e.into_inner()) = Some(found);
}

/// Comes back once the CLI is gone although the agent still waited for this call, and never otherwise. Never either when
/// nobody looked for the CLI: the call is to be left alone.
#[cfg(unix)]
pub(crate) async fn agent_went() {
    let found = FOUND.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(found) = found {
        if let Ok(Some(watch)) = found.await {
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

/// Whether `pid` is in the session that `shell` began.
#[cfg(unix)]
fn in_session(pid: libc::pid_t, shell: libc::pid_t) -> bool {
    // SAFETY: getsid(2) only reads.
    unsafe { libc::getsid(pid) == shell }
}

/// A process the command started.
#[cfg(unix)]
struct Other {
    pid: libc::pid_t,
    runs: bool,
    /// Whether it is a `tee` that the shell itself started, as this wrapper's own is (`hook::tee_redirect_rewrite`).
    is_tee: bool,
}

/// Whether `p` is a `tee` that `shell` itself started.
fn is_tee_of(p: &ProcInfo, shell: u32) -> bool {
    p.name == "tee" && p.ppid == Some(shell)
}

/// What the command started: all of its shell's session but the shell, also what has a process group of its own, as the
/// program of `timeout` has. `None` when that can't be told.
#[cfg(unix)]
fn others(shell: libc::pid_t) -> Option<Vec<Other>> {
    let of_the_command = |p: ProcInfo| {
        let pid = libc::pid_t::try_from(p.pid).ok().filter(|pid| *pid >= 2 && *pid != shell)?;
        // One without memory has ended, and stays in the list until the shell asks how.
        in_session(pid, shell).then(|| Other { pid, runs: p.mem_resident.is_some(), is_tee: is_tee_of(&p, shell.unsigned_abs()) })
    };
    Some(agentmux_procstats::snapshot().ok()?.into_iter().filter_map(of_the_command).collect())
}

/// Whether any of the [`others`] still runs. Yes when that can't be told.
#[cfg(unix)]
fn others_run(shell: libc::pid_t) -> bool {
    others(shell).is_none_or(|others| others.iter().any(|other| other.runs))
}

/// Sends `signal` to each of the [`others`] by itself. `false` when nobody knows which they are.
///
/// The shell's `tee` is not asked to end: it does once nobody writes to it any more, and without it a program that says
/// something while it cleans up would end there, at a pipe that nobody reads.
#[cfg(unix)]
fn signal_others(shell: libc::pid_t, signal: libc::c_int) -> bool {
    let Some(others) = others(shell) else { return false };
    for Other { pid, is_tee, .. } in others {
        if is_tee && signal == libc::SIGTERM {
            continue;
        }
        // Asked again: the one that was listed may be gone, and its pid another program's.
        if in_session(pid, shell) {
            // SAFETY: `pid` is one process of the command's, never a group or everybody.
            unsafe { libc::kill(pid, signal) };
        }
    }
    true
}

/// Whether `shell`, a child of this process, has stopped, now that it was told to. It doesn't at once: a signal that comes
/// before it has still reaches it.
#[cfg(unix)]
fn stops(shell: libc::pid_t) -> bool {
    let Ok(id) = libc::id_t::try_from(shell) else { return false };
    let until = Instant::now() + STOPS_WITHIN;
    loop {
        // SAFETY: all zeros is a valid `siginfo_t`, and waitid(2) writes no more than one. WNOWAIT leaves the shell as it is
        // for whoever waits for its end.
        let (asked, info) = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            (libc::waitid(libc::P_PID, id, &mut info, libc::WSTOPPED | libc::WNOHANG | libc::WNOWAIT), info)
        };
        if asked == 0 && info.si_signo == libc::SIGCHLD {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The command's shell, held: it neither ends nor goes on to the command's next step.
#[cfg(unix)]
struct Held {
    shell: libc::pid_t,
    /// Lets the shell go once its input is closed, so also when this process is ended: macOS doesn't wake a held shell that
    /// handles the end of its terminal.
    release: std::process::Child,
}

#[cfg(unix)]
impl Held {
    /// `None` when the shell doesn't stop, or nobody can be started who lets it go: one that goes too early is better than
    /// one that never does.
    fn hold(shell: libc::pid_t) -> Option<Self> {
        use std::os::unix::process::CommandExt as _;
        use std::process::{Command, Stdio};
        let release = Command::new("/bin/sh")
            .args(["-c", "trap '' HUP INT TERM; read -r _; kill -CONT \"$1\"", "sh", &shell.to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .ok()?;
        let held = Self { shell, release };
        // SAFETY: `shell` is one process, never a group or everybody.
        unsafe { libc::kill(shell, libc::SIGSTOP) };
        stops(shell).then_some(held)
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

/// Ends the command's shell and what it started: asks first, then ends what is left. Nothing is signalled that isn't the
/// command's. Blocks for up to [`ENDS_BY_ITSELF`], and [`ENDED_WITHIN`] more when something can't be ended.
///
/// The shell is held until the programs it started have ended, and is asked last. It would be gone at once, on macOS also
/// while it is held, and the system then hangs up on the programs in its terminal, also on one that is just cleaning up. Nor
/// may it go on to the command's next step. What a program starts while it cleans up is waited for and not asked to end.
#[cfg(unix)]
pub(crate) fn end_command() {
    use agentmux_common::process::{process_start_time, signal_process_group};
    let Some(shell) = *SHELL.lock().unwrap_or_else(|e| e.into_inner()) else { return };
    let Ok(pid @ 2..) = libc::pid_t::try_from(shell.pid) else { return };
    let shell_is_there = || process_start_time(shell.pid) == Some(shell.start);
    if !shell_is_there() || !in_session(pid, pid) {
        return;
    }
    let until = Instant::now() + ENDS_BY_ITSELF;
    let held = Held::hold(pid);
    if held.is_some() && signal_others(pid, libc::SIGTERM) {
        while others_run(pid) && Instant::now() < until {
            std::thread::sleep(POLL);
        }
    }
    // By now the shell alone, unless it isn't held or something doesn't listen.
    let _ = signal_process_group(shell.pid, libc::SIGTERM);
    drop(held);
    // Its pid is nobody else's as long as something is left of its session.
    let is_the_commands = || process_start_time(shell.pid).is_none_or(|start| start == shell.start);
    while is_the_commands() && (shell_is_there() || others_run(pid)) && Instant::now() < until + ENDED_WITHIN {
        if Instant::now() >= until {
            let _ = signal_process_group(shell.pid, libc::SIGKILL);
            signal_others(pid, libc::SIGKILL);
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

    #[test]
    fn only_a_tee_the_shell_itself_started_is_its_tee() {
        let named = |name: &str| ProcInfo { name: name.to_string(), ..process(50, 30, 500) };
        assert!(is_tee_of(&named("tee"), 30));
        assert!(!is_tee_of(&named("tee"), 20), "one that a program of the command's started");
        assert!(!is_tee_of(&named("sleep"), 30));
    }

    /// The shell can't ask how a program ended while it is held, so an ended one stays listed on Linux.
    #[cfg(unix)]
    #[test]
    fn a_program_that_has_ended_does_not_run_though_nobody_asked_how() {
        use std::io::BufRead as _;
        use std::os::unix::process::CommandExt as _;
        let mut command = std::process::Command::new("sh");
        command.args(["-c", "sh -c exit & sleep 60 > /dev/null & echo both; exec sleep 60"]).stdout(std::process::Stdio::piped());
        // SAFETY: setsid(2) may be called between fork and exec.
        unsafe { command.pre_exec(|| if libc::setsid() == -1 { Err(std::io::Error::last_os_error()) } else { Ok(()) }) };
        let mut shell = command.spawn().unwrap();
        std::io::BufReader::new(shell.stdout.take().unwrap()).read_line(&mut String::new()).unwrap();
        let pid = libc::pid_t::try_from(shell.id()).unwrap();
        let one_ran = others_run(pid);
        let asked = Instant::now();
        while others_run(pid) && asked.elapsed() < Duration::from_secs(10) {
            signal_others(pid, libc::SIGKILL);
            std::thread::sleep(POLL);
        }
        let one_runs = others_run(pid);
        let _ = shell.kill();
        shell.wait().unwrap();
        assert_eq!((one_ran, one_runs), (true, false));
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
