// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent runs a drone that needs the person's say: the `drone_fire` sensitive operation
//! (`docs/specs/SPEC_DRONE_AGENT_FIRST_2026_12_05.md` §4). Two cases: a drone it did not make and was not given, and the
//! first run, by the agent that made it or was given it, of a graph that reaches outside AgentMux (it writes there, reads a
//! Vault credential, runs a command or calls another drone). The request says what it is, who asked, which drone, what its
//! graph can do, whether it reaches outside, what payload goes in and which graph; the super agent reviews it and the person
//! can stop it in the countdown. When the countdown ends unstopped the run starts, recorded as the agent that asked, on the
//! graph the person was shown: a drone edited since is not run. The person's countdown is also what lets that agent run that
//! graph again without asking.
//!
//! Three guards keep the notices from becoming noise: an agent has at most two of them waiting, a graph the person stopped
//! is not asked about again by the same agent (by its uid, not its name) for 24 hours, and every stop is recorded against the agent.
//!
//! The payload is not a fact (a banner line is short), so it waits here by the request's id, with the graph's hash.
//! It is kept in memory, as the requests are: after a restart the request is gone too.

use std::collections::{BTreeMap, HashMap};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::backend::job_templates::graph;
use crate::backend::sensitive_ops::VALUE_MAX;
use crate::backend::sensitive_requests::{registry, Request};
use crate::drone::access::DroneAccessStore;
use crate::drone::storage::DroneStore;
use crate::drone::types::DroneDefinition;
use crate::drone::versions::graph_hash;
use crate::server::AppState;

/// How long a payload waits for its request: longer than the longest countdown and its review.
const HOLD: Duration = Duration::from_secs(30 * 60);
/// The most payloads held at once. A request that is never decided ends (`prune` in the registry); this is the
/// same bound, so a flood of fires cannot fill memory with payloads of 64 KB.
const MAX_HELD: usize = 64;

/// Why the person is asked: the agent does not own the drone, or it is the first run of a graph that reaches outside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum What {
    FirstRun,
    FireNotYours,
    ChangeNotYours,
}

/// A change to a drone the agent does not own, kept with the request until the countdown ends.
#[derive(Clone, Debug)]
pub(crate) enum Change {
    /// The drone as the agent proposes it.
    Update(Box<DroneDefinition>),
    Delete,
}

impl What {
    fn fact(self) -> &'static str {
        match self {
            What::FirstRun => "first run of a graph that reaches outside AgentMux",
            What::FireNotYours => "fire of a drone the agent does not own",
            What::ChangeNotYours => "change of a drone the agent does not own",
        }
    }
}

/// How many of these notices one agent has waiting at once.
const MAX_PENDING: usize = 2;
/// How long a graph the person stopped is not asked about again by the same agent.
const STOPPED_FOR_MS: i64 = 24 * 60 * 60 * 1000;

/// What the person stopped, by the agent's uid, drone and graph, and when. In memory, as the requests are.
static STOPPED: LazyLock<Mutex<HashMap<(String, String, String), i64>>> = LazyLock::new(Mutex::default);

fn stopped() -> std::sync::MutexGuard<'static, HashMap<(String, String, String), i64>> {
    STOPPED.lock().unwrap_or_else(|e| e.into_inner())
}

/// The first 16 characters of a graph's hash: what a request names the graph by.
fn graph_fact(hash: &str) -> String {
    hash.chars().take(16).collect()
}

/// The person stopped this request in its countdown: remember it against the agent, so the same graph is not asked about again
/// for 24 hours, and say so in the log.
pub(crate) fn note_stopped(request: &Request) {
    let (Some(drone), Some(graph)) = (request.facts.get("drone"), request.facts.get("graph")) else { return };
    tracing::warn!(agent = %request.requester_slug, drone = %drone, "the person stopped an agent's drone run");
    stopped().insert((request.requester_uid.clone(), drone.clone(), graph.clone()), agentmux_common::time::now_ms());
}

