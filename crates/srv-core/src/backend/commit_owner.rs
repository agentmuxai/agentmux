// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whose memory it is.
//!
//! The commit attribution log line used to count every agent's processes as one
//! "panes" total and to name the biggest processes outside agents by name only.
//! When one agent's build starts many copies of the same program, that cannot say
//! whose they are. These two fields name the biggest processes on the machine
//! with their parent and the agent they belong to, and add up memory per agent.

use std::collections::HashMap;

/// One process, as the attribution reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub pid: u32,
    pub parent: Option<u32>,
    pub name: String,
    pub commit_mb: f64,
    /// The agent block whose process tree holds it; `None` for a process outside every agent.
    pub owner: Option<String>,
}

/// How many processes and agents the log line names.
pub const TOP_N: usize = 5;

/// Joins what the attribution has about each process into rows.
///
/// `processes` is `(pid, name, commit_mb)`; `parents` maps a pid to its parent's; `owners` maps a
/// pid to the agent block that holds it.
pub fn rows(processes: &[(u32, String, f64)], parents: &HashMap<u32, u32>, owners: &HashMap<u32, String>) -> Vec<Row> {
    processes
        .iter()
        .map(|(pid, name, commit_mb)| Row {
            pid: *pid,
            parent: parents.get(pid).copied(),
            name: name.clone(),
            commit_mb: *commit_mb,
            owner: owners.get(pid).cloned(),
        })
        .collect()
}

/// The `n` processes using the most commit, as `name:pid:parent:owner:MB`, comma separated.
/// A missing parent or owner is `-`.
pub fn top_commit(rows: &[Row], n: usize) -> String {
    let mut sorted: Vec<&Row> = rows.iter().collect();
    sorted.sort_by(|a, b| b.commit_mb.partial_cmp(&a.commit_mb).unwrap_or(std::cmp::Ordering::Equal));
    sorted
        .iter()
        .take(n)
        .map(|r| {
            let parent = r.parent.map_or("-".to_string(), |p| p.to_string());
            format!("{}:{}:{}:{}:{:.0}MB", r.name, r.pid, parent, r.owner.as_deref().unwrap_or("-"), r.commit_mb)
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The `n` agents using the most commit, as `agent:MB`, comma separated. Processes outside every
/// agent are not counted.
pub fn by_agent(rows: &[Row], n: usize) -> String {
    let mut total: HashMap<&str, f64> = HashMap::new();
    for r in rows {
        if let Some(owner) = r.owner.as_deref() {
            *total.entry(owner).or_insert(0.0) += r.commit_mb;
        }
    }
    let mut sorted: Vec<(&str, f64)> = total.into_iter().collect();
    sorted.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal).then(a.0.cmp(b.0)));
    sorted.iter().take(n).map(|(o, mb)| format!("{o}:{mb:.0}MB")).collect::<Vec<_>>().join(", ")
}

/// The most one agent's process tree is walked for.
const MAX_PIDS_PER_AGENT: usize = 4096;

/// The log field: the biggest processes with parent and agent, then commit per agent.
/// `sys` must have been refreshed with memory (the attribution does that just before).
#[cfg(target_os = "windows")]
pub fn summary(sys: &sysinfo::System) -> String {
    use crate::backend::blockcontroller::{pidregistry, process_tree};
    let mut owners: HashMap<u32, String> = HashMap::new();
    for (block_id, pid) in pidregistry::get_all() {
        let tree = process_tree::collect_descendants(sys, sysinfo::Pid::from(pid as usize), MAX_PIDS_PER_AGENT);
        owners.extend(tree.iter().map(|p| (p.as_u32(), block_id.clone())));
    }
    let mut parents: HashMap<u32, u32> = HashMap::new();
    let mut procs: Vec<(u32, String, f64)> = Vec::new();
    for (pid, proc) in sys.processes() {
        if let Some(parent) = proc.parent() {
            parents.insert(pid.as_u32(), parent.as_u32());
        }
        procs.push((pid.as_u32(), proc.name().to_string_lossy().into_owned(), proc.virtual_memory() as f64 / (1024.0 * 1024.0)));
    }
    let rows = rows(&procs, &parents, &owners);
    format!("top: {}; agents: {}", top_commit(&rows, TOP_N), by_agent(&rows, 3))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Vec<Row> {
        let procs = vec![
            (10, "python3.exe".to_string(), 1400.0),
            (11, "python3.exe".to_string(), 1500.0),
            (12, "ninja.exe".to_string(), 200.0),
            (20, "chrome.exe".to_string(), 900.0),
            (30, "node.exe".to_string(), 300.0),
        ];
        let parents: HashMap<u32, u32> = [(10, 12), (11, 12), (12, 5), (30, 6)].into_iter().collect();
        let owners: HashMap<u32, String> = [(10, "agent-a".to_string()), (11, "agent-a".to_string()), (12, "agent-a".to_string()), (30, "agent-b".to_string())]
            .into_iter()
            .collect();
        rows(&procs, &parents, &owners)
    }

    #[test]
    fn the_biggest_processes_are_named_with_parent_and_owner() {
        assert_eq!(
            top_commit(&table(), 3),
            "python3.exe:11:12:agent-a:1500MB, python3.exe:10:12:agent-a:1400MB, chrome.exe:20:-:-:900MB"
        );
    }

    #[test]
    fn a_process_outside_every_agent_has_no_owner_and_none_without_a_parent_shows_a_dash() {
        let t = top_commit(&table(), 5);
        assert!(t.contains("chrome.exe:20:-:-:900MB"), "{t}");
    }

    #[test]
    fn commit_is_added_up_per_agent_and_the_largest_agent_comes_first() {
        assert_eq!(by_agent(&table(), 3), "agent-a:3100MB, agent-b:300MB");
    }

    #[test]
    fn fewer_processes_than_asked_for_is_fine() {
        assert_eq!(top_commit(&[], 5), "");
        assert_eq!(by_agent(&[], 3), "");
    }
}
