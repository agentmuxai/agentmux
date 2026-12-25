// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The routes of the `Drone` tool (`SPEC_DRONE_REAL_WORLD_JOBS_2026_11_11.md` §6.5): an agent lists the
//! drones on this computer, reads one, fires one with a payload, and reads its runs.
//!
//!   POST /api/v1/drone/{list,get,fire,runs,run,schema,validate,versions,templates,create,update,delete,cancel,resume,skip,rerun_step,replay}  { agent_id, drone_id?, input?, limit?, ... }
//!
//! `schema`, `validate`, `versions`, `templates` and `run` only read (`drone_agent_read.rs`); they store nothing,
//! start nothing and change no permission (docs/specs/SPEC_DRONE_AGENT_FIRST_2026_12_05.md, slice 1).
//! `create`, `update` and `delete` (`drone_agent_write.rs`) store a drone only when the check passes (slice 2); `cancel`, `resume`,
//! `skip`, `rerun_step` and `replay` (`drone_agent_control.rs`) steer a run (slice 3).
//!
//! The agent's token decides who acts; the body's `agent_id` must be a name that agent answers to. A
//! fired run is recorded in the ledger as that agent, never as the operator.
//!
//! What an agent may fire is narrower than what a person may run from the pane. The payload of a fire is
//! outside text (the run treats the whole trigger as tainted), so a drone that could turn that text into
//! a change outside AgentMux is refused here: one that writes outside (an API call that is not a read),
//! reads a Vault credential, runs a command, or calls another drone (what that one does is not in this
//! graph). Those a person runs from the Drone pane, where the person is the reader. This is the Rule of
//! Two with no Approval step to lean on yet; a drone with an Approval step will be allowed by a later change.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use super::caller::Caller;
use crate::backend::storage::drone_store::DroneStore;
use crate::drone::access::DroneAccessStore;
use crate::drone::versions::DroneVersionStore;
use super::drone_handlers::{list_drone_runs, list_drones, start_agent_drone_run, ListRunsReq, MAX_INPUT_BYTES};
use super::AppState;
use crate::backend::job_templates::graph;
use crate::drone::types::DroneDefinition;

#[path = "drone_agent_read.rs"]
mod read;
pub(crate) use read::cards;
#[path = "drone_agent_write.rs"]
mod write;
pub(crate) use write::CHANGING;
#[path = "drone_agent_control.rs"]
mod control;

/// The most runs `runs` returns, and how many it returns when `limit` is left out.
const MAX_RUNS: i64 = 50;
const DEFAULT_RUNS: i64 = 10;
/// How many runs a status filter reads before it keeps the ones that match.
const MAX_RUNS_READ: i64 = 200;
/// A run's output is cut to this many characters in an answer; the pane has all of it.
const OUTPUT_CHARS: usize = 2000;

pub(crate) async fn handle_drone(
    State(state): State<AppState>,
    caller: Option<axum::Extension<Caller>>,
    Path(action): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let forbid = |e: &str| (StatusCode::FORBIDDEN, Json(json!({ "error": e }))).into_response();
    let Some(uid) = caller.as_deref().and_then(Caller::uid).map(str::to_string) else {
        return forbid("FORBIDDEN: this acts for an agent, so the request must carry that agent's token");
    };
    let claimed = text(&body, "agent_id");
    let mstore = state.mstore.clone();
    let proven = {
        let uid = uid.clone();
        tokio::task::spawn_blocking(move || super::actor::proven_slug(&mstore, &uid, &claimed)).await.ok().flatten()
    };
    let Some(slug) = proven else {
        return forbid("FORBIDDEN: the token's agent doesn't answer to that agent_id");
    };
    match act(&state, (&uid, &slug), &action, &body).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => {
            let code = match e.split(':').next().unwrap_or("") {
                "INVALID_ARG" => StatusCode::BAD_REQUEST,
                "NOT_FOUND" => StatusCode::NOT_FOUND,
                "FORBIDDEN" => StatusCode::FORBIDDEN,
                _ => StatusCode::CONFLICT,
            };
            (code, Json(json!({ "error": e }))).into_response()
        }
    }
}

fn text(body: &Value, key: &str) -> String {
    body.get(key).and_then(Value::as_str).unwrap_or_default().trim().to_string()
}

