// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The `Drone` tool's author actions (`docs/specs/SPEC_DRONE_AGENT_FIRST_2026_12_05.md` §3.2, slice 2): `create`, `update` and
//! `delete`. A graph is stored only when the check of slice 1 finds nothing wrong with it, the save is recorded as the agent, a
//! change names the revision it was made from (so two authors cannot overwrite each other unseen), and a drone that is on or
//! running cannot be deleted from under its jobs. A drone an agent did not make and was not given is not its to change here:
//! that goes through the notice and veto of slice 4.

use std::sync::Mutex;

use serde_json::{json, Map, Value};

use super::read::{check_graph, graph_of, jobs_of, payload_fields, trigger_fields_of};
use super::{find, text, AppState, DroneDefinition};
use crate::backend::job_templates as jt;
use crate::drone::access::DroneAccessStore;
use crate::drone::check::Report;
use crate::drone::payload_schema::by_hand_fields;
use crate::backend::storage::drone_store::DroneStore;
use crate::drone::types::{DroneGraph, NodePosition};
use crate::drone::versions::{revision, DroneVersionStore};
use crate::server::drone_handlers::{delete_drone_as, upsert_drone_as, DeleteDroneReq};
use crate::server::drone_template_handlers::{build, MakeDroneReq};

/// One author's change at a time: `update` and `delete` read the revision and write in one step, so two changes made from the
/// same revision cannot both win.
static CHANGING: Mutex<()> = Mutex::new(());

/// The width and height of the grid a graph with no positions is laid out on, in the canvas's units.
const COLUMN: f64 = 280.0;
const ROW: f64 = 120.0;

/// Who a save is recorded as: the connection's agent, never an argument.
fn saved_by(slug: &str) -> String {
    format!("agent:{slug}")
}

/// The answer when the check refuses a graph: every problem, as the check lists them, so one round shows them all.
fn refused(report: &Report) -> String {
    let n = report.errors.len() + report.findings.len();
    format!("INVALID_ARG: the graph was not saved, because the check found {n} problem(s): {}", report.to_json())
}

/// A host Run step needs a named allowance this build does not give: an agent makes container steps.
fn refuse_host_run(graph: &DroneGraph) -> Result<(), String> {
    let host: Vec<&str> = graph
        .nodes
        .iter()
        .filter(|n| n.data.get("kind").and_then(Value::as_str) == Some("run") && n.data.get("where").and_then(Value::as_str) == Some("host"))
        .map(|n| n.id.as_str())
        .collect();
    if host.is_empty() {
        return Ok(());
    }
    Err(format!(
        "INVALID_ARG: node(s) {} run on the host, which needs a named allowance this build does not give yet; use where: container, or ask a person to make the step",
        host.join(", ")
    ))
}

/// A graph an agent saves reads only the Vault keys the agent could use itself.
fn refuse_unusable_vault(state: &AppState, graph: &DroneGraph, agent: &str) -> Result<(), String> {
    match super::vault_refusal(state, graph, agent) {
        Some(why) => Err(format!("INVALID_ARG: the graph was not saved: {why}")),
        None => Ok(()),
    }
}

