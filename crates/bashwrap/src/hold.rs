// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Windows: the terminal a command runs in outlives the call for as long as something the command started is running.
//!
//! The CLI waits for the process it started, so that process cannot stay to keep the terminal open; and when a
//! pseudoconsole closes, Windows ends every program attached to it, `nohup` or not. So a second process of this program
//! owns the terminal (`owner::own`): it runs the command as [`crate::bash_wrap::run_command`] always did, hands back the
//! text and the exit code, and goes away when nothing the command started is left: at once for nearly every call. The
//! process the CLI waits for (`owner::run`) only passes the answer on, so the call ends when the command does.
//!
//! A call that is stopped takes everything it started with it. When the first process goes before it had its answer, the
//! owner ends the command's processes and itself; and when the owner is ended, a job object of its own ends them. It is in
//! the agent's job object like everything else the agent runs, so what ends that ends the owner and what it kept.
//!
//! A call in the background is not tied to the agent like that: when the agent is stopped or restarted, it goes on. Its
//! first process says that it is one ([`agentmux_common::background_call`]), and the stop leaves that process and what is
//! below it alone. Something else may still end the agent's processes from the CLI down, the owner too; what that doesn't
//! reach, such as a script a shell runs, went on before there was an owner, and still does: once the agent no longer waits
//! for a call, the owner's end takes nothing else with it.
//!
//! On other systems the process the CLI started owns the terminal, and closes it with the call. There a stopped agent's
//! command is ended by that process, which looks for the CLI (`cli_watch.rs`).

use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::SeqCst};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use portable_pty::PtyPair;

#[cfg(windows)]
mod owner;
#[cfg(windows)]
mod process;
#[cfg(windows)]
pub(crate) use owner::{own, run};

/// After the command ended with its terminal kept, its last words may take this long to come out of the terminal.
const SETTLED: Duration = Duration::from_millis(300);

/// This process owns the terminal and may keep it after the command ended.
static OWNER: AtomicBool = AtomicBool::new(false);
/// The command was ended, because it was stuck or its call was stopped: what it left goes with it.
static ENDED_BY_US: AtomicBool = AtomicBool::new(false);
/// Jobs of this process's call end with it (no owner could be started).
static JOBS_END: AtomicBool = AtomicBool::new(cfg!(not(windows)));
/// The process the CLI started for this call, in its owner; 0 in that process itself.
static CALL_PID: AtomicU32 = AtomicU32::new(0);
/// How many milliseconds the agent waits for this call; 0 when that isn't known.
static WAITED_FOR: AtomicU64 = AtomicU64::new(0);
/// When the command's shell ended, in unix ms; 0 until then ([`shell_ended`]).
static ENDED_AT_MS: AtomicU64 = AtomicU64::new(0);
/// The shell the command runs in.
static SHELL: Mutex<Option<u32>> = Mutex::new(None);
/// When the command ended with its terminal kept.
static KEPT_SINCE: OnceLock<Instant> = OnceLock::new();
/// The kept terminal. Its input goes first: closing that is a Ctrl-C for whoever is attached.
#[cfg(windows)]
static KEPT: Mutex<Option<(Box<dyn Write + Send>, PtyPair)>> = Mutex::new(None);

/// Whether this process may outlive the call, and so has to go on reading the terminal: a job that prints into one that
/// nobody reads would stand still.
pub(crate) fn is_owner() -> bool {
    OWNER.load(SeqCst)
}

/// Whether a job the command left running has ended with the call.
pub(crate) fn jobs_end_with_the_call() -> bool {
    JOBS_END.load(SeqCst)
}

/// The agent waits this long for the call to be run. Then the CLI stops it or moves it to the background.
///
/// Looks for that agent from here on, for [`agent_went`]. Not on Windows, where the owner ends a stopped call, and not for
/// one that `goes_on` without its agent: it was made in the background, or can't be told from another agent's, which may wait
/// for another time.
pub(crate) fn agent_waits_for(milliseconds: Option<u64>, goes_on: bool) {
    WAITED_FOR.store(milliseconds.unwrap_or(0), SeqCst);
    #[cfg(unix)]
    if let Some(waited_for) = milliseconds.filter(|ms| *ms > 0 && !goes_on) {
        crate::cli_watch::look_for_the_cli(Duration::from_millis(waited_for));
    }
    #[cfg(not(unix))]
    let _ = goes_on;
}

