// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The processes' load for an observe (`debug_attach.rs`): CPU and memory of AgentMux's own processes, from the operating system's
//! process table, the way the task manager would show them. Numbers and a role name per process; never a command line, a path or
//! the name of a program an agent runs (those are counted together as `other_children`).
//!
//! Two reads of the table a short time apart give CPU as a share of one core (it can pass 100 for a process that uses several).
//! The host is the parent of srv; its other children that run the host's own program are the browser's renderer, GPU and
//! utility processes, named by the `--type=` of their command line (only that word is read).

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use agentmux_procstats::{ProcInfo, MEMORY_METRIC};
use serde_json::{json, Value};

/// The time between the two reads that CPU is taken over.
const SAMPLE: Duration = Duration::from_millis(300);

/// The roles of the browser's child processes an observe names; any other `--type=` is `cef-other`.
const CEF_ROLES: &[&str] = &["renderer", "gpu-process", "utility", "crashpad-handler"];

/// Reads the table twice and reduces it. The reads and the wait run on a blocking thread.
pub(super) async fn sample() -> Value {
    tokio::task::spawn_blocking(|| {
        let began = Instant::now();
        let first = agentmux_procstats::snapshot().unwrap_or_default();
        std::thread::sleep(SAMPLE);
        let second = agentmux_procstats::snapshot().unwrap_or_default();
        if second.is_empty() {
            return json!({ "available": false, "message": "the process table could not be read" });
        }
        process_load(&first, &second, began.elapsed(), std::process::id(), &|pid| agentmux_procstats::command_line(pid).and_then(|c| cef_type(&c)))
    })
    .await
    .unwrap_or_else(|_| json!({ "available": false, "message": "the process read did not finish" }))
}

/// The `--type=<word>` of a browser child's command line, the word only.
fn cef_type(command_line: &str) -> Option<String> {
    let rest = command_line.split("--type=").nth(1)?;
    Some(rest.split(|c: char| c.is_whitespace() || c == '"').next().unwrap_or_default().to_string())
}

/// CPU as a share of one core between two reads of the same process (percent, one decimal); `None` when the process is new or its CPU unread.
fn cpu_pct(before: Option<&ProcInfo>, after: &ProcInfo, wall: Duration) -> Option<f64> {
    let (b, a) = (before?.cpu_ns?, after.cpu_ns?);
    let wall_ns = wall.as_nanos() as f64;
    (wall_ns > 0.0 && before?.key() == after.key()).then(|| (a.saturating_sub(b) as f64 / wall_ns * 1000.0).round() / 10.0)
}

fn row(role: &str, p: &ProcInfo, cpu: Option<f64>) -> Value {
    json!({ "role": role, "pid": p.pid, "cpu_pct": cpu, "private_bytes": p.mem_private, "resident_bytes": p.mem_resident })
}

/// Every process below `root` (not `root` itself), through parents that are really parents (a reused process id is not followed).
fn descendants(all: &[ProcInfo], root: &ProcInfo) -> Vec<u32> {
    let mut found: Vec<u32> = Vec::new();
    let mut seen: HashSet<u32> = HashSet::from([root.pid]);
    let mut queue: Vec<&ProcInfo> = vec![root];
    while let Some(parent) = queue.pop() {
        for p in all.iter().filter(|p| p.is_child_of(parent) && seen.insert(p.pid)) {
            found.push(p.pid);
            queue.push(p);
        }
    }
    found
}

/// Whether a program is the browser host (`agentmux-cef`, with or without a version or an extension).
fn is_host_name(name: &str) -> bool {
    name.to_lowercase().starts_with("agentmux-cef")
}

/// Whether a program is a macOS browser helper (the packaged app runs its renderer, GPU and utility processes as `AgentMux Helper`).
fn is_helper_name(name: &str) -> bool {
    name.to_lowercase().starts_with("agentmux helper")
}

/// srv's parent and the browser host. Started by the launcher, srv and the host are siblings under it; started by the host (a dev run),
/// the host is srv's parent. With no program named like the host, the parent stands in for it.
fn find_host<'a>(all: &'a [ProcInfo], srv: Option<&ProcInfo>) -> (Option<&'a ProcInfo>, Option<&'a ProcInfo>) {
    let Some(srv) = srv else { return (None, None) };
    let parent = all.iter().find(|p| srv.is_child_of(p));
    let host = parent.filter(|p| is_host_name(&p.name)).or_else(|| parent.and_then(|pa| all.iter().find(|p| p.pid != srv.pid && p.is_child_of(pa) && is_host_name(&p.name)))).or(parent);
    (parent, host)
}

