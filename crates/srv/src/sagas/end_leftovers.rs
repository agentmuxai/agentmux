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

/// Ends what the tracker of `block_id` lists, once `cli`, the agent's stopped processes, have gone: until then they may
/// start more. Returns how many programs it ended, each with what it had started.
pub(super) async fn end_all(registry: &Arc<AgentProcessRegistry>, block_id: &str, cli: Vec<ProcKey>) -> usize {
    let until = Instant::now() + SHUTDOWN_GRACE;
    while cli.iter().any(|k| agentmux_procstats::is_running(*k)) && Instant::now() < until {
        tokio::time::sleep(POLL).await;
    }
    let mut ended = 0;
    for _ in 0..ROUNDS {
        let (registry, id, cli) = (registry.clone(), block_id.to_string(), cli.clone());
        let round = tokio::task::spawn_blocking(move || {
            let left = left_by(&registry, &id, &cli);
            left.iter().filter(|p| kill_tree_if_same_process(p.pid, p.started_at_ms.unwrap_or(0)) > 0).count()
        });
        match round.await {
            Ok(0) | Err(_) => break,
            Ok(n) => ended += n,
        }
        tokio::time::sleep(POLL).await;
    }
    if ended > 0 {
        tracing::info!(block_id = %block_id, ended, "agent_teardown: ended what the agent left running");
    }
    ended
}

/// What is running in the tracker of `block_id` and was not started by a CLI newer than `cli`.
fn left_by(registry: &AgentProcessRegistry, block_id: &str, cli: &[ProcKey]) -> Vec<ProcInfo> {
    // In this order: a new CLI is on record before it can start anything that is in the list.
    let listed: HashSet<u32> = registry.list_block(block_id).into_iter().map(|p| p.pid).collect();
    let newer: Vec<ProcKey> = registry.roots_running(block_id).into_iter().filter(|k| !cli.contains(k)).collect();
    if listed.is_empty() {
        return Vec::new();
    }
    leftovers(&listed, &newer, agentmux_procstats::snapshot().unwrap_or_default())
}

/// The processes in `listed` that ran before any of `newer` did. A process whose start time is not known is left alone
/// when there is a newer CLI it could belong to.
fn leftovers(listed: &HashSet<u32>, newer: &[ProcKey], now: Vec<ProcInfo>) -> Vec<ProcInfo> {
    let since = now.iter().filter(|p| newer.contains(&p.key())).map(|p| p.started_at_ms.unwrap_or(0)).min();
    let since = since.or((!newer.is_empty()).then_some(0));
    now.into_iter()
        .filter(|p| listed.contains(&p.pid))
        .filter(|p| since.is_none_or(|since| p.started_at_ms.is_some_and(|at| at < since)))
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
        let now = || vec![process(1, Some(100)), process(2, Some(200)), process(3, None), process(4, Some(50)), process(9, Some(150))];
        let listed = HashSet::from([1, 2, 3]);
        let pids = |newer: &[ProcKey]| leftovers(&listed, newer, now()).iter().map(|p| p.pid).collect::<Vec<_>>();
        assert_eq!(pids(&[]), [1, 2, 3], "4 and 9 are not the agent's");
        let new_cli = ProcKey { pid: 9, start_key: 9 };
        assert_eq!(pids(&[new_cli]), [1], "2 may be the new CLI's, and of 3 nobody knows");
        assert!(pids(&[ProcKey { pid: 9, start_key: 8 }]).is_empty(), "a new CLI that is gone again: nothing says what is its");
    }

    #[cfg(windows)]
    mod in_a_real_tree {
        use super::*;
        use std::process::{Child, Command, Stdio};

        /// A stand-in for an agent's CLI in the pane `block_id`: a second after it is on record it starts a program that
        /// pings `address`. Returns it with that program.
        fn cli(registry: &AgentProcessRegistry, block_id: &str, address: &str) -> (Child, ProcInfo) {
            use std::os::windows::process::CommandExt as _;
            let cli = Command::new("cmd")
                .raw_arg(format!("/C ping -n 2 127.0.0.1 & ping -n 60 {address}"))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .spawn()
                .unwrap();
            registry.assign_kind(block_id, cli.id(), true).unwrap();
            let until = Instant::now() + Duration::from_secs(15);
            loop {
                let found = agentmux_procstats::snapshot().unwrap().into_iter().find(|p| {
                    p.ppid == Some(cli.id()) && agentmux_procstats::command_line(p.pid).is_some_and(|line| line.contains(address))
                });
                if let Some(program) = found {
                    return (cli, program);
                }
                assert!(Instant::now() < until, "no program was started");
                std::thread::sleep(Duration::from_millis(50));
            }
        }

        fn is_running(program: &ProcInfo) -> bool {
            agentmux_procstats::is_running(program.key())
        }

        #[tokio::test]
        async fn what_the_stopped_cli_left_ends_and_what_a_new_one_runs_goes_on() {
            let registry = Arc::new(AgentProcessRegistry::new(None));
            let block_id = "end-leftovers";
            let (mut old, left) = cli(&registry, block_id, "127.0.0.51");
            let stopped = registry.roots_running(block_id);
            assert_eq!(stopped.iter().map(|k| k.pid).collect::<Vec<_>>(), [old.id()]);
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
    }
}
