// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Run block: runs a fixed command line in a container
//! (docs/specs/SPEC_DRONE_GENERAL_AUTOMATION_2026_11_11.md §3.6).
//!
//! Block config (`node.data`):
//!   * `command`  required, a list of strings: the program and its arguments. It is an argv, run
//!                directly, never through a shell: no pipes, no expansion.
//!   * `env`      optional, an object of environment variables.
//!   * `secrets`  optional, an object of environment variable names and Vault entries (`{ "DEPLOY_TOKEN": "api-key-deploy" }`).
//!                The value is put in that variable of the container when the command starts, and nowhere else. The person is asked
//!                the first time ("Always" is a grant for this drone, this entry and this program).
//!   * `mounts`   optional, up to 4 host folders: `[{ "path": "/srv/repo", "to": "/work", "write": false }]`. The folder is in the
//!                container at `to`, read-only unless `write` is `true`; nothing else of the host is. Not the home folder, AgentMux's
//!                own data, a system folder or a credential folder (`run_mounts`). A step that writes is listed with the graph's
//!                writes outside AgentMux, which is what the person sees when they turn the drone on.
//!   * `pin`      optional, up to 8 files inside the `mounts` that must be exactly what the step was written against:
//!                `[{ "path": "/work/build.sh", "sha256": "<64 lowercase hex>" }]`. The file is read once, hashed, and a private
//!                read-only copy of those same bytes is what the container is given in its place (`run_pin`); a different file
//!                stops the step before it starts.
//!   * `cwd`      optional, a directory inside the container.
//!   * `image`    optional, the container image; this AgentMux's base image when absent.
//!   * `where`    `"container"` (the default) or `"host"`: a step on this computer, which has its own, narrower settings
//!                and runs only once the person has let that exact command run (`run_host`).
//!   * `ok_exit_codes`  optional, the exit codes that are not a failure (`[0]` when absent).
//!   * `timeout_seconds`  how long it may run: 5 minutes when absent, at most 60 minutes.
//!
//! **The command line is never built from outside text.** Every `{{reference}}` in `command`, `env`
//! and `cwd` must read a clean value (written in the graph, or a number or id made of it); one that
//! reads text from outside the drone (an event, a web response, an agent's answer, or a number
//! worked out from one) is refused when the block runs.
//!
//! **A secret is only ever in `env`, never in argv** (argv is visible to other processes). Its value is never in the graph,
//! the run's state, a checkpoint, the Jobs row or the Vault's Activity (which name the entry). The output has the value
//! taken out before it is cut and before anything keeps it, but **that hides accidental prints and nothing more**: a command can encode a value
//! past any filter. What protects the value is the grant: the entries the step names, for that one run.
//!
//! The container has no network, no host folders but the `mounts`, a read-only root, no capabilities and limits on
//! memory, processes and CPU (`backend::container::oneshot`). Network hosts are not supported yet: a block that
//! asks for them is refused, so none is given by mistake.
//!
//! Output: `{ "exit_code", "stdout", "stderr", "duration_ms", "truncated" }`, with stdout and
//! stderr cut at 64 KB. All of it is outside text (the block's output is tainted). An exit code
//! that is not in `ok_exit_codes` fails the block.

use serde_json::{json, Value};

use crate::backend::container::image::{resolve_container_image, DEFAULT_AGENT_IMAGE};
use crate::backend::container::oneshot::{OneShot, OneShotOutcome, OUTPUT_CAP};
use crate::backend::vault::scrub::Scrubber;
use crate::drone::data_flow::ExecutionScope;
use crate::drone::types::FlowNode;

use super::run_mounts::{self, MountSpec};
use super::run_pin::{self, PinSpec};

/// The longest a Run block may be given, in seconds.
pub const MAX_TIMEOUT_SECONDS: u64 = 3_600;
/// How much of stderr is put in the error of a block that failed.
const ERROR_TAIL_CHARS: usize = 300;
/// What a block asking for these gets, until they are supported.
const NOT_YET: [&str; 3] = ["hosts", "network", "stdin"];
/// The most Vault entries one step may be given.
const MAX_SECRETS: usize = 8;

/// A command, with its references still to fill in.
#[derive(Debug, PartialEq)]
pub(crate) struct RunSpec {
    pub image: Option<String>,
    pub command: Vec<String>,
    pub env: Vec<(String, String)>,
    /// Environment variable names and the Vault entries they are filled from.
    pub secrets: Vec<(String, String)>,
    /// The host folders it is given, as written (looked at on the disk when it runs).
    pub mounts: Vec<MountSpec>,
    /// The files that must be the bytes they were pinned to.
    pub pins: Vec<PinSpec>,
    pub cwd: Option<String>,
    pub ok_exit_codes: Vec<i64>,
}

/// An environment variable name.
fn env_name_ok(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !name.starts_with(|c: char| c.is_ascii_digit())
}