/// `runs`: the drone's runs with each one's trigger/person/agent and whether output is withheld.
fn runs_answer(state: &AppState, who: &str, drone: &DroneDefinition, body: &Value) -> Result<Value, String> {
    let limit = body.get("limit").and_then(Value::as_i64).unwrap_or(DEFAULT_RUNS).clamp(1, MAX_RUNS);
    let status = text(body, "status");
    // The filter is applied after the read, so ask for all of the most it can return.
    let ask = if status.is_empty() { limit } else { MAX_RUNS_READ };
    let mut runs = list_drone_runs(state, ListRunsReq { drone_id: drone.id.clone(), limit: ask }).map_err(|e| format!("drone runs: {e}"))?;
    if !status.is_empty() {
        runs.retain(|r| r.status.eq_ignore_ascii_case(&status));
        runs.truncate(limit as usize);
    }
    // What a run returns can be what a Vault-authenticated call fetched (only the credential's own
    // value is scrubbed from it), here or in a drone it calls (the callee's Response is the call's value).
    // So an agent is shown the output and error text of the drones it may fire, and the status and times of
    // the others: anything else could be data it was never granted.
    let withheld = output_withheld(state, who, drone);
    // What started each run, where the ledger knows it: a trigger (by id/name), or a person/an agent by hand.
    let ledger_rows: Vec<crate::backend::storage::job_runs::JobRun> = match state.cron_scheduler.runs() {
        Some(ledger) => {
            let store = ledger.store();
            let mut rows = store.job_runs_for_job(&drone.id, 200, None).unwrap_or_default();
            for t in drone.triggers() {
                rows.extend(store.job_runs_for_job(&t.id, 200, None).unwrap_or_default());
            }
            rows
        }
        None => Vec::new(),
    };
    let briefs: Vec<Value> = runs
        .iter()
        .map(|r| {
            let mut v = run_brief(r, withheld);
            if let Some(l) = ledger_rows.iter().find(|l| {
                l.links.get("drone_run_id").and_then(Value::as_str) == Some(r.id.as_str()) || l.id == r.id
            }) {
                if l.job_id == drone.id {
                    let by = if l.triggered_by.is_empty() || l.triggered_by == crate::backend::jobs::BY_OPERATOR {
                        "by hand".to_string()
                    } else {
                        format!("agent {}", l.triggered_by)
                    };
                    v["by"] = json!(by);
                } else {
                    let name = drone
                        .triggers()
                        .iter()
                        .find(|t| t.id == l.job_id)
                        .map(|t| t.name.clone())
                        .unwrap_or_else(|| l.job_name.clone());
                    v["trigger_id"] = json!(l.job_id);
                    v["trigger_name"] = json!(name);
                }
            }
            v
        })
        .collect();
    let mut answer = json!({ "drone_id": drone.id, "runs": briefs });
    if withheld {
        answer["output_withheld"] = json!("this drone is not yours, or it reads a Vault credential, so its output and error text are not shown to an agent; the Drone pane has them");
    }
    Ok(answer)
}

