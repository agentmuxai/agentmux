// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A stop that ends the agent's background work too: everything its pane's process tracker lists, not only the tasks the
//! agent said it started. A script a finished call left running is no such task, and a task's own process may be gone while
//! what it started goes on.
//!
//! The tracker itself stays, because the pane does, and the agent may have been started again already: what the new CLI
//! runs is left alone.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agentmux_procstats::{ProcInfo, ProcKey};

use crate::backend::blockcontroller::SHUTDOWN_GRACE;
use crate::backend::process_tracker::registry::AgentProcessRegistry;
use crate::server::agent_resources::kill_tree_if_same_process;

/// How often the tracker is read again for what a leftover started just before it was ended.
const ROUNDS: usize = 4;
const POLL: Duration = Duration::from_millis(100);

/// The agent's own processes as its stop begins, which a CLI that is started later is told apart from.
pub(super) struct StoppedCli {
    running: Vec<ProcKey>,
    /// Those that had ended before too.
    all: HashSet<u32>,
}

impl StoppedCli {
    pub(super) fn of(registry: &AgentProcessRegistry, block_id: &str) -> Self {
        Self { running: registry.roots_running(block_id), all: registry.roots(block_id) }
    }
}

/// Ends what the tracker of `block_id` lists, once `cli`, the agent's stopped processes, have gone: until then they may
/// start more. Returns how many programs it ended, each with what it had started.
pub(super) async fn end_all(registry: &Arc<AgentProcessRegistry>, block_id: &str, cli: StoppedCli) -> usize {
    let (registry, id) = (registry.clone(), block_id.to_string());
    let ended = tokio::task::spawn_blocking(move || end_all_blocking(&registry, &id, &cli)).await.unwrap_or(0);
    if ended > 0 {
        tracing::info!(block_id = %block_id, ended, "agent_teardown: ended what the agent left running");
    }
    ended
}

fn end_all_blocking(registry: &AgentProcessRegistry, block_id: &str, cli: &StoppedCli) -> usize {
    let mut newer_since = None;
    let until = Instant::now() + SHUTDOWN_GRACE;
    loop {
        look_for_newer(registry, block_id, cli, &mut newer_since);
        if !cli.running.iter().any(|k| agentmux_procstats::is_running(*k)) || Instant::now() >= until {
            break;
        }
        std::thread::sleep(POLL);
    }
    let mut ended = 0;
    for _ in 0..ROUNDS {
        let left = left_by(registry, block_id, cli, &mut newer_since);
        let now = left.iter().filter(|p| kill_tree_if_same_process(p.pid, p.started_at_ms.unwrap_or(0)) > 0).count();
        if now == 0 {
            break;
        }
        ended += now;
        std::thread::sleep(POLL);
    }
    ended
}

/// Sets `since` to when the first CLI newer than `cli` started (unix ms), and keeps it: that CLI may be gone at the next
/// look while what it runs in the background goes on. 0 when it is gone already, so nothing says what is its.
fn look_for_newer(registry: &AgentProcessRegistry, block_id: &str, cli: &StoppedCli, since: &mut Option<u64>) {
    if since.is_some() {
        return;
    }
    let running: Vec<ProcKey> = registry.roots_running(block_id).into_iter().filter(|k| !cli.running.contains(k)).collect();
    let gone = registry.roots(block_id).into_iter().any(|pid| !cli.all.contains(&pid) && !running.iter().any(|k| k.pid == pid));
    if gone {
        *since = Some(0);
    } else if !running.is_empty() {
        let now = agentmux_procstats::snapshot().unwrap_or_default();
        let started = |k: &ProcKey| now.iter().find(|p| p.key() == *k).and_then(|p| p.started_at_ms).unwrap_or(0);
        *since = running.iter().map(started).min();
    }
}

/// What is running in the tracker of `block_id` and was not started by a CLI newer than `cli`.
fn left_by(registry: &AgentProcessRegistry, block_id: &str, cli: &StoppedCli, newer_since: &mut Option<u64>) -> Vec<ProcInfo> {
    let list = || registry.list_block_now(block_id).into_iter().map(|p| p.pid).collect::<HashSet<u32>>();
    // In this order: a new CLI is on record before it can start anything that is in the list.
    let listed = list();
    look_for_newer(registry, block_id, cli, newer_since);
    if listed.is_empty() {
        return Vec::new();
    }
    let now = agentmux_procstats::snapshot().unwrap_or_default();
    // Listed before and after the processes are read: one that has only the id of a listed process is not in the second.
    let still = list();
    leftovers(&listed.intersection(&still).copied().collect(), *newer_since, now)
}

