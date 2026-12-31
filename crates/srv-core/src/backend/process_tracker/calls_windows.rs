// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
#![cfg(windows)]

//! What one call started is one tree, also where the process in between has gone (`agentmux_common::call_job`).
//!
//! Without this a script that Git Bash runs, and each program that script runs, is a tree of its own: one dev server is
//! counted as two or three programs, and the number changes from one look to the next.

use std::collections::HashSet;
use std::time::Duration;

use super::TrackedProcess;

const WRAPPER: &str = "agentmux-bashwrap";
/// Only which process is older is read, and that doesn't change.
const TABLE_MAX_AGE: Duration = Duration::from_secs(1);

/// `members` with a starter for each process that a call started and whose own starter has gone.
pub fn with_what_a_call_started(members: Vec<TrackedProcess>) -> Vec<TrackedProcess> {
    let calls: Vec<(u32, HashSet<u32>)> = members
        .iter()
        .filter(|p| p.image() == WRAPPER)
        .filter_map(|p| Some((p.pid, agentmux_common::call_job::members_of(p.pid)?.into_iter().collect())))
        .collect();
    if calls.is_empty() {
        return members;
    }
    let table = agentmux_procstats::recent_parents(TABLE_MAX_AGE).ok();
    joined(members, calls, |pid| table.as_ref().and_then(|t| t.get(&pid)).map_or(u64::MAX, |(_, created)| *created))
}

/// `calls` are the processes that own a call's terminal, each with what is in its job.
///
/// While the call runs, its loose processes are put below the owner, and so below the call. After it, nothing is left that
/// they could belong to but each other: the oldest one stands for the call, and the others are put below it.
fn joined(mut members: Vec<TrackedProcess>, mut calls: Vec<(u32, HashSet<u32>)>, created: impl Fn(u32) -> u64) -> Vec<TrackedProcess> {
    let listed: HashSet<u32> = members.iter().map(|p| p.pid).collect();
    // A call that another one made is in both jobs. The inner one goes first, and what it took is not loose any more.
    calls.sort_by_key(|(_, pids)| pids.len());
    for (owner, pids) in calls {
        let call_runs = members.iter().any(|p| p.pid == owner && p.parent_pid.is_some_and(|parent| listed.contains(&parent)));
        let mut top: Vec<usize> = (0..members.len())
            .filter(|i| {
                let p = &members[*i];
                // Another call has a list of its own, and the hosts of consoles are no work of the agent's.
                p.pid != owner && pids.contains(&p.pid) && !matches!(p.image().as_str(), WRAPPER | "conhost" | "openconsole")
            })
            .filter(|i| members[*i].parent_pid.is_none_or(|parent| parent == owner || !listed.contains(&parent)))
            .collect();
        top.sort_by_key(|i| (created(members[*i].pid), members[*i].pid));
        let oldest = top.first().map(|i| members[*i].pid);
        for i in top {
            let below = oldest.filter(|pid| !call_runs && *pid != members[i].pid).unwrap_or(owner);
            members[i].parent_pid = Some(below);
        }
    }
    members
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::background_work::tree_members;
    use crate::backend::process_tracker::agent_started;

    const CLI: u32 = 10;

    fn process(pid: u32, parent: u32, exe: &str) -> TrackedProcess {
        TrackedProcess {
            pid,
            command: format!("C:\\Program Files\\Git\\usr\\bin\\{exe}.exe"),
            rss_bytes: 0,
            started_at_ms: 0,
            parent_pid: Some(parent),
            exe: String::new(),
        }
    }

    /// The pids of each tree the person is shown.
    fn trees(members: Vec<TrackedProcess>, calls: &[(u32, &[u32])]) -> Vec<Vec<u32>> {
        let calls = calls.iter().map(|(owner, pids)| (*owner, pids.iter().copied().chain([*owner]).collect())).collect();
        // A higher pid is a later process here.
        let shown = agent_started(joined(members, calls, u64::from), &HashSet::from([CLI]));
        tree_members(&shown).into_iter().map(|tree| tree.iter().map(|p| p.pid).collect()).collect()
    }

    /// A call that runs a script: the shell the CLI started, the wrapper, the terminal's owner and its shell; then the
    /// script and what it runs, both started by processes that have gone.
    fn a_script() -> Vec<TrackedProcess> {
        vec![
            process(CLI, 1, "claude"),
            process(20, CLI, "bash"),
            process(21, 20, "agentmux-bashwrap"),
            process(22, 21, "agentmux-bashwrap"),
            process(23, 22, "openconsole"),
            process(24, 22, "bash"),
            process(30, 900, "bash"),
            process(31, 901, "sleep"),
        ]
    }

    #[test]
    fn a_call_that_runs_is_one_tree_with_all_it_started() {
        assert_eq!(trees(a_script(), &[]).len(), 3, "as Windows tells it: the call, the script and what that runs");
        assert_eq!(trees(a_script(), &[(22, &[23, 24, 30, 31])]), [[20, 21, 24, 30, 31]]);
    }

    #[test]
    fn what_a_call_left_is_one_tree() {
        let left = vec![
            process(CLI, 1, "claude"),
            process(42, 902, "agentmux-bashwrap"),
            process(51, 903, "sleep"),
            process(50, 904, "bash"),
            process(62, 905, "agentmux-bashwrap"),
            process(70, 906, "node"),
            process(71, 70, "esbuild"),
        ];
        assert_eq!(trees(left, &[(42, &[50, 51]), (62, &[70, 71])]), [vec![50, 51], vec![70, 71]]);
    }

    #[test]
    fn what_has_its_starter_and_what_is_in_no_call_stay_where_they_are() {
        let members = [a_script(), vec![process(80, 907, "vite")]].concat();
        let calls = vec![(22, HashSet::from([22, 23, 24, 30, 31]))];
        let after = joined(members.clone(), calls, u64::from);
        let changed: Vec<u32> = members.iter().zip(&after).filter(|(a, b)| a.parent_pid != b.parent_pid).map(|(a, _)| a.pid).collect();
        assert_eq!(changed, [30, 31]);
    }

    #[test]
    fn a_call_inside_a_call_keeps_its_own() {
        let inner = vec![process(33, 30, "agentmux-bashwrap"), process(34, 33, "agentmux-bashwrap"), process(35, 908, "node")];
        let calls = vec![(22, HashSet::from([22, 24, 30, 31, 33, 34, 35])), (34, HashSet::from([34, 35]))];
        let after = joined([a_script(), inner].concat(), calls, u64::from);
        assert_eq!(after.iter().find(|p| p.pid == 35).unwrap().parent_pid, Some(34));
    }
}