async fn act(state: &AppState, who: (&str, &str), action: &str, body: &Value) -> Result<Value, String> {
    match action {
        "list" => {
            let drones = list_drones(state).map_err(|e| format!("drone list: {e}"))?;
            let yours = |d: &DroneDefinition| state.id_store.access_get(&d.id).map(|a| a.allows(who.1)).unwrap_or(false);
            let owned_only = body.get("owned").and_then(Value::as_bool).unwrap_or(false);
            let mine = |d: &DroneDefinition| state.id_store.access_get(&d.id).map(|a| a.owner == who.1).unwrap_or(false);
            let listed = drones.iter().filter(|d| !owned_only || mine(d)).map(|d| {
                let mut v = with_yours(brief(d), yours(d));
                let more = read::describe(state, d);
                v["revision"] = more["revision"].clone();
                v["owner"] = more["owner"].clone();
                v["enabled_triggers"] = more["enabled_triggers"].clone();
                v["triggers"] = more["triggers"].clone();
                v
            });
            Ok(json!({ "drones": listed.collect::<Vec<_>>() }))
        }
        "get" => {
            let drone = find(state, body)?;
            let access = state.id_store.access_get(&drone.id).map_err(|e| format!("drone: {e}"))?;
            let mut v = with_yours(brief(&drone), access.allows(who.1));
            v["owner"] = json!(access.owner);
            let summary = graph::summarize(&drone.graph);
            v["agents"] = json!(summary.agents);
            v["writes_outside"] = json!(summary.writes_outside);
            // How many, not which: the entries' names are the Vault's to show.
            v["credentials"] = json!(graph::credentials(&drone.graph, None).len());
            v["kinds"] = json!(kinds(&drone));
            let more = read::describe(state, &drone);
            v["revision"] = more["revision"].clone();
            v["enabled_triggers"] = more["enabled_triggers"].clone();
            v["triggers"] = more["triggers"].clone();
            // The whole graph is the point for an author; `graph: false` keeps the answer small.
            if body.get("graph").and_then(Value::as_bool) != Some(false) {
                v["graph"] = read::shown_graph(&drone.graph, access.allows(who.1));
            }
            Ok(v)
        }
        "fire" => fire(state, who, body).await,
        "runs" => {
            let drone = find(state, body)?;
            runs_answer(state, who.1, &drone, body)
        }
        "run" => read::run(state, who.1, body),
        "schema" => read::schema(body),
        "validate" => read::validate(state, body),
        "versions" => read::versions(state, who.1, body),
        "templates" => read::templates(body),
        "create" => write::create(state, who, body),
        "update" => write::update(state, who, body).await,
        "delete" => write::delete(state, who, body).await,
        "cancel" => control::cancel(state, who, body),
        "resume" | "skip" | "rerun_step" if goes_on_to_the_host(state, who.1, body) => {
            Err(format!("FORBIDDEN: {}", crate::drone::executor::blocks::run_host::NOT_FOR_A_CONTAINER_AGENT))
        }
        "resume" => control::resume(state, who, body),
        "skip" => control::skip(state, who, body),
        "rerun_step" => control::rerun_step(state, who, body),
        "replay" => control::replay(state, who, body).await,
        other => Err(format!("INVALID_ARG: unknown action {other:?}; use list, get, fire, runs, run, schema, validate, versions, templates, create, update, delete, cancel, resume, skip, rerun_step or replay")),
    }
}

/// Whether steering this run would have a container agent carry on a drone with a step on this computer.
fn goes_on_to_the_host(state: &AppState, agent: &str, body: &Value) -> bool {
    let Ok(Some(run)) = state.mstore.drone_run_get(&text(body, "run_id")) else { return false };
    let Ok(Some(drone)) = state.id_store.drone_get(&run.drone_id) else { return false };
    crate::server::drone_host_run::has_host_step(&drone) && crate::server::drone_host_run::is_container_agent(state, agent)
}

/// Where an agent stands on starting a run of a drone.
pub(crate) enum Stand {
    /// It may start now.
    Now,
    /// The person is asked first, for this reason.
    Asks(crate::server::drone_fire::What),
}

/// Whether `agent` may start a run of `drone` now, must have the person asked first, or is refused: a graph the check finds
/// something wrong with, or a Vault key the agent could not use itself, is refused whoever owns the drone. A drone that is the
/// agent's runs now when it stays inside AgentMux, or when this exact graph has been through the person's countdown (never one
/// that calls another drone, whose steps are not in the graph); anything else asks.
pub(crate) fn stand(state: &AppState, (uid, agent): (&str, &str), drone: &DroneDefinition) -> Result<Stand, String> {
    if let Some(why) = why_check_refuses(state, drone) {
        return Err(format!("FORBIDDEN: the check refuses {:?} for a run an agent starts: {why}", drone.name));
    }
    if let Some(why) = why_vault_refuses(state, drone, agent) {
        return Err(format!("FORBIDDEN: {why}"));
    }
    if let Some(why) = crate::server::drone_host_run::refusal_for_start(state, (uid, agent), drone) {
        return Err(format!("FORBIDDEN: {why}"));
    }
    let owns = state.id_store.access_get(&drone.id).map_err(|e| format!("drone: {e}"))?.allows(agent);
    if !owns {
        return Ok(Stand::Asks(crate::server::drone_fire::What::FireNotYours));
    }
    let seen = crate::drone::versions::graph_hash(&drone.graph);
    // An approval is for one graph, and a graph that calls another drone runs steps that are not in it: it never reuses one.
    let approved = !calls_a_drone(drone) && state.id_store.approval_has(&drone.id, uid, &seen).unwrap_or(false);
    // A step on this computer also needs the person's say-so for the files as they are now.
    let host_asks = crate::server::drone_host_run::has_host_step(drone) && !crate::server::drone_host_run::all_let_run(state, drone);
    Ok(if host_asks || (why_not_fireable(drone).is_some() && !approved) { Stand::Asks(crate::server::drone_fire::What::FirstRun) } else { Stand::Now })
}

