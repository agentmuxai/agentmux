// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A Run step on this computer (`where: host`), docs/specs/SPEC_DRONE_GENERAL_AUTOMATION_2026_11_11.md §3.6 and
//! SPEC_DRONE_AGENT_FIRST_2026_12_05.md §4.
//!
//! A host step runs only when all of these hold, looked at when the step runs: the run was not called by another drone;
//! the saved drone still has this step, unchanged; nothing outside this computer starts the drone; no container agent
//! can write a folder the command is run from or names; and the person's countdown let this graph run with this command,
//! this working folder and these files.
//!
//! **What is checked and what is not.** The command line, the working folder's real path, the program and every argument
//! that names a file are what was let run: a change to any of them asks again. What the program reads by itself (a
//! project file, an imported module, a git hook, a file named inside an argument such as `--config=x` or `@file`) is
//! not hashed.
//!
//!   * `command`  required: the program, by its full path, then its arguments. No `{{reference}}` anywhere: what the
//!                person is shown is what runs.
//!   * `cwd`      required, a folder by its full path.
//!   * `ok_exit_codes`, `timeout_seconds`  as for a container step.
//!
//! `env`, `secrets`, `mounts`, `pin` and `image` are refused: a host step has none of them. The files are hashed when
//! the person is asked, when the countdown ends and when the step runs. The child gets a small environment, not
//! AgentMux's own.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt as _};

use agentmux_common::win32::NoWindow as _;

use crate::backend::container::mounts::writable::agent_folders;
use crate::backend::container::oneshot::{OneShotOutcome, OUTPUT_CAP};
use crate::backend::fs_ops::container_folders::{overlap, written_by_a_container_agent};
use crate::drone::access::DroneAccessStore;
use crate::drone::data_flow::ExecutionScope;
use crate::drone::storage::DroneStore;
use crate::drone::types::{DroneDefinition, DroneGraph, DroneTrigger, FlowNode};
use crate::drone::versions::{graph_hash, DroneVersionStore};
use crate::server::AppState;

/// What a container agent is told.
pub(crate) const NOT_FOR_A_CONTAINER_AGENT: &str =
    "a container agent can't make or start a step that runs on the host; use container mode, or ask a native agent or the person";
/// What anyone is told about a drone that something outside this computer starts.
pub(crate) const NOT_FROM_OUTSIDE: &str = "a drone with a step on this computer can't also be started by an outside event or another computer";
/// What a step in a drone that another drone called is told.
pub(crate) const NOT_WHEN_CALLED: &str = "a step on this computer does not run in a drone that another drone called; fire that drone itself";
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
    // The command and folder read as they are written.
    if !agentmux_common::plain_label::is_plain(value) {
        return Err(format!("run block: {what} has a character that can't be seen or changes how the line reads (a control, direction or zero-width character)"));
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

/// The folders the command is run from and reads by name: the working folder, each named folder, and the folder of the
/// program and of each named file, as it is named and as it resolves.
fn folders_used(spec: &HostSpec) -> Vec<PathBuf> {
    let cwd = PathBuf::from(&spec.cwd);
    let mut used = vec![cwd.clone()];
    for item in &spec.command {
        let path = cwd.join(item);
        if path.is_dir() {
            used.push(path);
        } else if path.is_file() {
            used.extend(path.parent().map(Path::to_path_buf));
            used.extend(std::fs::canonicalize(&path).ok().and_then(|real| real.parent().map(Path::to_path_buf)));
        }
    }
    used
}

/// Every graph a step can run from, each with the name of a saved drone that reaches it: the saved drones, and each
/// version one of those calls, however far down.
fn graphs_that_can_run(state: &AppState) -> Result<Vec<(String, DroneGraph)>, String> {
    let unreadable = |e: crate::backend::storage::error::StoreError| format!("the drones can't be read: {e}");
    let drones = state.id_store.drone_list().map_err(unreadable)?;
    let mut graphs: Vec<(String, DroneGraph)> = drones.into_iter().map(|d| (d.name, d.graph)).collect();
    let mut seen = std::collections::HashSet::new();
    let mut next = 0;
    while next < graphs.len() {
        let (name, graph) = &graphs[next];
        let name = name.clone();
        let pinned: Vec<(String, i64)> = graph
            .nodes
            .iter()
            .filter_map(|n| Some((n.data.get("drone")?.as_str()?.trim().to_string(), n.data.get("version")?.as_i64()?)))
            .collect();
        next += 1;
        for (id, version) in pinned {
            if !seen.insert((id.clone(), version)) {
                continue;
            }
            // A version that isn't there runs nothing.
            if let Some(v) = state.id_store.version_get(&id, version).map_err(unreadable)? {
                graphs.push((name.clone(), v.graph));
            }
        }
    }
    Ok(graphs)
}

/// The folders written from inside a container, each with who writes it: a container agent's workspace and writable
/// volumes, and what a container Run step of a graph in [`graphs_that_can_run`] mounts with `write: true`.
fn written_in_containers(state: &AppState) -> Result<Vec<(PathBuf, String)>, String> {
    let mut writable = Vec::new();
    let agents = state.mstore.agent_def_list().map_err(|e| format!("the agents can't be read: {e}"))?;
    for def in agents.iter().filter(|d| d.runtime().is_container()) {
        let workspace = crate::backend::folder_overlap::open_folder(def);
        let folders = agent_folders(&workspace.to_string_lossy(), &def.container_volumes);
        writable.extend(folders.into_iter().filter(|f| f.writable).map(|f| (f.host, format!("the container agent {}", def.name))));
    }
    for (name, graph) in graphs_that_can_run(state)? {
        for node in graph.nodes.iter().filter(|n| n.data.get("kind").and_then(Value::as_str) == Some("run") && !is_host(n)) {
            // A step that is not set rightly runs nothing.
            let mounts = super::run_mounts::parse(node.data.get("mounts")).unwrap_or_default();
            writable.extend(mounts.into_iter().filter(|m| m.write).map(|m| (PathBuf::from(m.path), format!("a container step of the drone {name:?}"))));
        }
    }
    Ok(writable)
}

/// Refused when a folder the command uses is, holds or is inside one that is written from inside a container. Real paths
/// are compared.
pub(crate) fn refuse_container_writable(state: &AppState, spec: &HostSpec) -> Result<(), String> {
    let writable = written_in_containers(state)?;
    for folder in folders_used(spec) {
        let who = writable.iter().find(|(w, _)| overlap(&folder, w)).map(|(_, who)| who.as_str());
        if let Some(who) = who.or_else(|| written_by_a_container_agent(&folder).then_some("a container agent")) {
            return Err(format!("{} can be written by {who}, so a step on this computer can't use it", folder.display()));
        }
    }
    Ok(())
}

/// One thing on the disk that a step's say-so covers: the working folder, or a file the command names.
pub(crate) struct FilePart {
    /// `cwd`, or the argument's place in `command`.
    slot: String,
    /// What the person is told it is.
    name: String,
    /// What it adds to [`files_digest`].
    line: String,
}

fn hex_of(bytes: impl AsRef<[u8]>) -> String {
    Sha256::digest(bytes.as_ref()).iter().map(|b| format!("{b:02x}")).collect()
}

/// The working folder's real path, the program and every argument that names a file, as they are on the disk now.
pub(crate) fn file_parts(spec: &HostSpec) -> Result<Vec<FilePart>, String> {
    let cwd = PathBuf::from(&spec.cwd);
    if !cwd.is_dir() {
        return Err(format!("run block: `cwd` {} is not a folder", spec.cwd));
    }
    let real_cwd = std::fs::canonicalize(&cwd).map_err(|e| format!("run block: `cwd` {}: {e}", spec.cwd))?;
    let mut parts = vec![FilePart { slot: "cwd".to_string(), name: folder_name(spec), line: format!("cwd\0{}\n", real_cwd.display()) }];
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
        let line = format!("{i}\0{}\0{}\n", real.display(), hash_file(&real)?);
        parts.push(FilePart { slot: i.to_string(), name: path.display().to_string(), line });
    }
    Ok(parts)
}