/// Whether the agent may ask now: not with two waiting already, and not for a graph the person stopped in the last 24 hours.
fn may_ask(uid: &str, drone: &str, graph: &str, now_ms: i64) -> Result<(), String> {
    let waiting = registry().list(uid, false).iter().filter(|r| r.op == "drone_fire" && r.requester_uid == uid && r.status.is_open()).count();
    if waiting >= MAX_PENDING {
        return Err(format!("LIMIT: {MAX_PENDING} of your drone runs are waiting for the person; wait for one to be decided"));
    }
    let mut all = stopped();
    all.retain(|_, at| now_ms - *at < STOPPED_FOR_MS);
    if all.contains_key(&(uid.to_string(), drone.to_string(), graph.to_string())) {
        return Err("FORBIDDEN: the person stopped this graph of this drone less than 24 hours ago; change the drone, or ask the person".to_string());
    }
    Ok(())
}

struct Held {
    drone_id: String,
    graph_hash: String,
    /// Each step on this computer with its files, as they were when the person was asked.
    host: Vec<crate::server::drone_host_run::StepFiles>,
    input: Value,
    /// For a change: what to do, and the revision the agent saw (the change is not made over another one).
    change: Option<(Change, String)>,
    at: std::time::Instant,
}

static HELD: LazyLock<Mutex<HashMap<String, Held>>> = LazyLock::new(Mutex::default);

fn held() -> std::sync::MutexGuard<'static, HashMap<String, Held>> {
    HELD.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the banner says the drone can do: its steps by kind and, when any of them starts an agent, how many (each one spends).
pub(crate) fn can_do(drone: &DroneDefinition) -> String {
    let summary = graph::summarize(&drone.graph);
    let steps = if summary.nodes == 1 { "1 step".to_string() } else { format!("{} steps", summary.nodes) };
    let agents = match summary.agents {
        0 => String::new(),
        1 => "; 1 starts an agent, which spends".to_string(),
        n => format!("; {n} start an agent, which spends"),
    };
    format!("{steps}: {}{agents}", crate::server::drone_agent::kinds(drone).join(", "))
}

fn payload_fact(input: &Value) -> String {
    if input.is_null() {
        return "none".to_string();
    }
    let text = input.to_string();
    let digest = Sha256::digest(text.as_bytes());
    // All of it: requests with the same facts are joined, and a few bytes can be the same for two payloads.
    format!("{} bytes, sha256 {}", text.len(), digest.iter().map(|b| format!("{b:02x}")).collect::<String>())
}

/// The calls the graph makes to an outside host, as the banner shows them: each API node by method and place, the ones that
/// change something first (a read sends the request's own address and any key to that host too). Three are named; the rest are counted.
fn outside_calls(drone: &DroneDefinition) -> String {
    let mut calls: Vec<(bool, String)> = Vec::new();
    for n in drone.graph.nodes.iter().filter(|n| n.data.get("kind").and_then(Value::as_str) == Some("api")) {
        let method = n.data.get("method").and_then(Value::as_str).unwrap_or("GET").to_ascii_uppercase();
        let url = n.data.get("url").and_then(Value::as_str).unwrap_or("");
        let call = (method != "GET" && method != "HEAD", format!("{method} {}", url.split('?').next().unwrap_or(url)));
        if !calls.contains(&call) {
            calls.push(call);
        }
    }
    calls.sort_by_key(|(writes, _)| !*writes);
    if calls.is_empty() {
        return String::new();
    }
    let shown: Vec<&str> = calls.iter().take(3).map(|(_, c)| c.as_str()).collect();
    let more = calls.len().saturating_sub(3);
    format!("; calls: {}{}", shown.join(", "), if more > 0 { format!(" +{more} more") } else { String::new() })
}

/// File the request for `slug` (whose uid is `uid`) to run `drone` with `input`, and keep the payload for it.
pub(crate) async fn ask(state: &AppState, who: (&str, &str), drone: &DroneDefinition, input: Value, what: What) -> Result<Value, String> {
    let hash = graph_hash(&drone.graph);
    let can_do = fit(&format!("{}{}", can_do(drone), outside_calls(drone)));
    // A step on this computer is shown whole, and what it runs is noted as it is now.
    let commands = crate::server::drone_host_run::notice(drone)?;
    let host = crate::server::drone_host_run::files_now(drone).map_err(|e| format!("INVALID_ARG: {e}"))?;
    let reaches = commands.unwrap_or_else(|| reaches_of(drone));
    // A graph let run before is asked about again when a file of it differs: the card says which.
    let changed = match what {
        What::FirstRun => crate::server::drone_host_run::changed_since_let_run(state, drone),
        _ => Vec::new(),
    };
    let held = Held { drone_id: drone.id.clone(), graph_hash: hash.clone(), host, input: input.clone(), change: None, at: std::time::Instant::now() };
    file(state, who, drone, (what, can_do, payload_fact(&input), graph_fact(&hash), reaches), &changed, held).await
}

