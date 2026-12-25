// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The read-only half of the `Drone` tool's authoring aids
//! (`docs/specs/SPEC_DRONE_AGENT_FIRST_2026_12_05.md` §3.1 and §3.2, slice 1): `schema`, `validate`, `versions`,
//! `templates` and `run`, and the extra fields `list` and `get` carry. Nothing here stores a drone, starts a run or
//! changes a permission: an agent can check a graph it will hand to a person, and read why a run failed.

use serde_json::{json, Map, Value};

use super::{find, text, AppState, DroneDefinition};
use crate::server::drone_handlers::{DroneCardInfo, DroneLastRun};
use crate::backend::job_templates as jt;
use crate::backend::job_templates::manifest::JobTemplateKind;
use crate::backend::storage::drone_store::DroneStore;
use crate::drone::access::DroneAccessStore;
use crate::drone::check;
use crate::drone::kinds;
use crate::drone::payload_schema::{by_hand_fields, PayloadField};
use crate::drone::recorder::load;
use crate::drone::types::DroneGraph;
use crate::drone::versions::{graph_hash, revision_of, DroneVersionStore};

/// The most a graph sent to `validate` may weigh, and the most nodes and edges the check will read.
const MAX_GRAPH_BYTES: usize = 1_000_000;
const MAX_NODES: usize = 1_000;
const MAX_EDGES: usize = 5_000;
/// How much of a step's output, or of a run's trigger, an answer holds; the pane has all of it.
const STEP_CHARS: usize = 2_000;
/// How many saved versions `versions` lists.
const VERSION_LIST: i64 = 50;
/// How many steps of a run an answer lists.
const MAX_STEPS: usize = 200;

/// `schema`: the node kinds, or one kind's parameters as JSON Schema with a worked example.
pub(super) fn schema(body: &Value) -> Result<Value, String> {
    let want = text(body, "kind");
    if want.is_empty() {
        return Ok(json!({
            "kinds": kinds::KINDS.iter().map(kinds::Kind::line).collect::<Vec<_>>(),
            "graph": kinds::envelope(),
            "next": "Drone schema with a kind gives that kind's fields (JSON Schema), its handles, effect and a worked example; Drone validate checks a whole graph before it is stored.",
        }));
    }
    match kinds::named(&want) {
        Some(k) => Ok(k.schema()),
        None => {
            let near = kinds::nearest(&want, kinds::KINDS.iter().map(|k| k.name)).map(|n| format!("; did you mean {n:?}?")).unwrap_or_default();
            Err(format!("NOT_FOUND: no node kind {want:?}{near}. The kinds are {}", kinds::KINDS.iter().map(|k| k.name).collect::<Vec<_>>().join(", ")))
        }
    }
}

/// The graph a body carries in `graph`, read and bounded.
pub(super) fn graph_of(body: &Value) -> Result<Option<DroneGraph>, String> {
    let Some(raw) = body.get("graph").filter(|g| !g.is_null()) else { return Ok(None) };
    let size = raw.to_string().len();
    if size > MAX_GRAPH_BYTES {
        return Err(format!("INVALID_ARG: the graph is {size} bytes; at most {MAX_GRAPH_BYTES}"));
    }
    let graph: DroneGraph = serde_json::from_value(raw.clone())
        .map_err(|e| format!("INVALID_ARG: graph is {{ nodes: [{{ id, data: {{ kind, ... }} }}], edges: [{{ id, source, target }}] }}: {e}"))?;
    if graph.nodes.len() > MAX_NODES || graph.edges.len() > MAX_EDGES {
        return Err(format!("INVALID_ARG: a graph is at most {MAX_NODES} nodes and {MAX_EDGES} edges, and this one has {} and {}", graph.nodes.len(), graph.edges.len()));
    }
    Ok(Some(graph))
}