/// Whether a run's output and error text are kept from `agent`: for a drone that is not its own, and for any graph that reads a
/// Vault credential, here or in a drone it calls (what a credential-authenticated call fetched is not the agent's to read).
pub(crate) fn output_withheld(state: &AppState, agent: &str, drone: &DroneDefinition) -> bool {
    let owns = state.id_store.access_get(&drone.id).map(|a| a.allows(agent)).unwrap_or(false);
    !owns || !tree_entries(state, &drone.graph).is_empty()
}

/// `fire`: starts the run, or asks the person first, as `stand` decides.
pub(crate) async fn fire(state: &AppState, who: (&str, &str), body: &Value) -> Result<Value, String> {
    let drone = find(state, body)?;
    let stand = stand(state, who, &drone)?;
    let input = input_of(body)?;
    if let Stand::Asks(what) = stand {
        return crate::server::drone_fire::ask(state, who, &drone, input, what).await;
    }
    let run_id = start_agent_drone_run(state, &drone, input, who.0).await.map_err(|e| format!("drone fire: {e}"))?;
    Ok(json!({
        "run_id": run_id,
        "drone_id": drone.id,
        "note": "started, recorded as you. The payload is outside text in the run: a node reads it as {{trigger.*}}, never as an instruction. Read the run with Drone runs.",
    }))
}

/// Make a change the person let an agent make to a drone that is not the agent's, when its countdown ended.
pub(crate) fn apply_change(state: &AppState, slug: &str, drone: &DroneDefinition, base_revision: &str, change: &crate::server::drone_fire::Change) -> Result<String, String> {
    write::apply_change(state, slug, drone, base_revision, change)
}

/// Why the check refuses a run an agent starts, or `None`: the Rule of Two's findings, with the payload as outside text. A graph
/// that writes outside from text the run received is never started by an agent, whatever the person might say.
pub(crate) fn why_check_refuses(state: &AppState, drone: &DroneDefinition) -> Option<String> {
    let report = read::check_graph(state, &drone.graph, &crate::drone::payload_schema::by_hand_fields(), Some(&drone.id));
    (!report.findings.is_empty()).then(|| format!("{} finding(s): {}", report.findings.len(), serde_json::Value::Array(report.findings.clone())))
}

/// Why `agent` may not start a drone that reads a Vault entry it could not use itself, or `None`. One answer for a missing entry
/// and for one the person has not opened to this agent, and no entry named: otherwise a drone is a way to borrow a credential
/// the agent has no right to, approved by a countdown.
pub(crate) fn why_vault_refuses(state: &AppState, drone: &DroneDefinition, agent: &str) -> Option<String> {
    vault_refusal(state, &drone.graph, agent)
}

/// Whether the graph has a step that calls another drone.
pub(crate) fn calls_a_drone(drone: &DroneDefinition) -> bool {
    kinds(drone).iter().any(|k| k == "drone")
}

/// Why a drone starts something that spends on every run (an Agent or spawn step), in its own graph or a drone it
/// calls, or `None` when it has none. A job an agent makes with such a drone is refused until the notice and run limits
/// land, so it is not saved and then fails on every run.
pub(crate) fn why_spends(state: &AppState, drone: &DroneDefinition) -> Option<String> {
    why_graph_spends(state, &drone.graph)
}