/// Whether running `drone` reaches outside AgentMux, and why, as the notice says it.
fn reaches_of(drone: &DroneDefinition) -> String {
    match crate::server::drone_agent::why_not_fireable(drone) {
        Some(why) => fit(&format!("outside AgentMux: {why}")),
        None => "only inside AgentMux".to_string(),
    }
}

/// File the request for `slug` to make `change` to `drone`, which it does not own: `summary` says who made it and what differs,
/// `proposed` is the drone as it would be after (the drone itself for a delete) and `base_revision` the revision the agent saw.
pub(crate) async fn ask_change(
    state: &AppState,
    who: (&str, &str),
    drone: &DroneDefinition,
    (change, summary): (Change, String),
    base_revision: &str,
    proposed_revision: &str,
) -> Result<Value, String> {
    let proposed = match &change {
        Change::Update(next) => &**next,
        Change::Delete => drone,
    };
    let can_do = fit(&format!("{summary}; the graph after: {}{}", can_do(proposed), outside_calls(proposed)));
    let graph = match &change {
        Change::Update(_) => graph_fact(proposed_revision),
        Change::Delete => format!("delete {}", graph_fact(base_revision)),
    };
    let held = Held {
        drone_id: drone.id.clone(),
        graph_hash: graph_hash(&drone.graph),
        host: Vec::new(),
        input: Value::Null,
        change: Some((change.clone(), base_revision.to_string())),
        at: std::time::Instant::now(),
    };
    // What a change can do outside is what the graph after it can do; a delete reaches nothing.
    let reaches = match &change {
        Change::Update(next) => reaches_of(next),
        Change::Delete => "only inside AgentMux".to_string(),
    };
    file(state, who, drone, (What::ChangeNotYours, can_do, "none".to_string(), graph, reaches), &[], held).await
}

/// The request itself: the facts, the held entry, the limits.
async fn file(state: &AppState, (uid, slug): (&str, &str), drone: &DroneDefinition, (what, can_do, payload, graph, reaches): (What, String, String, String, String), changed: &[String], entry: Held) -> Result<Value, String> {
    let drone_text = drone_fact(drone);
    may_ask(uid, &drone_text, &graph, agentmux_common::time::now_ms())?;
    let why_asked = if changed.is_empty() {
        what.fact().to_string()
    } else {
        fit(&format!("run again, because a file changed since it was last let run: {}", changed.join(", ")))
    };
    let facts = BTreeMap::from([
        ("what".to_string(), why_asked),
        ("drone".to_string(), drone_text),
        ("can_do".to_string(), can_do),
        ("reaches".to_string(), reaches),
        ("payload".to_string(), payload),
        ("graph".to_string(), graph),
    ]);
    let filed = crate::server::sensitive_handlers::file_request(state, uid, slug, "drone_fire", &facts, &format!("{} the drone {}", if what == What::ChangeNotYours { "change" } else { "run" }, drone.name)).await?;
    let id = filed.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
    if !id.is_empty() && filed.get("joined") != Some(&json!(true)) && !hold(&id, entry) {
        // Without its payload the request could only fail at the end of the countdown: withdraw it now and say why.
        let _ = registry().cancel(&id, uid, agentmux_common::time::now_ms());
        return Err("LIMIT: too many drone requests are waiting for an answer; try again when one has been decided".to_string());
    }
    let why = match what {
        What::FirstRun if !changed.is_empty() => "A file a step runs changed since the person last let it run, so the person is asked again",
        What::FirstRun => "This is the first run of this graph, and it reaches outside AgentMux, so the person is asked first",
        What::FireNotYours => "You don't own this drone and weren't given it, so the person is asked first",
        What::ChangeNotYours => "You don't own this drone and weren't given it, so the person is asked before your change is saved",
    };
    let after = match what {
        What::ChangeNotYours => "It is made when the countdown ends unless it is stopped, recorded as you, and only if the drone is still as you read it; you are told. A changed graph asks again before its first run",
        _ => "It runs when the countdown ends unless it is stopped, recorded as you; you are told. After the person lets this graph run, you run the same graph (the same hash) without asking; a change to the drone asks again",
    };
    Ok(json!({
        "asked": true,
        "request_id": id,
        "drone_id": drone.id,
        "note": format!("{why}: the super agent reviews it and the person has a countdown to stop it. {after}.")
    }))
}