/// The fields a body says its trigger carries: names (outside text), or `{ path, clean? }` for a typed one.
pub(super) fn trigger_fields_of(body: &Value) -> Result<Option<Vec<PayloadField>>, String> {
    let Some(list) = body.get("trigger_fields").filter(|v| !v.is_null()) else { return Ok(None) };
    let list = list.as_array().ok_or("INVALID_ARG: trigger_fields is a list of field names, or of { path, clean } objects")?;
    let mut out = Vec::new();
    for item in list {
        let (path, clean) = match item {
            Value::String(s) => (s.trim().to_string(), false),
            Value::Object(o) => (o.get("path").and_then(Value::as_str).unwrap_or("").trim().to_string(), o.get("clean").and_then(Value::as_bool).unwrap_or(false)),
            _ => return Err("INVALID_ARG: trigger_fields is a list of field names, or of { path, clean } objects".to_string()),
        };
        if path.is_empty() {
            return Err("INVALID_ARG: a trigger field needs a name".to_string());
        }
        out.push(PayloadField { path, kind: "any".to_string(), clean, note: "given by the caller".to_string() });
    }
    Ok(Some(out))
}

/// What the triggers of `drone_id` give a run, or what a hand run has when none does.
pub(super) fn payload_fields(state: &AppState, drone_id: &str) -> Vec<PayloadField> {
    let triggers = crate::server::drone_payload::get_payload_schema(state, crate::server::drone_payload::PayloadSchemaReq { drone_id: drone_id.to_string() });
    match triggers {
        Ok(r) if !r.triggers.is_empty() => r.triggers.into_iter().flat_map(|t| t.fields).collect(),
        _ => by_hand_fields(),
    }
}

/// The check of slice 1 on a graph: the drones it calls are read from the stores, a version when it names one.
pub(super) fn check_graph(state: &AppState, graph: &DroneGraph, fields: &[PayloadField], own_id: Option<&str>) -> check::Report {
    let lookup = |id: &str, version: Option<i64>| -> Option<(String, DroneGraph)> {
        let def = state.id_store.drone_get(id).ok().flatten()?;
        match version {
            Some(v) => state.id_store.version_get(id, v).ok().flatten().map(|gv| (def.name, gv.graph)),
            None => Some((def.name, def.graph)),
        }
    };
    check::check(graph, fields, &lookup, own_id)
}

/// `validate`: the check of a graph, a dry run. It stores nothing and runs nothing.
pub(super) fn validate(state: &AppState, body: &Value) -> Result<Value, String> {
    let given = graph_of(body)?;
    let wanted = text(body, "drone_id");
    let stored = if wanted.is_empty() { None } else { Some(find(state, body)?) };
    let (graph, own_id) = match (given, &stored) {
        (Some(g), s) => (g, s.as_ref().map(|d| d.id.clone())),
        (None, Some(d)) => (d.graph.clone(), Some(d.id.clone())),
        (None, None) => return Err("INVALID_ARG: validate needs `graph` (a whole graph) or `drone_id` (the stored one)".to_string()),
    };
    let body_triggers = match body.get("triggers").filter(|v| !v.is_null()) {
        Some(v) => Some(
            serde_json::from_value::<Vec<crate::drone::types::DroneTrigger>>(v.clone())
                .map_err(|e| format!("INVALID_ARG: triggers: {e}"))?,
        ),
        None => None,
    };
    let fields = match (trigger_fields_of(body)?, body_triggers.filter(|l| !l.is_empty()), &own_id) {
        (Some(f), _, _) => f,
        (None, Some(list), _) => crate::server::drone_payload::fields_from_triggers(&list),
        (None, None, Some(id)) => payload_fields(state, id),
        (None, None, None) => by_hand_fields(),
    };
    let mut answer = check_graph(state, &graph, &fields, own_id.as_deref()).to_json();
    answer["nodes"] = json!(graph.nodes.len());
    // Triggers sent with the graph (or the stored ones when only the stored drone is checked) get the same rules a
    // save applies, reported under `trigger_errors` and in `errors` with their field.
    let now = agentmux_common::time::now_ms();
    let triggers = match body.get("triggers") {
        None | Some(Value::Null) => stored.as_ref().map(|d| d.triggers().to_vec()),
        Some(v) => Some(
            serde_json::from_value::<Vec<crate::drone::types::DroneTrigger>>(v.clone())
                .map_err(|e| format!("INVALID_ARG: triggers: {e}"))?,
        ),
    };
    let mut trigger_errors: Vec<Value> = Vec::new();
    if let Some(list) = &triggers {
        let owner = own_id.as_deref().unwrap_or("draft");
        for (i, t) in list.iter().enumerate() {
            if let Err(e) = t.validate(owner, true, now) {
                trigger_errors.push(json!({ "index": i, "trigger_id": t.id, "name": t.name, "message": e }));
                if let Some(errors) = answer["errors"].as_array_mut() {
                    errors.push(json!({ "code": "trigger", "field": format!("triggers[{i}]"), "message": e }));
                }
            }
        }
    }
    if !trigger_errors.is_empty() {
        answer["ok"] = json!(false);
    }
    answer["trigger_errors"] = json!(trigger_errors);
    if let (Some(d), true) = (&stored, body.get("graph").is_none()) {
        answer["revision"] = json!(revision_of(d));
    }
    Ok(answer)
}