fn folder_name(spec: &HostSpec) -> String {
    format!("the folder {}", spec.cwd)
}

/// One digest of all of `parts`.
pub(crate) fn digest_of(parts: &[FilePart]) -> String {
    hex_of(parts.iter().map(|p| p.line.as_str()).collect::<String>())
}

/// [`digest_of`] the step's [`file_parts`].
pub(crate) fn files_digest(spec: &HostSpec) -> Result<String, String> {
    file_parts(spec).map(|parts| digest_of(&parts))
}

/// `parts` as they are kept with a say-so, each on its own, so a later difference can be named.
pub(crate) fn record_of(parts: &[FilePart]) -> String {
    parts.iter().map(|p| format!("{}={}", p.slot, hex_of(&p.line))).collect::<Vec<_>>().join(";")
}

/// What differs between `before`, a [`record_of`] the same step, and `parts`: a changed or new file, and one that is gone.
pub(crate) fn changed_since(before: &str, spec: &HostSpec, parts: &[FilePart]) -> Vec<String> {
    let before: std::collections::HashMap<&str, &str> = before.split(';').filter_map(|p| p.split_once('=')).collect();
    let changed = parts.iter().filter(|p| before.get(p.slot.as_str()) != Some(&hex_of(&p.line).as_str())).map(|p| p.name.clone());
    let gone = (0..spec.command.len())
        .map(|i| (i.to_string(), i))
        .filter(|(slot, _)| before.contains_key(slot.as_str()) && !parts.iter().any(|p| &p.slot == slot))
        .map(|(_, i)| PathBuf::from(&spec.cwd).join(&spec.command[i]).display().to_string());
    changed.chain(gone).collect()
}

/// What the person's say-so is kept under: the graph, the step and its files.
pub(crate) fn allowance_key(graph_hash: &str, node_id: &str, files: &str) -> String {
    format!("{graph_hash}:{node_id}:{files}")
}

/// Whether something outside this computer starts the drone. A schedule and a person's own start are inside; any
/// other trigger that is on counts as outside.
pub(crate) fn started_from_outside(drone: &DroneDefinition) -> bool {
    starts_outside(drone.triggers())
}

/// [`started_from_outside`] for a list of triggers.
pub(crate) fn starts_outside(triggers: &[DroneTrigger]) -> bool {
    triggers.iter().any(|t| t.enabled && !matches!(t.kind.as_str(), "cron" | "every" | "once" | "manual"))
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
    refuse_container_writable(state, &spec).map_err(|e| format!("run block: {e}"))?;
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
pub(crate) async fn run(node: &FlowNode, scope: &ExecutionScope) -> Result<Value, String> {
    // A step on this computer runs only in a drone's own run.
    if scope.called {
        return Err(format!("run block: {NOT_WHEN_CALLED}"));
    }
    let state = crate::drone::host::state()?;
    let spec = gate(state, &scope.drone_id, node)?;
    let outcome = spawn(&spec).await?;
    super::run::outcome_of(&outcome, &spec.ok_exit_codes)
}

#[cfg(test)]
#[path = "run_host_tests.rs"]
mod tests;