/// A node with no position of its own is placed: the nodes of a graph that has none go in columns by how far they are from a
/// start, so an agent never computes coordinates and what it made opens tidy. A graph with any position of its own is left as it is.
pub(super) fn lay_out(graph: &mut DroneGraph) {
    let at_origin = |p: &NodePosition| p.x == 0.0 && p.y == 0.0;
    if graph.nodes.len() < 2 || !graph.nodes.iter().all(|n| at_origin(&n.position)) {
        return;
    }
    let ids: Vec<String> = graph.nodes.iter().map(|n| n.id.clone()).collect();
    let mut depth: Vec<usize> = vec![0; ids.len()];
    // Longest path from a start, with as many passes as there are nodes, so a cycle cannot loop forever.
    for _ in 0..ids.len() {
        let mut moved = false;
        for e in &graph.edges {
            let (Some(a), Some(b)) = (ids.iter().position(|i| *i == e.source), ids.iter().position(|i| *i == e.target)) else { continue };
            if depth[b] < depth[a] + 1 && depth[a] + 1 < ids.len() {
                depth[b] = depth[a] + 1;
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
    let mut seen_in_column: Vec<usize> = vec![0; ids.len() + 1];
    for (i, node) in graph.nodes.iter_mut().enumerate() {
        let column = depth[i];
        node.position = NodePosition { x: column as f64 * COLUMN, y: seen_in_column[column] as f64 * ROW };
        seen_in_column[column] += 1;
    }
}

/// What the saved drone answers: it, its revision, and the check's own answer.
fn saved_answer(drone: &DroneDefinition, report: &Report) -> Value {
    let mut v = report.to_json();
    v["drone_id"] = json!(drone.id);
    v["name"] = json!(drone.name);
    v["revision"] = json!(revision(&drone.name, &drone.description, &drone.graph));
    v["nodes"] = json!(drone.graph.nodes.len());
    v["saved"] = json!(true);
    v
}

/// Another drone with this name: `find` takes a name as an id, so two with one name could not be told apart.
fn name_taken(state: &AppState, name: &str, except: &str) -> Option<String> {
    state.id_store.drone_list().ok()?.into_iter().find(|d| d.name == name && d.id != except).map(|d| d.id)
}

/// `create`: a new drone from a graph, or from a template and its settings. The agent that makes it owns it.
pub(super) fn create(state: &AppState, who: (&str, &str), body: &Value) -> Result<Value, String> {
    create_with(state, who, body, jt::service().map(|s| &**s))
}

fn create_with(state: &AppState, who: (&str, &str), body: &Value, templates: Option<&jt::JobTemplates>) -> Result<Value, String> {
    let name_given = text(body, "name");
    let template = text(body, "template");
    let mut drone = if template.is_empty() {
        if name_given.is_empty() {
            return Err("INVALID_ARG: create needs `name`".to_string());
        }
        let graph = graph_of(body)?.ok_or("INVALID_ARG: create needs `graph` (or `template` and `params`)")?;
        DroneDefinition { id: String::new(), name: name_given.clone(), description: text(body, "description"), graph, viewport: Default::default(), created_at: 0, updated_at: 0 }
    } else {
        let svc = templates.ok_or("the job templates aren't available on this AgentMux")?;
        let params: Map<String, Value> = match body.get("params") {
            None | Some(Value::Null) => Map::new(),
            Some(Value::Object(m)) => m.clone(),
            Some(_) => return Err("INVALID_ARG: params is an object of the template's settings".to_string()),
        };
        let req = MakeDroneReq { id: template.clone(), version: None, params, name: Some(name_given.clone()).filter(|n| !n.is_empty()) };
        let (drone, _version, _hash) = build(svc, &req).map_err(|e| format!("INVALID_ARG: {e}"))?;
        drone
    };
    if let Some(other) = name_taken(state, &drone.name, "") {
        return Err(format!("INVALID_ARG: a drone named {:?} exists already (id {other}); a name picks one drone, so choose another", drone.name));
    }
    refuse_host_run(&drone.graph)?;
    refuse_unusable_vault(state, &drone.graph, who.1)?;
    let fields = trigger_fields_of(body)?.unwrap_or_else(by_hand_fields);
    let report = check_graph(state, &drone.graph, &fields, None);
    if !report.ok() {
        return Err(refused(&report));
    }
    lay_out(&mut drone.graph);
    let saved = upsert_drone_as(state, drone, &saved_by(who.1))?;
    Ok(saved_answer(&saved, &report))
}

/// Whether the agent may change this drone: the one that made it, or one it was given. Any other asks the person first, which is
/// slice 4's notice and veto; until then it is refused, and says whose it is.
fn may_change(state: &AppState, who: (&str, &str), drone: &DroneDefinition) -> Result<(), String> {
    let access = state.id_store.access_get(&drone.id).map_err(|e| format!("drone: {e}"))?;
    if access.allows(who.1) {
        return Ok(());
    }
    let owner = if access.owner.is_empty() { "a person".to_string() } else { access.owner.clone() };
    Err(format!("FORBIDDEN: {:?} was made by {owner} and not given to you, so you can't change it; ask its owner, or a person", drone.name))
}

/// The nodes that differ between two graphs, by id: added, removed and changed, for an agent that must decide whether to re-read.
fn difference(current: &DroneGraph, proposed: &DroneGraph) -> Value {
    let by_id = |g: &DroneGraph| g.nodes.iter().map(|n| (n.id.clone(), n.data.clone())).collect::<std::collections::BTreeMap<_, _>>();
    let (a, b) = (by_id(current), by_id(proposed));
    json!({
        "added_in_yours": b.keys().filter(|k| !a.contains_key(*k)).collect::<Vec<_>>(),
        "removed_in_yours": a.keys().filter(|k| !b.contains_key(*k)).collect::<Vec<_>>(),
        "changed": a.iter().filter(|(k, v)| b.get(*k).is_some_and(|w| w != *v)).map(|(k, _)| k).collect::<Vec<_>>(),
    })
}

/// The answer when a change names a revision that is not the current one: what is current, who saved it and when, and, for an
/// `update`, which nodes differ from what the agent proposes. There is no merge: the agent re-reads, or applies its change on top.
fn conflict(state: &AppState, drone: &DroneDefinition, current: &str, proposed: Option<&DroneGraph>) -> String {
    let latest = state.id_store.version_list(&drone.id, 1).ok().and_then(|rows| rows.into_iter().next());
    let mut v = json!({
        "current_revision": current,
        "saved_by": latest.as_ref().map(|l| l.saved_by.clone()),
        "saved_at": latest.as_ref().map(|l| l.saved_at),
    });
    if let Some(p) = proposed {
        v["difference"] = difference(&drone.graph, p);
    }
    format!("CONFLICT: {:?} changed since the revision you named; read it again with get, or apply your change to the current one: {v}", drone.name)
}

/// The revision a change says it was made from.
fn expected_revision(body: &Value) -> Result<String, String> {
    let r = text(body, "expected_revision");
    if r.is_empty() {
        return Err("INVALID_ARG: this needs `expected_revision`, the revision you read (get or list says it)".to_string());
    }
    Ok(r)
}

/// `update`: a change to a drone's name, description or graph, made from a revision.
pub(super) fn update(state: &AppState, who: (&str, &str), body: &Value) -> Result<Value, String> {
    let drone = find(state, body)?;
    may_change(state, who, &drone)?;
    let expected = expected_revision(body)?;
    let new_name = text(body, "name");
    let new_description = body.get("description").and_then(Value::as_str).map(|s| s.trim().to_string());
    let new_graph = graph_of(body)?;
    if new_name.is_empty() && new_description.is_none() && new_graph.is_none() {
        return Err("INVALID_ARG: update changes at least one of name, description or graph".to_string());
    }
    let _one_at_a_time = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    // Read again under the lock: the drone the revision is compared with is the one that is saved over.
    let drone = find(state, body)?;
    let current = revision(&drone.name, &drone.description, &drone.graph);
    if current != expected {
        return Err(conflict(state, &drone, &current, new_graph.as_ref()));
    }
    if !new_name.is_empty() {
        if let Some(other) = name_taken(state, &new_name, &drone.id) {
            return Err(format!("INVALID_ARG: a drone named {new_name:?} exists already (id {other}); choose another name"));
        }
    }
    let mut next = drone.clone();
    if !new_name.is_empty() {
        next.name = new_name;
    }
    if let Some(d) = new_description {
        next.description = d;
    }
    let report = match new_graph {
        Some(mut graph) => {
            refuse_host_run(&graph)?;
            refuse_unusable_vault(state, &graph, who.1)?;
            let fields = match trigger_fields_of(body)? {
                Some(f) => f,
                None => payload_fields(state, &drone.id),
            };
            let report = check_graph(state, &graph, &fields, Some(&drone.id));
            if !report.ok() {
                return Err(refused(&report));
            }
            lay_out(&mut graph);
            next.graph = graph;
            report
        }
        None => check_graph(state, &next.graph, &payload_fields(state, &drone.id), Some(&drone.id)),
    };
    let saved = upsert_drone_as(state, next, &saved_by(who.1))?;
    Ok(saved_answer(&saved, &report))
}

/// `delete`: a drone no job that is on runs and no run is going. The answer to a refusal lists what holds it.
pub(super) fn delete(state: &AppState, who: (&str, &str), body: &Value) -> Result<Value, String> {
    let drone = find(state, body)?;
    may_change(state, who, &drone)?;
    let expected = expected_revision(body)?;
    let _one_at_a_time = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let drone = find(state, body)?;
    let current = revision(&drone.name, &drone.description, &drone.graph);
    if current != expected {
        return Err(conflict(state, &drone, &current, None));
    }
    let on: Vec<Value> = jobs_of(state, &drone.id).into_iter().filter(|j| j["enabled"] == true).collect();
    if !on.is_empty() {
        return Err(format!("CONFLICT: {:?} is run by a job that is on; turn the job off or delete it first (Schedule pause or delete): {}", drone.name, Value::Array(on)));
    }
    let going: Vec<String> = state
        .mstore
        .drone_runs_for(&drone.id, 50)
        .map_err(|e| format!("drone: {e}"))?
        .into_iter()
        .filter(|r| matches!(r.status.as_str(), "running" | "needs_attention" | "waiting"))
        .map(|r| r.id)
        .collect();
    if !going.is_empty() {
        return Err(format!("CONFLICT: {:?} has run(s) going ({}); let them end, or cancel them, first", drone.name, going.join(", ")));
    }
    let deleted = delete_drone_as(state, DeleteDroneReq { id: drone.id.clone() }, &saved_by(who.1))?;
    Ok(json!({ "deleted": deleted.deleted, "drone_id": drone.id, "name": drone.name }))
}

#[cfg(test)]
#[path = "drone_agent_write_tests.rs"]
mod tests;