/// A graph as an agent is shown it. The Vault entries a graph reads are the Vault's to name: an agent that made the
/// drone, or was given it, sees them (it needs them to edit the graph), and any other sees the place and not the entry.
pub(super) fn shown_graph(graph: &DroneGraph, yours: bool) -> Value {
    let mut v = serde_json::to_value(graph).unwrap_or(Value::Null);
    if !yours {
        hide_vault_entries(&mut v);
    }
    v
}

const HIDDEN_ENTRY: &str = "(a Vault entry)";

fn hide_vault_entries(v: &mut Value) {
    match v {
        Value::Object(map) => {
            if let Some(Value::Object(auth)) = map.get_mut("auth") {
                if auth.contains_key("vault") {
                    auth.insert("vault".to_string(), json!(HIDDEN_ENTRY));
                }
            }
            map.values_mut().for_each(hide_vault_entries);
        }
        Value::Array(items) => items.iter_mut().for_each(hide_vault_entries),
        _ => {}
    }
}

/// Whether the agent made the drone or was given it.
fn is_yours(state: &AppState, drone_id: &str, slug: &str) -> bool {
    state.id_store.access_get(drone_id).map(|a| a.allows(slug)).unwrap_or(false)
}

/// `versions`: a drone's saved versions, or one version's graph.
pub(super) fn versions(state: &AppState, slug: &str, body: &Value) -> Result<Value, String> {
    let drone = find(state, body)?;
    let yours = is_yours(state, &drone.id, slug);
    let current = revision_of(&drone);
    if let Some(n) = body.get("version").filter(|v| !v.is_null()) {
        let n = n.as_i64().filter(|n| *n > 0).ok_or("INVALID_ARG: version is a saved version's number, 1 or more")?;
        let v = state.id_store.version_get(&drone.id, n).map_err(|e| format!("drone versions: {e}"))?.ok_or_else(|| format!("NOT_FOUND: {:?} has no saved version {n}", drone.name))?;
        let mut answer = json!({
            "drone_id": drone.id, "version": v.version, "hash": v.hash, "saved_by": v.saved_by, "saved_at": v.saved_at,
            "graph": shown_graph(&v.graph, yours),
            "current_revision": current,
        });
        // An empty list may only mean the version is from before versions kept triggers, and an update that sends `[]`
        // removes the drone's schedules: it is left out of the answer, not given as something to send back.
        if v.triggers.is_empty() {
            answer["note"] = json!("to go back to it, update the drone with this graph and leave `triggers` out: none are recorded for this version, and the drone's current ones stay. Send `triggers: []` only to remove them");
        } else {
            answer["triggers"] = serde_json::to_value(&v.triggers).unwrap_or(Value::Null);
            answer["note"] = json!("to go back to it, update the drone with this graph and these triggers");
        }
        return Ok(answer);
    }
    let rows = state.id_store.version_list(&drone.id, VERSION_LIST).map_err(|e| format!("drone versions: {e}"))?;
    let latest = rows.first().map(|v| v.hash.clone());
    Ok(json!({
        "drone_id": drone.id,
        "current_revision": current,
        "versions": rows
            .iter()
            .map(|v| {
                let mut row = json!({ "version": v.version, "hash": v.hash, "saved_by": v.saved_by, "saved_at": v.saved_at, "nodes": v.graph.nodes.len() });
                // Counted only when there are some: a 0 would read as "it had none", which an old version cannot say.
                if !v.triggers.is_empty() {
                    row["triggers"] = json!(v.triggers.len());
                }
                row
            })
            .collect::<Vec<_>>(),
        "current_is_latest_version": latest.is_some_and(|h| h == graph_hash(&drone.graph)),
    }))
}

