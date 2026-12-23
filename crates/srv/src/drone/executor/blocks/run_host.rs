// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A Run step on this computer (`where: host`), docs/specs/SPEC_DRONE_GENERAL_AUTOMATION_2026_11_11.md §3.6 and
//! SPEC_DRONE_AGENT_FIRST_2026_12_05.md §4.
//!
//! **What runs is what was let run.** A host step runs only when all of these hold, looked at when the step runs:
//! the saved drone still has this step, unchanged; the person's countdown let this graph run with this exact command and
//! these exact files; and nothing outside this computer starts the drone.
//!
//!   * `command`  required: the program, by its full path, then its arguments. No `{{reference}}` anywhere: what the
//!                person is shown is what runs.
//!   * `cwd`      required, a folder by its full path.
//!   * `ok_exit_codes`, `timeout_seconds`  as for a container step.
//!
//! `env`, `secrets`, `mounts`, `pin` and `image` are refused: a host step has none of them. The program and every
//! argument that names a file are hashed when the step is let run and again when it runs. The child gets a small
//! environment, not AgentMux's own.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt as _};

use agentmux_common::win32::NoWindow as _;

use crate::backend::container::oneshot::{OneShotOutcome, OUTPUT_CAP};
use crate::drone::access::DroneAccessStore;
use crate::drone::storage::DroneStore;
use crate::drone::types::{DroneDefinition, DroneGraph, FlowNode};
use crate::drone::versions::graph_hash;
use crate::server::AppState;

/// What a container agent is told.
pub(crate) const NOT_FOR_A_CONTAINER_AGENT: &str =
    "a container agent can't make or start a step that runs on the host; use container mode, or ask a native agent or the person";
/// What anyone is told about a drone that something outside this computer starts.
pub(crate) const NOT_FROM_OUTSIDE: &str = "a drone with a step on this computer can't also be started by an outside event or another computer";
/// What a step that has not been let run is told.
const NOT_LET_RUN: &str = "this command has not been let run as it is now (the command, the graph, the program or a file it names \
     changed, or it was never asked): fire the drone with the Drone tool so the person can let it run";

/// The largest program or file that is hashed.
const MAX_HASHED_BYTES: u64 = 512 * 1024 * 1024;
/// How long a host step may run when it says nothing.
const DEFAULT_TIMEOUT_SECONDS: u64 = 300;
/// Keys of a Run block that a host step doesn't take.
const NOT_ON_HOST: [&str; 8] = ["env", "secrets", "mounts", "pin", "image", "hosts", "network", "stdin"];
/// The variables of AgentMux's own environment that the command is given.
const KEPT_ENV: [&str; 12] = [
    "PATH", "PATHEXT", "SystemRoot", "SystemDrive", "ComSpec", "TEMP", "TMP", "TMPDIR", "HOME", "USERPROFILE", "LANG", "LC_ALL",
];

/// A host step as written.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HostSpec {
    pub command: Vec<String>,
    pub cwd: String,
    pub ok_exit_codes: Vec<i64>,
    pub timeout_seconds: u64,
}

/// Whether the block is a Run step on this computer.
pub(crate) fn is_host(node: &FlowNode) -> bool {
    let text = |key: &str| node.data.get(key).and_then(Value::as_str).map(str::trim);
    text("kind") != Some("drone") && text("where") == Some("host")
}

/// The graph's Run steps on this computer.
pub(crate) fn host_steps(graph: &DroneGraph) -> impl Iterator<Item = &FlowNode> {
    graph.nodes.iter().filter(|n| n.data.get("kind").and_then(Value::as_str) == Some("run") && is_host(n))
}

fn written(value: &str, what: &str) -> Result<(), String> {
    if value.contains("{{") {
        return Err(format!("run block: {what} must be written in the graph in full for a step on this computer, not a {{{{reference}}}}"));
    }
    if value.contains('\0') {
        return Err(format!("run block: {what} has a NUL character"));
    }
    Ok(())
}