/// The load of the instance's processes from two reads `wall` apart: the host, srv, the browser's children by role, and the rest
/// of what runs under the host (the agents' own programs) added together. `kind_of` reads a browser child's `--type`.
pub(super) fn process_load(first: &[ProcInfo], second: &[ProcInfo], wall: Duration, srv_pid: u32, kind_of: &dyn Fn(u32) -> Option<String>) -> Value {
    let before: HashMap<u32, &ProcInfo> = first.iter().map(|p| (p.pid, p)).collect();
    let cpu = |p: &ProcInfo| cpu_pct(before.get(&p.pid).copied(), p, wall);
    let mut rows: Vec<Value> = Vec::new();
    let srv = second.iter().find(|p| p.pid == srv_pid);
    let (parent, host) = find_host(second, srv);
    if let Some(h) = host {
        rows.push(row("host", h, cpu(h)));
    }
    if let Some(s) = srv {
        rows.push(row("srv", s, cpu(s)));
    }
    // The launcher that started them both is named when it is not the host itself.
    if let Some(l) = parent.filter(|l| host.is_some_and(|h| h.pid != l.pid)) {
        rows.push(row("launcher", l, cpu(l)));
    }
    // What runs under the host and under srv (its programs and the agents'), each once.
    let mut under_host: Vec<u32> = host.map(|h| descendants(second, h)).unwrap_or_default();
    for pid in srv.map(|s| descendants(second, s)).unwrap_or_default() {
        if !under_host.contains(&pid) {
            under_host.push(pid);
        }
    }
    let by_pid: HashMap<u32, &ProcInfo> = second.iter().map(|p| (p.pid, p)).collect();
    let (mut other_count, mut other_cpu, mut other_private) = (0u64, 0.0f64, 0u64);
    for pid in under_host.into_iter().filter(|pid| *pid != srv_pid && Some(*pid) != host.map(|h| h.pid)) {
        let Some(p) = by_pid.get(&pid).copied() else { continue };
        let is_cef = host.is_some_and(|h| h.name == p.name) || is_helper_name(&p.name);
        match is_cef.then(|| kind_of(pid)).flatten() {
            Some(kind) => {
                let role = if CEF_ROLES.contains(&kind.as_str()) { kind } else { "cef-other".to_string() };
                rows.push(row(&role, p, cpu(p)));
            }
            None => {
                other_count += 1;
                other_cpu += cpu(p).unwrap_or(0.0);
                other_private += p.mem_private.unwrap_or(0);
            }
        }
    }
    json!({
        "available": true,
        "memory_metric": MEMORY_METRIC,
        "sample_ms": wall.as_millis() as u64,
        "logical_cpus": std::thread::available_parallelism().map_or(1, |n| n.get()),
        "host_found": host.is_some(),
        "processes": rows,
        "other_children": { "count": other_count, "cpu_pct": (other_cpu * 10.0).round() / 10.0, "private_bytes": other_private },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(pid: u32, ppid: Option<u32>, name: &str, cpu_ms: u64, private_mb: u64) -> ProcInfo {
        ProcInfo { pid, ppid, start_key: pid as u64, started_at_ms: Some(pid as u64), name: name.into(), cpu_ns: Some(cpu_ms * 1_000_000), mem_private: Some(private_mb << 20), mem_resident: Some(private_mb << 21), mem_commit: None }
    }

    fn table(extra_cpu_ms: u64) -> Vec<ProcInfo> {
        vec![
            proc(10, Some(1), "agentmux", 1000 + extra_cpu_ms, 200),
            proc(11, Some(10), "agentmux-srv", 500 + extra_cpu_ms / 2, 100),
            proc(12, Some(10), "agentmux", 900 + extra_cpu_ms, 300),
            proc(13, Some(10), "agentmux", 100, 80),
            proc(14, Some(11), "secret-tool-name", 50 + extra_cpu_ms, 40),
            proc(15, Some(12), "unrelated-outside", 5, 1),
            proc(99, Some(5), "other-app", 7, 1),
        ]
    }

    fn kinds(pid: u32) -> Option<String> {
        match pid {
            12 => Some("renderer".into()),
            13 => Some("something-new".into()),
            _ => None,
        }
    }

    #[test]
    fn it_names_the_host_srv_and_the_browsers_children_and_adds_the_rest() {
        let out = process_load(&table(0), &table(150), Duration::from_millis(300), 11, &kinds);
        let rows = out["processes"].as_array().unwrap();
        let roles: Vec<&str> = rows.iter().map(|r| r["role"].as_str().unwrap()).collect();
        assert_eq!(roles, ["host", "srv", "renderer", "cef-other"]);
        assert_eq!(rows[0]["cpu_pct"], 50.0, "150 ms of CPU in 300 ms is half a core");
        assert_eq!(rows[2]["pid"], 12);
        assert_eq!(out["host_found"], true);
        // The srv child (an agent's program) and the host's child that is not the browser's both count as the rest; a process outside is left out.
        assert_eq!(out["other_children"]["count"], 2);
        let text = out.to_string();
        assert!(!text.contains("secret-tool-name") && !text.contains("other-app") && !text.contains("unrelated"), "{text}");
    }

    #[test]
    fn started_by_the_launcher_the_host_is_srvs_sibling_and_macos_helpers_are_the_browsers() {
        let table = |extra: u64| {
            vec![
                proc(5, Some(1), "agentmux", 10 + extra, 20),
                proc(10, Some(5), "agentmux-cef", 1000 + extra, 200),
                proc(11, Some(5), "agentmux-srv", 500 + extra, 100),
                proc(12, Some(10), "agentmux-cef", 900 + extra, 300),
                proc(13, Some(10), "AgentMux Helper (GPU)", 100, 80),
                proc(14, Some(11), "secret-tool-name", 50, 40),
                proc(99, Some(1), "other-app", 7, 1),
            ]
        };
        let kinds = |pid: u32| match pid {
            12 => Some("renderer".to_string()),
            13 => Some("gpu-process".to_string()),
            _ => None,
        };
        let out = process_load(&table(0), &table(150), Duration::from_millis(300), 11, &kinds);
        let rows = out["processes"].as_array().unwrap();
        let roles: Vec<(&str, u64)> = rows.iter().map(|r| (r["role"].as_str().unwrap(), r["pid"].as_u64().unwrap())).collect();
        assert_eq!(roles, [("host", 10), ("srv", 11), ("launcher", 5), ("renderer", 12), ("gpu-process", 13)]);
        assert_eq!(rows[0]["cpu_pct"], 50.0, "the host, not the launcher, is read as the host");
        // srv's own child is the one other program; the launcher is not counted twice and a process outside is left out.
        assert_eq!(out["other_children"]["count"], 1);
        let text = out.to_string();
        assert!(!text.contains("secret-tool-name") && !text.contains("other-app"), "{text}");
    }

    #[test]
    fn without_a_host_only_srv_is_named() {
        let alone = vec![proc(11, Some(77), "agentmux-srv", 10, 10)];
        let out = process_load(&alone, &alone, Duration::from_millis(300), 11, &|_| None);
        assert_eq!(out["host_found"], false);
        assert_eq!(out["processes"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_process_that_started_between_the_reads_has_no_cpu_figure() {
        let first = vec![proc(11, Some(10), "agentmux-srv", 10, 10)];
        let mut second = first.clone();
        second.push(proc(10, None, "agentmux", 10, 10));
        second[0].cpu_ns = Some(10_000_000);
        let out = process_load(&first, &second, Duration::from_millis(300), 11, &|_| None);
        let rows = out["processes"].as_array().unwrap();
        assert!(rows[0]["cpu_pct"].is_null(), "the host was not in the first read");
    }

    #[test]
    fn only_the_type_word_of_a_command_line_is_read() {
        assert_eq!(cef_type(r#""C:\Program Files\x\agentmux.exe" --type=renderer --lang=en --secret=abc"#).as_deref(), Some("renderer"));
        assert_eq!(cef_type("agentmux.exe --flag"), None);
    }
}