/// `templates`: the Drone templates this AgentMux ships or has installed, or one template's graph.
pub(super) fn templates(body: &Value) -> Result<Value, String> {
    templates_from(jt::service().ok_or("the drone templates aren't available on this AgentMux")?, body)
}

fn templates_from(svc: &jt::JobTemplates, body: &Value) -> Result<Value, String> {
    let want = text(body, "template");
    if want.is_empty() {
        let list: Vec<Value> = svc.list().iter().filter_map(card).collect();
        return Ok(json!({ "templates": list, "note": "Drone templates with an id give the graph; a template is an ordinary drone once it is made" }));
    }
    let (info, package) = svc.get(&want).ok_or_else(|| format!("NOT_FOUND: no template {want:?}; Drone templates lists them"))?;
    let mut v = card(&info).ok_or_else(|| format!("INVALID_ARG: {want:?} is not a Drone template"))?;
    match package.and_then(|p| p.graph) {
        Some(g) => v["graph"] = serde_json::to_value(&g).unwrap_or(Value::Null),
        None => v["graph"] = Value::Null,
    }
    Ok(v)
}

/// A Drone template's card, or `None` for a template that is not a Drone one.
fn card(info: &jt::JobTemplateInfo) -> Option<Value> {
    let invalid = info.error.is_some() && info.manifest.is_none();
    if invalid {
        return Some(json!({ "id": info.id, "state": state_of(info), "error": info.error }));
    }
    let m = info.manifest.as_ref()?;
    if m.kind != JobTemplateKind::Drone {
        return None;
    }
    let summary = info.drone.as_ref();
    Some(json!({
        "id": info.id,
        "title": m.name,
        "description": m.description,
        "version": m.version,
        "trigger": m.trigger.as_ref().and_then(|t| t.get("kind")).and_then(Value::as_str).unwrap_or("manual"),
        "settings": serde_json::to_value(&m.params).unwrap_or(Value::Null),
        "touches": {
            "nodes": summary.map(|s| s.nodes),
            "agents": summary.map(|s| s.agents),
            "writes_outside": summary.map(|s| s.writes_outside.clone()).unwrap_or_default(),
            "credentials": m.secrets.len(),
        },
        "needs_approval": m.requires_approval(),
        "state": state_of(info),
    }))
}

fn state_of(info: &jt::JobTemplateInfo) -> Value {
    serde_json::to_value(info.state).unwrap_or(Value::Null)
}