/// Keep the payload for `request_id`, after letting go of the payloads of requests that ended without running (cancelled,
/// denied, vetoed or expired) or waited too long. False when the room is full.
fn hold(request_id: &str, entry: Held) -> bool {
    let mut all = held();
    all.retain(|id, h| h.at.elapsed() < HOLD && registry().get(id).is_some_and(|r| r.status.is_open()));
    if all.len() >= MAX_HELD {
        return false;
    }
    all.insert(request_id.to_string(), entry);
    true
}

/// The drone as a fact: its name and its whole id. A long name is cut, never the id, so two drones are never one request.
fn drone_fact(drone: &DroneDefinition) -> String {
    let id = format!(" ({})", drone.id);
    let room = VALUE_MAX.saturating_sub(id.chars().count());
    let name = if drone.name.chars().count() <= room {
        drone.name.clone()
    } else {
        let mut cut: String = drone.name.chars().take(room.saturating_sub(1)).collect();
        cut.push('…');
        cut
    };
    format!("{name}{id}")
}

/// `text` cut to what a fact of a request may hold.
fn fit(text: &str) -> String {
    if text.chars().count() <= VALUE_MAX {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(VALUE_MAX - 1).collect();
    cut.push('…');
    cut
}

/// The runner: the countdown ended unvetoed.
pub(crate) async fn run_after_countdown(state: AppState, request: Request) -> Result<(), String> {
    let entry = held().remove(&request.id).ok_or("the payload for this request is gone (AgentMux restarted, or it waited too long); ask again")?;
    let drone = state
        .id_store
        .drone_get(&entry.drone_id)
        .map_err(|e| format!("drone: {e}"))?
        .ok_or("the drone was deleted while the request waited")?;
    if let Some((change, base)) = &entry.change {
        let done = crate::server::drone_agent::apply_change(&state, &request.requester_slug, &drone, base, change)?;
        crate::sagas::sensitive_window::tell_askers(&request, &format!("The person didn't stop it: {done}"));
        return Ok(());
    }
    if graph_hash(&drone.graph) != entry.graph_hash {
        return Err(format!("{:?} was edited while the request waited, so it is not what the person saw; ask again", drone.name));
    }
    if let Some(why) = crate::server::drone_agent::why_check_refuses(&state, &drone) {
        return Err(format!("the check refuses {:?} for a run an agent starts: {why}", drone.name));
    }
    if let Some(why) = crate::server::drone_agent::why_vault_refuses(&state, &drone, &request.requester_slug) {
        return Err(why);
    }
    if let Some(why) = crate::server::drone_host_run::refusal_for_start(&state, (&request.requester_uid, &request.requester_slug), &drone) {
        return Err(why);
    }
    if crate::server::drone_host_run::files_now(&drone)? != entry.host {
        return Err(format!("a program or script of {:?} changed while the request waited, so it is not what the person saw; ask again", drone.name));
    }
    // Before the run starts: the step looks for it when it runs.
    crate::server::drone_host_run::let_run(&state, &drone.id, &request.requester_uid, &entry.graph_hash, &entry.host, agentmux_common::time::now_ms())?;
    let run_id = crate::server::drone_handlers::start_agent_drone_run(&state, &drone, entry.input, &request.requester_uid).await?;
    // The person's countdown let this agent run this graph: the same graph runs again without asking.
    if crate::server::drone_agent::calls_a_drone(&drone) {
        // Its called drones are not in the graph the person saw: the next run asks again.
    } else if let Err(e) = state.id_store.approval_set(&drone.id, &request.requester_uid, &entry.graph_hash, agentmux_common::time::now_ms()) {
        tracing::warn!(drone_id = %drone.id, error = %e, "drone run: the person's say was not kept, so the next run asks again");
    }
    crate::sagas::sensitive_window::tell_askers(&request, &format!("The person didn't stop it: {:?} is running as your fire (run {run_id}). Read it with Drone runs.", drone.name));
    Ok(())
}

#[cfg(test)]
#[path = "drone_fire_tests.rs"]
mod tests;