/// [`why_spends`] for a graph a run executes, which may not be the saved drone's.
pub(crate) fn why_graph_spends(state: &AppState, graph: &crate::drone::types::DroneGraph) -> Option<String> {
    fn scan(state: &AppState, graph: &crate::drone::types::DroneGraph, depth: usize, seen: &mut std::collections::HashSet<(String, Option<i64>)>) -> Option<String> {
        for node in &graph.nodes {
            match node.data.get("kind").and_then(Value::as_str) {
                Some("agent") => return Some("its Agent step starts an agent, which spends".to_string()),
                Some("spawn") => return Some("its spawn step starts a worker, which spends".to_string()),
                Some("drone") => {
                    let Some(id) = node.data.get("drone").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
                        return Some("it calls another drone, whose steps cannot be checked".to_string());
                    };
                    if depth == 0 {
                        return Some("it calls another drone too deep to check for an Agent or spawn step".to_string());
                    }
                    let version = node.data.get("version").and_then(Value::as_i64);
                    if !seen.insert((id.to_string(), version)) {
                        continue;
                    }
                    let next = match version {
                        Some(v) => state.id_store.version_get(id, v).ok().flatten().map(|gv| gv.graph),
                        None => state.id_store.drone_get(id).ok().flatten().map(|d| d.graph),
                    };
                    let Some(next) = next else {
                        return Some(format!("it calls another drone ({id}) whose steps cannot be read"));
                    };
                    if let Some(why) = scan(state, &next, depth - 1, seen) {
                        return Some(format!("it calls another drone, and {why}"));
                    }
                }
                _ => {}
            }
        }
        None
    }
    scan(state, graph, CALL_DEPTH, &mut std::collections::HashSet::new())
}

/// Why `drone` may not be the action of a job an agent makes or edits, or `None` when it may: it must start nothing that
/// spends (no Agent or spawn step), and it must pass the same check an agent's `Drone fire` does (`stand`), including
/// the first run of a graph that reaches outside AgentMux.
pub(crate) fn job_check(state: &AppState, who: (&str, &str), drone: &DroneDefinition) -> Option<String> {
    if let Some(why) = why_spends(state, drone) {
        return Some(format!(
            "a drone an agent made doesn't run yet ({why}; agent-made drones get a notice with a veto window and run limits in the next change). Ask the person to create it in the Drones tab, or use a drone with no Agent or spawn step"
        ));
    }
    match stand(state, who, drone) {
        Ok(Stand::Now) => None,
        Ok(Stand::Asks(crate::server::drone_fire::What::FirstRun)) => Some(
            "this drone's first run reaches outside AgentMux, so the person is asked first: run it once with the Drone tool (fire) so the person can let this graph run, then schedule it".to_string(),
        ),
        Ok(Stand::Asks(crate::server::drone_fire::What::FireNotYours)) => Some(
            "this drone isn't yours and wasn't given to you, so the person is asked before you can run it: ask the person to share it with you, or create the drone in the Drones tab".to_string(),
        ),
        Ok(Stand::Asks(crate::server::drone_fire::What::ChangeNotYours)) => {
            Some("this drone can only be changed through the person's countdown".to_string())
        }
        Err(why) => Some(why.trim_start_matches("FORBIDDEN: ").to_string()),
    }
}

/// How deep a chain of called drones is followed for its Vault keys.
const CALL_DEPTH: usize = 8;

/// Every Vault entry the graph reads, and those of the drones it calls, as they are saved now (a version when the step names
/// one), to the depth a run can reach.
pub(crate) fn tree_entries(state: &AppState, graph: &crate::drone::types::DroneGraph) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut level = vec![graph.clone()];
    for _ in 0..CALL_DEPTH {
        let mut next = Vec::new();
        for g in &level {
            out.extend(graph::credentials(g, None).iter().filter_map(|c| c.split_once(": ").map(|(_, e)| e.trim().to_string())));
            for node in g.nodes.iter().filter(|n| n.data.get("kind").and_then(Value::as_str) == Some("drone")) {
                let Some(id) = node.data.get("drone").and_then(Value::as_str).map(str::trim) else { continue };
                let version = node.data.get("version").and_then(Value::as_i64);
                if !seen.insert((id.to_string(), version)) {
                    continue;
                }
                let called = match version {
                    Some(v) => state.id_store.version_get(id, v).ok().flatten().map(|gv| gv.graph),
                    None => state.id_store.drone_get(id).ok().flatten().map(|d| d.graph),
                };
                next.extend(called);
            }
        }
        if next.is_empty() {
            return out;
        }
        level = next;
    }
    // Drones are still being called past the depth followed: what they read is not known, so it reads as a credential
    // nobody can use (`vault_refusal` refuses it, `output_withheld` withholds for it).
    out.push(TOO_DEEP.to_string());
    out
}

/// The entry `tree_entries` names for a chain of called drones deeper than `CALL_DEPTH`. It is no Vault entry.
const TOO_DEEP: &str = "(calls nested deeper than the check follows)";