/// The block's settings, as written. Pure: nothing is filled in or run.
pub(crate) fn parse(node: &FlowNode) -> Result<RunSpec, String> {
    let data = &node.data;
    for key in NOT_YET {
        if data.get(key).is_some_and(|v| !v.is_null()) {
            return Err(format!("run block: `{key}` is not supported yet: the command runs with no network and no input"));
        }
    }
    match data.get("where").and_then(Value::as_str).map(str::trim) {
        None | Some("") | Some("container") => {}
        // A step on this computer is `run_host`'s: never composed for a container.
        Some("host") => return Err("run block: a step on this computer is not a container step".to_string()),
        Some(other) => return Err(format!("run block: `where` is `container` or `host`, not `{other}`")),
    }
    let command: Vec<String> = data
        .get("command")
        .and_then(Value::as_array)
        .ok_or("run block: `command` must be a list, the program and then its arguments")?
        .iter()
        .map(|a| a.as_str().map(str::to_string).ok_or("run block: every item of `command` must be text"))
        .collect::<Result<_, _>>()?;
    if command.first().map_or(true, |program| program.trim().is_empty()) {
        return Err("run block: `command` needs a program as its first item".to_string());
    }
    let env = match data.get("env") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Object(map)) => map
            .iter()
            .map(|(k, v)| {
                match (env_name_ok(k), v.as_str()) {
                    (true, Some(text)) => Ok((k.clone(), text.to_string())),
                    (false, _) => Err(format!("run block: `{k}` is not a name an environment variable can have")),
                    (_, None) => Err(format!("run block: `env.{k}` must be text")),
                }
            })
            .collect::<Result<_, _>>()?,
        Some(_) => return Err("run block: `env` must be an object of names and text".to_string()),
    };
    let secrets = match data.get("secrets") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Object(map)) if map.len() > MAX_SECRETS => return Err(format!("run block: `secrets` names at most {MAX_SECRETS} entries")),
        Some(Value::Object(map)) => map
            .iter()
            .map(|(name, entry)| {
                if !env_name_ok(name) {
                    return Err(format!("run block: `{name}` is not a name an environment variable can have"));
                }
                if env.iter().any(|(k, _)| k == name) {
                    return Err(format!("run block: `{name}` is in both `env` and `secrets`"));
                }
                let entry = entry.as_str().ok_or_else(|| format!("run block: `secrets.{name}` must be the id of a Vault entry"))?;
                crate::server::drone_vault::entry_text_ok(entry).map(|e| (name.clone(), e.to_string())).map_err(|e| format!("run block: `secrets.{name}`: {e}"))
            })
            .collect::<Result<_, _>>()?,
        Some(_) => return Err("run block: `secrets` must be an object of variable names and Vault entries".to_string()),
    };
    let mounts = run_mounts::parse(data.get("mounts"))?;
    let pins = run_pin::parse(data.get("pin"), &mounts)?;
    let cwd = match data.get("cwd") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.trim().is_empty() => None,
        Some(Value::String(s)) => Some(s.trim().to_string()),
        Some(_) => return Err("run block: `cwd` must be text".to_string()),
    };
    let image = match data.get("image") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.trim().is_empty() => None,
        Some(Value::String(s)) if s.contains("{{") => return Err("run block: `image` must be written in the graph, not a {{reference}}".to_string()),
        Some(Value::String(s)) => Some(s.trim().to_string()),
        Some(_) => return Err("run block: `image` must be text".to_string()),
    };
    let ok_exit_codes = match data.get("ok_exit_codes") {
        None | Some(Value::Null) => vec![0],
        Some(Value::Array(items)) if !items.is_empty() => {
            items.iter().map(|c| c.as_i64().ok_or("run block: `ok_exit_codes` must be a list of whole numbers")).collect::<Result<_, _>>()?
        }
        Some(_) => return Err("run block: `ok_exit_codes` must be a list of whole numbers".to_string()),
    };
    if let Some(secs) = data.get("timeout_seconds").and_then(Value::as_u64) {
        if secs > MAX_TIMEOUT_SECONDS {
            return Err(format!("run block: `timeout_seconds` is at most {MAX_TIMEOUT_SECONDS} (60 minutes)"));
        }
    }
    Ok(RunSpec { image, command, env, secrets, mounts, pins, cwd, ok_exit_codes })
}

/// The block is set rightly. Called when a graph is checked.
pub fn check(node: &FlowNode) -> Result<(), String> {
    if super::run_host::is_host(node) {
        return super::run_host::parse(node).map(|_| ());
    }
    parse(node).map(|_| ())
}