/// The drone's When to run triggers with their live state: id, name, kind, enabled/paused, state word, next run and
/// counters from the scheduler row (the row id is the trigger id).
pub(super) fn triggers_of(state: &AppState, d: &DroneDefinition) -> Vec<Value> {
    let rows = crate::server::cron::jobs_store(state)
        .and_then(|store| store.cron_list().ok())
        .unwrap_or_default();
    let paused_all = state.cron_scheduler.runs().and_then(|l| l.paused_all()).is_some();
    let now = agentmux_common::time::now_ms();
    d.triggers()
        .iter()
        .map(|t| {
            let row = rows.iter().find(|r| r.id == t.id);
            let enabled = row.map(|r| r.enabled).unwrap_or(t.enabled);
            let paused_reason = row.map(|r| r.paused_reason.clone()).unwrap_or_else(|| t.paused_reason.clone());
            let ended = row.is_some_and(|r| {
                r.max_fires.is_some_and(|m| r.fire_count >= m)
                    || r.max_age_secs.is_some_and(|max| (now / 1000).saturating_sub(r.created_at) >= max)
            });
            let state_word = if ended {
                "ended"
            } else if !enabled {
                "paused"
            } else if paused_all {
                "paused_all"
            } else {
                "active"
            };
            json!({
                "trigger_id": t.id,
                "name": t.name,
                "kind": t.kind,
                "enabled": enabled,
                "state": state_word,
                "paused_reason": paused_reason,
                "next_run_ms": row.and_then(|r| crate::backend::jobs::next_slot_after(r, now)),
                "fire_count": row.map(|r| r.fire_count).unwrap_or(0),
                "missed_count": row.map(|r| r.missed_count).unwrap_or(0),
                "last_run_ms": row.and_then(|r| r.last_fired).map(|s| s * 1000),
                "policy": &t.policy,
            })
        })
        .collect()
}

/// What each card of the Drone pane's "My drones" says: who made the drone, how many of its triggers are on, and how its newest run went.
pub(crate) fn cards(state: &AppState, drones: &[DroneDefinition]) -> Vec<DroneCardInfo> {
    drones
        .iter()
        .map(|d| DroneCardInfo {
            id: d.id.clone(),
            owner: state.id_store.access_get(&d.id).map(|a| a.owner).unwrap_or_default(),
            enabled_jobs: triggers_of(state, d).iter().filter(|t| t["enabled"] == true).count() as u32,
            last_run: state
                .mstore
                .drone_runs_for(&d.id, 1)
                .ok()
                .and_then(|runs| runs.into_iter().next())
                .map(|r| DroneLastRun { status: r.status, ended_at: r.ended_at }),
        })
        .collect()
}

/// What `list` and `get` add to a drone's brief: its owner, revision, and its When to run triggers.
pub(super) fn describe(state: &AppState, d: &DroneDefinition) -> Value {
    let triggers = triggers_of(state, d);
    json!({
        "revision": revision_of(d),
        "owner": state.id_store.access_get(&d.id).map(|a| a.owner).unwrap_or_default(),
        "enabled_triggers": triggers.iter().filter(|t| t["enabled"] == true).count(),
        "triggers": triggers,
    })
}

/// `value` as it is, or its first `STEP_CHARS` characters as text with a flag that it was cut.
fn bounded(value: &Value) -> (Value, bool) {
    let shown = value.to_string();
    if shown.chars().count() <= STEP_CHARS {
        (value.clone(), false)
    } else {
        (Value::String(shown.chars().take(STEP_CHARS).collect()), true)
    }
}