pub(crate) fn vault_refusal(state: &AppState, graph: &crate::drone::types::DroneGraph, agent: &str) -> Option<String> {
    let entries = tree_entries(state, graph);
    entries
        .iter()
        // A step may name a part (`entry.part`); the entry is what the agent must be able to use.
        .any(|entry| !matches!(crate::backend::vault::vaults::entry_usable(&state.identity_store, crate::backend::vault::slots::split(entry).0, Some(agent)), Ok(true)))
        .then(|| "a Vault key this drone reads is not available to this agent".to_string())
}

/// The drone the body names, by id or by its exact name (case-insensitive).
fn find(state: &AppState, body: &Value) -> Result<DroneDefinition, String> {
    let wanted = text(body, "drone_id");
    if wanted.is_empty() {
        return Err("INVALID_ARG: drone_id is required (an id or the name, from list)".to_string());
    }
    let all = list_drones(state).map_err(|e| format!("drone: {e}"))?;
    if let Some(d) = all.iter().find(|d| d.id == wanted) {
        return Ok(d.clone());
    }
    let mut by_name = all.into_iter().filter(|d| d.name.eq_ignore_ascii_case(&wanted));
    match (by_name.next(), by_name.next()) {
        (Some(d), None) => Ok(d),
        (Some(_), Some(_)) => Err(format!("INVALID_ARG: more than one drone is named {wanted:?}; use its id (from list)")),
        _ => Err(format!("NOT_FOUND: no drone {wanted:?} on this computer")),
    }
}

/// What a fire starts the run with: an object, at most the input limit. Left out means none.
pub(crate) fn input_of(body: &Value) -> Result<Value, String> {
    let input = match body.get("input") {
        None | Some(Value::Null) => return Ok(Value::Null),
        Some(v) => v.clone(),
    };
    if !input.is_object() {
        return Err("INVALID_ARG: input is a JSON object (the run reads its fields as {{trigger.name}})".to_string());
    }
    let size = input.to_string().len();
    if size > MAX_INPUT_BYTES {
        return Err(format!("INVALID_ARG: the input is {size} bytes; at most {MAX_INPUT_BYTES}"));
    }
    Ok(input)
}

/// The node kinds of a drone, each once, as the graph names them.
pub(crate) fn kinds(drone: &DroneDefinition) -> Vec<String> {
    let mut out: Vec<String> = drone.graph.nodes.iter().filter_map(|n| n.data.get("kind").and_then(Value::as_str)).map(str::to_string).collect();
    out.sort();
    out.dedup();
    out
}

/// Why an agent may not fire this drone, or `None` when it may. The Drone tool and an agent's own `rundrone` call
/// both ask it.
pub(crate) fn why_not_fireable(drone: &DroneDefinition) -> Option<String> {
    let summary = graph::summarize(&drone.graph);
    if !summary.writes_outside.is_empty() {
        return Some(format!("it writes outside AgentMux ({})", summary.writes_outside.join("; ")));
    }
    let credentials = graph::credentials(&drone.graph, None);
    if !credentials.is_empty() {
        return Some(format!("it reads a Vault credential ({} place(s))", credentials.len()));
    }
    let kinds = kinds(drone);
    if kinds.iter().any(|k| k == "run") {
        return Some("it runs a command".to_string());
    }
    if kinds.iter().any(|k| k == "drone") {
        return Some("it calls another drone, whose steps are not in this graph".to_string());
    }
    None
}

fn brief(d: &DroneDefinition) -> Value {
    let why = why_not_fireable(d);
    let mut v = json!({
        "id": d.id,
        "name": d.name,
        "description": d.description,
        "nodes": d.graph.nodes.len(),
        "fireable": why.is_none(),
    });
    if let Some(why) = why {
        v["why_not"] = json!(why);
    }
    v
}

/// Whether the agent made the drone or was given it: what `fire` runs at once.
fn with_yours(mut v: Value, yours: bool) -> Value {
    v["yours"] = json!(yours);
    v
}

fn run_brief(r: &crate::drone::types::DroneRun, withheld: bool) -> Value {
    let mut v = json!({ "id": r.id, "run_id": r.id, "status": r.status, "started_at": r.started_at, "ended_at": r.ended_at });
    if !withheld {
        v["error"] = json!(r.error);
        v["output"] = json!(r.output.chars().take(OUTPUT_CHARS).collect::<String>());
    }
    v
}

#[cfg(test)]
#[path = "drone_agent_tests.rs"]
mod tests;