/// What to run, with every reference filled in; refused when one reads outside text.
pub(crate) fn compose(node: &FlowNode, scope: &ExecutionScope) -> Result<(OneShot, Vec<i64>), String> {
    let spec = parse(node)?;
    let clean = |what: String, template: &str| -> Result<String, String> {
        let (tainted, derived) = scope.bits_of(template);
        if tainted || derived {
            let why = if tainted { "text from outside the drone" } else { "a value worked out from text from outside the drone" };
            return Err(format!("run block: {what} reads {why}; a command line is never built from outside text"));
        }
        Ok(scope.resolve(template))
    };
    let mut argv = Vec::with_capacity(spec.command.len());
    for (i, arg) in spec.command.iter().enumerate() {
        argv.push(clean(format!("`command[{i}]`"), arg)?);
    }
    if argv[0].trim().is_empty() {
        return Err("run block: the program is empty once its references are filled in".to_string());
    }
    let mut env = Vec::with_capacity(spec.env.len());
    for (name, value) in &spec.env {
        env.push((name.clone(), clean(format!("`env.{name}`"), value)?));
    }
    let cwd = spec.cwd.as_deref().map(|c| clean("`cwd`".to_string(), c)).transpose()?;
    let image = spec.image.unwrap_or_else(|| resolve_container_image(DEFAULT_AGENT_IMAGE));
    // The folders are looked at on the disk when the step runs (`run`), not when it is composed.
    Ok((OneShot { image, argv, env, cwd, mounts: Vec::new() }, spec.ok_exit_codes))
}

pub async fn run(node: &FlowNode, scope: &ExecutionScope) -> Result<Value, String> {
    if super::run_host::is_host(node) {
        return super::run_host::run(node, &scope.drone_id).await;
    }
    let (mut one, ok_codes) = compose(node, scope)?;
    let state = crate::drone::host::state()?;
    let spec = parse(node)?;
    run_mounts::check_run_author(state, &scope.drone_id, node, &spec.mounts).map_err(|e| format!("run block: {e}"))?;
    one.mounts = run_mounts::resolve(&spec.mounts)?;
    // Each pinned file is read once and checked; the container is given the checked bytes, not the live file. Kept until the step ends.
    let pinned = run_pin::apply(&spec.pins, &spec.mounts, &one.mounts)?;
    one.mounts.extend(pinned.mounts.iter().cloned());
    // The values are read now, for this one run, after the person has said yes (or an "Always" covers it).
    let (secrets, scrubber) = secrets_for(&state, node, scope, &one.argv[0]).await?;
    one.env.extend(secrets);
    let manager = state.container_manager.get_or_explain().await.map_err(|e| format!("run block: {e}"))?;
    // Read past the limit by the longest thing looked for, so a value at the limit is whole when it is looked for.
    let keep = OUTPUT_CAP + scrubber.as_ref().map_or(0, Scrubber::longest);
    let mut outcome = manager.run_oneshot_keeping(&one, keep).await.map_err(|e| format!("run block: {e}"))?;
    if let Some(scrubber) = scrubber {
        hide(&mut outcome, &scrubber);
    }
    outcome_of(&outcome, &ok_codes)
}

/// The step's Vault values as environment variables, and what takes them out of its output.
async fn secrets_for(
    state: &crate::server::AppState,
    node: &FlowNode,
    scope: &ExecutionScope,
    program: &str,
) -> Result<(Vec<(String, String)>, Option<Scrubber>), String> {
    let wanted = parse(node)?.secrets;
    if wanted.is_empty() {
        return Ok((Vec::new(), None));
    }
    let asking = if scope.never_ask { crate::server::drone_vault::Asking::Never } else { crate::server::drone_vault::Asking::Person };
    let (mut env, mut keep) = (Vec::with_capacity(wanted.len()), Vec::with_capacity(wanted.len()));
    for (name, entry) in &wanted {
        let got = crate::server::drone_vault::resolve_for_command(state, &scope.drone_id, entry, program, asking).await.map_err(|e| format!("run block: {e}"))?;
        keep.push((entry.clone(), got.value.to_string()));
        env.push((name.clone(), got.value.to_string()));
    }
    Ok((env, Some(Scrubber::new(&keep))))
}

/// The output as the step keeps it: the Vault values taken out, then cut to [`OUTPUT_CAP`]. This hides what a command
/// prints by accident; it does not make a leak impossible (see the module comment).
fn hide(outcome: &mut OneShotOutcome, scrubber: &Scrubber) {
    for text in [&mut outcome.stdout, &mut outcome.stderr] {
        let (kept, cut) = scrubber.scrub_to(text, OUTPUT_CAP);
        *text = kept;
        outcome.truncated |= cut;
    }
}

/// What the command came to, as the block's output; a code that is not an ok one fails the block.
pub(crate) fn outcome_of(done: &OneShotOutcome, ok_codes: &[i64]) -> Result<Value, String> {
    if !ok_codes.contains(&done.exit_code) {
        let tail = tail_line(&done.stderr);
        return Err(if tail.is_empty() { format!("run block: the command exited with code {}", done.exit_code) } else { format!("run block: the command exited with code {}: {tail}", done.exit_code) });
    }
    Ok(json!({
        "exit_code": done.exit_code,
        "stdout": done.stdout,
        "stderr": done.stderr,
        "duration_ms": done.duration_ms,
        "truncated": done.truncated,
    }))
}

/// The end of `text` on one line.
fn tail_line(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let count = flat.chars().count();
    if count <= ERROR_TAIL_CHARS {
        return flat;
    }
    let tail: String = flat.chars().skip(count - ERROR_TAIL_CHARS).collect();
    format!("…{tail}")
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