/// The step's settings, as written. Pure: nothing is looked at on the disk.
pub(crate) fn parse(node: &FlowNode) -> Result<HostSpec, String> {
    let data = &node.data;
    for key in NOT_ON_HOST {
        if data.get(key).is_some_and(|v| !v.is_null()) {
            return Err(format!("run block: `{key}` is not for a step on this computer"));
        }
    }
    let command: Vec<String> = data
        .get("command")
        .and_then(Value::as_array)
        .ok_or("run block: `command` must be a list, the program and then its arguments")?
        .iter()
        .map(|a| a.as_str().map(str::to_string).ok_or("run block: every item of `command` must be text"))
        .collect::<Result<_, _>>()?;
    for (i, item) in command.iter().enumerate() {
        written(item, &format!("`command[{i}]`"))?;
    }
    let program = command.first().map(String::as_str).unwrap_or_default();
    if !Path::new(program).is_absolute() {
        return Err("run block: on this computer the program is written by its full path".to_string());
    }
    // Windows runs a batch file through its command shell, which reads the arguments again: that is not an argv.
    let lower = program.to_ascii_lowercase();
    if lower.ends_with(".bat") || lower.ends_with(".cmd") {
        return Err("run block: a batch file is run by a shell; name the program and its arguments".to_string());
    }
    let cwd = data.get("cwd").and_then(Value::as_str).map(str::trim).unwrap_or_default().to_string();
    written(&cwd, "`cwd`")?;
    if !Path::new(&cwd).is_absolute() {
        return Err("run block: a step on this computer needs `cwd`, a folder by its full path".to_string());
    }
    let ok_exit_codes = match data.get("ok_exit_codes") {
        None | Some(Value::Null) => vec![0],
        Some(Value::Array(items)) if !items.is_empty() => {
            items.iter().map(|c| c.as_i64().ok_or("run block: `ok_exit_codes` must be a list of whole numbers")).collect::<Result<_, _>>()?
        }
        Some(_) => return Err("run block: `ok_exit_codes` must be a list of whole numbers".to_string()),
    };
    let timeout_seconds = data.get("timeout_seconds").and_then(Value::as_u64).unwrap_or(DEFAULT_TIMEOUT_SECONDS);
    if timeout_seconds > super::run::MAX_TIMEOUT_SECONDS {
        return Err(format!("run block: `timeout_seconds` is at most {} (60 minutes)", super::run::MAX_TIMEOUT_SECONDS));
    }
    Ok(HostSpec { command, cwd, ok_exit_codes, timeout_seconds })
}