/// `run`: one run's steps and where it stands. A step's output is shown under the rule `runs` has: for a drone an
/// agent owns or was given and that reads no Vault credential, and withheld, with the reason, for any other (what a credential-authenticated call fetched is not
/// the agent's to read).
pub(super) fn run(state: &AppState, agent: &str, body: &Value) -> Result<Value, String> {
    let run_id = text(body, "run_id");
    if run_id.is_empty() {
        return Err("INVALID_ARG: run_id is required (from Drone runs, or the run_id Drone fire answered)".to_string());
    }
    let row = state.mstore.drone_run_get(&run_id).map_err(|e| format!("drone run: {e}"))?.ok_or_else(|| format!("NOT_FOUND: no run {run_id:?}"))?;
    let drone = state.id_store.drone_get(&row.drone_id).ok().flatten();
    let withheld = drone.as_ref().map_or(true, |d| super::output_withheld(state, agent, d));

    let kind_of = |node: &str| -> Option<String> {
        let g = drone.as_ref().map(|d| &d.graph)?;
        g.nodes.iter().find(|n| n.id == node)?.data.get("kind").and_then(Value::as_str).map(str::to_string)
    };
    let mut steps: Vec<(&String, &crate::drone::types::BlockState)> = row.block_states.iter().collect();
    steps.sort_by_key(|(id, s)| (s.started_at.unwrap_or(i64::MAX), (*id).clone()));
    let total = steps.len();
    let steps: Vec<Value> = steps
        .into_iter()
        .take(MAX_STEPS)
        .map(|(id, s)| {
            let mut v = json!({ "node": id, "kind": kind_of(id), "status": s.status, "started_at": s.started_at, "completed_at": s.completed_at });
            if !withheld {
                v["error"] = json!(s.error);
                if let Some(out) = &s.output {
                    let (shown, cut) = bounded(out);
                    v["output"] = shown;
                    v["output_cut"] = json!(cut);
                }
            }
            v
        })
        .collect();

    let mut answer = json!({
        "run_id": row.id, "drone_id": row.drone_id, "drone": drone.as_ref().map(|d| d.name.clone()),
        "status": row.status, "started_at": row.started_at, "ended_at": row.ended_at,
        "steps": steps, "steps_total": total,
    });
    if !withheld {
        answer["error"] = json!(row.error);
        let (out, cut) = bounded(&Value::String(row.output.clone()));
        answer["output"] = out;
        answer["output_cut"] = json!(cut);
    } else {
        answer["output_withheld"] = json!("this drone is not yours, or it reads a Vault credential, so its output and error text are not shown to an agent; the Drone pane has them");
    }
    answer["checkpoint"] = checkpoint_of(state, &run_id);
    Ok(answer)
}

/// Where the run stands: its step, loop iterations, what it waits for, and the names (never the values) of its variables.
fn checkpoint_of(state: &AppState, run_id: &str) -> Value {
    let Ok(rows) = state.mstore.drone_checkpoints_for(run_id) else { return Value::Null };
    if rows.iter().any(|r| r.kind == crate::backend::storage::drone_retention::DROPPED_KIND) {
        return json!({ "removed": "what the run read was removed 30 days after it ended" });
    }
    let Ok(Some(cp)) = load(&rows) else { return Value::Null };
    // What each waiting block is, from the graph the run runs on: a key is shown only for a Wait.
    let graph = crate::server::drone_resume::graph_of(state, &cp.drone_id, &cp.graph).ok();
    let kind_of = |node: &str| -> Option<String> { graph.as_ref()?.nodes.iter().find(|n| n.id == node)?.data.get("kind").and_then(Value::as_str).map(str::to_string) };
    let waiting: Vec<Value> = cp
        .frontier
        .waiting
        .iter()
        .map(|n| {
            let mut w = Map::new();
            w.insert("node".to_string(), json!(n));
            if let Some(at) = cp.deadlines.get(n) {
                w.insert("until".to_string(), json!(at));
            }
            match (kind_of(n).as_deref(), cp.resume_on.get(n)) {
                (Some("approval"), _) => {
                    w.insert("answered_by".to_string(), json!("the person, in their AgentMux window"));
                }
                // With the graph not kept there is no kind to read: a key that `resume` would take is one to show.
                (kind, Some(key)) if kind == Some("wait") || (kind.is_none() && !crate::backend::drone_wait::is_for_person(key)) => {
                    w.insert("resume_key".to_string(), json!(key));
                }
                _ => {}
            }
            Value::Object(w)
        })
        .collect();
    json!({
        "step": cp.step,
        "loop_iterations": cp.loop_counters,
        "waiting": waiting,
        "running": cp.frontier.running,
        "cost_usd": cp.cost_usd,
        "elapsed_ms": cp.elapsed_ms,
        "variables": cp.state.vars.keys().collect::<Vec<_>>(),
        "graph_version": cp.graph.version,
    })
}

#[cfg(test)]
#[path = "drone_agent_read_tests.rs"]
mod tests;