/// Comes back when the agent is gone while it still waited for this call, whose command then has to end.
pub(crate) async fn agent_went() {
    #[cfg(unix)]
    crate::cli_watch::agent_went().await;
    #[cfg(not(unix))]
    std::future::pending().await
}

/// The process the CLI started for this call. It ends with the call, which this one may not.
pub(crate) fn call_pid() -> u32 {
    match CALL_PID.load(SeqCst) {
        0 => std::process::id(),
        pid => pid,
    }
}

/// The command runs in `shell`.
pub(crate) fn started(shell: Option<u32>) {
    #[cfg(unix)]
    crate::cli_watch::started(shell);
    *SHELL.lock().unwrap_or_else(|e| e.into_inner()) = shell;
}

/// The command is about to be ended, with everything it started: from here on nothing of it is let go any more.
pub(crate) fn ending_it() {
    ENDED_BY_US.store(true, SeqCst);
    #[cfg(windows)]
    process::end_what_runs();
}

/// The command's shell ended just now. Its last lines may still be on their way to the pane.
pub(crate) fn shell_ended() {
    ENDED_AT_MS.store(agentmux_common::time::now_ms_u64(), SeqCst);
}

/// When the command ended, in unix ms: now, when nobody saw it end. srv compares it with the time of a stop, so the time its
/// last line went out won't do.
pub(crate) fn ended_at_ms() -> u64 {
    match ENDED_AT_MS.load(SeqCst) {
        0 => agentmux_common::time::now_ms_u64(),
        at => at,
    }
}

/// The command ended: closes its terminal, or keeps it when this process owns it and something is left running.
pub(crate) fn command_ended(input: Box<dyn Write + Send>, terminal: PtyPair) {
    shell_ended();
    #[cfg(windows)]
    if is_owner() && !ENDED_BY_US.load(SeqCst) && process::something_is_left(owner::ENDING) {
        let _ = KEPT_SINCE.set(Instant::now());
        *KEPT.lock().unwrap_or_else(|e| e.into_inner()) = Some((input, terminal));
        return;
    }
    drop(input);
    drop(terminal);
}

/// What the terminal's reader sent next, waiting up to `pause` for it. When the command ended and its terminal was kept,
/// no end of output comes, so a pause means the command's own output is all read, and that counts as the reader's end.
/// A job that prints without a pause gives none; the call then ends when the time its lines have to reach the pane is up
/// (`PANE_DRAIN`).
pub(crate) fn next_read<T>(reads: &Receiver<T>, pause: Duration) -> Result<T, RecvTimeoutError> {
    let over = || KEPT_SINCE.get().is_some_and(|since| since.elapsed() >= SETTLED);
    match reads.recv_timeout(pause) {
        Err(RecvTimeoutError::Timeout) if over() => Err(RecvTimeoutError::Disconnected),
        next => next,
    }
}

/// Ends the command that the agent waited for when it went, and returns its exit code.
pub(crate) async fn end_without_its_agent(tool_id: &str, wait_task: &mut tokio::task::JoinHandle<anyhow::Result<i32>>) -> i32 {
    tracing::info!(target: "bashwrap", tool_id, "the agent went while it waited for this command; ending it");
    ending_it();
    #[cfg(unix)]
    let _ = tokio::task::spawn_blocking(crate::cli_watch::end_command).await;
    // As with an idle command: a wait that doesn't come back must not keep this process.
    match tokio::time::timeout(Duration::from_secs(5), wait_task).await {
        Ok(Ok(Ok(code))) => code,
        _ => 143, // what a shell says of a command ended by SIGTERM
    }
}
