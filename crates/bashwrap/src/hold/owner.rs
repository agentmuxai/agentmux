// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The two processes of a call on Windows (`hold.rs`), and what they say to each other.

use std::io::{BufRead, BufReader, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::channel;
use std::sync::OnceLock;
use std::time::Duration;

use agentmux_common::background_call::{mark, Mark};
use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};

use super::{process, CALL_PID, JOBS_END, KEPT, OWNER, SHELL, WAITED_FOR};
use crate::exec_args::Args;

/// How long a process that is ending anyway (the rest of a pipeline) has before it counts as left running.
pub(super) const ENDING: Duration = Duration::from_millis(100);
/// The longest the ending of a stopped command's processes may take before the owner goes regardless.
const STOP_MAX: Duration = Duration::from_secs(5);
/// How long the first process waits for an owner that has nothing left to do, so that none is left when the call ends.
const OWNER_EXIT: Duration = Duration::from_secs(2);
/// How long after its timeout a call that still runs has surely been moved to the background, and not stopped.
const MOVED: Duration = Duration::from_secs(1);

/// What the owner is asked to run: one line on its stdin, which then stays open for as long as the call runs.
#[derive(Serialize, Deserialize)]
struct Call {
    args: Args,
    command: String,
    /// The first process.
    pid: u32,
    /// How many milliseconds the agent waits for the call; 0 when that isn't known.
    waited_for: u64,
}

/// What the owner answers: one line on its stdout.
#[derive(Serialize, Deserialize)]
struct Answer {
    /// The text the agent reads and the exit code, or why there are none.
    result: std::result::Result<(String, i32), String>,
    /// The owner stays, because something the command started is still running.
    stays: bool,
    /// The owner can't tell what is still running, so it kept nothing.
    jobs_end: bool,
}

/// The answer is on its way: the first process is free to go.
static ANSWERED: AtomicBool = AtomicBool::new(false);
/// This process runs a call in the background, which a stop of the agent leaves alone.
static IN_BACKGROUND: OnceLock<Mark> = OnceLock::new();

/// Does `it` once the agent no longer waits for its call: at once for one it made in the background, and for another when
/// it has surely been moved there.
fn once_in_background(declared: bool, waited_for: u64, it: fn()) {
    if declared {
        it();
    } else if waited_for > 0 {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(waited_for) + MOVED);
            it();
        });
    }
}

/// When the agent is stopped, this process stays, and so does everything below it.
fn stay_when_the_agent_is_stopped() {
    match mark(std::process::id()) {
        Ok(mark) => drop(IN_BACKGROUND.set(mark)),
        Err(e) => tracing::warn!(target: "bashwrap", error = %e, "this background call may end when its agent is stopped"),
    }
}

/// Runs a call's command in a terminal that has an owner of its own. Returns what the agent reads and the exit code.
pub(crate) async fn run(args: Args, command: String) -> Result<(String, i32)> {
    let call = Call { args, command, pid: std::process::id(), waited_for: WAITED_FOR.load(SeqCst) };
    once_in_background(call.args.declared_background, call.waited_for, stay_when_the_agent_is_stopped);
    match process::start() {
        Ok(owner) => tokio::task::spawn_blocking(move || ask(owner, &call)).await.context("asking the terminal's owner")?,
        Err(e) => {
            tracing::warn!(target: "bashwrap", error = %e, "the terminal gets no owner of its own; a job this command leaves ends with it");
            JOBS_END.store(true, SeqCst);
            crate::bash_wrap::run_command(call.args, call.command).await
        }
    }
}

fn ask(owner: process::Owner, call: &Call) -> Result<(String, i32)> {
    let process::Owner { mut to, from, process } = owner;
    let mut line = serde_json::to_string(call)?;
    line.push('\n');
    let sent = to.write_all(line.as_bytes());
    let mut answer = String::new();
    BufReader::new(from).read_line(&mut answer).context("reading the terminal owner's answer")?;
    let answer: Answer = serde_json::from_str(&answer)
        .map_err(|e| anyhow!("the process that ran this command ended before it had answered ({e}; {sent:?})"))?;
    JOBS_END.store(answer.jobs_end, SeqCst);
    if !answer.stays {
        process.wait(OWNER_EXIT);
    }
    answer.result.map_err(|e| anyhow!(e))
}

/// `agentmux-bashwrap hold`: the terminal's owner.
pub(crate) fn own() -> ! {
    if let Err(e) = answer_a_call() {
        tracing::warn!(target: "bashwrap", error = %format!("{e:#}"), "the terminal's owner gives up");
        process::end(1);
    }
    process::end(0)
}

fn answer_a_call() -> Result<()> {
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    let Call { args, command, pid, waited_for } = serde_json::from_str(&line).context("reading the call to run")?;
    CALL_PID.store(pid, SeqCst);
    let watching = process::watch_what_is_started();
    if let Err(e) = &watching {
        tracing::warn!(target: "bashwrap", error = %e, "no job object; a job this command leaves ends with it");
    }
    once_in_background(args.declared_background, waited_for, process::let_go_of_what_runs);
    OWNER.store(true, SeqCst);
    std::thread::spawn(|| {
        // Nothing more is sent: this ends when the first process does.
        let _ = std::io::stdin().read_to_end(&mut Vec::new());
        call_is_gone();
    });
    let runtime = tokio::runtime::Runtime::new()?;
    let result = runtime.block_on(crate::bash_wrap::run_command(args, command)).map_err(|e| format!("{e:#}"));
    // Nothing of this call is published after its answer.
    runtime.shutdown_background();
    let kept = KEPT.lock().unwrap_or_else(|e| e.into_inner()).take();
    let stays = kept.is_some() && process::something_is_left(Duration::ZERO);
    ANSWERED.store(true, SeqCst);
    process::let_go_of_what_runs();
    let mut answer = serde_json::to_string(&Answer { result, stays, jobs_end: watching.is_err() })?;
    answer.push('\n');
    let mut out = std::io::stdout();
    let _ = out.write_all(answer.as_bytes()).and_then(|()| out.flush());
    if stays {
        tracing::info!(target: "bashwrap", "the command left something running; its terminal stays open");
        process::wait_until_nothing_is_left();
        tracing::info!(target: "bashwrap", "nothing the command started is left; closing its terminal");
    }
    drop(kept);
    Ok(())
}

/// The first process ended. Before the answer that means the call was stopped, and so is everything it runs.
fn call_is_gone() {
    if ANSWERED.load(SeqCst) {
        return;
    }
    tracing::info!(target: "bashwrap", "the call was stopped; ending its command");
    // First of all: once the shell is gone, the other thread takes the command for one that ended by itself.
    super::ending_it();
    let shell = *SHELL.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(shell) = shell {
        let (done, ended) = channel();
        std::thread::spawn(move || {
            crate::bash_wrap::kill_process_tree(shell);
            let _ = done.send(());
        });
        let _ = ended.recv_timeout(STOP_MAX);
    }
    // Closes the terminal, which ends whatever is still attached to it.
    process::end(1);
}