fn hash_file(path: &Path) -> Result<String, String> {
    let unreadable = |e: std::io::Error| format!("run block: {} can't be read: {e}", path.display());
    let file = std::fs::File::open(path).map_err(unreadable)?;
    if file.metadata().map_err(unreadable)?.len() > MAX_HASHED_BYTES {
        return Err(format!("run block: {} is too large to be checked", path.display()));
    }
    let mut reader = file.take(MAX_HASHED_BYTES);
    let (mut hasher, mut chunk) = (Sha256::new(), vec![0u8; 64 * 1024]);
    loop {
        let n = reader.read(&mut chunk).map_err(unreadable)?;
        if n == 0 {
            break;
        }
        hasher.update(&chunk[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// One digest of the program and of every argument that names a file, as they are on the disk now.
pub(crate) fn files_digest(spec: &HostSpec) -> Result<String, String> {
    let cwd = PathBuf::from(&spec.cwd);
    if !cwd.is_dir() {
        return Err(format!("run block: `cwd` {} is not a folder", spec.cwd));
    }
    let mut all = Sha256::new();
    for (i, item) in spec.command.iter().enumerate() {
        // `join` keeps an absolute argument as it is.
        let path = cwd.join(item);
        if !path.is_file() {
            if i == 0 {
                return Err(format!("run block: there is no program at {item}"));
            }
            continue;
        }
        let real = std::fs::canonicalize(&path).map_err(|e| format!("run block: {item}: {e}"))?;
        all.update(format!("{i}\0{}\0{}\n", real.display(), hash_file(&real)?).as_bytes());
    }
    Ok(all.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// What the person's say-so is kept under: the graph, the step and its files.
pub(crate) fn allowance_key(graph_hash: &str, node_id: &str, files: &str) -> String {
    format!("{graph_hash}:{node_id}:{files}")
}

/// Whether something outside this computer starts the drone. A schedule and a person's own start are inside; any
/// other trigger that is on counts as outside.
pub(crate) fn started_from_outside(drone: &DroneDefinition) -> bool {
    drone.triggers().iter().any(|t| t.enabled && !matches!(t.kind.as_str(), "cron" | "every" | "once" | "manual"))
}

/// Whether the step may run now, and what it is.
pub(crate) fn gate(state: &AppState, drone_id: &str, node: &FlowNode) -> Result<HostSpec, String> {
    let drone = state.id_store.drone_get(drone_id).map_err(|e| format!("run block: {e}"))?.ok_or(format!("run block: {NOT_LET_RUN}"))?;
    if !drone.graph.nodes.iter().any(|n| n.id == node.id && n.data == node.data) {
        return Err(format!("run block: {NOT_LET_RUN}"));
    }
    if started_from_outside(&drone) {
        return Err(format!("run block: {NOT_FROM_OUTSIDE}"));
    }
    let spec = parse(node)?;
    let key = allowance_key(&graph_hash(&drone.graph), &node.id, &files_digest(&spec)?);
    if !state.id_store.host_allow_has(&drone.id, &key).map_err(|e| format!("run block: {e}"))? {
        return Err(format!("run block: {NOT_LET_RUN}"));
    }
    Ok(spec)
}

/// Ends the command and what it started when the step is left early: a timeout, or a run that was cancelled.
struct KillOnLeave(Option<u32>);

impl Drop for KillOnLeave {
    fn drop(&mut self) {
        if let Some(pid) = self.0 {
            agentmux_common::process::kill_tree(pid);
        }
    }
}

/// The first [`OUTPUT_CAP`] bytes of `from`; the rest is read and dropped, so the command is not left blocked on a full pipe.
async fn capped(from: Option<impl AsyncRead + Unpin>) -> (String, bool) {
    let Some(mut from) = from else { return (String::new(), false) };
    let (mut kept, mut cut, mut chunk) = (Vec::new(), false, [0u8; 8 * 1024]);
    while let Ok(n) = from.read(&mut chunk).await {
        if n == 0 {
            break;
        }
        let room = OUTPUT_CAP.saturating_sub(kept.len());
        kept.extend_from_slice(&chunk[..n.min(room)]);
        cut |= n > room;
    }
    (String::from_utf8_lossy(&kept).into_owned(), cut)
}

/// Run the command, directly, never through a shell.
pub(crate) async fn spawn(spec: &HostSpec) -> Result<OneShotOutcome, String> {
    let mut command = tokio::process::Command::new(&spec.command[0]);
    command
        .args(&spec.command[1..])
        .current_dir(&spec.cwd)
        .env_clear()
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .no_window();
    for name in KEPT_ENV {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    // Its own process group, so ending it ends what it started.
    #[cfg(unix)]
    command.process_group(0);
    let started = Instant::now();
    let mut child = command.spawn().map_err(|e| format!("run block: the program didn't start: {e}"))?;
    let mut leave = KillOnLeave(child.id());
    let (out, err) = (child.stdout.take(), child.stderr.take());
    let all = async { tokio::join!(child.wait(), capped(out), capped(err)) };
    let (status, (stdout, cut_out), (stderr, cut_err)) = tokio::time::timeout(Duration::from_secs(spec.timeout_seconds), all)
        .await
        .map_err(|_| format!("run block: the command ran longer than {} seconds and was stopped", spec.timeout_seconds))?;
    leave.0 = None;
    let status = status.map_err(|e| format!("run block: {e}"))?;
    Ok(OneShotOutcome {
        exit_code: i64::from(status.code().unwrap_or(-1)),
        stdout,
        stderr,
        truncated: cut_out || cut_err,
        duration_ms: started.elapsed().as_millis() as u64,
    })
}

/// The block: the gate, then the command.
pub(crate) async fn run(node: &FlowNode, drone_id: &str) -> Result<Value, String> {
    let state = crate::drone::host::state()?;
    let spec = gate(state, drone_id, node)?;
    let outcome = spawn(&spec).await?;
    super::run::outcome_of(&outcome, &spec.ok_exit_codes)
}

#[cfg(test)]
#[path = "run_host_tests.rs"]
mod tests;