/// The processes in `listed` that ran before `newer_since`, when there was a newer CLI. One whose start time is not known
/// is left alone then: it could belong to that CLI.
fn leftovers(listed: &HashSet<u32>, newer_since: Option<u64>, now: Vec<ProcInfo>) -> Vec<ProcInfo> {
    now.into_iter()
        .filter(|p| listed.contains(&p.pid))
        .filter(|p| newer_since.is_none_or(|since| p.started_at_ms.is_some_and(|at| at < since)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: u32, started_at_ms: Option<u64>) -> ProcInfo {
        ProcInfo {
            pid,
            ppid: None,
            start_key: u64::from(pid),
            started_at_ms,
            name: String::new(),
            cpu_ns: None,
            mem_private: None,
            mem_resident: None,
            mem_commit: None,
        }
    }

    #[test]
    fn everything_listed_is_left_over_until_a_new_cli_runs() {
        let now = || vec![process(1, Some(100)), process(2, Some(200)), process(3, None), process(4, Some(50))];
        let listed = HashSet::from([1, 2, 3]);
        let pids = |newer_since| leftovers(&listed, newer_since, now()).iter().map(|p| p.pid).collect::<Vec<_>>();
        assert_eq!(pids(None), [1, 2, 3], "4 is not the agent's");
        assert_eq!(pids(Some(150)), [1], "2 may be the new CLI's, and of 3 nobody knows");
        assert!(pids(Some(0)).is_empty(), "a new CLI that is gone again: nothing says what is its");
    }

    /// Where the tracker reads a process table that the panes share, that table may be from just before the stop.
    #[cfg(target_os = "linux")]
    #[test]
    fn what_the_cli_started_just_before_its_stop_ends_too() {
        use std::io::{BufRead as _, Write as _};
        use std::process::{Command, Stdio};
        let registry = AgentProcessRegistry::new(None);
        let block = format!("just-before-the-stop-{}", std::process::id());
        let mut cli = Command::new("sh")
            .args(["-c", "read go; sleep 4771 > /dev/null & echo $!; wait"])
            .env("AGENTMUX_BLOCKID", &block)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        registry.assign_kind(&block, cli.id(), true).unwrap();
        let stopped = StoppedCli::of(&registry, &block);
        let _ = registry.list_block(&block); // what a pane that is shown has read
        cli.stdin.take().unwrap().write_all(b"go\n").unwrap();
        let mut line = String::new();
        std::io::BufReader::new(cli.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let program = agentmux_procstats::key_of(line.trim().parse().unwrap()).unwrap();
        cli.kill().unwrap();
        cli.wait().unwrap();
        let ended = end_all_blocking(&registry, &block, &stopped);
        let goes_on = agentmux_procstats::is_running(program);
        kill_tree_if_same_process(program.pid, 0);
        assert!(ended >= 1 && !goes_on, "ended {ended}, it goes on: {goes_on}");
    }

    #[cfg(windows)]
    mod in_a_real_tree {
        use super::*;
        use std::io::Read as _;
        use std::process::{Child, Command, Stdio};

        /// A stand-in for an agent's CLI in the pane `block_id`: a second after it is on record it starts a program that
        /// pings `address`. Returns it with that program, which has said its first words: one whose starter is ended while it
        /// is still being set up can end with the console it was about to join.
        fn cli(registry: &AgentProcessRegistry, block_id: &str, address: &str) -> (Child, ProcInfo) {
            use std::os::windows::process::CommandExt as _;
            let mut cli = Command::new("cmd")
                .raw_arg(format!("/C ping -n 2 127.0.0.1 & ping -n 60 {address}"))
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            registry.assign_kind(block_id, cli.id(), true).unwrap();
            let mut said = Vec::new();
            let mut some = [0; 512];
            while !String::from_utf8_lossy(&said).contains(address) {
                let n = cli.stdout.as_mut().unwrap().read(&mut some).unwrap();
                assert!(n > 0, "no program was started");
                said.extend_from_slice(&some[..n]);
            }
            let program = agentmux_procstats::snapshot().unwrap().into_iter().find(|p| {
                p.ppid == Some(cli.id()) && agentmux_procstats::command_line(p.pid).is_some_and(|line| line.contains(address))
            });
            (cli, program.unwrap())
        }

        fn is_running(program: &ProcInfo) -> bool {
            agentmux_procstats::is_running(program.key())
        }

        #[tokio::test]
        async fn what_the_stopped_cli_left_ends_and_what_a_new_one_runs_goes_on() {
            let registry = Arc::new(AgentProcessRegistry::new(None));
            let block_id = "end-leftovers";
            let (mut old, left) = cli(&registry, block_id, "127.0.0.51");
            let stopped = StoppedCli::of(&registry, block_id);
            assert_eq!(stopped.running.iter().map(|k| k.pid).collect::<Vec<_>>(), [old.id()]);
            old.kill().unwrap();
            old.wait().unwrap();
            assert!(is_running(&left), "Windows ends no child with its parent");
            let (mut new, its) = cli(&registry, block_id, "127.0.0.52");

            assert!(end_all(&registry, block_id, stopped).await >= 1);
            let (left_runs, its_runs) = (is_running(&left), is_running(&its));
            // Ends everything in the job.
            registry.remove(block_id);
            new.wait().unwrap();
            assert!(!left_runs, "what the agent left running goes on");
            assert!(its_runs, "the new CLI's own program was ended");
        }

        /// A CLI that runs for one turn is over before what it left in the background is.
        #[test]
        fn what_a_new_cli_left_goes_on_when_that_cli_is_gone_before_the_cleanup() {
            let registry = Arc::new(AgentProcessRegistry::new(None));
            let block_id = "end-leftovers-of-a-turn";
            let (mut old, left) = cli(&registry, block_id, "127.0.0.54");
            let stopped = StoppedCli::of(&registry, block_id);
            let ending = std::thread::spawn({
                let registry = registry.clone();
                move || end_all_blocking(&registry, block_id, &stopped)
            });
            // Meanwhile the old one is still going.
            let (mut new, its) = cli(&registry, block_id, "127.0.0.55");
            std::thread::sleep(3 * POLL);
            for cli in [&mut new, &mut old] {
                cli.kill().unwrap();
                cli.wait().unwrap();
            }

            assert!(ending.join().unwrap() >= 1);
            let (left_runs, its_runs) = (is_running(&left), is_running(&its));
            registry.remove(block_id);
            assert!(!left_runs, "what the agent left running goes on");
            assert!(its_runs, "what the turn in between left running was ended");
        }
    }
}
